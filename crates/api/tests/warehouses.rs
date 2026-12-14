//! Tests d'intégration PostgreSQL 16 de l'endpoint `GET /api/v1/warehouses` (`FE4`).
//!
//! Vérifie :
//! - Rejet `401` RFC 7807 sans jeton Bearer ;
//! - `Admin` reçoit tous les dépôts actifs non archivés (inactifs et archivés exclus) ;
//! - `StockManager` et `Seller` ne reçoivent que leurs dépôts actifs affectés dans
//!   `user_warehouses` (*fail-closed*, liste vide si aucune affectation).

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::path::PathBuf;
use std::sync::Arc;
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertService, AnalyticsService, AuditService, AuthService, CatalogService, HealthService,
    PurchasingService, RequestContext, StockService, UnavailablePaymentStatusProvider,
};
use sunustock_infrastructure::{
    Argon2PasswordHasher, ImagePhotoProcessor, JwtTokenService, LocalDiskFileStorage,
    PgAlertRepository, PgAlertRuleRepository, PgAnalyticsRepository, PgAuditLogRepository,
    PgCategoryRepository, PgInventoryRepository, PgNotificationOutboxRepository,
    PgProductRepository, PgPurchaseOrderRepository, PgPurchasingUnitOfWork, PgRecipientResolver,
    PgRefreshTokenRepository, PgStockRepository, PgStockUnitOfWork, PgSupplierRepository,
    PgTransferRepository, PgUserRepository, PgWarehouseAccessRepository, PostgresReadinessProbe,
    SystemClock,
};
use sunustock_shared::{
    AuthTokensResponse, CreateUserRequest, ProblemDetails, WarehouseListResponse,
};
use tower::ServiceExt;
use uuid::Uuid;

const TEST_SECRET: &str = "sunustock-warehouses-integration-test-jwt-secret-64-chars-min!!";

