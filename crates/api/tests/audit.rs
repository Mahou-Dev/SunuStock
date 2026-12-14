//! Tests d'intégration PostgreSQL 16 exhaustifs du module **Audit, Traçabilité, Chaînage de Hash
//! & Non-Répudiation** (`SunuStock` — P9).
//!
//! Couvre l'intégralité de l'Étape 3 :
//! 1. Immutabilité stricte (`UPDATE`, `DELETE`, `TRUNCATE`) par trigger PostgreSQL ET par séparation
//!    de rôle (`SET LOCAL ROLE sunustock_app` → SQLSTATE `42501` `permission denied`)
//! 2. Détection d'altération volontaire (`GET /api/v1/audit/verify` → `corrupted` avec `seq`/`id`
//!    exact), reprise paginée (`from_seq` / `max_rows` / `next_from_seq`), parité bit-à-bit
//!    Rust ↔ PostgreSQL du JSON canonique v2 et rétrocompatibilité `hash_version = 1`
//! 3. Concurrence : 50 écritures auditées simultanées derrière une barrière → chaîne linéaire
//!    strictement continue (`seq = 1..=N`), zéro trou, zéro fourche
//! 4. Atomicité bidirectionnelle : échec métier → 0 ligne d'audit ; panne injectée lors de l'écriture
//!    d'audit (`AuditWriteFaultHook`) → rollback intégral de la mutation métier (Produit, Utilisateur,
//!    Fournisseur, Vente/Stock)
//! 5. Rédaction obligatoire (redaction) : aucun secret (`password_hash`, `refresh_token`,
//!    `wave_api_key`, `wave_webhook_secret`, `jwt_secret`, `Authorization`) dans `audit_log`,
//!    propagation `User-Agent` / `X-Request-Id` (`correlation_id`) et diff lisible `GET /audit/{id}`
//! 6. RBAC strict : `401` anonyme, `403` Gestionnaire et Vendeur sur les 4 routes `/api/v1/audit*`,
//!    API strictement en lecture seule (`405` sur `POST`/`PUT`/`PATCH`/`DELETE`)
//! 7. Export CSV streaming (`GET /api/v1/audit/export.csv`) : neutralisation OWASP anti-injection de
//!    formules (`=`, `+`, `-`, `@`, `\t`), streaming multi-lots > 1 150 lignes, snapshot cohérent et
//!    auto-audit `audit.export_csv`
//! 8. Scénario complet de bout en bout (réception BC, vente comptoir, casse avec `before_state`,
//!    comptage inventaire, changement de rôle, filtrage/pagination keyset, `verify` OK, altération
//!    simulée, `verify` KO).

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::collections::HashSet;
use std::sync::Arc;
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertService, AnalyticsService, AppError, AuditLogRepository, AuditQueryRepository,
    AuditService, AuthService, CatalogService, HealthService, PurchasingService, RequestContext,
    StockService, UnavailablePaymentStatusProvider,
};
use sunustock_domain::{
    AuditAction, AuditEvent, AuditOutcome, AuditResourceType, NewAuditEvent, compute_audit_hash_v2,
};
use sunustock_infrastructure::{
    Argon2PasswordHasher, AuditWriteFaultHook, ImagePhotoProcessor, JwtTokenService,
    LocalDiskFileStorage, PgAlertRepository, PgAlertRuleRepository, PgAnalyticsRepository,
    PgAuditLogRepository, PgCategoryRepository, PgInventoryRepository,
    PgNotificationOutboxRepository, PgProductRepository, PgPurchaseOrderRepository,
    PgPurchasingUnitOfWork, PgRecipientResolver, PgRefreshTokenRepository, PgStockRepository,
    PgStockUnitOfWork, PgSupplierRepository, PgTransferRepository, PgUserRepository,
    PgWarehouseAccessRepository, PostgresReadinessProbe, SystemClock,
};
use sunustock_shared::{
    AuditEntryDetailDto, AuditListResponse, AuditVerifyResponse, CreateUserRequest,
    InventorySessionDto, ProductDto, PurchaseOrderDto, SaleDto, SupplierDto,
};
use tokio::sync::Barrier;
use tower::ServiceExt;
use uuid::Uuid;

const TEST_SECRET: &str = "sunustock-audit-integration-secret-key-at-least-64-characters-ok!";

#[derive(Default)]
struct FaultHooks {
    users: Option<AuditWriteFaultHook>,
    products: Option<AuditWriteFaultHook>,
    suppliers: Option<AuditWriteFaultHook>,
    stock: Option<AuditWriteFaultHook>,
}

struct AuditTestEnv {
    router: Router,
    admin_token: String,
    manager_token: String,
    seller_token: String,
    admin_id: Uuid,
    seller_id: Uuid,
    wh_a: Uuid,
    cat_id: Uuid,
}

