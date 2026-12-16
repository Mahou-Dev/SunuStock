//! Tests d'intégration du service de fichiers statiques frontend par `sunustock-api` (`ADR-0007` / `A2`) :
//! - `FRONTEND_DIST_DIR` + repli SPA sur `index.html` uniquement hors `/api`, `/swagger-ui`, `/api-docs` et assets ;
//! - Politique `Cache-Control` différenciée (`no-cache` vs `immutable` sur hash vs `86400` sans hash) ;
//! - Précompression Brotli/Gzip (`ServeDir::precompressed_*`) et compression dynamique (`CompressionLayer`) ;
//! - `Content-Type: application/wasm` pour `.wasm`, `404 application/problem+json` sur `/api/*` inconnue ;
//! - En-têtes de sécurité (`nosniff`, `Referrer-Policy`, `Permissions-Policy: camera=(self)`) et CSP stricte
//!   avec exemption `/swagger-ui` uniquement quand `OPENAPI_ENABLED=true`.

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use sqlx::postgres::PgPoolOptions;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use sunustock_api::frontend::{
    CACHE_CONTROL_IMMUTABLE, CACHE_CONTROL_NO_CACHE, CACHE_CONTROL_STATIC_DAY, STRICT_CSP_HEADER,
    SWAGGER_UI_CSP_HEADER,
};
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertService, AnalyticsService, AuditService, AuthService, CatalogService, HealthService,
    PurchasingService, StockService, UnavailablePaymentStatusProvider,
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
use tower::ServiceExt;
use uuid::Uuid;

struct TempDistDir(PathBuf);