fn build_test_router(pool: &PgPool) -> Result<(Router, AuthService), Box<dyn std::error::Error>> {
    let clock = Arc::new(SystemClock);
    let tokens = JwtTokenService::new(TEST_SECRET, 900, 604_800)?;
    let audit_repo = Arc::new(PgAuditLogRepository::new(pool.clone()));
    let auth = AuthService::new(
        Arc::new(PgUserRepository::new(pool.clone())),
        Arc::new(PgRefreshTokenRepository::new(pool.clone())),
        audit_repo.clone(),
        Arc::new(Argon2PasswordHasher::owasp_default()),
        Arc::new(tokens),
        clock.clone(),
    );
    let media_dir = PathBuf::from(format!("/tmp/sunustock-wh-test-{}", Uuid::now_v7()));
    let catalog = CatalogService::new(
        Arc::new(PgCategoryRepository::new(pool.clone())),
        Arc::new(PgProductRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(LocalDiskFileStorage::new(media_dir)),
        Arc::new(ImagePhotoProcessor),
        clock.clone(),
    );
    let purchasing = PurchasingService::new(
        Arc::new(PgSupplierRepository::new(pool.clone())),
        Arc::new(PgPurchaseOrderRepository::new(pool.clone())),
        Arc::new(PgPurchasingUnitOfWork::new(pool.clone())),
        Arc::new(UnavailablePaymentStatusProvider),
        clock.clone(),
    );
    let stock = StockService::new(
        Arc::new(PgStockRepository::new(pool.clone())),
        Arc::new(PgTransferRepository::new(pool.clone())),
        Arc::new(PgInventoryRepository::new(pool.clone())),
        Arc::new(PgStockUnitOfWork::new(pool.clone())),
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
        cors_allowed_origins: vec!["http://localhost:3000".to_owned()],
        auth_rate_limit_per_second: 60,
        auth_rate_limit_burst: 100,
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

async fn get_warehouses(
    router: &Router,
    token: Option<&str>,
) -> Result<(StatusCode, Option<String>, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/warehouses");
    if let Some(tok) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    let resp = router.clone().oneshot(builder.body(Body::empty())?).await?;
    let status = resp.status();
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let body = String::from_utf8(resp.into_body().collect().await?.to_bytes().to_vec())?;
    Ok((status, ct, body))
}

#[sqlx::test(migrations = "../../migrations")]
async fn warehouses_endpoint_enforces_auth_and_fail_closed_user_scope(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let (router, auth) = build_test_router(&pool)?;
    let admin_pwd = "AdminZiguinchor#2026!";
    let mgr_pwd = "ManagerBoucotte#2026!";
    let seller_pwd = "SellerCentreZig#2026!";

    let _ = auth
        .create_initial_admin("Admin Dépôts", "admin-wh@exemple.sn", admin_pwd)
        .await?;
    let admin_login = auth
        .login("admin-wh@exemple.sn", admin_pwd, &RequestContext::default())
        .await?;
    let admin_principal = auth.authenticate_bearer(&admin_login.access_token).await?;

    let mgr_dto = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Gestionnaire Boucotte".to_owned(),
                email: "mgr-wh@exemple.sn".to_owned(),
                phone: Some("+221770001010".to_owned()),
                password: mgr_pwd.to_owned(),
                role: "stock_manager".to_owned(),
            },
            &RequestContext::default(),
        )
        .await?;
    let seller_dto = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Vendeur Centre".to_owned(),
                email: "seller-wh@exemple.sn".to_owned(),
                phone: Some("+221770001020".to_owned()),
                password: seller_pwd.to_owned(),
                role: "seller".to_owned(),
            },
            &RequestContext::default(),
        )
        .await?;

    let mgr_login_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "email": "mgr-wh@exemple.sn", "password": mgr_pwd }).to_string(),
                ))?,
        )
        .await?;
    let mgr_tokens: AuthTokensResponse =
        serde_json::from_slice(&mgr_login_res.into_body().collect().await?.to_bytes())?;

    let seller_login_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "email": "seller-wh@exemple.sn", "password": seller_pwd }).to_string(),
                ))?,
        )
        .await?;
    let seller_tokens: AuthTokensResponse =
        serde_json::from_slice(&seller_login_res.into_body().collect().await?.to_bytes())?;

    // Prépare 4 dépôts : 2 actifs, 1 inactif, 1 archivé
    let wh_center = Uuid::now_v7();
    let wh_boucotte = Uuid::now_v7();
    let wh_inactive = Uuid::now_v7();
    let wh_archived = Uuid::now_v7();

    sqlx::query(
        "INSERT INTO warehouses (id, code, name, warehouse_type, address, is_active, deleted_at)
         VALUES
           ($1, 'DEP-01', 'Boutique Centre Ziguinchor', 'main_store'::warehouse_type, 'Avenue Émile Badiane', TRUE, NULL),
           ($2, 'DEP-02', 'Entrepôt Boucotte', 'warehouse'::warehouse_type, 'Boucotte Nord', TRUE, NULL),
           ($3, 'DEP-03', 'Dépôt Inactif', 'warehouse'::warehouse_type, NULL, FALSE, NULL),
           ($4, 'DEP-04', 'Dépôt Archivé', 'warehouse'::warehouse_type, NULL, TRUE, now())",
    )
    .bind(wh_center)
    .bind(wh_boucotte)
    .bind(wh_inactive)
    .bind(wh_archived)
    .execute(&pool)
    .await?;

    // 1. Anonyme -> 401 RFC 7807
    let (st_anon, ct_anon, body_anon) = get_warehouses(&router, None).await?;
    assert_eq!(st_anon, StatusCode::UNAUTHORIZED);
    assert_eq!(ct_anon.as_deref(), Some("application/problem+json"));
    let _prob: ProblemDetails = serde_json::from_str(&body_anon)?;

    // 2. Admin -> uniquement les 2 dépôts actifs non archivés triés par code
    let (st_adm, _, body_adm) = get_warehouses(&router, Some(&admin_login.access_token)).await?;
    assert_eq!(st_adm, StatusCode::OK);
    let adm_list: WarehouseListResponse = serde_json::from_str(&body_adm)?;
    assert_eq!(adm_list.total, 2);
    assert_eq!(adm_list.items[0].code, "DEP-01");
    assert_eq!(adm_list.items[0].warehouse_type, "main_store");
    assert_eq!(adm_list.items[1].code, "DEP-02");
    assert_eq!(adm_list.items[1].warehouse_type, "warehouse");

    // 3. Sans affectation -> fail-closed (liste vide) pour Gestionnaire et Vendeur
    let (st_mgr0, _, body_mgr0) = get_warehouses(&router, Some(&mgr_tokens.access_token)).await?;
    assert_eq!(st_mgr0, StatusCode::OK);
    let mgr0: WarehouseListResponse = serde_json::from_str(&body_mgr0)?;
    assert_eq!(mgr0.total, 0);

    let (st_sel0, _, body_sel0) =
        get_warehouses(&router, Some(&seller_tokens.access_token)).await?;
    assert_eq!(st_sel0, StatusCode::OK);
    let sel0: WarehouseListResponse = serde_json::from_str(&body_sel0)?;
    assert_eq!(sel0.total, 0);

    // 4. Affectations explicites (+ dépôt archivé assigné au vendeur -> exclu!)
    sqlx::query(
        "INSERT INTO user_warehouses (user_id, warehouse_id) VALUES ($1, $2), ($3, $4), ($3, $5)",
    )
    .bind(mgr_dto.id)
    .bind(wh_boucotte)
    .bind(seller_dto.id)
    .bind(wh_center)
    .bind(wh_archived)
    .execute(&pool)
    .await?;

    let (st_mgr1, _, body_mgr1) = get_warehouses(&router, Some(&mgr_tokens.access_token)).await?;
    assert_eq!(st_mgr1, StatusCode::OK);
    let mgr1: WarehouseListResponse = serde_json::from_str(&body_mgr1)?;
    assert_eq!(mgr1.total, 1);
    assert_eq!(mgr1.items[0].id, wh_boucotte);

    let (st_sel1, _, body_sel1) =
        get_warehouses(&router, Some(&seller_tokens.access_token)).await?;
    assert_eq!(st_sel1, StatusCode::OK);
    let sel1: WarehouseListResponse = serde_json::from_str(&body_sel1)?;
    assert_eq!(sel1.total, 1);
    assert_eq!(sel1.items[0].id, wh_center);

    // Vérifie qu'aucun Value JSON invalide n'est émis
    let raw_val: Value = serde_json::from_str(&body_sel1)?;
    assert_eq!(raw_val["items"][0]["is_active"], true);

    Ok(())
}
