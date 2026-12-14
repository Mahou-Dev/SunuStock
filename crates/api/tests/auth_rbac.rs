//! Tests d'intégration complets Auth JWT + RBAC + Rate-limit + Audit contre une vraie base PostgreSQL 16.

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, TimeZone, Utc};
use http_body_util::BodyExt;
use serde_json::json;
use sqlx::PgPool;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertService, AnalyticsService, AuditService, AuthService, CatalogService, Clock,
    HealthService, PurchasingService, StockService, UnavailablePaymentStatusProvider,
};
use sunustock_infrastructure::{
    Argon2PasswordHasher, ImagePhotoProcessor, JwtTokenService, LocalDiskFileStorage,
    PgAlertRepository, PgAlertRuleRepository, PgAnalyticsRepository, PgAuditLogRepository,
    PgCategoryRepository, PgInventoryRepository, PgNotificationOutboxRepository,
    PgProductRepository, PgPurchaseOrderRepository, PgPurchasingUnitOfWork, PgRecipientResolver,
    PgRefreshTokenRepository, PgStockRepository, PgStockUnitOfWork, PgSupplierRepository,
    PgTransferRepository, PgUserRepository, PgWarehouseAccessRepository, PostgresReadinessProbe,
};
use sunustock_shared::{AuthTokensResponse, MeResponse, UserDto, UserListResponse};
use tower::ServiceExt;

const TEST_SECRET: &str = "sunustock-integration-test-jwt-secret-key-64-chars-minimum-ok";

struct TestClock(Mutex<DateTime<Utc>>);

impl TestClock {
    fn new(start: DateTime<Utc>) -> Self {
        Self(Mutex::new(start))
    }

    fn advance(&self, delta: Duration) {
        if let Ok(mut guard) = self.0.lock() {
            *guard += delta;
        }
    }
}

impl Clock for TestClock {
    fn now(&self) -> DateTime<Utc> {
        self.0.lock().map_or_else(|_| Utc::now(), |g| *g)
    }
}

fn build_test_app(
    pool: &PgPool,
    clock: Arc<TestClock>,
    rate_limit_burst: u32,
) -> Result<(Router, AuthService), Box<dyn std::error::Error>> {
    build_test_app_with_cookie_secure(pool, clock, rate_limit_burst, false)
}