fn build_audit_router(
    pool: &PgPool,
    hooks: FaultHooks,
) -> Result<(Router, AuthService), Box<dyn std::error::Error>> {
    let clock = Arc::new(SystemClock);
    let tokens = JwtTokenService::new(TEST_SECRET, 900, 604_800)?;
    let audit_repo = Arc::new(PgAuditLogRepository::new(pool.clone()));

    let mut user_repo = PgUserRepository::new(pool.clone());
    if let Some(hook) = hooks.users {
        user_repo = user_repo.with_audit_fault_hook(hook);
    }

    let mut product_repo = PgProductRepository::new(pool.clone());
    if let Some(hook) = hooks.products {
        product_repo = product_repo.with_audit_fault_hook(hook);
    }

    let mut supplier_repo = PgSupplierRepository::new(pool.clone());
    if let Some(hook) = hooks.suppliers {
        supplier_repo = supplier_repo.with_audit_fault_hook(hook);
    }

    let mut stock_uow = PgStockUnitOfWork::new(pool.clone());
    if let Some(hook) = hooks.stock {
        stock_uow = stock_uow.with_audit_fault_hook(hook);
    }

    let auth = AuthService::new(
        Arc::new(user_repo),
        Arc::new(PgRefreshTokenRepository::new(pool.clone())),
        audit_repo.clone(),
        Arc::new(Argon2PasswordHasher::owasp_default()),
        Arc::new(tokens),
        clock.clone(),
    );
    let catalog = CatalogService::new(
        Arc::new(PgCategoryRepository::new(pool.clone())),
        Arc::new(product_repo),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(LocalDiskFileStorage::new(
            std::env::temp_dir().join("sunustock-audit-test-media"),
        )),
        Arc::new(ImagePhotoProcessor),
        clock.clone(),
    );
    let purchasing = PurchasingService::new(
        Arc::new(supplier_repo),
        Arc::new(PgPurchaseOrderRepository::new(pool.clone())),
        Arc::new(PgPurchasingUnitOfWork::new(pool.clone())),
        Arc::new(UnavailablePaymentStatusProvider),
        clock.clone(),
    );
    let stock = StockService::new(
        Arc::new(PgStockRepository::new(pool.clone())),
        Arc::new(PgTransferRepository::new(pool.clone())),
        Arc::new(PgInventoryRepository::new(pool.clone())),
        Arc::new(stock_uow),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock.clone(),
    );
    let audit = AuditService::new(audit_repo.clone(), audit_repo, clock.clone());
    let alerts = AlertService::new(
        Arc::new(PgAlertRuleRepository::new(pool.clone())),
        Arc::new(PgAlertRepository::new(pool.clone())),
        Arc::new(PgNotificationOutboxRepository::new(pool.clone())),
        Arc::new(PgRecipientResolver::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock.clone(),
    );
    let analytics = AnalyticsService::new(
        Arc::new(PgAnalyticsRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock,
    );
    let health = HealthService::new(
        SERVICE_NAME,
        SERVICE_VERSION,
        vec![Arc::new(PostgresReadinessProbe::new(pool.clone()))],
    );
    let security = SecurityHttpConfig {
        cors_allowed_origins: vec!["http://localhost:8081".to_owned()],
        auth_rate_limit_per_second: 500,
        auth_rate_limit_burst: 500,
        refresh_ttl_seconds: 604_800,
        secure_cookies: false,
        ..SecurityHttpConfig::default()
    };

    let router = build_router(AppState::new(
        health,
        auth.clone(),
        catalog,
        purchasing,
        stock,
        audit,
        alerts,
        analytics,
        security,
    ));
    Ok((router, auth))
}

async fn setup_env(pool: &PgPool) -> Result<AuditTestEnv, Box<dyn std::error::Error>> {
    setup_env_with_hooks(pool, FaultHooks::default()).await
}

async fn setup_env_with_hooks(
    pool: &PgPool,
    hooks: FaultHooks,
) -> Result<AuditTestEnv, Box<dyn std::error::Error>> {
    let (router, auth) = build_audit_router(pool, FaultHooks::default())?;
    let ctx = RequestContext {
        actor_ip: Some("127.0.0.1".to_owned()),
        user_agent: Some("SunuStock-Test-Setup/1.0".to_owned()),
        correlation_id: Some("setup-corr-001".to_owned()),
    };

    let admin = auth
        .create_initial_admin(
            "Admin Audit",
            "admin-audit@sunustock.sn",
            "AdminCasamance#2026!",
        )
        .await?;
    let admin_login = auth
        .login("admin-audit@sunustock.sn", "AdminCasamance#2026!", &ctx)
        .await?;
    let admin_principal = auth.authenticate_bearer(&admin_login.access_token).await?;

    let _mgr = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Manager Audit".to_owned(),
                email: "manager-audit@sunustock.sn".to_owned(),
                phone: None,
                password: "ManagerCasamance#2026!".to_owned(),
                role: "stock_manager".to_owned(),
            },
            &ctx,
        )
        .await?;
    let seller = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Vendeur Audit".to_owned(),
                email: "seller-audit@sunustock.sn".to_owned(),
                phone: None,
                password: "VendeurCasamance#2026!".to_owned(),
                role: "seller".to_owned(),
            },
            &ctx,
        )
        .await?;

    let mgr_login = auth
        .login("manager-audit@sunustock.sn", "ManagerCasamance#2026!", &ctx)
        .await?;
    let seller_login = auth
        .login("seller-audit@sunustock.sn", "VendeurCasamance#2026!", &ctx)
        .await?;

    let wh_a = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO warehouses (id, code, name, warehouse_type) VALUES \
         ($1, 'MAG-ZIG', 'Magasin Principal Ziguinchor', 'main_store')",
    )
    .bind(wh_a)
    .execute(pool)
    .await?;

    sqlx::query("INSERT INTO user_warehouses (user_id, warehouse_id) VALUES ($1, $2)")
        .bind(seller.id)
        .bind(wh_a)
        .execute(pool)
        .await?;

    let cat_id = Uuid::now_v7();
    sqlx::query("INSERT INTO categories (id, code, name) VALUES ($1, 'CAT-ALIM', 'Alimentation')")
        .bind(cat_id)
        .execute(pool)
        .await?;

    // Reconstruit le routeur avec les hooks de panne demandés après la phase d'initialisation
    let (final_router, _) = if hooks.users.is_some()
        || hooks.products.is_some()
        || hooks.suppliers.is_some()
        || hooks.stock.is_some()
    {
        build_audit_router(pool, hooks)?
    } else {
        (router, auth)
    };

    Ok(AuditTestEnv {
        router: final_router,
        admin_token: admin_login.access_token,
        manager_token: mgr_login.access_token,
        seller_token: seller_login.access_token,
        admin_id: admin.id,
        seller_id: seller.id,
        wh_a,
        cat_id,
    })
}

async fn send_req(
    app: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
    extra_headers: &[(&str, &str)],
) -> Result<(StatusCode, HeaderMap, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let req = if let Some(val) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&val)?))?
    } else {
        builder.body(Body::empty())?
    };

    let response = app.clone().oneshot(req).await?;
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await?.to_bytes();
    let text = String::from_utf8(bytes.to_vec())?;
    Ok((status, headers, text))
}

fn parse_csv_line(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    let _ = chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_quotes = true;
        } else if c == ',' {
            cells.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    cells.push(cur);
    cells
}

