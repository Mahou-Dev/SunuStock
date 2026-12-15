//! Point d'entrée binaire du serveur API `SunuStock` et commande CLI `create-admin`.

use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use sunustock_api::{
    AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router, run_healthcheck,
    serve_tls,
};
use sunustock_application::{
    AlertService, AnalyticsService, AuditService, AuthService, CatalogService, HealthService,
    PurchasingService, ReportService, ReportServiceConfig, StockService, SupplierPaymentService,
    TokenService,
};
#[cfg(feature = "pq-experimental")]
use sunustock_infrastructure::MlDsa65TokenService;
use sunustock_infrastructure::{
    AppConfig, Argon2PasswordHasher, CompositeReportRenderer, ImagePhotoProcessor, JwtTokenService,
    LocalDiskFileStorage, PgAlertRepository, PgAlertRuleRepository, PgAnalyticsRepository,
    PgAuditLogRepository, PgCategoryRepository, PgInventoryRepository,
    PgNotificationOutboxRepository, PgPaymentStatusProvider, PgPool, PgProductRepository,
    PgPurchaseOrderRepository, PgPurchasingUnitOfWork, PgRecipientResolver,
    PgRefreshTokenRepository, PgReportQueryRepository, PgStockRepository, PgStockUnitOfWork,
    PgSupplierPaymentRepository, PgSupplierPaymentUnitOfWork, PgSupplierRepository,
    PgTransferRepository, PgUserRepository, PgWarehouseAccessRepository, PostgresReadinessProbe,
    SystemClock, TokenSigningMode, build_payment_gateway_from_config,
    build_pq_tls_server_config_from_files, create_pool_lazy, init_tracing,
    install_pq_crypto_provider,
};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|arg| arg == "--healthcheck") {
        let port = std::env::var("APP_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8080);

        return match run_healthcheck(port) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("healthcheck failed: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if args.get(1).is_some_and(|cmd| cmd == "create-admin") {
        return match run_create_admin(&args[2..]).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("create-admin error: {err}");
                ExitCode::FAILURE
            }
        };
    }

    match run_server().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("sunustock-api startup error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn build_auth_service(
    pool: &PgPool,
    config: &AppConfig,
) -> Result<AuthService, Box<dyn std::error::Error>> {
    let tokens: Arc<dyn TokenService> = match config.token_signing_mode {
        TokenSigningMode::Hs256 => Arc::new(JwtTokenService::with_keyring(
            &config.jwt_active_kid,
            config.jwt_keyring(),
            config.jwt_access_ttl_seconds,
            config.jwt_refresh_ttl_seconds,
        )?),
        TokenSigningMode::MlDsa65Experimental => {
            #[cfg(feature = "pq-experimental")]
            {
                tracing::warn!(
                    kid = %config.jwt_active_kid,
                    "MODE EXPÉRIMENTAL ACTIF : signature JWT ML-DSA-65 (FIPS 204) — NON RECOMMANDÉ EN PRODUCTION"
                );
                Arc::new(MlDsa65TokenService::generate_ephemeral(
                    &config.jwt_active_kid,
                    config.jwt_access_ttl_seconds,
                    config.jwt_refresh_ttl_seconds,
                )?)
            }
            #[cfg(not(feature = "pq-experimental"))]
            {
                return Err(
                    "TOKEN_SIGNING_MODE=ml-dsa-65-experimental requiert la compilation avec `--features pq-experimental`"
                        .into(),
                );
            }
        }
    };

    Ok(AuthService::new(
        Arc::new(PgUserRepository::new(pool.clone())),
        Arc::new(PgRefreshTokenRepository::new(pool.clone())),
        Arc::new(PgAuditLogRepository::new(pool.clone())),
        Arc::new(Argon2PasswordHasher::owasp_default()),
        tokens,
        Arc::new(SystemClock),
    )
    .with_refresh_grace_seconds(config.auth_refresh_grace_seconds))
}

