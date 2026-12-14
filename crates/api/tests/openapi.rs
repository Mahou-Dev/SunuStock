//! Tests d'intégration CI de couverture et fidélité **`OpenAPI` 3.1** (`SunuStock` — P14).
//!
//! Vérifie :
//! 1. Couverture 100 % bidirectionnelle des 93 routes entre `routes::registered_routes()`,
//!    `/api-docs/openapi.json` et le routeur `Axum` réel ;
//! 2. Validation **JSON Schema Draft 2020-12** (`jsonschema`) de tous les exemples et réponses ;
//! 3. Cohérence `x-required-permission` / `x-allowed-roles` avec `docs/permissions-matrix.md` ;
//! 4. Preuves HTTP réelles des codes RFC 7807 (`400`, `401`, `403`, `404`, `405`, `413`, `415`,
//!    `422`, `429`), en-tête `Retry-After`, CORS (`Idempotency-Key` vs `Wave-Signature`) et
//!    bascule `OPENAPI_ENABLED` / `OPENAPI_SERVER_URL` ;
//! 5. Unicité des DTO dans `sunustock-shared` et synchronisation `docs/openapi.yaml` / Postman ;
//! 6. Scénario E2E `login -> vente` piloté dynamiquement depuis `/api-docs/openapi.json`.

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::Utc;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use sunustock_api::routes::CANONICAL_TAGS;
use sunustock_api::{
    AppState, RouteAccess, RouteDescriptor, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig,
    build_openapi_spec, build_router, registered_routes,
};
use sunustock_application::{
    AlertService, AnalyticsService, AuditService, AuthService, CatalogService, HealthService,
    PurchasingService, ReportService, ReportServiceConfig, RequestContext, StockService,
    SupplierPaymentService, UnavailablePaymentStatusProvider,
};
use sunustock_domain::{Permission, Role};
use sunustock_infrastructure::{
    Argon2PasswordHasher, CompositeReportRenderer, ImagePhotoProcessor, JwtTokenService,
    LocalDiskFileStorage, MockGateway, PgAlertRepository, PgAlertRuleRepository,
    PgAnalyticsRepository, PgAuditLogRepository, PgCategoryRepository, PgInventoryRepository,
    PgNotificationOutboxRepository, PgProductRepository, PgPurchaseOrderRepository,
    PgPurchasingUnitOfWork, PgRecipientResolver, PgRefreshTokenRepository, PgReportQueryRepository,
    PgStockRepository, PgStockUnitOfWork, PgSupplierPaymentRepository, PgSupplierPaymentUnitOfWork,
    PgSupplierRepository, PgTransferRepository, PgUserRepository, PgWarehouseAccessRepository,
    PostgresReadinessProbe, SystemClock,
};
use sunustock_shared::{AuthTokensResponse, CreateUserRequest};
use tower::ServiceExt;
use uuid::Uuid;

const TEST_JWT_SECRET: &str = "sunustock-openapi-integration-secret-key-at-least-64-chars-ok";
const TEST_ADMIN_PWD: &str = "Ziguinchor#2026!Dir";
const TEST_SELLER_PWD: &str = "Boucotte#2026!Caisse";

fn workspace_root() -> PathBuf {
    let api_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    api_dir
        .parent()
        .and_then(Path::parent)
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn validate_against_schema(
    root_spec: &Value,
    schema: &Value,
    instance: &Value,
    label: &str,
) -> Result<(), String> {
    let components = root_spec
        .get("components")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let wrapped = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "components": components,
        "allOf": [schema.clone()]
    });
    let validator = jsonschema::draft202012::options()
        .should_validate_formats(true)
        .build(&wrapped)
        .map_err(|err| format!("{label}: compilation JSON Schema échouée : {err}"))?;

    if let Err(err) = validator.validate(instance) {
        return Err(format!(
            "{label}: exemple non conforme au schéma ({err}) — exemple={instance}"
        ));
    }
    Ok(())
}