impl TempDistDir {
    fn create_sample() -> Result<Self, Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("sunustock-dist-test-{}", Uuid::now_v7()));
        fs::create_dir_all(root.join("fonts"))?;
        fs::create_dir_all(root.join("icons"))?;

        fs::write(
            root.join("index.html"),
            b"<!doctype html><html lang=\"fr\"><body>SunuStock Frontend App Shell</body></html>",
        )?;
        fs::write(
            root.join("sw.js"),
            b"self.addEventListener('install', function () { self.skipWaiting(); });",
        )?;
        fs::write(
            root.join("theme-init.js"),
            b"document.documentElement.dataset.theme = 'light';",
        )?;

        // Binaire WASM factice + sidecars précompressés .br et .gz
        fs::write(
            root.join("sunustock-app-a1b2c3d4e5f67890_bg.wasm"),
            b"\x00asm\x01\x00\x00\x00RAW_WASM_PAYLOAD_SUNUSTOCK",
        )?;
        fs::write(
            root.join("sunustock-app-a1b2c3d4e5f67890_bg.wasm.br"),
            b"PRECOMPRESSED_BROTLI_SIDECAR",
        )?;
        fs::write(
            root.join("sunustock-app-a1b2c3d4e5f67890_bg.wasm.gz"),
            b"PRECOMPRESSED_GZIP_SIDECAR",
        )?;

        // Fichier JS empreinté sans sidecar (> 32 octets pour déclencher CompressionLayer)
        let js_payload = "export async function initSunuStock() { console.log('SunuStock WASM boot script ready and sufficiently long for compression layer threshold'); }\n";
        fs::write(root.join("sunustock-app-a1b2c3d4e5f67890.js"), js_payload)?;

        // Assets non empreintés (police + icône)
        fs::write(
            root.join("fonts/plus-jakarta-sans-latin-wght-normal.woff2"),
            b"wOF2FAKEFONT",
        )?;
        fs::write(root.join("icons/icon-192.png"), b"\x89PNG\r\n\x1a\nFAKEPNG")?;

        Ok(Self(root))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDistDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn build_frontend_router(
    dist_dir: PathBuf,
    openapi_enabled: bool,
) -> Result<Router, Box<dyn std::error::Error>> {
    let pool = PgPoolOptions::new()
        .connect_lazy("postgres://sunustock:unused@127.0.0.1:5434/sunustock")?;
    let clock = Arc::new(SystemClock);
    let tokens = JwtTokenService::new(
        "sunustock-frontend-serving-test-secret-key-64-chars-min",
        900,
        604_800,
    )?;
    let audit_repo = Arc::new(PgAuditLogRepository::new(pool.clone()));
    let auth = AuthService::new(
        Arc::new(PgUserRepository::new(pool.clone())),
        Arc::new(PgRefreshTokenRepository::new(pool.clone())),
        audit_repo.clone(),
        Arc::new(Argon2PasswordHasher::owasp_default()),
        Arc::new(tokens),
        clock.clone(),
    );
    let catalog = CatalogService::new(
        Arc::new(PgCategoryRepository::new(pool.clone())),
        Arc::new(PgProductRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(LocalDiskFileStorage::new(
            std::env::temp_dir().join("sunustock-fs-media"),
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
        vec![Arc::new(PostgresReadinessProbe::new(pool))],
    );
    let security = SecurityHttpConfig {
        cors_allowed_origins: vec!["http://localhost:3000".to_owned()],
        openapi_enabled,
        frontend_dist_dir: Some(dist_dir),
        ..SecurityHttpConfig::default()
    };

    Ok(build_router(AppState::new(
        health, auth, catalog, purchasing, stock, audit, alerts, analytics, security,
    )))
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    accept_encoding: Option<&str>,
) -> Result<(StatusCode, axum::http::HeaderMap, Vec<u8>), Box<dyn std::error::Error>> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(enc) = accept_encoding {
        builder = builder.header(header::ACCEPT_ENCODING, enc);
    }
    let resp = app.clone().oneshot(builder.body(Body::empty())?).await?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await?.to_bytes().to_vec();
    Ok((status, headers, bytes))
}

fn header_str<'a>(headers: &'a axum::http::HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
}

fn assert_common_security_headers(headers: &axum::http::HeaderMap, expected_csp: &str) {
    assert_eq!(header_str(headers, "x-content-type-options"), "nosniff");
    assert_eq!(header_str(headers, "x-frame-options"), "DENY");
    assert_eq!(
        header_str(headers, "referrer-policy"),
        "strict-origin-when-cross-origin"
    );
    assert_eq!(
        header_str(headers, "permissions-policy"),
        "camera=(self), microphone=(), geolocation=()"
    );
    assert_eq!(header_str(headers, "content-security-policy"), expected_csp);
}

#[tokio::test]
async fn serves_spa_fallback_cache_policies_wasm_mime_and_precompression()
-> Result<(), Box<dyn std::error::Error>> {
    let dist = TempDistDir::create_sample()?;
    let app = build_frontend_router(dist.path().to_path_buf(), false)?;

    // 1. Racine et routes SPA -> index.html + no-cache + CSP stricte
    for spa_route in [
        "/",
        "/login",
        "/catalog/01930000-0000-7000-8000-000000000001",
    ] {
        let (st, hdrs, body) = send(&app, Method::GET, spa_route, None).await?;
        assert_eq!(st, StatusCode::OK, "SPA {spa_route}");
        assert!(header_str(&hdrs, "content-type").starts_with("text/html"));
        assert_eq!(header_str(&hdrs, "cache-control"), CACHE_CONTROL_NO_CACHE);
        assert_common_security_headers(&hdrs, STRICT_CSP_HEADER);
        assert!(String::from_utf8_lossy(&body).contains("SunuStock Frontend App Shell"));
    }

    // 2. Service worker sw.js et script thème -> no-cache vs max-age=86400
    let (st_sw, h_sw, _) = send(&app, Method::GET, "/sw.js", None).await?;
    assert_eq!(st_sw, StatusCode::OK);
    assert_eq!(header_str(&h_sw, "cache-control"), CACHE_CONTROL_NO_CACHE);

    let (st_theme, h_theme, _) = send(&app, Method::GET, "/theme-init.js", None).await?;
    assert_eq!(st_theme, StatusCode::OK);
    assert_eq!(
        header_str(&h_theme, "cache-control"),
        CACHE_CONTROL_STATIC_DAY
    );

    // 3. WASM empreinté : Content-Type application/wasm, immutable, sidecars .br et .gz
    let (st_raw, h_raw, b_raw) = send(
        &app,
        Method::GET,
        "/sunustock-app-a1b2c3d4e5f67890_bg.wasm",
        Some("identity"),
    )
    .await?;
    assert_eq!(st_raw, StatusCode::OK);
    assert_eq!(header_str(&h_raw, "content-type"), "application/wasm");
    assert_eq!(header_str(&h_raw, "cache-control"), CACHE_CONTROL_IMMUTABLE);
    assert_eq!(header_str(&h_raw, "content-encoding"), "");
    assert_eq!(b_raw, b"\x00asm\x01\x00\x00\x00RAW_WASM_PAYLOAD_SUNUSTOCK");

    for (enc, expected_bytes) in [
        ("br", b"PRECOMPRESSED_BROTLI_SIDECAR".as_slice()),
        ("gzip", b"PRECOMPRESSED_GZIP_SIDECAR".as_slice()),
    ] {
        let (st, hdrs, body) = send(
            &app,
            Method::GET,
            "/sunustock-app-a1b2c3d4e5f67890_bg.wasm",
            Some(enc),
        )
        .await?;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(header_str(&hdrs, "content-type"), "application/wasm");
        assert_eq!(header_str(&hdrs, "content-encoding"), enc);
        assert_eq!(header_str(&hdrs, "cache-control"), CACHE_CONTROL_IMMUTABLE);
        assert_eq!(body.as_slice(), expected_bytes);
    }

    // 4. Compression dynamique CompressionLayer sur JS empreinté sans sidecar
    let (st_js, h_js, b_js) = send(
        &app,
        Method::GET,
        "/sunustock-app-a1b2c3d4e5f67890.js",
        Some("gzip"),
    )
    .await?;
    assert_eq!(st_js, StatusCode::OK);
    assert_eq!(header_str(&h_js, "content-encoding"), "gzip");
    assert_eq!(header_str(&h_js, "cache-control"), CACHE_CONTROL_IMMUTABLE);
    assert_ne!(b_js.as_slice(), b"export async function initSunuStock");

    // 5. Polices et icônes sans hash -> max-age=86400 (jamais immutable)
    for unhashed in [
        "/fonts/plus-jakarta-sans-latin-wght-normal.woff2",
        "/icons/icon-192.png",
    ] {
        let (st, hdrs, _) = send(&app, Method::GET, unhashed, None).await?;
        assert_eq!(st, StatusCode::OK, "{unhashed}");
        assert_eq!(header_str(&hdrs, "cache-control"), CACHE_CONTROL_STATIC_DAY);
    }

    Ok(())
}

#[tokio::test]
async fn isolates_api_docs_and_missing_static_assets_as_problem_json()
-> Result<(), Box<dyn std::error::Error>> {
    let dist = TempDistDir::create_sample()?;
    let app = build_frontend_router(dist.path().to_path_buf(), false)?;

    // 1. Asset statique inexistant -> 404 JSON (jamais index.html)
    let (st_miss, h_miss, _) =
        send(&app, Method::GET, "/assets/missing-12345678.wasm", None).await?;
    assert_eq!(st_miss, StatusCode::NOT_FOUND);
    assert_eq!(
        header_str(&h_miss, "content-type"),
        "application/problem+json"
    );

    // 2. Routes /api/*, /api-docs/*, /swagger-ui* (quand OPENAPI_ENABLED=false)
    //    et /design-system* (vitrine réservée au dev) -> 404 ProblemDetails
    for (method, path) in [
        (Method::GET, "/api"),
        (Method::GET, "/api/v1/inconnue"),
        (Method::POST, "/api/v1/inconnue"),
        (Method::GET, "/api-docs/openapi.json"),
        (Method::GET, "/swagger-ui"),
        (Method::GET, "/swagger-ui/index.html"),
        (Method::GET, "/design-system"),
        (Method::GET, "/design-system/buttons"),
    ] {
        let (st, hdrs, body) = send(&app, method, path, None).await?;
        assert_eq!(st, StatusCode::NOT_FOUND, "{path} doit retourner 404");
        assert_eq!(
            header_str(&hdrs, "content-type"),
            "application/problem+json"
        );
        assert_common_security_headers(&hdrs, STRICT_CSP_HEADER);
        assert!(!String::from_utf8_lossy(&body).contains("<html"));
    }

    // 3. Méthode HTTP non autorisée sur route API -> 405 ProblemDetails
    let (st_405, h_405, _) = send(&app, Method::DELETE, "/api/v1/products", None).await?;
    assert_eq!(st_405, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        header_str(&h_405, "content-type"),
        "application/problem+json"
    );

    // 4. Traversée de répertoire bloquée (ne divulgue aucun fichier hôte ni SPA fallback)
    for bad_path in ["/../../etc/passwd", "/%2e%2e/%2e%2e/etc/passwd"] {
        let (st_trav, h_trav, b_trav) = send(&app, Method::GET, bad_path, None).await?;
        assert_eq!(st_trav, StatusCode::BAD_REQUEST, "{bad_path}");
        assert_eq!(
            header_str(&h_trav, "content-type"),
            "application/problem+json"
        );
        assert!(!String::from_utf8_lossy(&b_trav).contains("root:"));
    }

    Ok(())
}

#[tokio::test]
async fn openapi_csp_exception_is_strictly_bounded_to_swagger_ui_when_enabled()
-> Result<(), Box<dyn std::error::Error>> {
    let dist = TempDistDir::create_sample()?;
    let app = build_frontend_router(dist.path().to_path_buf(), true)?;

    // /swagger-ui/ obtient l'exception CSP bornée uniquement quand OPENAPI_ENABLED=true
    let (st_swg, h_swg, _) = send(&app, Method::GET, "/swagger-ui/", None).await?;
    assert_eq!(st_swg, StatusCode::OK);
    assert_common_security_headers(&h_swg, SWAGGER_UI_CSP_HEADER);

    // /login, /health et /api-docs/openapi.json conservent la CSP stricte SANS 'unsafe-inline'
    for path in ["/login", "/health", "/api-docs/openapi.json"] {
        let (st, hdrs, _) = send(&app, Method::GET, path, None).await?;
        assert_eq!(st, StatusCode::OK, "{path}");
        assert_common_security_headers(&hdrs, STRICT_CSP_HEADER);
        assert!(
            !header_str(&hdrs, "content-security-policy").contains("'unsafe-inline'"),
            "{path} ne doit jamais autoriser 'unsafe-inline'"
        );
    }

    Ok(())
}

#[test]
fn rg01_shared_matches_domain_on_all_cases() -> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        0_i64,
        49,
        50,
        -49,
        -50,
        999,
        1_000,
        -999,
        -1_000,
        150_049,
        150_050,
        -250_050,
        125_000_050,
        128_475_000,
        i64::MAX / 2,
        i64::MIN / 2,
    ];
    for centimes in cases {
        let domain_round = sunustock_domain::round_centimes_to_fcfa(centimes)?;
        let shared_round =
            sunustock_shared::money::round_centimes_to_fcfa(centimes).ok_or("shared overflow")?;
        assert_eq!(domain_round, shared_round, "centimes={centimes}");

        let domain_fmt = sunustock_domain::format_fcfa(centimes)?;
        let shared_fmt = sunustock_shared::money::format_fcfa(centimes);
        assert_eq!(
            domain_fmt.replace('\u{00A0}', " "),
            shared_fmt.replace('\u{202F}', " "),
            "centimes={centimes}"
        );
    }

    for millis in [0_i64, 50_000, 1_250_500, -3_250, 1_005, -1_000_250] {
        let domain_qty = sunustock_domain::format_quantity_fr(millis);
        let shared_qty = sunustock_shared::money::format_quantity_millis_fr(
            millis,
            sunustock_shared::money::NO_BREAK_SPACE,
        );
        assert_eq!(domain_qty, shared_qty, "millis={millis}");
    }
    Ok(())
}