fn build_test_app_with_cookie_secure(
    pool: &PgPool,
    clock: Arc<TestClock>,
    rate_limit_burst: u32,
    secure_cookies: bool,
) -> Result<(Router, AuthService), Box<dyn std::error::Error>> {
    let tokens = JwtTokenService::new(TEST_SECRET, 900, 604_800)?;
    let catalog = CatalogService::new(
        Arc::new(PgCategoryRepository::new(pool.clone())),
        Arc::new(PgProductRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(LocalDiskFileStorage::new(
            std::env::temp_dir().join("sunustock-auth-test-media"),
        )),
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
    let audit_repo = Arc::new(PgAuditLogRepository::new(pool.clone()));
    let audit = AuditService::new(audit_repo.clone(), audit_repo.clone(), clock.clone());
    let alerts = AlertService::new(
        Arc::new(PgAlertRuleRepository::new(pool.clone())),
        Arc::new(PgAlertRepository::new(pool.clone())),
        Arc::new(PgNotificationOutboxRepository::new(pool.clone())),
        Arc::new(PgRecipientResolver::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock.clone(),
    );
    let auth = AuthService::new(
        Arc::new(PgUserRepository::new(pool.clone())),
        Arc::new(PgRefreshTokenRepository::new(pool.clone())),
        audit_repo,
        Arc::new(Argon2PasswordHasher::owasp_default()),
        Arc::new(tokens),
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
        auth_rate_limit_per_second: 60,
        auth_rate_limit_burst: rate_limit_burst,
        refresh_ttl_seconds: 604_800,
        secure_cookies,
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

/// Vérifie qu'aucune réponse JSON ne contient jamais `"password"` ni `"hash"` (insensible à la casse).
fn assert_no_secret_leak(raw_body: &str, context: &str) {
    let lower = raw_body.to_ascii_lowercase();
    assert!(
        !lower.contains("password"),
        "Fuite potentielle de 'password' détectée dans {context}: {raw_body}"
    );
    assert!(
        !lower.contains("hash"),
        "Fuite potentielle de 'hash' détectée dans {context}: {raw_body}"
    );
}

async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<serde_json::Value>,
    client_ip: Option<&str>,
) -> Result<(StatusCode, axum::http::HeaderMap, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if uri == "/api/v1/auth/refresh" || uri == "/api/v1/auth/logout" {
        builder = builder.header("X-Requested-With", "SunuStock");
    }
    if let Some(ip) = client_ip {
        builder = builder.header("x-forwarded-for", ip);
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

#[sqlx::test(migrations = "../../migrations")]
async fn full_auth_lifecycle_rotation_reuse_logout_and_no_secret_leak(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 3, 10, 0, 0)
        .single()
        .unwrap_or_else(Utc::now);
    let clock = Arc::new(TestClock::new(start));
    let (app, auth) = build_test_app(&pool, clock.clone(), 50)?;

    let admin = auth
        .create_initial_admin("Admin Ziguinchor", "admin@sunustock.sn", "Casamance#2026!")
        .await?;

    // 1. Login invalide (email inconnu vs mot de passe faux -> même 401 RFC 7807 + timing comparable)
    let t1 = Instant::now();
    let (s_unk, h_unk, body_unk) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "inconnu@sunustock.sn", "password": "WrongPassword#123" })),
        Some("10.0.0.1"),
    )
    .await?;
    let dur_unknown = t1.elapsed();

    let t2 = Instant::now();
    let (s_bad, h_bad, body_bad) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "admin@sunustock.sn", "password": "WrongPassword#123" })),
        Some("10.0.0.1"),
    )
    .await?;
    let dur_wrong = t2.elapsed();

    assert_eq!(s_unk, StatusCode::UNAUTHORIZED);
    assert_eq!(s_bad, StatusCode::UNAUTHORIZED);
    assert_eq!(
        h_unk
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );
    assert_eq!(
        h_bad
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );
    assert_eq!(
        body_unk, body_bad,
        "Le corps 401 doit être strictement identique"
    );
    assert_no_secret_leak(&body_unk, "login 401");
    // Les deux ont exécuté Argon2id -> temps mesurable et comparable (non instantané)
    assert!(
        dur_unknown.as_millis() >= 5 && dur_wrong.as_millis() >= 5,
        "dummy Argon2id doit égaliser le temps de calcul (unknown={dur_unknown:?}, wrong={dur_wrong:?})"
    );

    // 2. Login valide Admin
    let (status, headers, body) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "admin@sunustock.sn", "password": "Casamance#2026!" })),
        Some("10.0.0.2"),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_no_secret_leak(&body, "POST /auth/login");
    let cookie = headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));

    let login_res: AuthTokensResponse = serde_json::from_str(&body)?;
    assert_eq!(login_res.user.id, admin.id);
    assert_eq!(login_res.expires_in, 900);

    // 3. GET /auth/me valide
    let (me_status, _, me_body) = send_json(
        &app,
        Method::GET,
        "/api/v1/auth/me",
        Some(&login_res.access_token),
        None,
        None,
    )
    .await?;
    assert_eq!(me_status, StatusCode::OK);
    assert_no_secret_leak(&me_body, "GET /auth/me");
    let me: MeResponse = serde_json::from_str(&me_body)?;
    assert_eq!(me.user.role, "admin");
    assert_eq!(me.permissions.len(), 30);
    assert!(me.permissions.iter().any(|p| p == "notifications:manage"));

    // 4. Expiration de l'access token après +15 min -> 401
    clock.advance(Duration::minutes(15));
    let (exp_status, _, exp_body) = send_json(
        &app,
        Method::GET,
        "/api/v1/auth/me",
        Some(&login_res.access_token),
        None,
        None,
    )
    .await?;
    assert_eq!(exp_status, StatusCode::UNAUTHORIZED);
    assert_no_secret_leak(&exp_body, "expired access token");

    // 5. Rotation du refresh token (R1 -> R2)
    let (ref_status, _, ref_body) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        Some(json!({ "refresh_token": login_res.refresh_token })),
        Some("10.0.0.2"),
    )
    .await?;
    assert_eq!(ref_status, StatusCode::OK);
    assert_no_secret_leak(&ref_body, "POST /auth/refresh");
    let rotated: AuthTokensResponse = serde_json::from_str(&ref_body)?;
    assert_ne!(rotated.refresh_token, login_res.refresh_token);

    // 6. Réutilisation tardive de l'ancien refresh token R1 (> 15 s de grâce) -> 401 ET révocation de toute la famille (R2 invalidé!)
    clock.advance(Duration::seconds(20));
    let (reuse_status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        Some(json!({ "refresh_token": login_res.refresh_token })),
        Some("10.0.0.99"),
    )
    .await?;
    assert_eq!(reuse_status, StatusCode::UNAUTHORIZED);

    let (r2_status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        Some(json!({ "refresh_token": rotated.refresh_token })),
        Some("10.0.0.2"),
    )
    .await?;
    assert_eq!(
        r2_status,
        StatusCode::UNAUTHORIZED,
        "R2 doit être révoqué dès la réutilisation frauduleuse de R1"
    );

    // 7. Re-login puis logout -> réutilisation du refresh après logout refusée (401)
    let (s_relog, _, b_relog) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "admin@sunustock.sn", "password": "Casamance#2026!" })),
        Some("10.0.0.2"),
    )
    .await?;
    assert_eq!(s_relog, StatusCode::OK);
    let session2: AuthTokensResponse = serde_json::from_str(&b_relog)?;

    let (s_logout, _, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/logout",
        Some(&session2.access_token),
        Some(json!({ "refresh_token": session2.refresh_token })),
        Some("10.0.0.2"),
    )
    .await?;
    assert_eq!(s_logout, StatusCode::NO_CONTENT);

    let (s_after_logout, _, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        Some(json!({ "refresh_token": session2.refresh_token })),
        Some("10.0.0.2"),
    )
    .await?;
    assert_eq!(s_after_logout, StatusCode::UNAUTHORIZED);

    // 8. Vérification audit_log (événements écrits + chaîne SHA-256 intacte)
    let audit_chain_valid: bool = sqlx::query_scalar!("SELECT verify_audit_log_chain() AS \"ok!\"")
        .fetch_one(&pool)
        .await?;
    assert!(
        audit_chain_valid,
        "La chaîne SHA-256 d'audit_log doit rester valide"
    );

    let reuse_logged: i64 = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!\" FROM audit_log WHERE action = 'auth.refresh.reuse_detected'"
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(reuse_logged, 3);

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn rbac_denies_all_users_routes_for_seller_and_manager_and_handles_deactivation(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let clock = Arc::new(TestClock::new(Utc::now()));
    let (app, auth) = build_test_app(&pool, clock, 50)?;

    auth.create_initial_admin("Admin Principal", "admin@sunustock.sn", "Casamance#2026!")
        .await?;

    let (_, _, admin_login_body) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "admin@sunustock.sn", "password": "Casamance#2026!" })),
        None,
    )
    .await?;
    let admin_tokens: AuthTokensResponse = serde_json::from_str(&admin_login_body)?;

    // Création d'un Vendeur et d'un Gestionnaire via POST /api/v1/users
    let (s_seller, _, b_seller) = send_json(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_tokens.access_token),
        Some(json!({
            "full_name": "Ousmane Vendeur",
            "email": "vendeur@sunustock.sn",
            "password": "Boucotte#2026!",
            "role": "seller"
        })),
        None,
    )
    .await?;
    assert_eq!(s_seller, StatusCode::CREATED);
    assert_no_secret_leak(&b_seller, "POST /users seller");
    let seller: UserDto = serde_json::from_str(&b_seller)?;

    let (s_mgr, _, b_mgr) = send_json(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_tokens.access_token),
        Some(json!({
            "full_name": "Aissatou Gestionnaire",
            "email": "gest@sunustock.sn",
            "password": "ManagerZig#2026!",
            "role": "stock_manager"
        })),
        None,
    )
    .await?;
    assert_eq!(s_mgr, StatusCode::CREATED);
    assert_no_secret_leak(&b_mgr, "POST /users stock_manager");

    // GET /users par Admin -> 200 sans fuite
    let (s_list, _, b_list) = send_json(
        &app,
        Method::GET,
        "/api/v1/users",
        Some(&admin_tokens.access_token),
        None,
        None,
    )
    .await?;
    assert_eq!(s_list, StatusCode::OK);
    assert_no_secret_leak(&b_list, "GET /users");
    let list: UserListResponse = serde_json::from_str(&b_list)?;
    assert_eq!(list.total, 3);

    // Login Vendeur & Gestionnaire
    let (_, _, b_s_tok) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "vendeur@sunustock.sn", "password": "Boucotte#2026!" })),
        None,
    )
    .await?;
    let seller_tokens: AuthTokensResponse = serde_json::from_str(&b_s_tok)?;

    let (_, _, b_m_tok) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "gest@sunustock.sn", "password": "ManagerZig#2026!" })),
        None,
    )
    .await?;
    let mgr_tokens: AuthTokensResponse = serde_json::from_str(&b_m_tok)?;

    // Vérifie 403 Forbidden sur CHAQUE route /api/v1/users pour Vendeur ET Gestionnaire
    let user_id_path = format!("/api/v1/users/{}", seller.id);
    let role_path = format!("/api/v1/users/{}/role", seller.id);
    let status_path = format!("/api/v1/users/{}/status", seller.id);
    let reset_path = format!("/api/v1/users/{}/reset-password", seller.id);

    for (label, token) in [
        ("seller", seller_tokens.access_token.as_str()),
        ("stock_manager", mgr_tokens.access_token.as_str()),
    ] {
        let checks = [
            (Method::GET, "/api/v1/users", None),
            (
                Method::POST,
                "/api/v1/users",
                Some(json!({
                    "full_name": "Intrus",
                    "email": "intrus@sunustock.sn",
                    "password": "IntrusPass#2026!",
                    "role": "seller"
                })),
            ),
            (Method::GET, user_id_path.as_str(), None),
            (
                Method::PATCH,
                role_path.as_str(),
                Some(json!({ "role": "admin" })),
            ),
            (
                Method::PATCH,
                status_path.as_str(),
                Some(json!({ "is_active": false })),
            ),
            (
                Method::POST,
                reset_path.as_str(),
                Some(json!({ "new_password": "ResetPass#2026!" })),
            ),
        ];

        for (method, path, payload) in checks {
            let (st, _, err_body) =
                send_json(&app, method.clone(), path, Some(token), payload, None).await?;
            assert_eq!(
                st,
                StatusCode::FORBIDDEN,
                "{label} doit recevoir 403 sur {method} {path} (body={err_body})"
            );
            assert_no_secret_leak(&err_body, "403 forbidden");
        }
    }

    // Admin change rôle du vendeur puis désactive son compte -> accès immédiatement bloqué (401)
    let (s_role, _, b_role) = send_json(
        &app,
        Method::PATCH,
        &role_path,
        Some(&admin_tokens.access_token),
        Some(json!({ "role": "stock_manager" })),
        None,
    )
    .await?;
    assert_eq!(s_role, StatusCode::OK);
    assert_no_secret_leak(&b_role, "PATCH /users/{id}/role");

    let (s_deact, _, b_deact) = send_json(
        &app,
        Method::PATCH,
        &status_path,
        Some(&admin_tokens.access_token),
        Some(json!({ "is_active": false })),
        None,
    )
    .await?;
    assert_eq!(s_deact, StatusCode::OK);
    assert_no_secret_leak(&b_deact, "PATCH /users/{id}/status");

    // Le jeton d'accès encore non expiré du compte désactivé est immédiatement rejeté (401)
    let (s_blocked, _, _) = send_json(
        &app,
        Method::GET,
        "/api/v1/auth/me",
        Some(&seller_tokens.access_token),
        None,
        None,
    )
    .await?;
    assert_eq!(s_blocked, StatusCode::UNAUTHORIZED);

    // Login d'un compte désactivé -> 401
    let (s_login_dis, _, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "vendeur@sunustock.sn", "password": "Boucotte#2026!" })),
        None,
    )
    .await?;
    assert_eq!(s_login_dis, StatusCode::UNAUTHORIZED);

    // Token falsifié / alg:none -> 401
    let (s_forged, _, _) = send_json(
        &app,
        Method::GET,
        "/api/v1/auth/me",
        Some("eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.eyJzdWIiOiIwMDAwMDAwMC0wMDAwLTAwMDAtMDAwMC0wMDAwMDAwMDAwMDAiLCJyb2xlIjoiYWRtaW4iLCJleHAiOjk5OTk5OTk5OTl9."),
        None,
        None,
    )
    .await?;
    assert_eq!(s_forged, StatusCode::UNAUTHORIZED);

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn lockout_change_password_reset_password_and_rate_limiting(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 3, 14, 0, 0)
        .single()
        .unwrap_or_else(Utc::now);
    let clock = Arc::new(TestClock::new(start));
    // Burst volontairement serré (6) pour tester 429 sur une IP dédiée
    let (app, auth) = build_test_app(&pool, clock.clone(), 6)?;

    let admin = auth
        .create_initial_admin("Admin Lock", "lockadmin@sunustock.sn", "TilenePro#2026!")
        .await?;

    // 5 échecs depuis IP 10.1.0.1 -> 401, 6e tentative -> 423 Locked
    for _ in 0..5 {
        let (st, _, _) = send_json(
            &app,
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(json!({ "email": "lockadmin@sunustock.sn", "password": "MauvaisPass#11" })),
            Some("10.1.0.1"),
        )
        .await?;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }

    let (st_locked, _, body_locked) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "lockadmin@sunustock.sn", "password": "TilenePro#2026!" })),
        Some("10.1.0.2"), // Autre IP pour ne pas confondre 423 et 429
    )
    .await?;
    assert_eq!(st_locked, StatusCode::LOCKED);
    assert_no_secret_leak(&body_locked, "423 locked");

    // Après 15 min + 1s -> déverrouillé et login OK + change-password
    clock.advance(Duration::minutes(15) + Duration::seconds(1));
    let (st_ok, _, body_ok) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "lockadmin@sunustock.sn", "password": "TilenePro#2026!" })),
        Some("10.1.0.3"),
    )
    .await?;
    assert_eq!(st_ok, StatusCode::OK);
    let tok: AuthTokensResponse = serde_json::from_str(&body_ok)?;

    // Mot de passe faible refusé en 422
    let (st_weak, _, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/change-password",
        Some(&tok.access_token),
        Some(json!({ "current_password": "TilenePro#2026!", "new_password": "password123" })),
        Some("10.1.0.4"),
    )
    .await?;
    assert_eq!(st_weak, StatusCode::UNPROCESSABLE_ENTITY);

    // Changement valide -> 204 et ancien refresh token révoqué
    let (st_chg, _, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/change-password",
        Some(&tok.access_token),
        Some(
            json!({ "current_password": "TilenePro#2026!", "new_password": "SuperNewPass#2026!" }),
        ),
        Some("10.1.0.4"),
    )
    .await?;
    assert_eq!(st_chg, StatusCode::NO_CONTENT);

    let (st_old_ref, _, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        Some(json!({ "refresh_token": tok.refresh_token })),
        Some("10.1.0.5"),
    )
    .await?;
    assert_eq!(st_old_ref, StatusCode::UNAUTHORIZED);

    // Reset password Admin sur lui-même -> 204
    let (st_relogin, _, b_relogin) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "lockadmin@sunustock.sn", "password": "SuperNewPass#2026!" })),
        Some("10.1.0.6"),
    )
    .await?;
    assert_eq!(st_relogin, StatusCode::OK);
    let tok2: AuthTokensResponse = serde_json::from_str(&b_relogin)?;

    let (st_reset, _, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/users/{}/reset-password", admin.id),
        Some(&tok2.access_token),
        Some(json!({ "new_password": "FinalReset#2026!" })),
        Some("10.1.0.6"),
    )
    .await?;
    assert_eq!(st_reset, StatusCode::NO_CONTENT);

    // Rate limiting 429 sur une même IP dépassant le burst (6)
    let mut got_429 = false;
    for _ in 0..8 {
        let (st, headers, body_rl) = send_json(
            &app,
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(json!({ "email": "nobody@sunustock.sn", "password": "x" })),
            Some("10.9.9.9"),
        )
        .await?;
        if st == StatusCode::TOO_MANY_REQUESTS {
            got_429 = true;
            assert_eq!(
                headers
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok()),
                Some("application/problem+json")
            );
            assert_no_secret_leak(&body_rl, "429 rate-limit");
            break;
        }
    }
    assert!(
        got_429,
        "Le rate-limiter /api/v1/auth/* doit renvoyer 429 Too Many Requests"
    );

    Ok(())
}