fn build_full_test_router(
    pool: &PgPool,
    openapi_enabled: bool,
    openapi_server_url: Option<String>,
    auth_burst: u32,
) -> Result<(Router, AuthService), Box<dyn std::error::Error>> {
    let clock = Arc::new(SystemClock);
    let tokens = Arc::new(JwtTokenService::new(TEST_JWT_SECRET, 900, 604_800)?);
    let audit_repo = Arc::new(PgAuditLogRepository::new(pool.clone()));
    let wh_access = Arc::new(PgWarehouseAccessRepository::new(pool.clone()));
    let auth = AuthService::new(
        Arc::new(PgUserRepository::new(pool.clone())),
        Arc::new(PgRefreshTokenRepository::new(pool.clone())),
        audit_repo.clone(),
        Arc::new(Argon2PasswordHasher::owasp_default()),
        tokens,
        clock.clone(),
    );
    let catalog = CatalogService::new(
        Arc::new(PgCategoryRepository::new(pool.clone())),
        Arc::new(PgProductRepository::new(pool.clone())),
        wh_access.clone(),
        Arc::new(LocalDiskFileStorage::new(
            std::env::temp_dir().join(format!("sunustock-oa-media-{}", Uuid::now_v7())),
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
        wh_access.clone(),
        clock.clone(),
    );
    let audit = AuditService::new(audit_repo.clone(), audit_repo.clone(), clock.clone());
    let alerts = AlertService::new(
        Arc::new(PgAlertRuleRepository::new(pool.clone())),
        Arc::new(PgAlertRepository::new(pool.clone())),
        Arc::new(PgNotificationOutboxRepository::new(pool.clone())),
        Arc::new(PgRecipientResolver::new(pool.clone())),
        wh_access.clone(),
        clock.clone(),
    );
    let analytics = AnalyticsService::new(
        Arc::new(PgAnalyticsRepository::new(pool.clone())),
        wh_access.clone(),
        clock.clone(),
    );
    let reports = ReportService::new(
        Arc::new(PgReportQueryRepository::new(pool.clone())),
        Arc::new(CompositeReportRenderer::new()),
        audit_repo,
        wh_access.clone(),
        analytics.clone(),
        clock.clone(),
        ReportServiceConfig::default(),
    );
    let payments = SupplierPaymentService::new(
        Arc::new(PgSupplierPaymentRepository::new(pool.clone())),
        Arc::new(PgSupplierPaymentUnitOfWork::new(pool.clone())),
        Arc::new(MockGateway::new("wave_test_hmac_secret_32_chars_min", 300)),
        wh_access,
        clock,
    );
    let health = HealthService::new(
        SERVICE_NAME,
        SERVICE_VERSION,
        vec![Arc::new(PostgresReadinessProbe::new(pool.clone()))],
    );
    let security = SecurityHttpConfig {
        cors_allowed_origins: vec!["http://localhost:8081".to_owned()],
        auth_rate_limit_per_second: 1,
        auth_rate_limit_burst: auth_burst,
        openapi_enabled,
        openapi_server_url,
        ..SecurityHttpConfig::default()
    };
    let state = AppState::new(
        health,
        auth.clone(),
        catalog,
        purchasing,
        stock,
        audit,
        alerts,
        analytics,
        security,
    )
    .with_reports(reports)
    .with_payments(payments)
    .with_webhook_rate_limit(100, 100);

    Ok((build_router(state), auth))
}

async fn send_req(
    router: &Router,
    req: Request<Body>,
) -> Result<(StatusCode, HeaderMap, Vec<u8>), Box<dyn std::error::Error>> {
    let resp = router.clone().oneshot(req).await?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = resp.into_body().collect().await?.to_bytes().to_vec();
    Ok((status, headers, body))
}

fn assert_problem_json(
    spec: &Value,
    status: StatusCode,
    headers: &HeaderMap,
    body: &[u8],
    expected_status: StatusCode,
    context: &str,
) -> Result<Value, Box<dyn std::error::Error>> {
    assert_eq!(status, expected_status, "{context}: statut HTTP inattendu");
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        ct.starts_with("application/problem+json"),
        "{context}: Content-Type attendu application/problem+json, reçu '{ct}'"
    );
    let parsed: Value = serde_json::from_slice(body)?;
    assert_eq!(
        parsed.get("status").and_then(Value::as_u64),
        Some(u64::from(expected_status.as_u16())),
        "{context}: ProblemDetails.status discordant"
    );
    let problem_schema = spec
        .pointer("/components/schemas/ProblemDetails")
        .ok_or("composant ProblemDetails absent")?;
    validate_against_schema(spec, problem_schema, &parsed, context)?;
    Ok(parsed)
}

fn verify_operation_security(path: &str, op: &Value) -> Result<(), String> {
    let security = op
        .get("security")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{path}: champ security absent"))?;

    if matches!(
        path,
        "/health" | "/ready" | "/api/v1/auth/login" | "/api/v1/auth/refresh"
    ) {
        if security != &vec![json!({})] {
            return Err(format!("{path}: security publique attendue `[{{}}]`"));
        }
    } else if path == "/api/v1/auth/logout" {
        if security != &vec![json!({}), json!({"bearer_auth": []})] {
            return Err(format!("{path}: security mixte attendue pour logout"));
        }
    } else if path == "/api/v1/webhooks/wave" {
        if security != &vec![json!({"wave_signature": []})] {
            return Err(format!("{path}: security `wave_signature` seule attendue"));
        }
    } else if security != &vec![json!({"bearer_auth": []})] {
        return Err(format!("{path}: security `bearer_auth` requise"));
    }
    Ok(())
}

fn validate_operation_media(
    root_spec: &Value,
    method: &str,
    path: &str,
    op: &Value,
) -> Result<(), String> {
    if let Some(json_req) = op.pointer("/requestBody/content/application~1json") {
        let schema = json_req
            .get("schema")
            .ok_or_else(|| format!("{method} {path}: requestBody sans schéma"))?;
        let example = json_req
            .get("example")
            .ok_or_else(|| format!("{method} {path}: requestBody sans exemple"))?;
        validate_against_schema(root_spec, schema, example, &format!("{method} {path} req"))?;
    }

    let responses = op
        .get("responses")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{method} {path}: responses absent"))?;

    for (code_str, resp) in responses {
        let code = code_str
            .parse::<u16>()
            .map_err(|_| format!("{method} {path}: statut invalide '{code_str}'"))?;
        let Some(content) = resp.get("content").and_then(Value::as_object) else {
            continue;
        };
        if (200..300).contains(&code)
            && let Some(media) = content.get("application/json")
        {
            let schema = media
                .get("schema")
                .ok_or_else(|| format!("{method} {path} {code}: schéma 2xx absent"))?;
            let example = media
                .get("example")
                .ok_or_else(|| format!("{method} {path} {code}: exemple 2xx absent"))?;
            validate_against_schema(
                root_spec,
                schema,
                example,
                &format!("{method} {path} {code}"),
            )?;
        } else if code >= 400 && !(path == "/ready" && code == 503) {
            if content.contains_key("application/json") {
                return Err(format!(
                    "{method} {path} {code}: erreur doit utiliser application/problem+json"
                ));
            }
            let prob_media = content.get("application/problem+json").ok_or_else(|| {
                format!("{method} {path} {code}: application/problem+json manquant")
            })?;
            let schema = prob_media
                .get("schema")
                .ok_or_else(|| format!("{method} {path} {code}: schéma erreur absent"))?;
            let example = prob_media
                .get("example")
                .ok_or_else(|| format!("{method} {path} {code}: exemple erreur absent"))?;
            validate_against_schema(
                root_spec,
                schema,
                example,
                &format!("{method} {path} {code} err"),
            )?;
        }
    }
    Ok(())
}

#[test]
fn openapi_covers_100_percent_of_registered_routes_tags_security_and_examples()
-> Result<(), Box<dyn std::error::Error>> {
    let spec = serde_json::to_value(build_openapi_spec(None))?;
    assert_eq!(spec.get("openapi").and_then(Value::as_str), Some("3.1.0"));

    let routes = registered_routes();
    assert_eq!(routes.len(), 93, "nombre exact de routes attendues");

    let route_pairs: BTreeSet<(String, String)> = routes
        .iter()
        .map(|r| (r.method.to_ascii_lowercase(), r.path.clone()))
        .collect();
    assert_eq!(
        route_pairs.len(),
        routes.len(),
        "doublon détecté dans registered_routes"
    );

    let paths_obj = spec
        .get("paths")
        .and_then(Value::as_object)
        .ok_or("paths absent")?;
    let mut spec_pairs = BTreeSet::new();
    let canonical_tag_names: BTreeSet<&str> = CANONICAL_TAGS.iter().map(|(n, _)| *n).collect();
    let mut seen_tags = BTreeSet::new();

    for (path, path_item) in paths_obj {
        let item_obj = path_item.as_object().ok_or("path item non objet")?;
        for method in ["get", "post", "put", "patch", "delete"] {
            let Some(op) = item_obj.get(method) else {
                continue;
            };
            spec_pairs.insert((method.to_owned(), path.clone()));

            let summary = op
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let desc = op
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default();
            assert!(!summary.trim().is_empty(), "{method} {path}: summary vide");
            assert!(!desc.trim().is_empty(), "{method} {path}: description vide");

            let tag = op
                .pointer("/tags/0")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{method} {path}: tag absent"))?;
            assert!(
                canonical_tag_names.contains(tag),
                "{method} {path}: tag non canonique '{tag}'"
            );
            seen_tags.insert(tag);

            verify_operation_security(path, op)?;
            validate_operation_media(&spec, method, path, op)?;
        }
    }

    assert_eq!(
        route_pairs, spec_pairs,
        "écart entre registered_routes() et OpenAPI paths"
    );
    assert_eq!(
        seen_tags, canonical_tag_names,
        "les 10 tags métier doivent être représentés"
    );

    let webhook_desc = spec
        .pointer("/paths/~1api~1v1~1webhooks~1wave/post/description")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        webhook_desc.contains("format à valider"),
        "webhook Wave doit signaler 'format à valider'"
    );

    Ok(())
}