#[sqlx::test(migrations = "../../migrations")]
async fn audit_log_rejects_update_delete_and_truncate_by_trigger_and_app_role(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let repo = PgAuditLogRepository::new(pool.clone());
    repo.append(AuditEvent::new(NewAuditEvent {
        actor_id: None,
        actor_ip: Some("10.0.0.10".to_owned()),
        user_agent: Some("immutability-test".to_owned()),
        correlation_id: Some("corr-immut-1".to_owned()),
        action: AuditAction::SystemSeedInitialized,
        resource_type: AuditResourceType::System,
        resource_id: None,
        outcome: Some(AuditOutcome::Success),
        before_state: None,
        after_state: Some(json!({ "check": "immutability" })),
        occurred_at: Utc::now(),
    }))
    .await?;

    let row_id: Uuid = sqlx::query_scalar("SELECT id FROM audit_log ORDER BY seq ASC LIMIT 1")
        .fetch_one(&pool)
        .await?;

    // 1. Trigger immutabilité (même en tant que propriétaire de la table) : UPDATE / DELETE / TRUNCATE refusés
    let upd_err = sqlx::query("UPDATE audit_log SET action = 'forged' WHERE id = $1")
        .bind(row_id)
        .execute(&pool)
        .await
        .err()
        .ok_or("UPDATE sur audit_log aurait dû échouer")?;
    assert!(
        upd_err.to_string().contains("immuable"),
        "Message d'erreur UPDATE inattendu: {upd_err}"
    );

    let del_err = sqlx::query("DELETE FROM audit_log WHERE id = $1")
        .bind(row_id)
        .execute(&pool)
        .await
        .err()
        .ok_or("DELETE sur audit_log aurait dû échouer")?;
    assert!(
        del_err.to_string().contains("immuable"),
        "Message d'erreur DELETE inattendu: {del_err}"
    );

    let trunc_err = sqlx::query("TRUNCATE TABLE audit_log")
        .execute(&pool)
        .await
        .err()
        .ok_or("TRUNCATE sur audit_log aurait dû échouer")?;
    assert!(
        trunc_err.to_string().contains("TRUNCATE") || trunc_err.to_string().contains("immuable"),
        "Message d'erreur TRUNCATE inattendu: {trunc_err}"
    );

    // Vérifie aussi que TRUNCATE est bloqué sur stock_movements (RG-07)
    let trunc_mv_err = sqlx::query("TRUNCATE TABLE stock_movements")
        .execute(&pool)
        .await
        .err()
        .ok_or("TRUNCATE sur stock_movements aurait dû échouer")?;
    assert!(
        trunc_mv_err.to_string().contains("TRUNCATE")
            || trunc_mv_err.to_string().contains("immuable"),
        "Message TRUNCATE stock_movements inattendu: {trunc_mv_err}"
    );

    // 2. Séparation des privilèges : sous SET LOCAL ROLE sunustock_app,
    //    SELECT et INSERT réussissent, tandis que UPDATE / DELETE / TRUNCATE échouent avec 42501 (permission denied).
    {
        let mut tx = pool.begin().await?;
        sqlx::query("SET LOCAL ROLE sunustock_app")
            .execute(&mut *tx)
            .await?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log")
            .fetch_one(&mut *tx)
            .await?;
        assert_eq!(count, 1);
        sqlx::query(
            "INSERT INTO audit_log (action, resource_type, outcome, after_state) \
             VALUES ('system.seed_initialized', 'system', 'success', '{\"role\":\"sunustock_app\"}'::jsonb)",
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }

    for (label, stmt) in [
        ("UPDATE", "UPDATE audit_log SET action = 'hacked'"),
        ("DELETE", "DELETE FROM audit_log"),
        ("TRUNCATE", "TRUNCATE TABLE audit_log"),
    ] {
        let mut tx = pool.begin().await?;
        sqlx::query("SET LOCAL ROLE sunustock_app")
            .execute(&mut *tx)
            .await?;
        let err = sqlx::query(stmt)
            .execute(&mut *tx)
            .await
            .err()
            .ok_or_else(|| format!("{label} sous sunustock_app aurait dû échouer"))?;
        let sqlstate = err
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .map(std::borrow::Cow::into_owned);
        assert_eq!(
            sqlstate.as_deref(),
            Some("42501"),
            "{label} sous sunustock_app doit renvoyer SQLSTATE 42501 (permission denied), reçu: {err}"
        );
        tx.rollback().await?;
    }

    let chain_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok, "La chaîne SHA-256 doit rester intacte");
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn tampering_detection_verify_batch_resume_and_bit_for_bit_rust_pg_parity(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let repo = PgAuditLogRepository::new(pool.clone());

    // 1. Insère un événement avec JSON complexe imbriqué, accents français, clés non triées, guillemets et retours ligne
    let complex_before = json!({
        "z_champ": "Thiebou Dieune \"maison\"\nLigne 2",
        "a_nested": { "é": 1, "b": [true, false, null, { "y": 2, "x": "café" }] },
        "m_vide": {}
    });
    let complex_after = json!({
        "prix_fcfa": 25000,
        "libellé": "Ciment SOCOCIM 50kg — Ziguinchor",
        "tags": ["matériaux", "bâtiment"]
    });
    repo.append(AuditEvent::new(NewAuditEvent {
        actor_id: Some(sunustock_domain::UserId::from_uuid(env.admin_id)),
        actor_ip: Some("196.207.211.42".to_owned()),
        user_agent: Some("Mozilla/5.0 (Casamance)".to_owned()),
        correlation_id: Some("corr-parity-01".to_owned()),
        action: AuditAction::ProductUpdated,
        resource_type: AuditResourceType::Product,
        resource_id: Some(Uuid::now_v7()),
        outcome: Some(AuditOutcome::Success),
        before_state: Some(complex_before),
        after_state: Some(complex_after),
        occurred_at: Utc::now(),
    }))
    .await?;

    // 2. Preuve de parité bit-à-bit Rust (compute_audit_hash_v2) == PostgreSQL (compute_audit_log_hash_v2)
    let all_rows = repo.fetch_chain_batch(1, None, 100).await?;
    assert!(all_rows.len() >= 6);
    for row in &all_rows {
        assert_eq!(row.hash_version, 2);
        let rust_hash = compute_audit_hash_v2(row);
        assert_eq!(
            rust_hash, row.current_hash,
            "Divergence de hash v2 entre Rust et PostgreSQL sur seq={} (action={})",
            row.seq, row.action
        );
    }

    // 3. Vérification complète OK via GET /api/v1/audit/verify
    let (st, _, body) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit/verify",
        Some(&env.admin_token),
        None,
        &[("x-request-id", "verify-full-ok")],
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "verify body: {body}");
    let report: AuditVerifyResponse = serde_json::from_str(&body)?;
    assert_eq!(report.status, "ok");
    assert!(!report.has_more);
    assert!(report.first_anomaly.is_none());
    assert_eq!(report.first_checked_seq, Some(1));
    assert!(report.checked_count >= 6);

    // 4. Vérification bornée + reprise incrémentale via from_seq / max_rows / next_from_seq
    let (st_p1, _, b_p1) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit/verify?from_seq=1&max_rows=3&batch_size=50",
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_p1, StatusCode::OK, "verify page 1: {b_p1}");
    let p1: AuditVerifyResponse = serde_json::from_str(&b_p1)?;
    assert_eq!(p1.status, "ok");
    assert_eq!(p1.checked_count, 3);
    assert_eq!(p1.first_checked_seq, Some(1));
    assert_eq!(p1.last_checked_seq, Some(3));
    assert!(p1.has_more);
    assert_eq!(p1.next_from_seq, Some(4));

    let (st_p2, _, b_p2) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit/verify?from_seq=4&max_rows=50&batch_size=50",
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_p2, StatusCode::OK, "verify page 2: {b_p2}");
    let p2: AuditVerifyResponse = serde_json::from_str(&b_p2)?;
    assert_eq!(p2.status, "ok");
    assert!(!p2.has_more);
    assert_eq!(p2.first_checked_seq, Some(4));

    // 5. Validation 422 des paramètres de verify
    for bad_qs in [
        "from_seq=0",
        "from_seq=5&to_seq=2",
        "max_rows=0",
        "max_rows=999999",
        "batch_size=10",
    ] {
        let (st_bad, _, _) = send_req(
            &env.router,
            Method::GET,
            &format!("/api/v1/audit/verify?{bad_qs}"),
            Some(&env.admin_token),
            None,
            &[],
        )
        .await?;
        assert_eq!(
            st_bad,
            StatusCode::UNPROCESSABLE_ENTITY,
            "verify?{bad_qs} doit renvoyer 422"
        );
    }

    // 6. Ancre absente (from_seq au-delà de la table) -> corrupted sequence_gap
    let (st_gap, _, b_gap) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit/verify?from_seq=99999",
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_gap, StatusCode::OK);
    let gap_rep: AuditVerifyResponse = serde_json::from_str(&b_gap)?;
    assert_eq!(gap_rep.status, "corrupted");
    assert_eq!(
        gap_rep.first_anomaly.as_ref().map(|a| a.kind.as_str()),
        Some("sequence_gap")
    );

    // 7. Vérifie le chemin de rétrocompatibilité hash_version = 1 via recompute_v1_hash
    let v1_recomputed = repo.recompute_v1_hash(1).await?;
    assert!(
        v1_recomputed.as_ref().is_some_and(|h| h.len() == 64),
        "recompute_v1_hash doit retourner un SHA-256 hex de 64 caractères"
    );

    // 8. Altération volontaire en base sur la ligne seq = 3 (simulation d'un superuser malveillant)
    let target_seq: i64 = 3;
    let target_id: Uuid = sqlx::query_scalar("SELECT id FROM audit_log WHERE seq = $1")
        .bind(target_seq)
        .fetch_one(&pool)
        .await?;

    sqlx::query("ALTER TABLE audit_log DISABLE TRIGGER trg_audit_log_immutable")
        .execute(&pool)
        .await?;
    sqlx::query(
        "UPDATE audit_log SET after_state = jsonb_set(COALESCE(after_state, '{}'::jsonb), '{tampered}', 'true'::jsonb) \
         WHERE seq = $1",
    )
    .bind(target_seq)
    .execute(&pool)
    .await?;
    sqlx::query("ALTER TABLE audit_log ENABLE TRIGGER trg_audit_log_immutable")
        .execute(&pool)
        .await?;

    // La fonction SQL verify_audit_log_chain() détecte immédiatement l'altération
    let pg_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(
        !pg_ok,
        "verify_audit_log_chain() doit retourner FALSE après altération"
    );

    // L'endpoint GET /api/v1/audit/verify signale l'anomalie exacte (seq = 3, id = target_id, hash_mismatch)
    let (st_ko, _, b_ko) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit/verify",
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_ko, StatusCode::OK, "verify corrupted: {b_ko}");
    let ko: AuditVerifyResponse = serde_json::from_str(&b_ko)?;
    assert_eq!(ko.status, "corrupted");
    let anomaly = ko
        .first_anomaly
        .ok_or("first_anomaly doit être présent après altération")?;
    assert_eq!(anomaly.seq, target_seq);
    assert_eq!(anomaly.id, target_id);
    assert_eq!(anomaly.kind, "hash_mismatch");
    assert_ne!(anomaly.expected, anomaly.actual);

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn fifty_concurrent_audit_writes_produce_unbroken_linear_chain(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    const WORKERS: usize = 50;
    let env = setup_env(&pool).await?;

    let initial_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log")
        .fetch_one(&pool)
        .await?;

    let barrier = Arc::new(Barrier::new(WORKERS));
    let mut handles = Vec::with_capacity(WORKERS);

    for idx in 0..WORKERS {
        let router = env.router.clone();
        let token = env.admin_token.clone();
        let b = barrier.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            let body = json!({
                "code": format!("CAT-CONC-{idx:02}"),
                "name": format!("Catégorie Concurrente {idx:02}")
            });
            let req_id = format!("conc-req-{idx:02}");
            let req_builder = Request::builder()
                .method(Method::POST)
                .uri("/api/v1/categories")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-request-id", req_id)
                .header(header::USER_AGENT, "SunuStock-Concurrency-Test/1.0");
            let payload = serde_json::to_vec(&body).unwrap_or_default();
            let req = req_builder
                .body(Body::from(payload))
                .map_err(|e| e.to_string())?;
            let Ok(resp) = router.oneshot(req).await;
            Ok::<StatusCode, String>(resp.status())
        }));
    }

    for handle in handles {
        let st = handle
            .await
            .map_err(|e| format!("join error: {e}"))?
            .map_err(|e| format!("task error: {e}"))?;
        assert_eq!(
            st,
            StatusCode::CREATED,
            "Chaque création concurrente doit réussir (201)"
        );
    }

    let expected_total = initial_count + i64::try_from(WORKERS)?;
    let rows = sqlx::query("SELECT seq, prev_hash, current_hash FROM audit_log ORDER BY seq ASC")
        .fetch_all(&pool)
        .await?;
    assert_eq!(
        i64::try_from(rows.len())?,
        expected_total,
        "Exactement 50 nouvelles entrées d'audit doivent avoir été ajoutées"
    );

    // Preuve mathématique : séquence continue 1..=N, aucun doublon de prev_hash (zéro fourche)
    let mut expected_prev = "0".repeat(64);
    let mut seen_prev = HashSet::with_capacity(rows.len());
    for (idx, row) in rows.iter().enumerate() {
        let seq: i64 = row.get("seq");
        let prev_hash: String = row.get("prev_hash");
        let current_hash: String = row.get("current_hash");
        assert_eq!(seq, i64::try_from(idx + 1)?, "Trou détecté dans seq");
        assert_eq!(prev_hash, expected_prev, "Fourche détectée sur seq={seq}");
        assert!(
            seen_prev.insert(prev_hash),
            "Fourche détectée : prev_hash dupliqué sur seq={seq}"
        );
        expected_prev = current_hash;
    }

    let pg_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(pg_ok);

    let (st_v, _, b_v) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit/verify",
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_v, StatusCode::OK);
    let rep: AuditVerifyResponse = serde_json::from_str(&b_v)?;
    assert_eq!(rep.status, "ok");
    assert_eq!(rep.checked_count, u64::try_from(expected_total)?);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn bidirectional_atomicity_business_failure_and_injected_audit_failure(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Setup sans panne : création d'un produit en stock (5 unités) pour tester la vente ensuite
    let base_env = setup_env(&pool).await?;

    let (st_prod, _, b_prod) = send_req(
        &base_env.router,
        Method::POST,
        "/api/v1/products",
        Some(&base_env.admin_token),
        Some(json!({
            "sku": "ATOM-001",
            "name": "Sac de Riz Brisé 50kg",
            "category_id": base_env.cat_id,
            "unit": "bag",
            "sale_price_centimes": 2_200_000,
            "min_stock_threshold_millis": 2000,
            "is_perishable": false
        })),
        &[],
    )
    .await?;
    assert_eq!(st_prod, StatusCode::CREATED, "create product: {b_prod}");
    let product: ProductDto = serde_json::from_str(&b_prod)?;

    // Ajuste le stock à +5 unités (5000 millièmes)
    let (st_adj, _, b_adj) = send_req(
        &base_env.router,
        Method::POST,
        "/api/v1/stock/adjustments",
        Some(&base_env.admin_token),
        Some(json!({
            "product_id": product.id,
            "warehouse_id": base_env.wh_a,
            "quantity_delta_millis": 5000,
            "reason": "Dotation initiale pour test atomicité"
        })),
        &[("idempotency-key", "adj-atom-init-001")],
    )
    .await?;
    assert_eq!(st_adj, StatusCode::CREATED, "adjust stock: {b_adj}");

    // Sens A : une opération métier qui échoue ne doit écrire AUCUNE entrée d'audit
    let audit_before_biz_fail: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log")
        .fetch_one(&pool)
        .await?;

    // A1. Doublon SKU -> 409
    let (st_dup, _, _) = send_req(
        &base_env.router,
        Method::POST,
        "/api/v1/products",
        Some(&base_env.admin_token),
        Some(json!({
            "sku": "ATOM-001",
            "name": "Doublon",
            "category_id": base_env.cat_id,
            "unit": "bag",
            "sale_price_centimes": 2_200_000,
            "min_stock_threshold_millis": 1000,
            "is_perishable": false
        })),
        &[],
    )
    .await?;
    assert_eq!(st_dup, StatusCode::CONFLICT);

    // A2. Vente avec stock insuffisant (demande 999 sur 5) -> 422 / 409
    let (st_insuff, _, _) = send_req(
        &base_env.router,
        Method::POST,
        "/api/v1/stock/sales",
        Some(&base_env.admin_token),
        Some(json!({
            "warehouse_id": base_env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": product.id, "quantity_millis": 999_000 }]
        })),
        &[("idempotency-key", "sale-fail-insufficient-001")],
    )
    .await?;
    assert!(
        st_insuff == StatusCode::UNPROCESSABLE_ENTITY || st_insuff == StatusCode::CONFLICT,
        "Vente sans stock suffisant attendue 422/409, reçu {st_insuff}"
    );

    let audit_after_biz_fail: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log")
        .fetch_one(&pool)
        .await?;
    assert_eq!(
        audit_after_biz_fail, audit_before_biz_fail,
        "Aucune ligne d'audit fantôme ne doit être écrite lors d'un échec métier"
    );

    // Sens B : panne injectée sur l'écriture d'audit -> rollback TOTAL de la mutation métier !
    let fail_hook: AuditWriteFaultHook = Arc::new(|_event| {
        Err(AppError::Internal(
            "panne injectée lors de l'écriture dans audit_log".to_owned(),
        ))
    });
    let (faulty_router, _) = build_audit_router(
        &pool,
        FaultHooks {
            users: Some(fail_hook.clone()),
            products: Some(fail_hook.clone()),
            suppliers: Some(fail_hook.clone()),
            stock: Some(fail_hook),
        },
    )?;

    let audit_before_fault: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log")
        .fetch_one(&pool)
        .await?;
    let products_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM products")
        .fetch_one(&pool)
        .await?;
    let suppliers_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM suppliers")
        .fetch_one(&pool)
        .await?;
    let sales_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sales")
        .fetch_one(&pool)
        .await?;
    let movements_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stock_movements")
        .fetch_one(&pool)
        .await?;
    let stock_before: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(quantity), 0)::BIGINT FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
    )
    .bind(product.id)
    .bind(base_env.wh_a)
    .fetch_one(&pool)
    .await?;
    assert_eq!(stock_before, 5);

    // B1. Création produit -> panne audit -> 500 + produit NON créé
    let (st_p_fail, _, _) = send_req(
        &faulty_router,
        Method::POST,
        "/api/v1/products",
        Some(&base_env.admin_token),
        Some(json!({
            "sku": "ROLLBACK-PROD-1",
            "name": "Produit Annulé",
            "category_id": base_env.cat_id,
            "unit": "unit",
            "sale_price_centimes": 100_000,
            "min_stock_threshold_millis": 1000,
            "is_perishable": false
        })),
        &[],
    )
    .await?;
    assert_eq!(st_p_fail, StatusCode::INTERNAL_SERVER_ERROR);

    // B2. Changement de rôle utilisateur -> panne audit -> 500 + rôle TOUJOURS 'seller'
    let (st_r_fail, _, _) = send_req(
        &faulty_router,
        Method::PATCH,
        &format!("/api/v1/users/{}/role", base_env.seller_id),
        Some(&base_env.admin_token),
        Some(json!({ "role": "stock_manager" })),
        &[],
    )
    .await?;
    assert_eq!(st_r_fail, StatusCode::INTERNAL_SERVER_ERROR);

    // B3. Création fournisseur -> panne audit -> 500 + fournisseur NON créé
    let (st_s_fail, _, _) = send_req(
        &faulty_router,
        Method::POST,
        "/api/v1/suppliers",
        Some(&base_env.admin_token),
        Some(json!({
            "code": "SUP-ROLLBACK-01",
            "name": "Fournisseur Rollback SA",
            "phone": "+221771234567"
        })),
        &[],
    )
    .await?;
    assert_eq!(st_s_fail, StatusCode::INTERNAL_SERVER_ERROR);

    // B4. Vente comptoir -> panne audit -> 500 + vente NON créée, stock TOUJOURS 5, 0 mouvement
    let (st_sale_fail, _, _) = send_req(
        &faulty_router,
        Method::POST,
        "/api/v1/stock/sales",
        Some(&base_env.admin_token),
        Some(json!({
            "warehouse_id": base_env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": product.id, "quantity_millis": 2000 }]
        })),
        &[("idempotency-key", "sale-audit-fault-rollback-001")],
    )
    .await?;
    assert_eq!(st_sale_fail, StatusCode::INTERNAL_SERVER_ERROR);

    // Vérifie le rollback intégral sur TOUTES les tables métier + audit_log
    let products_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM products")
        .fetch_one(&pool)
        .await?;
    let suppliers_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM suppliers")
        .fetch_one(&pool)
        .await?;
    let sales_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sales")
        .fetch_one(&pool)
        .await?;
    let movements_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stock_movements")
        .fetch_one(&pool)
        .await?;
    let stock_after: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(quantity), 0)::BIGINT FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
    )
    .bind(product.id)
    .bind(base_env.wh_a)
    .fetch_one(&pool)
    .await?;
    let seller_role: String = sqlx::query_scalar("SELECT role::TEXT FROM users WHERE id = $1")
        .bind(base_env.seller_id)
        .fetch_one(&pool)
        .await?;
    let audit_after_fault: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log")
        .fetch_one(&pool)
        .await?;

    assert_eq!(
        products_after, products_before,
        "Produit doit être rollback"
    );
    assert_eq!(
        suppliers_after, suppliers_before,
        "Fournisseur doit être rollback"
    );
    assert_eq!(sales_after, sales_before, "Vente doit être rollback");
    assert_eq!(
        movements_after, movements_before,
        "Mouvements stock doivent être rollback"
    );
    assert_eq!(stock_after, 5, "Le stock ne doit pas avoir été décrémenté");
    assert_eq!(
        seller_role, "seller",
        "Le rôle utilisateur ne doit pas avoir changé"
    );
    assert_eq!(
        audit_after_fault, audit_before_fault,
        "Aucune ligne d'audit partielle ne doit exister"
    );

    let chain_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn redaction_prevents_sensitive_fields_across_modules_and_detail_diff_works(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let repo = PgAuditLogRepository::new(pool.clone());

    // 1. Teste la redaction automatique sur un événement contenant tous les secrets interdits
    let redacted_event = AuditEvent::new(NewAuditEvent {
        actor_id: Some(sunustock_domain::UserId::from_uuid(env.admin_id)),
        actor_ip: Some("192.168.1.50".to_owned()),
        user_agent: Some("SunuStock-Redaction-Test/1.0".to_owned()),
        correlation_id: Some("corr-redact-001".to_owned()),
        action: AuditAction::SystemSeedInitialized,
        resource_type: AuditResourceType::System,
        resource_id: None,
        outcome: Some(AuditOutcome::Success),
        before_state: Some(json!({
            "password_hash": "$argon2id$v=19$m=19456,t=2,p=1$fakehash",
            "refresh_token": "raw-refresh-secret-value",
            "nested": {
                "wave_api_key": "wave_sn_prod_secret_999",
                "wave_webhook_secret": "whsec_wave_ultra_secret",
                "jwt_secret": "jwt-super-secret",
                "Authorization": "Bearer eyJ.secret.sig",
                "safe_label": "Ziguinchor"
            }
        })),
        after_state: Some(json!({
            "items": [
                { "access_token": "eyJ.access.secret", "sku": "RIZ-50" },
                { "api_key": "sk_live_secret", "qty": 10 }
            ]
        })),
        occurred_at: Utc::now(),
    });
    repo.append(redacted_event).await?;
    let redacted_id: Uuid =
        sqlx::query_scalar("SELECT id FROM audit_log WHERE correlation_id = 'corr-redact-001'")
            .fetch_one(&pool)
            .await?;

    // 2. Effectue un changement de rôle avec en-têtes User-Agent et X-Request-Id explicites
    let (st_role, _, b_role) = send_req(
        &env.router,
        Method::PATCH,
        &format!("/api/v1/users/{}/role", env.seller_id),
        Some(&env.admin_token),
        Some(json!({ "role": "stock_manager" })),
        &[
            ("user-agent", "SunuStock-AdminConsole/2.1"),
            ("x-request-id", "corr-role-change-42"),
            ("x-forwarded-for", "41.82.12.34"),
        ],
    )
    .await?;
    assert_eq!(st_role, StatusCode::OK, "role change: {b_role}");

    // 3. Vérifie sur TOUTES les lignes de audit_log qu'AUCUN secret en clair n'est présent
    let all_states =
        sqlx::query("SELECT seq, before_state::TEXT AS b, after_state::TEXT AS a FROM audit_log")
            .fetch_all(&pool)
            .await?;
    let forbidden_literals = [
        "AdminCasamance#2026!",
        "ManagerCasamance#2026!",
        "VendeurCasamance#2026!",
        "$argon2",
        "raw-refresh-secret-value",
        "wave_sn_prod_secret_999",
        "whsec_wave_ultra_secret",
        "jwt-super-secret",
        "eyJ.secret.sig",
        "eyJ.access.secret",
        "sk_live_secret",
    ];
    for row in &all_states {
        let seq: i64 = row.get("seq");
        let combined = format!(
            "{} {}",
            row.get::<Option<String>, _>("b").unwrap_or_default(),
            row.get::<Option<String>, _>("a").unwrap_or_default()
        );
        for secret in forbidden_literals {
            assert!(
                !combined.contains(secret),
                "FUITE DE SECRET '{secret}' détectée dans audit_log seq={seq}: {combined}"
            );
        }
    }

    // 4. Vérifie le détail de l'entrée redactée via GET /api/v1/audit/{id}
    let (st_red, _, b_red) = send_req(
        &env.router,
        Method::GET,
        &format!("/api/v1/audit/{redacted_id}"),
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_red, StatusCode::OK, "redacted detail: {b_red}");
    let red_dto: AuditEntryDetailDto = serde_json::from_str(&b_red)?;
    let before_val = red_dto
        .before_state
        .ok_or("before_state attendu sur l'entrée redactée")?;
    assert_eq!(before_val["password_hash"], "[REDACTED]");
    assert_eq!(before_val["refresh_token"], "[REDACTED]");
    assert_eq!(before_val["nested"]["wave_api_key"], "[REDACTED]");
    assert_eq!(before_val["nested"]["wave_webhook_secret"], "[REDACTED]");
    assert_eq!(before_val["nested"]["jwt_secret"], "[REDACTED]");
    assert_eq!(before_val["nested"]["Authorization"], "[REDACTED]");
    assert_eq!(before_val["nested"]["safe_label"], "Ziguinchor");

    // 5. Vérifie GET /api/v1/audit/{id} sur user.role.changed : diff ciblé + user_agent + correlation_id
    let role_audit_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM audit_log WHERE action = 'user.role.changed' AND resource_id = $1 ORDER BY seq DESC LIMIT 1",
    )
    .bind(env.seller_id)
    .fetch_one(&pool)
    .await?;

    let (st_det, _, b_det) = send_req(
        &env.router,
        Method::GET,
        &format!("/api/v1/audit/{role_audit_id}"),
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_det, StatusCode::OK, "role detail: {b_det}");
    let det: AuditEntryDetailDto = serde_json::from_str(&b_det)?;
    assert_eq!(det.action, "user.role.changed");
    assert_eq!(det.actor_email.as_deref(), Some("admin-audit@sunustock.sn"));
    assert_eq!(det.actor_ip.as_deref(), Some("41.82.12.34"));
    assert_eq!(
        det.user_agent.as_deref(),
        Some("SunuStock-AdminConsole/2.1")
    );
    assert_eq!(det.correlation_id.as_deref(), Some("corr-role-change-42"));
    assert_eq!(det.changes.len(), 1);
    assert_eq!(det.changes[0].path, "role");
    assert_eq!(det.changes[0].kind, "changed");
    assert_eq!(det.changes[0].before, Some(json!("seller")));
    assert_eq!(det.changes[0].after, Some(json!("stock_manager")));

    // 6. GET /api/v1/audit/{id} inexistant -> 404 RFC 7807
    let (st_404, _, _) = send_req(
        &env.router,
        Method::GET,
        &format!("/api/v1/audit/{}", Uuid::now_v7()),
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_404, StatusCode::NOT_FOUND);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn rbac_forbids_manager_and_seller_on_all_audit_endpoints_and_no_mutation_routes(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let sample_id: Uuid = sqlx::query_scalar("SELECT id FROM audit_log ORDER BY seq ASC LIMIT 1")
        .fetch_one(&pool)
        .await?;

    let endpoints = [
        "/api/v1/audit".to_owned(),
        format!("/api/v1/audit/{sample_id}"),
        "/api/v1/audit/verify".to_owned(),
        "/api/v1/audit/export.csv".to_owned(),
    ];

    // 1. Anonyme -> 401
    for uri in &endpoints {
        let (st, _, _) = send_req(&env.router, Method::GET, uri, None, None, &[]).await?;
        assert_eq!(
            st,
            StatusCode::UNAUTHORIZED,
            "GET {uri} sans jeton doit renvoyer 401"
        );
    }

    // 2. Gestionnaire & Vendeur -> 403 Forbidden sur TOUTES les routes d'audit
    for (role_label, token) in [
        ("stock_manager", env.manager_token.as_str()),
        ("seller", env.seller_token.as_str()),
    ] {
        for uri in &endpoints {
            let (st, headers, _) =
                send_req(&env.router, Method::GET, uri, Some(token), None, &[]).await?;
            assert_eq!(
                st,
                StatusCode::FORBIDDEN,
                "GET {uri} pour {role_label} doit renvoyer 403"
            );
            assert_eq!(
                headers
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok()),
                Some("application/problem+json")
            );
        }
    }

    // 3. Admin -> 200 OK sur les 4 routes GET
    for uri in &endpoints {
        let (st, _, _) = send_req(
            &env.router,
            Method::GET,
            uri,
            Some(&env.admin_token),
            None,
            &[],
        )
        .await?;
        assert_eq!(st, StatusCode::OK, "GET {uri} pour Admin doit renvoyer 200");
    }

    // 4. Aucune route d'écriture/suppression exposée sur /api/v1/audit* (405 Method Not Allowed)
    for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
        let (st_col, _, _) = send_req(
            &env.router,
            method.clone(),
            "/api/v1/audit",
            Some(&env.admin_token),
            Some(json!({})),
            &[],
        )
        .await?;
        assert_eq!(
            st_col,
            StatusCode::METHOD_NOT_ALLOWED,
            "{method} /api/v1/audit ne doit pas exister (405 attendu)"
        );

        let (st_item, _, _) = send_req(
            &env.router,
            method.clone(),
            &format!("/api/v1/audit/{sample_id}"),
            Some(&env.admin_token),
            Some(json!({})),
            &[],
        )
        .await?;
        assert_eq!(
            st_item,
            StatusCode::METHOD_NOT_ALLOWED,
            "{method} /api/v1/audit/{{id}} ne doit pas exister (405 attendu)"
        );
    }

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn csv_export_neutralizes_formula_injection_streams_large_volume_and_self_audits(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let repo = PgAuditLogRepository::new(pool.clone());

    // 1. Insère des événements portant des charges d'injection de formules CSV (=, +, -, @, \t)
    let malicious_payloads = [
        ("=CMD|' /C calc'!A0", "+1+1"),
        ("-2+3", "@SUM(1+1)"),
        ("\t=HYPERLINK(\"http://evil.sn\")", "\r=1+2"),
    ];
    for (ua, corr) in malicious_payloads {
        repo.append(AuditEvent::new(NewAuditEvent {
            actor_id: Some(sunustock_domain::UserId::from_uuid(env.admin_id)),
            actor_ip: Some("10.10.0.1".to_owned()),
            user_agent: Some(ua.to_owned()),
            correlation_id: Some(corr.to_owned()),
            action: AuditAction::ProductCreated,
            resource_type: AuditResourceType::Product,
            resource_id: Some(Uuid::now_v7()),
            outcome: Some(AuditOutcome::Success),
            before_state: None,
            after_state: Some(json!({ "name": "=1+1", "sku": "CSV-SEC" })),
            occurred_at: Utc::now(),
        }))
        .await?;
    }

    // 2. Insère 1 150 lignes supplémentaires (> 2 lots de 500) pour éprouver le streaming O(1) multi-lots
    sqlx::query(
        "INSERT INTO audit_log (action, resource_type, outcome, after_state) \
         SELECT 'system.seed_initialized', 'system', 'success', jsonb_build_object('batch_idx', g) \
         FROM generate_series(1, 1150) AS g",
    )
    .execute(&pool)
    .await?;

    let expected_snapshot_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log")
        .fetch_one(&pool)
        .await?;
    assert!(
        expected_snapshot_rows > 1150,
        "Volume attendu > 1150, obtenu {expected_snapshot_rows}"
    );

    // 3. Export CSV complet (streaming multi-lots, ordre ASC par défaut)
    let (st, headers, csv_body) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit/export.csv",
        Some(&env.admin_token),
        None,
        &[("x-request-id", "csv-export-large-01")],
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("text/csv; charset=utf-8")
    );
    assert_eq!(
        headers
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let disp = headers
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(disp.starts_with("attachment; filename=\"sunustock-audit-"));

    // Note : une cellule avec \r interne est entre guillemets RFC 4180, donc on vérifie l'en-tête et le comptage
    assert!(csv_body.starts_with(
        "seq,id,occurred_at,action,outcome,resource_type,resource_id,actor_id,actor_email,actor_ip,user_agent,correlation_id,before_state,after_state,prev_hash,current_hash\r\n"
    ));

    // Vérifie que toutes les formules malveillantes ont été préfixées par `'`
    // (les espaces/tabulations en tête de user_agent/correlation_id sont normalisés par trim, puis neutralisés)
    assert!(csv_body.contains("'=CMD|' /C calc'!A0"));
    assert!(csv_body.contains("'+1+1"));
    assert!(csv_body.contains("'-2+3"));
    assert!(csv_body.contains("'@SUM(1+1)"));
    assert!(csv_body.contains("'=HYPERLINK(\"\"http://evil.sn\"\")"));
    assert!(csv_body.contains("'=1+2"));

    // Vérifie aussi une cellule commençant par `\t` brut en base (sans passer par trim applicatif)
    sqlx::query(
        "INSERT INTO audit_log (action, resource_type, outcome, user_agent) \
         VALUES ('product.created', 'product', 'success', E'\\t=TAB_INJECT')",
    )
    .execute(&pool)
    .await?;

    // Vérifie aussi l'export filtré DESC sur action=product.created (nos 3 + 1 lignes malveillantes)
    let (st_f, _, csv_filtered) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit/export.csv?action=product.created&order=desc",
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_f, StatusCode::OK);
    assert!(
        csv_filtered.contains("'\t=TAB_INJECT"),
        "Une cellule commençant par \\t doit être neutralisée par ': {csv_filtered}"
    );
    let lines: Vec<&str> = csv_filtered
        .split("\r\n")
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(
        lines.len(),
        5,
        "1 en-tête + 4 lignes product.created attendues"
    );

    let mut prev_seq = i64::MAX;
    for data_line in &lines[1..] {
        let cols = parse_csv_line(data_line);
        assert_eq!(cols.len(), 16, "Chaque ligne CSV doit contenir 16 colonnes");
        let seq: i64 = cols[0].parse()?;
        assert!(seq < prev_seq, "L'ordre DESC doit être respecté");
        prev_seq = seq;
        // Aucune cellule ne doit commencer par un caractère de formule non neutralisé
        for cell in &cols {
            let first = cell.chars().next();
            assert!(
                !matches!(first, Some('=' | '+' | '-' | '@' | '\t' | '\r')),
                "Cellule formule non neutralisée détectée: {cell:?}"
            );
        }
    }

    // Vérifie le nombre total d'entrées dans l'export complet (snapshot cohérent avant l'auto-audit)
    let sanitized_full = csv_body.replace("'\r=1+2", "'<CR>=1+2");
    let full_lines: Vec<&str> = sanitized_full
        .split("\r\n")
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(
        i64::try_from(full_lines.len() - 1)?,
        expected_snapshot_rows,
        "L'export streaming complet doit retourner exactement le snapshot figé ({expected_snapshot_rows} lignes)"
    );

    // Vérifie que l'auto-audit `audit.export_csv` a bien été enregistré (2 appels export)
    let export_audits: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM audit_log WHERE action = 'audit.export_csv'")
            .fetch_one(&pool)
            .await?;
    assert_eq!(export_audits, 2);

    // Vérifie les erreurs 422 sur filtres invalides (GET /audit & /audit/export.csv)
    for bad_uri in [
        "/api/v1/audit?action=unknown.action",
        "/api/v1/audit?resource_type=invalid_res",
        "/api/v1/audit?outcome=maybe",
        "/api/v1/audit?order=random",
        "/api/v1/audit?limit=0",
        "/api/v1/audit?limit=101",
        "/api/v1/audit?cursor=not-valid-base64",
        "/api/v1/audit?from=2026-12-10T00:00:00Z&to=2026-12-01T00:00:00Z",
        "/api/v1/audit/export.csv?action=unknown.action",
    ] {
        let (st_err, _, _) = send_req(
            &env.router,
            Method::GET,
            bad_uri,
            Some(&env.admin_token),
            None,
            &[],
        )
        .await?;
        assert_eq!(
            st_err,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{bad_uri} doit renvoyer 422"
        );
    }

    // Chaîne toujours 100 % valide sur > 1 150 lignes !
    let chain_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