async fn send_custom_auth_post(
    app: &Router,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<serde_json::Value>,
) -> Result<(StatusCode, axum::http::HeaderMap, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder().method(Method::POST).uri(uri);
    for (k, v) in headers {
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
    let resp_headers = response.headers().clone();
    let bytes = response.into_body().collect().await?.to_bytes();
    let text = String::from_utf8(bytes.to_vec())?;
    Ok((status, resp_headers, text))
}

fn extract_set_cookie_header(headers: &axum::http::HeaderMap) -> Result<String, &'static str> {
    headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned)
        .ok_or("En-tête Set-Cookie absent")
}

fn extract_cookie_token_value(set_cookie: &str) -> Result<String, &'static str> {
    let first_pair = set_cookie
        .split(';')
        .next()
        .ok_or("Set-Cookie vide")?
        .trim();
    first_pair
        .strip_prefix("sunustock_refresh_token=")
        .map(ToOwned::to_owned)
        .ok_or("Cookie sunustock_refresh_token introuvable")
}

#[sqlx::test(migrations = "../../migrations")]
async fn cookie_security_attributes_and_csrf_protection_on_refresh_and_logout(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 14, 12, 0, 0)
        .single()
        .unwrap_or_else(Utc::now);
    let clock = Arc::new(TestClock::new(start));
    let (app_dev, auth) = build_test_app_with_cookie_secure(&pool, clock.clone(), 100, false)?;
    let (app_prod, _) = build_test_app_with_cookie_secure(&pool, clock, 100, true)?;

    auth.create_initial_admin("Admin CSRF", "csrf@sunustock.sn", "Casamance#2026!")
        .await?;

    // 1. Attributs cookie dev (secure=false) : HttpOnly, SameSite=Strict, Path=/api/v1/auth, sans Secure
    let (st_login, h_login, _) = send_json(
        &app_dev,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "csrf@sunustock.sn", "password": "Casamance#2026!" })),
        Some("10.5.0.1"),
    )
    .await?;
    assert_eq!(st_login, StatusCode::OK);
    let dev_cookie_hdr = extract_set_cookie_header(&h_login)?;
    assert!(dev_cookie_hdr.contains("HttpOnly"));
    assert!(dev_cookie_hdr.contains("SameSite=Strict"));
    assert!(dev_cookie_hdr.contains("Path=/api/v1/auth"));
    assert!(dev_cookie_hdr.contains("Max-Age=604800"));
    assert!(!dev_cookie_hdr.contains("; Secure"));
    let r1 = extract_cookie_token_value(&dev_cookie_hdr)?;
    let cookie_header = format!("sunustock_refresh_token={r1}");

    // 2. Sans X-Requested-With -> 403 RFC 7807 sur /refresh et /logout (sans révoquer ni tourner R1)
    for uri in ["/api/v1/auth/refresh", "/api/v1/auth/logout"] {
        let (st, h, body) = send_custom_auth_post(
            &app_dev,
            uri,
            &[
                ("cookie", &cookie_header),
                ("origin", "http://localhost:8081"),
            ],
            None,
        )
        .await?;
        assert_eq!(st, StatusCode::FORBIDDEN, "{uri} sans X-Requested-With");
        assert_eq!(
            h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
            Some("application/problem+json")
        );
        assert_no_secret_leak(&body, uri);
    }

    // 3. Avec X-Requested-With mais Origin malveillante ou nulle -> 403 RFC 7807 (et R1 intact)
    for bad_origin in ["https://evil.example", "null"] {
        for uri in ["/api/v1/auth/refresh", "/api/v1/auth/logout"] {
            let (st, h, _) = send_custom_auth_post(
                &app_dev,
                uri,
                &[
                    ("cookie", &cookie_header),
                    ("x-requested-with", "SunuStock"),
                    ("origin", bad_origin),
                    ("host", "localhost:8080"),
                ],
                None,
            )
            .await?;
            assert_eq!(st, StatusCode::FORBIDDEN, "{uri} origin={bad_origin}");
            assert_eq!(
                h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
                Some("application/problem+json")
            );
        }
    }

    // 4. Requête légitime avec cookie HttpOnly + X-Requested-With + Origin CORS autorisée -> 200 OK
    let (st_ok, h_ok, _) = send_custom_auth_post(
        &app_dev,
        "/api/v1/auth/refresh",
        &[
            ("cookie", &cookie_header),
            ("x-requested-with", "SunuStock"),
            ("origin", "http://localhost:8081"),
        ],
        None,
    )
    .await?;
    assert_eq!(st_ok, StatusCode::OK);
    let dev_ref_cookie = extract_set_cookie_header(&h_ok)?;
    assert!(!dev_ref_cookie.contains("; Secure"));
    let r2 = extract_cookie_token_value(&dev_ref_cookie)?;
    assert_ne!(r2, r1);

    // 5. Même origine Host + Origin (proxy trunk serve dev) + logout -> 200 puis 204
    let r2_cookie = format!("sunustock_refresh_token={r2}");
    let (st_same, h_same, _) = send_custom_auth_post(
        &app_dev,
        "/api/v1/auth/refresh",
        &[
            ("cookie", &r2_cookie),
            ("x-requested-with", "SunuStock"),
            ("host", "localhost:3000"),
            ("origin", "http://localhost:3000"),
        ],
        None,
    )
    .await?;
    assert_eq!(st_same, StatusCode::OK);
    let r3 = extract_cookie_token_value(&extract_set_cookie_header(&h_same)?)?;

    let r3_cookie = format!("sunustock_refresh_token={r3}");
    let (st_out, h_out, _) = send_custom_auth_post(
        &app_dev,
        "/api/v1/auth/logout",
        &[
            ("cookie", &r3_cookie),
            ("x-requested-with", "SunuStock"),
            ("host", "localhost:3000"),
            ("origin", "http://localhost:3000"),
        ],
        None,
    )
    .await?;
    assert_eq!(st_out, StatusCode::NO_CONTENT);
    let clear_dev = extract_set_cookie_header(&h_out)?;
    assert!(clear_dev.contains("Max-Age=0"));
    assert!(clear_dev.contains("HttpOnly; SameSite=Strict; Path=/api/v1/auth"));
    assert!(!clear_dev.contains("; Secure"));

    // 6. Mode secure_cookies=true (production/TLS) -> attribut `; Secure` posé sur login/refresh/logout
    let (st_p_login, h_p_login, _) = send_json(
        &app_prod,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "csrf@sunustock.sn", "password": "Casamance#2026!" })),
        Some("10.5.0.2"),
    )
    .await?;
    assert_eq!(st_p_login, StatusCode::OK);
    let prod_login_cookie = extract_set_cookie_header(&h_p_login)?;
    assert!(prod_login_cookie.contains("; Secure"));
    let p1 = extract_cookie_token_value(&prod_login_cookie)?;

    let p1_cookie = format!("sunustock_refresh_token={p1}");
    let (st_p_ref, h_p_ref, _) = send_custom_auth_post(
        &app_prod,
        "/api/v1/auth/refresh",
        &[
            ("cookie", &p1_cookie),
            ("x-requested-with", "SunuStock"),
            ("host", "app.sunustock.sn"),
            ("origin", "https://app.sunustock.sn"),
        ],
        None,
    )
    .await?;
    assert_eq!(st_p_ref, StatusCode::OK);
    let prod_ref_cookie = extract_set_cookie_header(&h_p_ref)?;
    assert!(prod_ref_cookie.contains("; Secure"));
    let p2 = extract_cookie_token_value(&prod_ref_cookie)?;

    let p2_cookie = format!("sunustock_refresh_token={p2}");
    let (st_p_out, h_p_out, _) = send_custom_auth_post(
        &app_prod,
        "/api/v1/auth/logout",
        &[
            ("cookie", &p2_cookie),
            ("x-requested-with", "SunuStock"),
            ("host", "app.sunustock.sn"),
            ("origin", "https://app.sunustock.sn"),
        ],
        None,
    )
    .await?;
    assert_eq!(st_p_out, StatusCode::NO_CONTENT);
    assert!(extract_set_cookie_header(&h_p_out)?.contains("; Secure"));

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_refresh_within_grace_window_preserves_family_and_late_reuse_revokes_all(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 14, 14, 0, 0)
        .single()
        .unwrap_or_else(Utc::now);
    let clock = Arc::new(TestClock::new(start));
    let (app, auth) = build_test_app_with_cookie_secure(&pool, clock.clone(), 100, false)?;

    auth.create_initial_admin("Admin Grace", "grace@sunustock.sn", "Casamance#2026!")
        .await?;

    let (st_login, h_login, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "grace@sunustock.sn", "password": "Casamance#2026!" })),
        Some("10.6.0.1"),
    )
    .await?;
    assert_eq!(st_login, StatusCode::OK);
    let r1 = extract_cookie_token_value(&extract_set_cookie_header(&h_login)?)?;
    let r1_cookie = format!("sunustock_refresh_token={r1}");

    // 1. Deux renouvellements rigoureusement simultanés (2 onglets) avec le même R1
    let req_headers = [
        ("cookie", r1_cookie.as_str()),
        ("x-requested-with", "SunuStock"),
        ("origin", "http://localhost:8081"),
    ];
    let (res_a, res_b) = tokio::join!(
        send_custom_auth_post(&app, "/api/v1/auth/refresh", &req_headers, None),
        send_custom_auth_post(&app, "/api/v1/auth/refresh", &req_headers, None),
    );
    let (st_a, h_a, body_a) = res_a?;
    let (st_b, h_b, body_b) = res_b?;
    assert_eq!(
        st_a,
        StatusCode::OK,
        "Premier onglet doit réussir: {body_a}"
    );
    assert_eq!(
        st_b,
        StatusCode::OK,
        "Second onglet dans la fenêtre de grâce doit réussir sans révoquer la famille: {body_b}"
    );
    let r2_a = extract_cookie_token_value(&extract_set_cookie_header(&h_a)?)?;
    let r2_b = extract_cookie_token_value(&extract_set_cookie_header(&h_b)?)?;
    assert_ne!(r2_a, r1);
    assert_ne!(r2_b, r1);
    assert_ne!(r2_a, r2_b);

    // Vérification piste d'audit : 1 rotated + 1 grace_accepted + 0 reuse_detected
    let rotated_count: i64 = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!\" FROM audit_log WHERE action = 'auth.refresh.rotated'"
    )
    .fetch_one(&pool)
    .await?;
    let grace_count: i64 = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!\" FROM audit_log WHERE action = 'auth.refresh.grace_accepted'"
    )
    .fetch_one(&pool)
    .await?;
    let reuse_before: i64 = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!\" FROM audit_log WHERE action = 'auth.refresh.reuse_detected'"
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(rotated_count, 1);
    assert_eq!(grace_count, 1);
    assert_eq!(reuse_before, 0);

    // 2. La famille reste valide : R2_a tourne vers R3
    let r2_a_cookie = format!("sunustock_refresh_token={r2_a}");
    let (st_r3, h_r3, _) = send_custom_auth_post(
        &app,
        "/api/v1/auth/refresh",
        &[("cookie", &r2_a_cookie), ("x-requested-with", "SunuStock")],
        None,
    )
    .await?;
    assert_eq!(st_r3, StatusCode::OK);
    let r3 = extract_cookie_token_value(&extract_set_cookie_header(&h_r3)?)?;

    // 3. Réutilisation tardive de R1 (> 15 s) -> 401 ET révocation de toute la famille (R3 et R2_b invalidés)
    clock.advance(Duration::seconds(16));
    let (st_late, _, _) = send_custom_auth_post(
        &app,
        "/api/v1/auth/refresh",
        &[("cookie", &r1_cookie), ("x-requested-with", "SunuStock")],
        None,
    )
    .await?;
    assert_eq!(st_late, StatusCode::UNAUTHORIZED);

    let r3_cookie = format!("sunustock_refresh_token={r3}");
    let (st_r3_after, _, _) = send_custom_auth_post(
        &app,
        "/api/v1/auth/refresh",
        &[("cookie", &r3_cookie), ("x-requested-with", "SunuStock")],
        None,
    )
    .await?;
    assert_eq!(
        st_r3_after,
        StatusCode::UNAUTHORIZED,
        "R3 doit être révoqué dès la réutilisation tardive de R1"
    );

    let reuse_after: i64 = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!\" FROM audit_log WHERE action = 'auth.refresh.reuse_detected'"
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(reuse_after, 2);

    // 4. Logout ne peut jamais être contourné même à l'intérieur de la fenêtre de grâce
    let (st_s1, h_s1, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "grace@sunustock.sn", "password": "Casamance#2026!" })),
        Some("10.6.0.2"),
    )
    .await?;
    assert_eq!(st_s1, StatusCode::OK);
    let s1 = extract_cookie_token_value(&extract_set_cookie_header(&h_s1)?)?;
    let s1_cookie = format!("sunustock_refresh_token={s1}");

    let (st_s2, h_s2, _) = send_custom_auth_post(
        &app,
        "/api/v1/auth/refresh",
        &[("cookie", &s1_cookie), ("x-requested-with", "SunuStock")],
        None,
    )
    .await?;
    assert_eq!(st_s2, StatusCode::OK);
    let s2 = extract_cookie_token_value(&extract_set_cookie_header(&h_s2)?)?;
    let s2_cookie = format!("sunustock_refresh_token={s2}");

    let (st_logout, _, _) = send_custom_auth_post(
        &app,
        "/api/v1/auth/logout",
        &[("cookie", &s2_cookie), ("x-requested-with", "SunuStock")],
        None,
    )
    .await?;
    assert_eq!(st_logout, StatusCode::NO_CONTENT);

    clock.advance(Duration::seconds(2));
    let (st_bypass, _, _) = send_custom_auth_post(
        &app,
        "/api/v1/auth/refresh",
        &[("cookie", &s1_cookie), ("x-requested-with", "SunuStock")],
        None,
    )
    .await?;
    assert_eq!(
        st_bypass,
        StatusCode::UNAUTHORIZED,
        "Logout doit invalider toute la famille même dans la fenêtre de grâce"
    );

    let audit_chain_valid: bool = sqlx::query_scalar!("SELECT verify_audit_log_chain() AS \"ok!\"")
        .fetch_one(&pool)
        .await?;
    assert!(audit_chain_valid);

    Ok(())
}