#[test]
fn openapi_x_required_permission_and_allowed_roles_match_domain_and_matrix()
-> Result<(), Box<dyn std::error::Error>> {
    let spec = serde_json::to_value(build_openapi_spec(None))?;
    let matrix_path = workspace_root().join("docs/permissions-matrix.md");
    let matrix_md = fs::read_to_string(matrix_path)?;

    for perm in Permission::ALL {
        let variant_name = format!("{perm:?}");
        if variant_name.starts_with("Alert")
            || variant_name.starts_with("Notifications")
            || variant_name.starts_with("Analytics")
            || variant_name.starts_with("OwnSales")
            || variant_name.starts_with("Reports")
            || variant_name.starts_with("SupplierPayment")
        {
            assert!(
                matrix_md.contains(&variant_name),
                "permission {variant_name} absente de docs/permissions-matrix.md"
            );
        }
    }

    for desc in registered_routes() {
        let method_lc = desc.method.to_ascii_lowercase();
        let op = spec
            .get("paths")
            .and_then(|p| p.get(&desc.path))
            .and_then(|pi| pi.get(&method_lc))
            .ok_or_else(|| format!("opération absente : {} {}", desc.method, desc.path))?;

        let x_perm = op
            .get("x-required-permission")
            .ok_or_else(|| format!("x-required-permission absent sur {}", desc.path))?;
        assert_eq!(x_perm, &desc.access.x_required_permission_value());

        let x_roles: Vec<&str> = op
            .get("x-allowed-roles")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("x-allowed-roles absent sur {}", desc.path))?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(x_roles, desc.access.allowed_roles());

        match desc.access {
            RouteAccess::Permission(perm) => {
                for role in Role::ALL {
                    let expected = role.has_permission(perm);
                    assert_eq!(
                        x_roles.contains(&role.as_str()),
                        expected,
                        "{} {}: rôle {:?} incompatible avec Permission::{:?}",
                        desc.method,
                        desc.path,
                        role,
                        perm
                    );
                }
            }
            RouteAccess::AuthenticatedAnyRole => {
                assert_eq!(x_roles, vec!["admin", "stock_manager", "seller"]);
            }
            RouteAccess::Public
            | RouteAccess::PublicOrAuthenticated
            | RouteAccess::WaveWebhookSignature => {
                assert_eq!(x_roles, Vec::<&str>::new());
            }
            RouteAccess::AnyPermission(_) => {}
        }
    }

    Ok(())
}