#[allow(clippy::too_many_lines)]
async fn full_audit_scenario_sale_reception_role_change_filter_verify_and_tamper(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let t_start = Utc::now() - Duration::seconds(5);

    // 1. Créer fournisseur + produit
    let (st_sup, _, b_sup) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/suppliers",
        Some(&env.admin_token),
        Some(json!({
            "code": "SUP-SOCO-ZIG",
            "name": "SOCOCIM Distribution Ziguinchor",
            "phone": "+221771112233",
            "email": "ventes@sococim.sn"
        })),
        &[],
    )
    .await?;
    assert_eq!(st_sup, StatusCode::CREATED, "supplier: {b_sup}");
    let supplier: SupplierDto = serde_json::from_str(&b_sup)?;

    let (st_prod, _, b_prod) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/products",
        Some(&env.admin_token),
        Some(json!({
            "sku": "CIM-50KG",
            "name": "Ciment 32.5R 50kg",
            "category_id": env.cat_id,
            "unit": "bag",
            "sale_price_centimes": 420_000,
            "min_stock_threshold_millis": 5000,
            "is_perishable": false
        })),
        &[],
    )
    .await?;
    assert_eq!(st_prod, StatusCode::CREATED, "product: {b_prod}");
    let product: ProductDto = serde_json::from_str(&b_prod)?;

    // 2. Créer, valider et réceptionner un bon de commande (purchase_order.received)
    let (st_po, _, b_po) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/purchase-orders",
        Some(&env.manager_token),
        Some(json!({
            "supplier_id": supplier.id,
            "warehouse_id": env.wh_a,
            "lines": [{
                "product_id": product.id,
                "ordered_quantity_millis": 20_000,
                "unit_cost_centimes": 360_000,
                "vat_rate_bps": 1800
            }]
        })),
        &[],
    )
    .await?;
    assert_eq!(st_po, StatusCode::CREATED, "create PO: {b_po}");
    let po: PurchaseOrderDto = serde_json::from_str(&b_po)?;

    let (st_val, _, b_val) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", po.id),
        Some(&env.manager_token),
        Some(json!({ "expected_version": po.version })),
        &[],
    )
    .await?;
    assert_eq!(st_val, StatusCode::OK, "validate PO: {b_val}");
    let po_val: PurchaseOrderDto = serde_json::from_str(&b_val)?;

    let (st_rec, _, b_rec) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po.id),
        Some(&env.manager_token),
        Some(json!({
            "expected_version": po_val.version,
            "lines": [{
                "product_id": product.id,
                "received_quantity_millis": 20_000
            }]
        })),
        &[("x-request-id", "scenario-po-receive-01")],
    )
    .await?;
    assert_eq!(st_rec, StatusCode::OK, "receive PO: {b_rec}");

    // 3. Vente comptoir (DOIT générer sale.created dans la même transaction)
    let (st_sale, _, b_sale) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        Some(&env.seller_token),
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": product.id, "quantity_millis": 3000 }]
        })),
        &[
            ("idempotency-key", "scenario-sale-001"),
            ("x-request-id", "scenario-sale-req-01"),
            ("user-agent", "SunuStock-POS/1.0"),
        ],
    )
    .await?;
    assert_eq!(st_sale, StatusCode::CREATED, "sale: {b_sale}");
    let sale: SaleDto = serde_json::from_str(&b_sale)?;

    // 4. Sortie casse (DOIT contenir before_state & after_state)
    let (st_brk, _, b_brk) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/outputs",
        Some(&env.manager_token),
        Some(json!({
            "product_id": product.id,
            "warehouse_id": env.wh_a,
            "output_type": "breakage",
            "quantity_millis": 1000,
            "reason": "casse_manutention",
            "comment": "Sac déchiré lors du déchargement au magasin"
        })),
        &[("idempotency-key", "scenario-breakage-001")],
    )
    .await?;
    assert_eq!(st_brk, StatusCode::CREATED, "breakage: {b_brk}");

    // 5. Ouverture & saisie de comptage inventaire (DOIT générer inventory.opened & inventory.counts_recorded)
    let (st_inv, _, b_inv) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/inventories",
        Some(&env.manager_token),
        Some(json!({
            "warehouse_id": env.wh_a,
            "notes": "Inventaire mensuel Boucotte"
        })),
        &[],
    )
    .await?;
    assert_eq!(st_inv, StatusCode::CREATED, "open inv: {b_inv}");
    let inv: InventorySessionDto = serde_json::from_str(&b_inv)?;

    let (st_cnt, _, b_cnt) = send_req(
        &env.router,
        Method::PUT,
        &format!("/api/v1/inventories/{}/counts", inv.id),
        Some(&env.manager_token),
        Some(json!({
            "lines": [{ "product_id": product.id, "counted_quantity_millis": 16_000 }]
        })),
        &[],
    )
    .await?;
    assert_eq!(st_cnt, StatusCode::OK, "counts inv: {b_cnt}");

    // 6. Changement de rôle (user.role.changed)
    let (st_role, _, b_role) = send_req(
        &env.router,
        Method::PATCH,
        &format!("/api/v1/users/{}/role", env.seller_id),
        Some(&env.admin_token),
        Some(json!({ "role": "stock_manager" })),
        &[("x-request-id", "scenario-role-01")],
    )
    .await?;
    assert_eq!(st_role, StatusCode::OK, "role: {b_role}");

    let t_end = Utc::now() + Duration::seconds(5);

    // 7. Consultation filtrée GET /api/v1/audit?action=sale.created&resource_type=sale&outcome=success
    let (st_sale_q, _, b_sale_q) = send_req(
        &env.router,
        Method::GET,
        &format!(
            "/api/v1/audit?action=sale.created&resource_type=sale&resource_id={}&outcome=success&from={}&to={}",
            sale.id,
            t_start.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            t_end.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        ),
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_sale_q, StatusCode::OK, "filter sale: {b_sale_q}");
    let sale_list: AuditListResponse = serde_json::from_str(&b_sale_q)?;
    assert_eq!(sale_list.items.len(), 1);
    let sale_audit = &sale_list.items[0];
    assert_eq!(sale_audit.action, "sale.created");
    assert_eq!(sale_audit.resource_id, Some(sale.id));
    assert_eq!(
        sale_audit.correlation_id.as_deref(),
        Some("scenario-sale-req-01")
    );
    assert_eq!(sale_audit.user_agent.as_deref(), Some("SunuStock-POS/1.0"));

    // Vérifie que la casse dispose bien de before_state & after_state
    let (st_brk_q, _, b_brk_q) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit?action=stock.output.breakage",
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_brk_q, StatusCode::OK);
    let brk_list: AuditListResponse = serde_json::from_str(&b_brk_q)?;
    assert_eq!(brk_list.items.len(), 1);
    let (st_brk_d, _, b_brk_d) = send_req(
        &env.router,
        Method::GET,
        &format!("/api/v1/audit/{}", brk_list.items[0].id),
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_brk_d, StatusCode::OK);
    let brk_detail: AuditEntryDetailDto = serde_json::from_str(&b_brk_d)?;
    assert!(brk_detail.before_state.is_some());
    assert!(brk_detail.after_state.is_some());
    assert!(
        brk_detail.changes.iter().any(|c| {
            c.path == "warehouse_balance_millis"
                && c.before == Some(json!(17_000))
                && c.after == Some(json!(16_000))
        }),
        "Diff warehouse_balance_millis 17000 -> 16000 attendu, reçu: {:?}",
        brk_detail.changes
    );

    // Vérifie que inventory.counts_recorded et purchase_order.received sont bien tracés
    for expected_action in [
        "purchase_order.received",
        "inventory.opened",
        "inventory.counts_recorded",
        "user.role.changed",
    ] {
        let (st_a, _, b_a) = send_req(
            &env.router,
            Method::GET,
            &format!("/api/v1/audit?action={expected_action}"),
            Some(&env.admin_token),
            None,
            &[],
        )
        .await?;
        assert_eq!(st_a, StatusCode::OK);
        let list: AuditListResponse = serde_json::from_str(&b_a)?;
        assert!(
            !list.items.is_empty(),
            "L'action '{expected_action}' doit apparaître dans GET /api/v1/audit"
        );
    }

    // 8. Pagination keyset complète (ASC et DESC) avec limit=3 : zéro doublon, ordre strict
    for order in ["asc", "desc"] {
        let mut seen = HashSet::new();
        let mut cursor: Option<String> = None;
        let mut pages = 0usize;
        let mut prev_seq: Option<i64> = None;
        loop {
            let uri = match &cursor {
                Some(c) => format!(
                    "/api/v1/audit?resource_type=purchase_order&order={order}&limit=2&cursor={c}"
                ),
                None => format!("/api/v1/audit?resource_type=purchase_order&order={order}&limit=2"),
            };
            let (st_p, _, b_p) = send_req(
                &env.router,
                Method::GET,
                &uri,
                Some(&env.admin_token),
                None,
                &[],
            )
            .await?;
            assert_eq!(st_p, StatusCode::OK, "page {order}: {b_p}");
            let page: AuditListResponse = serde_json::from_str(&b_p)?;
            pages += 1;
            for item in &page.items {
                assert!(
                    seen.insert(item.seq),
                    "Doublon détecté en pagination {order}"
                );
                if let Some(p) = prev_seq {
                    if order == "asc" {
                        assert!(item.seq > p);
                    } else {
                        assert!(item.seq < p);
                    }
                }
                prev_seq = Some(item.seq);
            }
            if !page.has_more {
                break;
            }
            cursor = page.next_cursor;
            assert!(cursor.is_some());
        }
        assert_eq!(
            seen.len(),
            3,
            "3 événements purchase_order attendus (created, validated, received)"
        );
        assert_eq!(pages, 2, "limit=2 sur 3 items doit donner 2 pages");
    }

    // 9. GET /api/v1/audit/verify -> OK
    let (st_v1, _, b_v1) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit/verify",
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_v1, StatusCode::OK);
    let v1: AuditVerifyResponse = serde_json::from_str(&b_v1)?;
    assert_eq!(v1.status, "ok");

    // 10. Auto-audit : audit.list, audit.read et audit.verify présents !
    for self_action in ["audit.list", "audit.read", "audit.verify"] {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_log WHERE action = $1 AND resource_type = 'audit_log'",
        )
        .bind(self_action)
        .fetch_one(&pool)
        .await?;
        assert!(
            count >= 1,
            "Auto-audit '{self_action}' doit être enregistré"
        );
    }

    // 11. Altération simulée sur la ligne de vente -> GET /api/v1/audit/verify -> KO exact !
    sqlx::query("ALTER TABLE audit_log DISABLE TRIGGER trg_audit_log_immutable")
        .execute(&pool)
        .await?;
    sqlx::query(
        "UPDATE audit_log SET after_state = jsonb_set(after_state, '{total_ttc_centimes}', '0'::jsonb) \
         WHERE id = $1",
    )
    .bind(sale_audit.id)
    .execute(&pool)
    .await?;
    sqlx::query("ALTER TABLE audit_log ENABLE TRIGGER trg_audit_log_immutable")
        .execute(&pool)
        .await?;

    let (st_v2, _, b_v2) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/audit/verify",
        Some(&env.admin_token),
        None,
        &[],
    )
    .await?;
    assert_eq!(st_v2, StatusCode::OK);
    let v2: AuditVerifyResponse = serde_json::from_str(&b_v2)?;
    assert_eq!(v2.status, "corrupted");
    let anomaly = v2.first_anomaly.ok_or("first_anomaly attendu")?;
    assert_eq!(anomaly.id, sale_audit.id);
    assert_eq!(anomaly.seq, sale_audit.seq);
    assert_eq!(anomaly.kind, "hash_mismatch");

    Ok(())
}