fn build_catalog_service(pool: &PgPool, config: &AppConfig) -> CatalogService {
    CatalogService::new(
        Arc::new(PgCategoryRepository::new(pool.clone())),
        Arc::new(PgProductRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(LocalDiskFileStorage::new(&config.media_root)),
        Arc::new(ImagePhotoProcessor),
        Arc::new(SystemClock),
    )
}

fn build_purchasing_service(pool: &PgPool) -> PurchasingService {
    PurchasingService::new(
        Arc::new(PgSupplierRepository::new(pool.clone())),
        Arc::new(PgPurchaseOrderRepository::new(pool.clone())),
        Arc::new(PgPurchasingUnitOfWork::new(pool.clone())),
        Arc::new(PgPaymentStatusProvider::new(pool.clone())),
        Arc::new(SystemClock),
    )
}

fn build_payment_service(
    pool: &PgPool,
    config: &AppConfig,
) -> Result<SupplierPaymentService, Box<dyn std::error::Error>> {
    let gateway = build_payment_gateway_from_config(config)?;
    Ok(SupplierPaymentService::new(
        Arc::new(PgSupplierPaymentRepository::new(pool.clone())),
        Arc::new(PgSupplierPaymentUnitOfWork::new(pool.clone())),
        gateway,
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(SystemClock),
    ))
}

fn build_stock_service(pool: &PgPool) -> StockService {
    StockService::new(
        Arc::new(PgStockRepository::new(pool.clone())),
        Arc::new(PgTransferRepository::new(pool.clone())),
        Arc::new(PgInventoryRepository::new(pool.clone())),
        Arc::new(PgStockUnitOfWork::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(SystemClock),
    )
}

fn build_audit_service(pool: &PgPool) -> AuditService {
    let repo = Arc::new(PgAuditLogRepository::new(pool.clone()));
    AuditService::new(repo.clone(), repo, Arc::new(SystemClock))
}

fn build_alert_service(pool: &PgPool) -> AlertService {
    AlertService::new(
        Arc::new(PgAlertRuleRepository::new(pool.clone())),
        Arc::new(PgAlertRepository::new(pool.clone())),
        Arc::new(PgNotificationOutboxRepository::new(pool.clone())),
        Arc::new(PgRecipientResolver::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(SystemClock),
    )
}

fn build_analytics_service(pool: &PgPool) -> AnalyticsService {
    AnalyticsService::new(
        Arc::new(PgAnalyticsRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(SystemClock),
    )
}

fn build_report_service(
    pool: &PgPool,
    config: &AppConfig,
    analytics: &AnalyticsService,
) -> ReportService {
    let report_config = ReportServiceConfig {
        max_pdf_rows: config.report_max_pdf_rows,
        max_xlsx_rows: config.report_max_xlsx_rows,
        max_concurrent_reports: config.report_max_concurrent,
        company_profile: config.company_profile.clone(),
        ..ReportServiceConfig::default()
    };
    ReportService::new(
        Arc::new(PgReportQueryRepository::new(pool.clone())),
        Arc::new(CompositeReportRenderer::new()),
        Arc::new(PgAuditLogRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        analytics.clone(),
        Arc::new(SystemClock),
        report_config,
    )
}

async fn run_create_admin(cli_args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    install_pq_crypto_provider();
    let config = AppConfig::from_env()?;
    let pool = create_pool_lazy(&config)?;
    let auth = build_auth_service(&pool, &config)?;

    let email = parse_flag(cli_args, "--email")
        .or_else(|| std::env::var("ADMIN_EMAIL").ok())
        .ok_or("email requis (--email <addr> ou ADMIN_EMAIL)")?;
    let name = parse_flag(cli_args, "--name")
        .or_else(|| std::env::var("ADMIN_NAME").ok())
        .unwrap_or_else(|| "Administrateur SunuStock".to_owned());
    let password = parse_flag(cli_args, "--password")
        .or_else(|| std::env::var("ADMIN_PASSWORD").ok())
        .ok_or("mot de passe requis (--password <pwd> ou ADMIN_PASSWORD)")?;

    let created = auth.create_initial_admin(&name, &email, &password).await?;
    println!(
        "Administrateur créé avec succès : id={} email={} role={}",
        created.id, created.email, created.role
    );
    Ok(())
}

fn parse_flag(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
}

async fn run_server() -> Result<(), Box<dyn std::error::Error>> {
    install_pq_crypto_provider();
    let config = AppConfig::from_env()?;
    init_tracing(&config);

    if let Some(dist_dir) = &config.frontend_dist_dir
        && (!dist_dir.is_dir() || !dist_dir.join("index.html").is_file())
    {
        return Err(format!(
            "FRONTEND_DIST_DIR invalide ({}) : le dossier doit exister et contenir index.html",
            dist_dir.display()
        )
        .into());
    }

    let pool = create_pool_lazy(&config)?;
    let auth_service = build_auth_service(&pool, &config)?;
    let catalog_service = build_catalog_service(&pool, &config);
    let purchasing_service = build_purchasing_service(&pool);
    let stock_service = build_stock_service(&pool);
    let audit_service = build_audit_service(&pool);
    let alert_service = build_alert_service(&pool);
    let analytics_service = build_analytics_service(&pool);
    let report_service = build_report_service(&pool, &config, &analytics_service);
    let payment_service = build_payment_service(&pool, &config)?;
    let pg_probe = Arc::new(PostgresReadinessProbe::new(pool));
    let health_service = HealthService::new(SERVICE_NAME, SERVICE_VERSION, vec![pg_probe]);
    let security_cfg = SecurityHttpConfig::from_app_config(&config);

    let state = AppState::new(
        health_service,
        auth_service,
        catalog_service,
        purchasing_service,
        stock_service,
        audit_service,
        alert_service,
        analytics_service,
        security_cfg,
    )
    .with_reports(report_service)
    .with_payments(payment_service)
    .with_webhook_rate_limit(
        config.wave_webhook_rate_limit_per_second,
        config.wave_webhook_rate_limit_burst,
    );

    let router = build_router(state);

    let addr = config.socket_addr();
    let listener = TcpListener::bind(addr).await?;

    if let (Some(cert_path), Some(key_path)) = (&config.tls_cert_path, &config.tls_key_path) {
        let tls_config = build_pq_tls_server_config_from_files(cert_path, key_path)?;
        tracing::info!(
            service = SERVICE_NAME,
            version = SERVICE_VERSION,
            %addr,
            tls = true,
            kx_group_preferred = "X25519MLKEM768",
            "Serveur SunuStock API démarré en HTTPS natif (TLS hybride post-quantique)"
        );
        serve_tls(listener, tls_config, router, shutdown_signal()).await?;
    } else {
        tracing::info!(
            service = SERVICE_NAME,
            version = SERVICE_VERSION,
            %addr,
            tls = false,
            "Serveur SunuStock API démarré"
        );

        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    }

    tracing::info!(
        service = SERVICE_NAME,
        "Arrêt propre du serveur SunuStock API"
    );
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sigterm) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sigterm.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