#[test]
fn shared_is_single_source_of_truth_and_artifacts_are_in_sync()
-> Result<(), Box<dyn std::error::Error>> {
    let root = workspace_root();
    let api_src = root.join("crates/api/src");
    for entry in fs::read_dir(&api_src)? {
        let path = entry?.path();
        if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let content = fs::read_to_string(&path)?;
            assert!(
                !content.contains("derive(ToSchema") && !content.contains("derive(IntoParams"),
                "DTO/Params dupliqué détecté dans {} (doit être uniquement dans crates/shared)",
                path.display()
            );
        }
    }

    let yaml_str = fs::read_to_string(root.join("docs/openapi.yaml"))?;
    let yaml_value: Value = yaml_serde::from_str(&yaml_str)?;
    let live_value = serde_json::to_value(build_openapi_spec(None))?;
    assert_eq!(
        yaml_value, live_value,
        "docs/openapi.yaml désynchronisé ; exécuter `cargo xtask api-docs`"
    );

    let col_str = fs::read_to_string(root.join("docs/postman/sunustock.postman_collection.json"))?;
    let col: Value = serde_json::from_str(&col_str)?;
    let folders = col
        .get("item")
        .and_then(Value::as_array)
        .ok_or("collection Postman sans dossiers")?;
    assert_eq!(folders.len(), CANONICAL_TAGS.len());
    let total_reqs: usize = folders
        .iter()
        .filter_map(|f| f.get("item").and_then(Value::as_array).map(Vec::len))
        .sum();
    assert_eq!(
        total_reqs, 93,
        "la collection Postman doit contenir les 93 routes"
    );

    let env_str =
        fs::read_to_string(root.join("docs/postman/sunustock.postman_environment.example.json"))?;
    let env: Value = serde_json::from_str(&env_str)?;
    let serialized_all = format!("{col_str}\n{env_str}");
    assert!(env.get("values").and_then(Value::as_array).is_some());
    assert!(!serialized_all.contains("sk_live"));
    assert!(!serialized_all.contains("whsec_live"));
    assert!(col_str.contains("CryptoJS.HmacSHA256"));
    assert!(col_str.contains("access_token"));

    Ok(())
}

async fn seed_admin_and_seller(
    pool: &PgPool,
    auth: &AuthService,
) -> Result<(String, String, Uuid, Uuid), Box<dyn std::error::Error>> {
    let ctx = RequestContext {
        actor_ip: Some("127.0.0.1".to_owned()),
        ..RequestContext::default()
    };
    let _admin = auth
        .create_initial_admin("Admin OpenAPI", "admin@exemple.sn", TEST_ADMIN_PWD)
        .await?;
    let admin_login = auth.login("admin@exemple.sn", TEST_ADMIN_PWD, &ctx).await?;
    let admin_principal = auth.authenticate_bearer(&admin_login.access_token).await?;

    let seller = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Vendeur OpenAPI".to_owned(),
                email: "seller@exemple.sn".to_owned(),
                phone: None,
                password: TEST_SELLER_PWD.to_owned(),
                role: "seller".to_owned(),
            },
            &ctx,
        )
        .await?;
    let seller_login = auth
        .login("seller@exemple.sn", TEST_SELLER_PWD, &ctx)
        .await?;

    let wh_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO warehouses (id, code, name, warehouse_type) \
         VALUES ($1, 'MAG-OA', 'Magasin Boucotte Test', 'main_store')",
    )
    .bind(wh_id)
    .execute(pool)
    .await?;
    sqlx::query("INSERT INTO user_warehouses (user_id, warehouse_id) VALUES ($1, $2)")
        .bind(seller.id)
        .bind(wh_id)
        .execute(pool)
        .await?;

    let cat_id = Uuid::now_v7();
    sqlx::query("INSERT INTO categories (id, code, name) VALUES ($1, 'FAM-OA', 'Quincaillerie')")
        .bind(cat_id)
        .execute(pool)
        .await?;

    Ok((
        admin_login.access_token,
        seller_login.access_token,
        wh_id,
        cat_id,
    ))
}

fn probe_path(desc: &RouteDescriptor, dummy_uuid: Uuid) -> String {
    desc.path
        .replace("{id}", &dummy_uuid.to_string())
        .replace("{code}", "4006381333931")
}

async fn verify_all_93_routes_routable(
    router: &Router,
    admin_token: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let dummy = Uuid::now_v7();
    let bearer = format!("Bearer {admin_token}");
    for desc in registered_routes() {
        let method = desc.method.parse::<Method>()?;
        let uri = probe_path(&desc, dummy);
        let mut builder = Request::builder().method(method).uri(&uri);
        if !matches!(
            desc.access,
            RouteAccess::Public | RouteAccess::WaveWebhookSignature
        ) {
            builder = builder.header(header::AUTHORIZATION, &bearer);
        }
        let body = if matches!(desc.method, "POST" | "PUT" | "PATCH") {
            if uri.ends_with("/photo") {
                builder = builder.header(header::CONTENT_TYPE, "multipart/form-data; boundary=x");
                Body::from("--x--\r\n")
            } else {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                Body::from("{}")
            }
        } else {
            Body::empty()
        };

        let (status, _hdrs, bytes) = send_req(router, builder.body(body)?).await?;
        assert_ne!(
            status,
            StatusCode::METHOD_NOT_ALLOWED,
            "{} {}: route non câblée (405)",
            desc.method,
            uri
        );
        if status == StatusCode::NOT_FOUND {
            let parsed: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            assert_ne!(
                parsed.get("detail").and_then(Value::as_str),
                Some("Route introuvable."),
                "{} {}: tombée dans fallback 404 Route introuvable",
                desc.method,
                uri
            );
        }
    }
    Ok(())
}

async fn send_probe(
    router: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> Result<(StatusCode, HeaderMap, Vec<u8>), Box<dyn std::error::Error>> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(auth_val) = bearer {
        builder = builder.header(header::AUTHORIZATION, auth_val);
    }
    if let Some(ct_val) = content_type {
        builder = builder.header(header::CONTENT_TYPE, ct_val);
    }
    send_req(router, builder.body(Body::from(body))?).await
}

async fn verify_http_extractor_and_auth_errors(
    router: &Router,
    spec: &Value,
    admin_token: &str,
    seller_token: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    verify_http_400_errors(router, spec, admin_token).await?;
    verify_http_auth_and_routing_errors(router, spec, seller_token).await
}

async fn verify_http_400_errors(
    router: &Router,
    spec: &Value,
    admin_token: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let bearer_admin = format!("Bearer {admin_token}");
    let json_ct = Some("application/json");

    let (s, h, b) = send_probe(
        router,
        Method::POST,
        "/api/v1/auth/login",
        None,
        json_ct,
        b"{invalid-json".to_vec(),
    )
    .await?;
    assert_problem_json(
        spec,
        s,
        &h,
        &b,
        StatusCode::BAD_REQUEST,
        "400 malformed json",
    )?;

    let (s, h, b) = send_probe(
        router,
        Method::GET,
        "/api/v1/products/not-a-uuid",
        Some(&bearer_admin),
        None,
        Vec::new(),
    )
    .await?;
    assert_problem_json(spec, s, &h, &b, StatusCode::BAD_REQUEST, "400 invalid uuid")?;

    let (s, h, b) = send_probe(
        router,
        Method::GET,
        "/api/v1/products?limit=abc",
        Some(&bearer_admin),
        None,
        Vec::new(),
    )
    .await?;
    assert_problem_json(
        spec,
        s,
        &h,
        &b,
        StatusCode::BAD_REQUEST,
        "400 invalid query",
    )?;
    Ok(())
}

async fn verify_http_auth_and_routing_errors(
    router: &Router,
    spec: &Value,
    seller_token: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let bearer_seller = format!("Bearer {seller_token}");

    let (s, h, b) = send_probe(
        router,
        Method::GET,
        "/api/v1/products",
        None,
        None,
        Vec::new(),
    )
    .await?;
    assert_problem_json(
        spec,
        s,
        &h,
        &b,
        StatusCode::UNAUTHORIZED,
        "401 missing bearer",
    )?;

    let (s, h, b) = send_req(
        router,
        Request::builder()
            .method(Method::POST)
            .uri("/api/v1/webhooks/wave")
            .header(header::CONTENT_TYPE, "application/json")
            .header("Wave-Signature", "t=1,v1=deadbeef")
            .body(Body::from("{}"))?,
    )
    .await?;
    assert_problem_json(spec, s, &h, &b, StatusCode::UNAUTHORIZED, "401 wave sig")?;

    let (s, h, b) = send_probe(
        router,
        Method::GET,
        "/api/v1/users",
        Some(&bearer_seller),
        None,
        Vec::new(),
    )
    .await?;
    assert_problem_json(spec, s, &h, &b, StatusCode::FORBIDDEN, "403 seller users")?;

    for auth_csrf_path in ["/api/v1/auth/refresh", "/api/v1/auth/logout"] {
        let (s, h, b) =
            send_probe(router, Method::POST, auth_csrf_path, None, None, Vec::new()).await?;
        assert_problem_json(
            spec,
            s,
            &h,
            &b,
            StatusCode::FORBIDDEN,
            &format!("403 missing CSRF header {auth_csrf_path}"),
        )?;
    }

    let (s, h, b) = send_probe(
        router,
        Method::GET,
        "/api/v1/route-inexistante",
        None,
        None,
        Vec::new(),
    )
    .await?;
    assert_problem_json(spec, s, &h, &b, StatusCode::NOT_FOUND, "404 unknown route")?;

    let (s, h, b) = send_probe(
        router,
        Method::DELETE,
        "/api/v1/products",
        None,
        None,
        Vec::new(),
    )
    .await?;
    assert_problem_json(
        spec,
        s,
        &h,
        &b,
        StatusCode::METHOD_NOT_ALLOWED,
        "405 delete products",
    )?;
    Ok(())
}

async fn verify_http_limits_and_cors(
    router: &Router,
    spec: &Value,
    admin_token: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let bearer_admin = format!("Bearer {admin_token}");
    let json_ct = Some("application/json");

    let (s, h, b) = send_probe(
        router,
        Method::POST,
        "/api/v1/webhooks/wave",
        None,
        json_ct,
        vec![b'a'; 70 * 1024],
    )
    .await?;
    assert_problem_json(
        spec,
        s,
        &h,
        &b,
        StatusCode::PAYLOAD_TOO_LARGE,
        "413 webhook limit",
    )?;

    let (s, h, b) = send_probe(
        router,
        Method::POST,
        "/api/v1/auth/login",
        None,
        json_ct,
        vec![b' '; 2_300_000],
    )
    .await?;
    assert_problem_json(
        spec,
        s,
        &h,
        &b,
        StatusCode::PAYLOAD_TOO_LARGE,
        "413 json default limit",
    )?;

    let (s, h, b) = send_probe(
        router,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some("text/plain"),
        b"{}".to_vec(),
    )
    .await?;
    assert_problem_json(
        spec,
        s,
        &h,
        &b,
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "415 json text/plain",
    )?;

    let photo_uri = format!("/api/v1/products/{}/photo", Uuid::now_v7());
    let (s, h, b) = send_probe(
        router,
        Method::PUT,
        &photo_uri,
        Some(&bearer_admin),
        json_ct,
        b"{}".to_vec(),
    )
    .await?;
    assert_problem_json(
        spec,
        s,
        &h,
        &b,
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "415 photo non-multipart",
    )?;

    let (s, h, b) = send_probe(
        router,
        Method::POST,
        "/api/v1/auth/login",
        None,
        json_ct,
        br#"{"email":123,"password":"abc"}"#.to_vec(),
    )
    .await?;
    assert_problem_json(
        spec,
        s,
        &h,
        &b,
        StatusCode::UNPROCESSABLE_ENTITY,
        "422 json type mismatch",
    )?;

    verify_cors_headers(router).await
}

async fn verify_cors_headers(router: &Router) -> Result<(), Box<dyn std::error::Error>> {
    let (s, h, _) = send_req(
        router,
        Request::builder()
            .method(Method::OPTIONS)
            .uri("/api/v1/stock/sales")
            .header(header::ORIGIN, "http://localhost:8081")
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
            .header(
                header::ACCESS_CONTROL_REQUEST_HEADERS,
                "authorization, content-type, idempotency-key, x-requested-with",
            )
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(s, StatusCode::OK);
    let allow_headers = h
        .get(header::ACCESS_CONTROL_ALLOW_HEADERS)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    assert!(allow_headers.contains("idempotency-key"));
    assert!(allow_headers.contains("x-requested-with"));
    assert!(!allow_headers.contains("wave-signature"));

    let (s, h, _) = send_req(
        router,
        Request::builder()
            .method(Method::GET)
            .uri("/health")
            .header(header::ORIGIN, "http://localhost:8081")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(s, StatusCode::OK);
    let expose = h
        .get(header::ACCESS_CONTROL_EXPOSE_HEADERS)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    for expected in ["retry-after", "etag", "content-disposition"] {
        assert!(
            expose.contains(expected),
            "Expose-Headers doit contenir '{expected}' (reçu '{expose}')"
        );
    }

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn http_fidelity_all_93_routes_errors_retry_after_cors_and_toggle(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let demo_url = "https://demo-api.exemple.sn".to_owned();
    let (router, auth) = build_full_test_router(&pool, true, Some(demo_url.clone()), 500)?;
    let (admin_token, seller_token, _wh_id, _cat_id) = seed_admin_and_seller(&pool, &auth).await?;

    // Toggle OPENAPI_ENABLED=true + OPENAPI_SERVER_URL
    let (s, h, b) = send_req(
        &router,
        Request::builder()
            .method(Method::GET)
            .uri("/api-docs/openapi.json")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(s, StatusCode::OK);
    let live_spec: Value = serde_json::from_slice(&b)?;
    assert_eq!(
        live_spec.get("openapi").and_then(Value::as_str),
        Some("3.1.0")
    );
    assert_eq!(
        live_spec.pointer("/servers/0/url").and_then(Value::as_str),
        Some(demo_url.as_str())
    );
    let ct = h
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(ct.contains("application/json"));

    let (s, _, b) = send_req(
        &router,
        Request::builder()
            .method(Method::GET)
            .uri("/swagger-ui/")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(s, StatusCode::OK);
    assert!(
        String::from_utf8_lossy(&b)
            .to_ascii_lowercase()
            .contains("swagger")
    );

    verify_all_93_routes_routable(&router, &admin_token).await?;
    verify_http_extractor_and_auth_errors(&router, &live_spec, &admin_token, &seller_token).await?;
    verify_http_limits_and_cors(&router, &live_spec, &admin_token).await?;

    // 429 avec Retry-After >= 1 sur /api/v1/auth/login
    let (burst_router, _) = build_full_test_router(&pool, false, None, 2)?;
    let mut got_429 = false;
    for _ in 0..8 {
        let (s, h, b) = send_req(
            &burst_router,
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"email":"none@exemple.sn","password":"bad"}"#,
                ))?,
        )
        .await?;
        if s == StatusCode::TOO_MANY_REQUESTS {
            assert_problem_json(
                &live_spec,
                s,
                &h,
                &b,
                StatusCode::TOO_MANY_REQUESTS,
                "429 auth rate limit",
            )?;
            let retry_after: u32 = h
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            assert!(retry_after >= 1, "Retry-After doit être >= 1 sur 429");
            got_429 = true;
            break;
        }
    }
    assert!(got_429, "le limiteur auth doit retourner 429 après rafale");

    // Toggle OPENAPI_ENABLED=false => 404 application/problem+json
    for closed_path in ["/swagger-ui/", "/api-docs/openapi.json"] {
        let (s, h, b) = send_req(
            &burst_router,
            Request::builder()
                .method(Method::GET)
                .uri(closed_path)
                .body(Body::empty())?,
        )
        .await?;
        assert_problem_json(
            &live_spec,
            s,
            &h,
            &b,
            StatusCode::NOT_FOUND,
            "OPENAPI_ENABLED=false",
        )?;
    }

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn e2e_swagger_login_to_sale_driven_from_live_openapi_spec(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let (router, auth) = build_full_test_router(&pool, true, None, 500)?;
    let (admin_token, _seller_token, wh_id, cat_id) = seed_admin_and_seller(&pool, &auth).await?;

    // 1. Lire la spec OpenAPI réelle servie sur /api-docs/openapi.json
    let (s, _, spec_bytes) = send_req(
        &router,
        Request::builder()
            .method(Method::GET)
            .uri("/api-docs/openapi.json")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(s, StatusCode::OK);
    let spec: Value = serde_json::from_slice(&spec_bytes)?;

    // Prépare un produit + stock initial via API Admin
    let (prod_s, _, prod_bytes) = send_req(
        &router,
        Request::builder()
            .method(Method::POST)
            .uri("/api/v1/products")
            .header(header::AUTHORIZATION, format!("Bearer {admin_token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "sku": "CIM-OA-50KG",
                    "name": "Ciment Test OpenAPI 50kg",
                    "category_id": cat_id,
                    "unit": "bag",
                    "avg_purchase_price_centimes": 420_000,
                    "sale_price_centimes": 500_000,
                    "vat_rate_bps": 1800,
                    "min_stock_threshold_millis": 5_000
                })
                .to_string(),
            ))?,
    )
    .await?;
    assert_eq!(prod_s, StatusCode::CREATED);
    let prod: Value = serde_json::from_slice(&prod_bytes)?;
    let product_id = prod["id"].as_str().ok_or("product id absent")?.to_owned();

    let (adj_s, _, _) = send_req(
        &router,
        Request::builder()
            .method(Method::POST)
            .uri("/api/v1/stock/adjustments")
            .header(header::AUTHORIZATION, format!("Bearer {admin_token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "product_id": product_id,
                    "warehouse_id": wh_id,
                    "quantity_delta_millis": 10_000,
                    "reason": "Stock initial pour test E2E OpenAPI"
                })
                .to_string(),
            ))?,
    )
    .await?;
    assert_eq!(adj_s, StatusCode::CREATED);

    // 2. Exécute login -> catalogue -> niveaux stock -> vente en résolvant chemins & schémas depuis `spec`
    let login_path = "/api/v1/auth/login";
    assert!(spec["paths"][login_path]["post"].is_object());
    let (s, _, login_bytes) = send_req(
        &router,
        Request::builder()
            .method(Method::POST)
            .uri(login_path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "email": "seller@exemple.sn",
                    "password": TEST_SELLER_PWD
                })
                .to_string(),
            ))?,
    )
    .await?;
    assert_eq!(s, StatusCode::OK);
    let login_json: Value = serde_json::from_slice(&login_bytes)?;
    let login_schema = spec["paths"][login_path]["post"]["responses"]["200"]["content"]
        ["application/json"]["schema"]
        .clone();
    validate_against_schema(&spec, &login_schema, &login_json, "E2E login 200")?;
    let tokens: AuthTokensResponse = serde_json::from_value(login_json)?;
    let seller_bearer = format!("Bearer {}", tokens.access_token);

    let products_path = "/api/v1/products";
    let (s, _, list_bytes) = send_req(
        &router,
        Request::builder()
            .method(Method::GET)
            .uri(format!("{products_path}?warehouse_id={wh_id}"))
            .header(header::AUTHORIZATION, &seller_bearer)
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(s, StatusCode::OK);
    let list_json: Value = serde_json::from_slice(&list_bytes)?;
    let list_schema = spec["paths"][products_path]["get"]["responses"]["200"]["content"]
        ["application/json"]["schema"]
        .clone();
    validate_against_schema(&spec, &list_schema, &list_json, "E2E products 200")?;

    let stock_path = "/api/v1/stock/levels";
    let (s, _, levels_bytes) = send_req(
        &router,
        Request::builder()
            .method(Method::GET)
            .uri(format!("{stock_path}?warehouse_id={wh_id}"))
            .header(header::AUTHORIZATION, &seller_bearer)
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(s, StatusCode::OK);
    let levels_json: Value = serde_json::from_slice(&levels_bytes)?;
    let levels_schema = spec["paths"][stock_path]["get"]["responses"]["200"]["content"]
        ["application/json"]["schema"]
        .clone();
    validate_against_schema(&spec, &levels_schema, &levels_json, "E2E stock levels 200")?;

    let sale_path = "/api/v1/stock/sales";
    let idem_key = format!("e2e-openapi-{}", Utc::now().timestamp_millis());
    let (s, _, sale_bytes) = send_req(
        &router,
        Request::builder()
            .method(Method::POST)
            .uri(sale_path)
            .header(header::AUTHORIZATION, &seller_bearer)
            .header(header::CONTENT_TYPE, "application/json")
            .header("Idempotency-Key", &idem_key)
            .body(Body::from(
                json!({
                    "warehouse_id": wh_id,
                    "payment_method": "cash",
                    "lines": [{
                        "product_id": product_id,
                        "quantity_millis": 2_000,
                        "discount_bps": 500
                    }]
                })
                .to_string(),
            ))?,
    )
    .await?;
    assert_eq!(s, StatusCode::CREATED);
    let sale_json: Value = serde_json::from_slice(&sale_bytes)?;
    let sale_schema = spec["paths"][sale_path]["post"]["responses"]["201"]["content"]
        ["application/json"]["schema"]
        .clone();
    validate_against_schema(&spec, &sale_schema, &sale_json, "E2E sale 201")?;

    Ok(())
}
