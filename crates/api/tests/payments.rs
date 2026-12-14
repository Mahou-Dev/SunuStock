//! Tests d'intégration PostgreSQL 16 + `wiremock` du module **Paiements fournisseurs Wave** (`P13`).
//!
//! Couvre intégralement :
//! 1. Cycle complet `MockGateway` : initiation (`simulated: true`, `en_attente`) → rejeu idempotent →
//!    webhook signé → `payé` → email Admin via outbox → `/settle` → litige post-`settled` refusé (`409`).
//! 2. `WaveSandboxGateway` + `wiremock` : succès, retry `500 × 2 → 200` avec même `Idempotency-Key`,
//!    timeout → libération de bail → retry idempotent sans double débit, rejet `4xx` → `failed`.
//! 3. Sécurité webhook : signature absente/invalide `401` (avant JSON), multi-`v1=`, timestamp expiré `401`,
//!    JSON malformé `400`, > 64 Kio `413`, rate-limit `429`, doublon identique `200`, double webhook avec
//!    `event_id` différent sur paiement déjà `paid` (`200`), paiement inconnu `200` + audit sans secrets,
//!    montant/réf falsifiés `422` + audit + alerte Admin, webhook précoce avant finalisation Phase 3.
//! 4. Sécurité bénéficiaire (`suppliers.wave_phone` uniquement) : modification < 24 h auditée + alerte
//!    Admin + absence totale de fuite `WAVE_API_KEY` / `WAVE_WEBHOOK_SECRET`.
//! 5. Paiements partiels, litiges (ouverture + résolution `refund_cancel` libérant la capacité et
//!    `pay_supplier` comptant comme payé), blocage `/settle`.
//! 6. RBAC : `Seller` (`403` partout), `StockManager` lecture seule cloisonnée fail-closed (`user_warehouses`)
//!    et `403` sur toutes les mutations.
//! 7. Concurrence : retry concurrent pendant appel en vol (`409`), 2 initiations simultanées,
//!    2 webhooks simultanés, tempête simultanée webhook + reconcile + settle + dispute sans deadlock (`40P01`).
//! 8. Réconciliation manuelle + worker (`PgPaymentReconciler` sous verrou consultatif + orphelin `wave_reference = NULL`).

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, TimeZone, Utc};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::{Arc, Mutex, RwLock};
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertProcessorConfig, AlertProcessorService, AlertService, AnalyticsService, AppError,
    AuditService, AuthService, CatalogService, Clock, EmailMessage, EmailSender,
    GatewayInitiateRequest, GatewayInitiateResponse, GatewayPaymentStatus,
    GatewayPaymentStatusReport, HealthService, PaymentGateway, PaymentGatewayError,
    PurchasingService, RequestContext, SmsMessage, SmsSender, StockService, SupplierPaymentService,
    VerifiedWaveWebhookEvent, WebhookVerificationError,
};
use sunustock_domain::{BoxFuture, PaymentId, PaymentReference, Role};
use sunustock_infrastructure::{
    Argon2PasswordHasher, ImagePhotoProcessor, JwtTokenService, LocalDiskFileStorage, MockGateway,
    MockGatewayBehavior, PAYMENT_RECONCILE_ADVISORY_LOCK_KEY, PgAlertEvaluationEngine,
    PgAlertRepository, PgAlertRuleRepository, PgAnalyticsRepository, PgAuditLogRepository,
    PgCategoryRepository, PgInventoryRepository, PgNotificationOutboxRepository,
    PgPaymentReconciler, PgPaymentStatusProvider, PgProductRepository, PgPurchaseOrderRepository,
    PgPurchasingUnitOfWork, PgRecipientResolver, PgRefreshTokenRepository, PgStockRepository,
    PgStockUnitOfWork, PgSupplierPaymentRepository, PgSupplierPaymentUnitOfWork,
    PgSupplierRepository, PgTransferRepository, PgUserRepository, PgWarehouseAccessRepository,
    PostgresReadinessProbe, WaveSandboxConfig, WaveSandboxGateway, compute_wave_hmac_hex,
    compute_wave_signature_header,
};
use sunustock_shared::{
    CreateUserRequest, PaymentHistoryResponse, PaymentReconcileResultDto, PurchaseOrderDto,
    PurchaseOrderPaymentsResponse, SupplierDto, SupplierPaymentDto, WaveWebhookAckResponse,
};
use tokio::sync::Notify;
use tower::ServiceExt;
use uuid::Uuid;
use wiremock::matchers::{header as wm_header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TEST_JWT_SECRET: &str = "sunustock-payments-integration-test-jwt-secret-64-chars-ok!!";
const TEST_WAVE_API_KEY: &str = "wave_sandbox_super_secret_api_key_99887766";
const TEST_WEBHOOK_SECRET: &str = "wave_sandbox_super_secret_webhook_hmac_55443322";

// =============================================================================
// Infrastructure de test (Horloge mutable, Captures Email, Helpers HTTP)
// =============================================================================

#[derive(Clone)]
struct MutableClock(Arc<RwLock<DateTime<Utc>>>);

impl MutableClock {
    fn new(start: DateTime<Utc>) -> Self {
        Self(Arc::new(RwLock::new(start)))
    }

    fn advance(&self, delta: Duration) {
        if let Ok(mut guard) = self.0.write() {
            *guard += delta;
        }
    }
}

impl Clock for MutableClock {
    fn now(&self) -> DateTime<Utc> {
        self.0.read().map_or_else(|_| Utc::now(), |g| *g)
    }
}

#[derive(Clone, Default)]
struct RecordingEmailSender(Arc<Mutex<Vec<EmailMessage>>>);

impl RecordingEmailSender {
    fn snapshot(&self) -> Vec<EmailMessage> {
        self.0
            .lock()
            .map_or_else(|_| Vec::new(), |guard| guard.clone())
    }
}

impl EmailSender for RecordingEmailSender {
    fn send(&self, message: &EmailMessage) -> BoxFuture<'_, Result<(), AppError>> {
        let msg = message.clone();
        Box::pin(async move {
            if let Ok(mut guard) = self.0.lock() {
                guard.push(msg);
            }
            Ok(())
        })
    }
}

struct NoopSmsSender;
impl SmsSender for NoopSmsSender {
    fn provider_name(&self) -> &'static str {
        "noop"
    }
    fn send(&self, _: &SmsMessage) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
}

struct TestEnv {
    router: Router,
    processor: AlertProcessorService,
    payment_service: SupplierPaymentService,
    emails: RecordingEmailSender,
    clock: MutableClock,
    admin_token: String,
    manager_token: String,
    manager_unassigned_token: String,
    seller_token: String,
    warehouse_a: Uuid,
    warehouse_b: Uuid,
    category_id: Uuid,
}

#[allow(clippy::too_many_lines)]
async fn setup_env(
    pool: &PgPool,
    gateway: Arc<dyn PaymentGateway>,
    start: DateTime<Utc>,
    webhook_burst: u32,
) -> Result<TestEnv, Box<dyn std::error::Error>> {
    let clock = MutableClock::new(start);
    let clock_arc: Arc<dyn Clock> = Arc::new(clock.clone());
    let emails = RecordingEmailSender::default();

    let auth_service = AuthService::new(
        Arc::new(PgUserRepository::new(pool.clone())),
        Arc::new(PgRefreshTokenRepository::new(pool.clone())),
        Arc::new(PgAuditLogRepository::new(pool.clone())),
        Arc::new(Argon2PasswordHasher::owasp_default()),
        Arc::new(JwtTokenService::new(TEST_JWT_SECRET, 172_800, 604_800)?),
        clock_arc.clone(),
    );
    let temp_media = std::env::temp_dir().join(format!("sunustock-pay-{}", Uuid::now_v7()));
    let catalog_service = CatalogService::new(
        Arc::new(PgCategoryRepository::new(pool.clone())),
        Arc::new(PgProductRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(LocalDiskFileStorage::new(temp_media)),
        Arc::new(ImagePhotoProcessor),
        clock_arc.clone(),
    );
    let purchasing_service = PurchasingService::new(
        Arc::new(PgSupplierRepository::new(pool.clone())),
        Arc::new(PgPurchaseOrderRepository::new(pool.clone())),
        Arc::new(PgPurchasingUnitOfWork::new(pool.clone())),
        Arc::new(PgPaymentStatusProvider::new(pool.clone())),
        clock_arc.clone(),
    );
    let stock_service = StockService::new(
        Arc::new(PgStockRepository::new(pool.clone())),
        Arc::new(PgTransferRepository::new(pool.clone())),
        Arc::new(PgInventoryRepository::new(pool.clone())),
        Arc::new(PgStockUnitOfWork::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock_arc.clone(),
    );
    let audit_repo = Arc::new(PgAuditLogRepository::new(pool.clone()));
    let audit_service = AuditService::new(audit_repo.clone(), audit_repo, clock_arc.clone());
    let alert_service = AlertService::new(
        Arc::new(PgAlertRuleRepository::new(pool.clone())),
        Arc::new(PgAlertRepository::new(pool.clone())),
        Arc::new(PgNotificationOutboxRepository::new(pool.clone())),
        Arc::new(PgRecipientResolver::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock_arc.clone(),
    );
    let analytics_service = AnalyticsService::new(
        Arc::new(PgAnalyticsRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock_arc.clone(),
    );
    let payment_service = SupplierPaymentService::new(
        Arc::new(PgSupplierPaymentRepository::new(pool.clone())),
        Arc::new(PgSupplierPaymentUnitOfWork::new(pool.clone())),
        gateway,
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        clock_arc.clone(),
    );
    let health = HealthService::new(
        SERVICE_NAME,
        SERVICE_VERSION,
        vec![Arc::new(PostgresReadinessProbe::new(pool.clone()))],
    );
    let security = SecurityHttpConfig {
        cors_allowed_origins: vec!["http://localhost:8081".to_owned()],
        auth_rate_limit_per_second: 100,
        auth_rate_limit_burst: 100,
        refresh_ttl_seconds: 86_400,
        secure_cookies: false,
        ..SecurityHttpConfig::default()
    };
    let state = AppState::new(
        health,
        auth_service.clone(),
        catalog_service,
        purchasing_service,
        stock_service,
        audit_service,
        alert_service,
        analytics_service,
        security,
    )
    .with_payments(payment_service.clone())
    .with_webhook_rate_limit(100, webhook_burst);
    let router = build_router(state);

    let processor = AlertProcessorService::new(
        Arc::new(PgAlertEvaluationEngine::new(pool.clone())),
        Arc::new(PgNotificationOutboxRepository::new(pool.clone())),
        Arc::new(emails.clone()),
        Arc::new(NoopSmsSender),
        clock_arc,
        AlertProcessorConfig::default(),
    );

    // Utilisateurs, dépôts A/B et catégorie de base
    let admin = auth_service
        .create_initial_admin(
            "Admin Paiements",
            "admin.pay@sunustock.sn",
            "AdminPay#2026!",
        )
        .await?;
    let admin_principal = sunustock_application::AuthenticatedPrincipal {
        user_id: sunustock_domain::UserId::from_uuid(admin.id),
        email: sunustock_domain::Email::parse(&admin.email)?,
        role: Role::Admin,
    };
    let ctx = RequestContext::default();

    let manager = auth_service
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Manager Dépôt A".to_owned(),
                email: "mgr.a@sunustock.sn".to_owned(),
                phone: Some("+221771112233".to_owned()),
                password: "ManagerPay#2026!".to_owned(),
                role: "stock_manager".to_owned(),
            },
            &ctx,
        )
        .await?;
    let _manager_unassigned = auth_service
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Manager Sans Dépôt".to_owned(),
                email: "mgr.none@sunustock.sn".to_owned(),
                phone: Some("+221771112234".to_owned()),
                password: "ManagerPay#2026!".to_owned(),
                role: "stock_manager".to_owned(),
            },
            &ctx,
        )
        .await?;
    let seller = auth_service
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Vendeur Comptoir".to_owned(),
                email: "seller.pay@sunustock.sn".to_owned(),
                phone: Some("+221771112235".to_owned()),
                password: "SellerPay#2026!".to_owned(),
                role: "seller".to_owned(),
            },
            &ctx,
        )
        .await?;

    let warehouse_a = Uuid::now_v7();
    let warehouse_b = Uuid::now_v7();
    for (id, code, name) in [
        (warehouse_a, "DEP-A", "Dépôt Principal A"),
        (warehouse_b, "DEP-B", "Dépôt Secondaire B"),
    ] {
        sqlx::query(
            "INSERT INTO warehouses (id, code, name, warehouse_type, is_active) VALUES ($1, $2, $3, 'warehouse'::warehouse_type, TRUE)",
        )
        .bind(id)
        .bind(code)
        .bind(name)
        .execute(pool)
        .await?;
    }
    sqlx::query("INSERT INTO user_warehouses (user_id, warehouse_id) VALUES ($1, $2)")
        .bind(manager.id)
        .bind(warehouse_a)
        .execute(pool)
        .await?;
    sqlx::query("INSERT INTO user_warehouses (user_id, warehouse_id) VALUES ($1, $2)")
        .bind(seller.id)
        .bind(warehouse_a)
        .execute(pool)
        .await?;

    let category_id = Uuid::now_v7();
    sqlx::query("INSERT INTO categories (id, code, name) VALUES ($1, 'CAT-PAY', 'Matériaux')")
        .bind(category_id)
        .execute(pool)
        .await?;

    let admin_token = login_token(&router, "admin.pay@sunustock.sn", "AdminPay#2026!").await?;
    let manager_token = login_token(&router, "mgr.a@sunustock.sn", "ManagerPay#2026!").await?;
    let manager_unassigned_token =
        login_token(&router, "mgr.none@sunustock.sn", "ManagerPay#2026!").await?;
    let seller_token = login_token(&router, "seller.pay@sunustock.sn", "SellerPay#2026!").await?;

    Ok(TestEnv {
        router,
        processor,
        payment_service,
        emails,
        clock,
        admin_token,
        manager_token,
        manager_unassigned_token,
        seller_token,
        warehouse_a,
        warehouse_b,
        category_id,
    })
}

async fn login_token(
    router: &Router,
    email: &str,
    password: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(
            &json!({ "email": email, "password": password }),
        )?))?;
    let resp = router.clone().oneshot(req).await?;
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await?.to_bytes();
    let val: Value = serde_json::from_slice(&body)?;
    Ok(val["access_token"].as_str().ok_or("no token")?.to_owned())
}

async fn send_api(
    router: &Router,
    method: Method,
    uri: &str,
    token: &str,
    idem_key: Option<&str>,
    body: Option<Value>,
) -> Result<(StatusCode, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(k) = idem_key {
        builder = builder.header("Idempotency-Key", k);
    }
    let req = if let Some(json_body) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json_body)?))?
    } else {
        builder.body(Body::empty())?
    };
    let resp = router.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = resp.into_body().collect().await?.to_bytes();
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

async fn send_webhook(
    router: &Router,
    signature_header: Option<&str>,
    raw_body: Vec<u8>,
) -> Result<(StatusCode, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/webhooks/wave")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(sig) = signature_header {
        builder = builder.header("Wave-Signature", sig);
    }
    let resp = router
        .clone()
        .oneshot(builder.body(Body::from(raw_body))?)
        .await?;
    let status = resp.status();
    let bytes = resp.into_body().collect().await?.to_bytes();
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

async fn create_received_po(
    pool: &PgPool,
    env: &TestEnv,
    code_suffix: &str,
    warehouse_id: Uuid,
    wave_phone: Option<&str>,
    unit_cost_centimes: i64,
    qty_units: i64,
) -> Result<(SupplierDto, PurchaseOrderDto), Box<dyn std::error::Error>> {
    let (st, sup_body) = send_api(
        &env.router,
        Method::POST,
        "/api/v1/suppliers",
        &env.admin_token,
        None,
        Some(json!({
            "code": format!("SUP-{code_suffix}"),
            "name": format!("Fournisseur {code_suffix}"),
            "phone": "+221775101001",
            "wave_phone": wave_phone,
            "payment_terms_days": 30,
            "lead_time_days": 5
        })),
    )
    .await?;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "create supplier failed: {sup_body}"
    );
    let supplier: SupplierDto = serde_json::from_str(&sup_body)?;

    let product_id = Uuid::now_v7();
    sqlx::query(
        r"
        INSERT INTO products (
            id, sku, name, category_id, unit, avg_purchase_price_centimes,
            sale_price_centimes, vat_rate_bps, min_stock_threshold, is_perishable
        )
        VALUES ($1, $2, $3, $4, 'unit'::unit_of_measure, $5, $6, 0, 0, FALSE)
        ",
    )
    .bind(product_id)
    .bind(format!("SKU-{code_suffix}"))
    .bind(format!("Article {code_suffix}"))
    .bind(env.category_id)
    .bind(unit_cost_centimes)
    .bind(unit_cost_centimes + 50_000)
    .execute(pool)
    .await?;

    let (st, po_body) = send_api(
        &env.router,
        Method::POST,
        "/api/v1/purchase-orders",
        &env.admin_token,
        None,
        Some(json!({
            "supplier_id": supplier.id,
            "warehouse_id": warehouse_id,
            "lines": [{
                "product_id": product_id,
                "ordered_quantity_millis": qty_units * 1_000,
                "unit_cost_centimes": unit_cost_centimes,
                "vat_rate_bps": 0
            }]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED, "create PO failed: {po_body}");
    let po_draft: PurchaseOrderDto = serde_json::from_str(&po_body)?;

    let (st, val_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", po_draft.id),
        &env.admin_token,
        None,
        Some(json!({ "expected_version": po_draft.version })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "validate PO failed: {val_body}");
    let po_val: PurchaseOrderDto = serde_json::from_str(&val_body)?;

    let (st, rec_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po_val.id),
        &env.admin_token,
        None,
        Some(json!({
            "expected_version": po_val.version,
            "lines": [{
                "product_id": product_id,
                "received_quantity_millis": qty_units * 1_000
            }]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "receive PO failed: {rec_body}");
    let po_rec: PurchaseOrderDto = serde_json::from_str(&rec_body)?;
    assert_eq!(po_rec.status, "received");
    Ok((supplier, po_rec))
}

// =============================================================================
// TEST 1 : Cycle complet MockGateway + webhook + email Admin + /settle + post-settled 409
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn full_mock_cycle_initiate_webhook_settle_audit_and_admin_email_outbox(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 8, 9, 0, 0)
        .single()
        .ok_or("ts")?;
    let mock_gw = Arc::new(MockGateway::new(TEST_WEBHOOK_SECRET, 300));
    let env = setup_env(&pool, mock_gw.clone(), start, 30).await?;

    let (_supplier, po) = create_received_po(
        &pool,
        &env,
        "T1",
        env.warehouse_a,
        Some("+221775101001"),
        1_000_000,
        10,
    )
    .await?;
    assert_eq!(po.total_centimes, 10_000_000);

    // 1. `/settle` avant paiement -> 409
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/settle", po.id),
        &env.admin_token,
        None,
        Some(json!({ "expected_version": po.version })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);

    // 2. Garde-fous d'entrée : champ téléphone libre refusé (Amendement 4), Idempotency-Key obligatoire, entier FCFA
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 10_000_000, "recipient_phone": "+221770000000" })),
    )
    .await?;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        None,
        Some(json!({ "amount_centimes": 10_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 10_000_050 })),
    )
    .await?;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // 3. Initiation nominale -> 201 Created, simulated: true, en_attente
    let idem_key = Uuid::now_v7().to_string();
    let (st, body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&idem_key),
        Some(json!({ "amount_centimes": 10_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED, "initiate failed: {body}");
    let created: SupplierPaymentDto = serde_json::from_str(&body)?;
    assert_eq!(created.status, "pending");
    assert_eq!(created.status_label_fr, "en_attente");
    assert_eq!(created.sub_status, "initiated");
    assert_eq!(created.recipient_phone, "+221775101001");
    assert!(created.simulated);
    assert!(!created.recent_phone_change_flagged);
    assert!(created.wave_reference.is_some());
    assert_eq!(mock_gw.initiate_call_count(), 1);

    // 4. Rejeu idempotent identique -> 200 OK, même paiement, 0 second appel Wave
    let (st, replay_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&idem_key),
        Some(json!({ "amount_centimes": 10_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let replayed: SupplierPaymentDto = serde_json::from_str(&replay_body)?;
    assert_eq!(replayed.id, created.id);
    assert_eq!(mock_gw.initiate_call_count(), 1);

    // 5. Même Idempotency-Key avec montant différent -> 409 Conflict
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&idem_key),
        Some(json!({ "amount_centimes": 5_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);

    // 6. Webhook signé Wave -> 200 OK -> paiement confirmé `paid` (`payé`)
    let payload_bytes = serde_json::to_vec(&json!({
        "id": "evt_wave_t1_ok",
        "type": "payout.succeeded",
        "data": {
            "id": created.wave_reference,
            "client_reference": created.id.to_string(),
            "status": "succeeded",
            "receive_amount": "100000",
            "currency": "XOF"
        }
    }))?;
    let sig = compute_wave_signature_header(
        TEST_WEBHOOK_SECRET,
        env.clock.now().timestamp(),
        &payload_bytes,
    );
    let (st, wh_body) = send_webhook(&env.router, Some(&sig), payload_bytes).await?;
    assert_eq!(st, StatusCode::OK, "webhook failed: {wh_body}");
    let ack: WaveWebhookAckResponse = serde_json::from_str(&wh_body)?;
    assert_eq!(ack.outcome, "processed");

    // 7. Outbox -> email Admin expédié (zéro secret, mention simulation)
    let outbox_sum = env.processor.process_domain_events(50).await?;
    assert!(outbox_sum.notifications_enqueued >= 1);
    let dispatch_sum = env.processor.dispatch_pending_notifications(50).await?;
    assert!(dispatch_sum.sent >= 1);
    let sent_emails = env.emails.snapshot();
    assert!(sent_emails.iter().any(|m| {
        m.to.as_str() == "admin.pay@sunustock.sn"
            && m.subject.contains("confirmé")
            && m.text_body.contains("simulation")
            && !m.text_body.contains(TEST_WEBHOOK_SECRET)
    }));

    // 8. `/settle` maintenant autorisé -> 200 OK `settled`
    let (st, settle_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/settle", po.id),
        &env.admin_token,
        None,
        Some(json!({ "expected_version": po.version })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "settle failed: {settle_body}");
    let settled_po: PurchaseOrderDto = serde_json::from_str(&settle_body)?;
    assert_eq!(settled_po.status, "settled");

    // 9. Amendement 9 : ouverture de litige interdite sur BC déjà `settled` -> 409 Conflict
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{}/dispute", created.id),
        &env.admin_token,
        None,
        Some(json!({ "reason": "Tentative litige après solde comptable" })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);

    // 10. Historique + liste BC + intégrité chaîne SHA-256 audit_log
    let (st, hist_body) = send_api(
        &env.router,
        Method::GET,
        &format!("/api/v1/payments/{}/history", created.id),
        &env.admin_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let hist: PaymentHistoryResponse = serde_json::from_str(&hist_body)?;
    let subs: Vec<&str> = hist
        .items
        .iter()
        .map(|i| i.to_sub_status.as_str())
        .collect();
    assert_eq!(subs, vec!["initiated", "succeeded"]);

    let chain_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok);
    Ok(())
}

// =============================================================================
// TEST 2 : WaveSandboxGateway + wiremock (500->retry, timeout->retry 0 doublon, 4xx->failed)
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn wiremock_wave_sandbox_retry_500_timeout_zero_double_debit_and_4xx_reject(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 8, 10, 0, 0)
        .single()
        .ok_or("ts")?;
    let server = MockServer::start().await;
    let wave_gw = Arc::new(WaveSandboxGateway::new(WaveSandboxConfig {
        api_url: server.uri(),
        api_key: TEST_WAVE_API_KEY.to_owned(),
        webhook_secret: TEST_WEBHOOK_SECRET.to_owned(),
        webhook_tolerance_secs: 300,
        http_timeout_ms: 500,
        max_retries: 2,
    })?);
    let env = setup_env(&pool, wave_gw, start, 30).await?;

    let (_sup1, po1) = create_received_po(
        &pool,
        &env,
        "WM1",
        env.warehouse_a,
        Some("+221775101002"),
        1_000_000,
        5,
    )
    .await?;

    // 2a. 500 x 2 puis 200 avec la MÊME Idempotency-Key
    let idem_retry = Uuid::now_v7().to_string();
    Mock::given(method("POST"))
        .and(path("/v1/payout"))
        .and(wm_header("Idempotency-Key", idem_retry.as_str()))
        .respond_with(ResponseTemplate::new(500).set_body_string("upstream error"))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/payout"))
        .and(wm_header("Idempotency-Key", idem_retry.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "pt-wave-retry-ok",
            "status": "processing"
        })))
        .mount(&server)
        .await;

    let (st, body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po1.id),
        &env.admin_token,
        Some(&idem_retry),
        Some(json!({ "amount_centimes": 2_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED, "500->200 retry failed: {body}");
    let p_retry: SupplierPaymentDto = serde_json::from_str(&body)?;
    assert_eq!(p_retry.wave_reference.as_deref(), Some("pt-wave-retry-ok"));
    assert!(p_retry.simulated);

    // 2b. Amendement 7 & 14 : Timeout -> 504 + libération bail -> retry idempotent -> 1 seul paiement (0 double débit)
    let idem_timeout = Uuid::now_v7().to_string();
    Mock::given(method("POST"))
        .and(path("/v1/payout"))
        .and(wm_header("Idempotency-Key", idem_timeout.as_str()))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_millis(1_000))
                .set_body_json(json!({ "id": "pt-late", "status": "processing" })),
        )
        .up_to_n_times(3) // couvre 1 appel + 2 retries internes -> tous timeout (> 500 ms)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/payout"))
        .and(wm_header("Idempotency-Key", idem_timeout.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "pt-wave-after-timeout",
            "status": "succeeded"
        })))
        .mount(&server)
        .await;

    let (st_to, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po1.id),
        &env.admin_token,
        Some(&idem_timeout),
        Some(json!({ "amount_centimes": 2_000_000 })),
    )
    .await?;
    assert_eq!(st_to, StatusCode::GATEWAY_TIMEOUT);

    // Vérifie qu'une seule ligne orpheline (wave_reference IS NULL, bail libéré) existe
    let orphan_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM supplier_payments WHERE purchase_order_id = $1 AND idempotency_key = $2",
    )
    .bind(po1.id)
    .bind(Uuid::parse_str(&idem_timeout)?)
    .fetch_one(&pool)
    .await?;

    // Retry client avec la MÊME Idempotency-Key -> réutilise le même payment_id sans doublon !
    let (st_ok, body_ok) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po1.id),
        &env.admin_token,
        Some(&idem_timeout),
        Some(json!({ "amount_centimes": 2_000_000 })),
    )
    .await?;
    assert_eq!(
        st_ok,
        StatusCode::CREATED,
        "retry after timeout failed: {body_ok}"
    );
    let p_after: SupplierPaymentDto = serde_json::from_str(&body_ok)?;
    assert_eq!(p_after.id, orphan_id);
    assert_eq!(p_after.status, "paid");
    assert_eq!(
        p_after.wave_reference.as_deref(),
        Some("pt-wave-after-timeout")
    );

    let count_for_key: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM supplier_payments WHERE idempotency_key = $1")
            .bind(Uuid::parse_str(&idem_timeout)?)
            .fetch_one(&pool)
            .await?;
    assert_eq!(
        count_for_key, 1,
        "aucun double paiement ne doit être créé après timeout"
    );

    // 2c. Rejet 4xx déterministe -> pas de retry, marqué failed, 422, zéro fuite de WAVE_API_KEY
    let idem_4xx = Uuid::now_v7().to_string();
    Mock::given(method("POST"))
        .and(path("/v1/payout"))
        .and(wm_header("Idempotency-Key", idem_4xx.as_str()))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "recipient_limit_exceeded",
            "message": "Plafond destinataire dépassé"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let (st_4xx, body_4xx) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po1.id),
        &env.admin_token,
        Some(&idem_4xx),
        Some(json!({ "amount_centimes": 1_000_000 })),
    )
    .await?;
    assert_eq!(st_4xx, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!body_4xx.contains(TEST_WAVE_API_KEY));

    let failed_sub: String = sqlx::query_scalar(
        "SELECT sub_status::TEXT FROM supplier_payments WHERE idempotency_key = $1",
    )
    .bind(Uuid::parse_str(&idem_4xx)?)
    .fetch_one(&pool)
    .await?;
    assert_eq!(failed_sub, "failed");
    Ok(())
}

// =============================================================================
// TEST 3 : Durcissement Webhook (401/400/413/422/429, multi-v1, double event_id, early webhook)
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn webhook_security_hardening_multi_v1_mismatch_rate_limit_and_unknown(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 8, 11, 0, 0)
        .single()
        .ok_or("ts")?;
    let mock_gw = Arc::new(MockGateway::new(TEST_WEBHOOK_SECRET, 300));
    let env = setup_env(&pool, mock_gw, start, 30).await?;

    let (_sup, po) = create_received_po(
        &pool,
        &env,
        "WHSEC",
        env.warehouse_a,
        Some("+221775101003"),
        1_000_000,
        5,
    )
    .await?;

    let (st, p_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 5_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let payment: SupplierPaymentDto = serde_json::from_str(&p_body)?;
    let ts = env.clock.now().timestamp();

    // 1. Signature absente -> 401 ; signature invalide sur corps NON JSON -> 401 (vérifié AVANT JSON !)
    let (st, _) = send_webhook(&env.router, None, b"not-json".to_vec()).await?;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let bad_hdr = format!("t={ts},v1={}", "a".repeat(64));
    let (st, _) = send_webhook(&env.router, Some(&bad_hdr), b"not-json".to_vec()).await?;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 2. Timestamp expiré (> 300 s) -> 401
    let exp_body = br#"{"id":"evt_exp","status":"succeeded"}"#.to_vec();
    let exp_hdr = compute_wave_signature_header(TEST_WEBHOOK_SECRET, ts - 305, &exp_body);
    let (st, _) = send_webhook(&env.router, Some(&exp_hdr), exp_body).await?;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 3. Signature valide sur JSON malformé -> 400 Bad Request
    let malformed = b"{broken_json".to_vec();
    let mal_hdr = compute_wave_signature_header(TEST_WEBHOOK_SECRET, ts, &malformed);
    let (st, _) = send_webhook(&env.router, Some(&mal_hdr), malformed).await?;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 4. Corps > 64 Kio -> 413 Payload Too Large (RFC 7807)
    let huge = vec![b'x'; 65 * 1024];
    let huge_hdr = compute_wave_signature_header(TEST_WEBHOOK_SECRET, ts, &huge);
    let (st, huge_body) = send_webhook(&env.router, Some(&huge_hdr), huge).await?;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE, "body: {huge_body}");

    // 5. Paiement inconnu (signature valide) -> 200 OK + audit sans secret
    let unknown_body = serde_json::to_vec(&json!({
        "id": "evt_unknown_999",
        "type": "payout.succeeded",
        "data": {
            "id": "pt-never-existed",
            "client_reference": Uuid::now_v7().to_string(),
            "status": "succeeded",
            "receive_amount": "50000",
            "currency": "XOF"
        }
    }))?;
    let unk_hdr = compute_wave_signature_header(TEST_WEBHOOK_SECRET, ts, &unknown_body);
    let (st, unk_resp) = send_webhook(&env.router, Some(&unk_hdr), unknown_body).await?;
    assert_eq!(st, StatusCode::OK);
    let unk_ack: WaveWebhookAckResponse = serde_json::from_str(&unk_resp)?;
    assert_eq!(unk_ack.outcome, "unknown_payment_logged");

    // 6. Amendement 5 : montant falsifié -> 422 neutre, 0 changement d'état, audit + alerte Admin
    let tampered_body = serde_json::to_vec(&json!({
        "id": "evt_tampered_amount",
        "type": "payout.succeeded",
        "data": {
            "id": payment.wave_reference,
            "client_reference": payment.id.to_string(),
            "status": "succeeded",
            "receive_amount": "999999",
            "currency": "XOF"
        }
    }))?;
    let tamp_hdr = compute_wave_signature_header(TEST_WEBHOOK_SECRET, ts, &tampered_body);
    let (st, _) = send_webhook(&env.router, Some(&tamp_hdr), tampered_body).await?;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    let (st, check_body) = send_api(
        &env.router,
        Method::GET,
        &format!("/api/v1/payments/{}", payment.id),
        &env.admin_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let unchanged: SupplierPaymentDto = serde_json::from_str(&check_body)?;
    assert_eq!(unchanged.status, "pending");
    assert_eq!(unchanged.sub_status, "initiated");

    let anomaly_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log WHERE resource_id = $1 AND action = 'payment.security_anomaly' AND outcome = 'failure'",
    )
    .bind(payment.id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(anomaly_count, 1);

    // 7. Amendement 5 & 14 : signature multi-`v1=` (ancienne + active) -> 200 OK `processed`
    let good_body = serde_json::to_vec(&json!({
        "id": "evt_multi_v1_ok",
        "type": "payout.succeeded",
        "data": {
            "id": payment.wave_reference,
            "client_reference": payment.id.to_string(),
            "status": "succeeded",
            "receive_amount": "50000",
            "currency": "XOF"
        }
    }))?;
    let good_mac = compute_wave_hmac_hex(TEST_WEBHOOK_SECRET, &ts.to_string(), &good_body);
    let multi_v1_hdr = format!("t={ts},v1={},v1={good_mac}", "0".repeat(64));
    let (st, multi_resp) =
        send_webhook(&env.router, Some(&multi_v1_hdr), good_body.clone()).await?;
    assert_eq!(st, StatusCode::OK, "multi-v1 failed: {multi_resp}");
    let ack1: WaveWebhookAckResponse = serde_json::from_str(&multi_resp)?;
    assert_eq!(ack1.outcome, "processed");

    // 8. Rejeu du MÊME event_id -> 200 OK `duplicate_ignored`
    let (st, dup_resp) = send_webhook(&env.router, Some(&multi_v1_hdr), good_body).await?;
    assert_eq!(st, StatusCode::OK);
    let ack2: WaveWebhookAckResponse = serde_json::from_str(&dup_resp)?;
    assert_eq!(ack2.outcome, "duplicate_ignored");

    // 9. Amendement 14 : double webhook avec event_id DIFFÉRENT sur paiement déjà `paid` -> 200 `already_settled`
    let diff_id_body = serde_json::to_vec(&json!({
        "id": "evt_different_id_on_paid",
        "type": "payout.succeeded",
        "data": {
            "id": payment.wave_reference,
            "client_reference": payment.id.to_string(),
            "status": "succeeded",
            "receive_amount": "50000",
            "currency": "XOF"
        }
    }))?;
    let diff_hdr = compute_wave_signature_header(TEST_WEBHOOK_SECRET, ts, &diff_id_body);
    let (st, diff_resp) = send_webhook(&env.router, Some(&diff_hdr), diff_id_body).await?;
    assert_eq!(st, StatusCode::OK);
    let ack3: WaveWebhookAckResponse = serde_json::from_str(&diff_resp)?;
    assert_eq!(ack3.outcome, "already_settled");

    let hist_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM payment_status_history WHERE payment_id = $1")
            .bind(payment.id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(
        hist_count, 2,
        "aucune transition dupliquée sur double webhook"
    );

    // 10. Rate-limit dédié /webhooks/wave -> 429 Too Many Requests avec Retry-After
    let rl_env = setup_env(
        &pool,
        Arc::new(MockGateway::new(TEST_WEBHOOK_SECRET, 300)),
        start,
        2,
    )
    .await;
    // Note : on instancie simplement un routeur séparé avec burst=2 sur la même base
    drop(rl_env);
    let rl_state = AppState::new(
        HealthService::new(SERVICE_NAME, SERVICE_VERSION, vec![]),
        AuthService::new(
            Arc::new(PgUserRepository::new(pool.clone())),
            Arc::new(PgRefreshTokenRepository::new(pool.clone())),
            Arc::new(PgAuditLogRepository::new(pool.clone())),
            Arc::new(Argon2PasswordHasher::owasp_default()),
            Arc::new(JwtTokenService::new(TEST_JWT_SECRET, 172_800, 604_800)?),
            Arc::new(env.clock.clone()),
        ),
        CatalogService::new(
            Arc::new(PgCategoryRepository::new(pool.clone())),
            Arc::new(PgProductRepository::new(pool.clone())),
            Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
            Arc::new(LocalDiskFileStorage::new(std::env::temp_dir())),
            Arc::new(ImagePhotoProcessor),
            Arc::new(env.clock.clone()),
        ),
        PurchasingService::new(
            Arc::new(PgSupplierRepository::new(pool.clone())),
            Arc::new(PgPurchaseOrderRepository::new(pool.clone())),
            Arc::new(PgPurchasingUnitOfWork::new(pool.clone())),
            Arc::new(PgPaymentStatusProvider::new(pool.clone())),
            Arc::new(env.clock.clone()),
        ),
        StockService::new(
            Arc::new(PgStockRepository::new(pool.clone())),
            Arc::new(PgTransferRepository::new(pool.clone())),
            Arc::new(PgInventoryRepository::new(pool.clone())),
            Arc::new(PgStockUnitOfWork::new(pool.clone())),
            Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
            Arc::new(env.clock.clone()),
        ),
        AuditService::new(
            Arc::new(PgAuditLogRepository::new(pool.clone())),
            Arc::new(PgAuditLogRepository::new(pool.clone())),
            Arc::new(env.clock.clone()),
        ),
        AlertService::new(
            Arc::new(PgAlertRuleRepository::new(pool.clone())),
            Arc::new(PgAlertRepository::new(pool.clone())),
            Arc::new(PgNotificationOutboxRepository::new(pool.clone())),
            Arc::new(PgRecipientResolver::new(pool.clone())),
            Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
            Arc::new(env.clock.clone()),
        ),
        AnalyticsService::new(
            Arc::new(PgAnalyticsRepository::new(pool.clone())),
            Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
            Arc::new(env.clock.clone()),
        ),
        SecurityHttpConfig::default(),
    )
    .with_payments(env.payment_service.clone())
    .with_webhook_rate_limit(1, 2);
    let rl_router = build_router(rl_state);
    let _ = send_webhook(&rl_router, None, b"{}".to_vec()).await?;
    let _ = send_webhook(&rl_router, None, b"{}".to_vec()).await?;
    let (st_429, _) = send_webhook(&rl_router, None, b"{}".to_vec()).await?;
    assert_eq!(st_429, StatusCode::TOO_MANY_REQUESTS);

    // Zéro fuite du secret webhook dans audit_log
    let secret_leaks: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log WHERE COALESCE(after_state::TEXT, '') LIKE $1",
    )
    .bind(format!("%{TEST_WEBHOOK_SECRET}%"))
    .fetch_one(&pool)
    .await?;
    assert_eq!(secret_leaks, 0);
    Ok(())
}

// =============================================================================
// TEST 3b (Amendement 14) : Webhook précoce AVANT finalisation Phase 3
// =============================================================================

struct EarlyWebhookGateway {
    inner: MockGateway,
    router_slot: Arc<RwLock<Option<Router>>>,
    clock: MutableClock,
}

impl PaymentGateway for EarlyWebhookGateway {
    fn mode_name(&self) -> &'static str {
        "mock"
    }
    fn is_simulated(&self) -> bool {
        true
    }
    fn initiate(
        &self,
        req: &GatewayInitiateRequest,
    ) -> BoxFuture<'_, Result<GatewayInitiateResponse, PaymentGatewayError>> {
        let req = req.clone();
        let router_opt = self.router_slot.read().ok().and_then(|g| g.clone());
        let ts = self.clock.now().timestamp();
        Box::pin(async move {
            let gw_resp = self.inner.initiate(&req).await?;
            // Simule l'arrivée du webhook Wave AVANT que Phase 3 ne finalise la ligne !
            if let Some(router) = router_opt {
                let body = serde_json::to_vec(&json!({
                    "id": format!("evt_early_{}", req.payment_id),
                    "type": "payout.succeeded",
                    "data": {
                        "id": gw_resp.wave_reference.as_str(),
                        "client_reference": req.payment_id.to_string(),
                        "status": "succeeded",
                        "receive_amount": req.amount.to_wave_receive_amount(),
                        "currency": "XOF"
                    }
                }))
                .unwrap_or_default();
                let sig = compute_wave_signature_header(TEST_WEBHOOK_SECRET, ts, &body);
                let _ = send_webhook(&router, Some(&sig), body).await;
            }
            // Phase 2 retourne ensuite `Processing` : Phase 3 NE DOIT PAS écraser `paid` !
            Ok(gw_resp)
        })
    }
    fn get_status(
        &self,
        wave_reference: Option<&PaymentReference>,
        client_reference: PaymentId,
    ) -> BoxFuture<'_, Result<GatewayPaymentStatusReport, PaymentGatewayError>> {
        self.inner.get_status(wave_reference, client_reference)
    }
    fn verify_webhook(
        &self,
        signature_header: Option<&str>,
        raw_body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<VerifiedWaveWebhookEvent, WebhookVerificationError> {
        self.inner.verify_webhook(signature_header, raw_body, now)
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn early_webhook_before_phase3_finalization_is_never_overwritten(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 8, 12, 0, 0)
        .single()
        .ok_or("ts")?;
    let router_slot = Arc::new(RwLock::new(None));
    let clock = MutableClock::new(start);
    let gw = Arc::new(EarlyWebhookGateway {
        inner: MockGateway::new(TEST_WEBHOOK_SECRET, 300),
        router_slot: router_slot.clone(),
        clock: clock.clone(),
    });
    let env = setup_env(&pool, gw, start, 30).await?;
    if let Ok(mut slot) = router_slot.write() {
        *slot = Some(env.router.clone());
    }

    let (_sup, po) = create_received_po(
        &pool,
        &env,
        "EARLY",
        env.warehouse_a,
        Some("+221775101004"),
        1_000_000,
        3,
    )
    .await?;

    let (st, body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 3_000_000 })),
    )
    .await?;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "early webhook initiate failed: {body}"
    );
    let payment: SupplierPaymentDto = serde_json::from_str(&body)?;
    assert_eq!(
        payment.status, "paid",
        "Phase 3 ne doit jamais écraser le statut paid posé par un webhook précoce"
    );
    assert_eq!(payment.sub_status, "succeeded");
    assert!(payment.settled_at.is_some());
    assert!(payment.wave_reference.is_some());
    Ok(())
}

// =============================================================================
// TEST 4 (Amendement 4) : Changement de wave_phone < 24 h audité + alerte Admin
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn wave_phone_change_within_24h_is_audited_flagged_and_alerts_admin(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 8, 8, 0, 0)
        .single()
        .ok_or("ts")?;
    let mock_gw = Arc::new(MockGateway::new(TEST_WEBHOOK_SECRET, 300));
    let env = setup_env(&pool, mock_gw, start, 30).await?;

    let (supplier, po) = create_received_po(
        &pool,
        &env,
        "PH24",
        env.warehouse_a,
        Some("+221775101001"),
        1_000_000,
        10,
    )
    .await?;

    // Modification du numéro Wave du fournisseur -> auditée avec wave_phone_changed = true
    let (st, upd_body) = send_api(
        &env.router,
        Method::PATCH,
        &format!("/api/v1/suppliers/{}", supplier.id),
        &env.admin_token,
        None,
        Some(json!({ "wave_phone": "+221785559988" })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "patch supplier failed: {upd_body}");
    let updated_sup: SupplierDto = serde_json::from_str(&upd_body)?;
    assert_eq!(updated_sup.wave_phone.as_deref(), Some("+221785559988"));
    assert_eq!(updated_sup.wave_phone_changed_at, Some(start));

    let sup_audit: Value = sqlx::query_scalar(
        "SELECT after_state FROM audit_log WHERE resource_id = $1 AND action = 'supplier.updated' ORDER BY seq DESC LIMIT 1",
    )
    .bind(supplier.id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(sup_audit["wave_phone_changed"], json!(true));
    assert_eq!(sup_audit["wave_phone"], json!("+221785559988"));

    // Initiation à t0 + 2 h (< 24 h) -> signalée dans DTO, audit_log et email sécurité Admin !
    env.clock.advance(Duration::hours(2));
    let (st, p1_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 4_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let p1: SupplierPaymentDto = serde_json::from_str(&p1_body)?;
    assert!(p1.recent_phone_change_flagged);
    assert_eq!(p1.recipient_phone, "+221785559988");

    let pay_audit: Value = sqlx::query_scalar(
        "SELECT after_state FROM audit_log WHERE resource_id = $1 AND action = 'payment.initiated' ORDER BY seq DESC LIMIT 1",
    )
    .bind(p1.id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(pay_audit["recent_phone_change_flagged"], json!(true));

    env.processor.process_domain_events(50).await?;
    env.processor.dispatch_pending_notifications(50).await?;
    assert!(env.emails.snapshot().iter().any(|m| {
        m.subject.contains("ALERTE SÉCURITÉ") && m.text_body.contains("moins de 24 h")
    }));

    // Initiation à t0 + 25 h (>= 24 h) -> plus signalée !
    env.clock.advance(Duration::hours(23));
    let (st, p2_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 6_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let p2: SupplierPaymentDto = serde_json::from_str(&p2_body)?;
    assert!(!p2.recent_phone_change_flagged);
    Ok(())
}

// =============================================================================
// TEST 5 : Paiements partiels, litiges (`refund_cancel` + `pay_supplier`) et blocage `/settle`
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn partial_payments_dispute_resolutions_and_settlement_guards(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 8, 13, 0, 0)
        .single()
        .ok_or("ts")?;
    let mock_gw = Arc::new(MockGateway::new(TEST_WEBHOOK_SECRET, 300));
    mock_gw.set_behavior(MockGatewayBehavior::ImmediateSuccess);
    let env = setup_env(&pool, mock_gw, start, 30).await?;

    let (_sup, po) = create_received_po(
        &pool,
        &env,
        "PART",
        env.warehouse_a,
        Some("+221775101005"),
        1_000_000,
        10,
    )
    .await?;

    // Paiement partiel #1 (40 %) confirmé immédiatement
    let (st, b1) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 4_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let p1: SupplierPaymentDto = serde_json::from_str(&b1)?;
    assert_eq!(p1.status, "paid");

    // `/settle` bloqué tant que somme < total (40 % < 100 %) ; dépassement 70 % bloqué (409)
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/settle", po.id),
        &env.admin_token,
        None,
        Some(json!({ "expected_version": po.version })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 7_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);

    // Paiement partiel #2 (60 %) -> ouverture de litige -> bloque `/settle` (409)
    let (st, b2) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 6_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let p2: SupplierPaymentDto = serde_json::from_str(&b2)?;

    // Motif trop court -> 422 ; motif valide -> 200 litige
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{}/dispute", p2.id),
        &env.admin_token,
        None,
        Some(json!({ "reason": "non" })),
    )
    .await?;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    let (st, d_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{}/dispute", p2.id),
        &env.admin_token,
        None,
        Some(json!({ "reason": "Fournisseur signale un virement non crédité" })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let disputed: SupplierPaymentDto = serde_json::from_str(&d_body)?;
    assert_eq!(disputed.status, "dispute");
    assert_eq!(disputed.status_label_fr, "litige");
    assert_eq!(disputed.sub_status, "dispute_opened");

    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/settle", po.id),
        &env.admin_token,
        None,
        Some(json!({ "expected_version": po.version })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);

    // Résolution #2 en `refund_cancel` -> libellé explicite & capacité de 6 000 000 libérée
    let (st, r_cancel_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{}/resolve-dispute", p2.id),
        &env.admin_token,
        None,
        Some(json!({
            "outcome": "refund_cancel",
            "reason": "Remboursement Wave confirmé après incident réseau"
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let refunded: SupplierPaymentDto = serde_json::from_str(&r_cancel_body)?;
    assert_eq!(refunded.status, "dispute");
    assert_eq!(refunded.sub_status, "refunded_cancelled");
    assert_eq!(refunded.sub_status_label_fr, "Remboursé / Annulé (litige)");

    // Paiement #3 (60 %) -> litige puis résolution `pay_supplier` -> total payé == 100 % -> `/settle` 200 OK
    let (st, b3) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 6_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let p3: SupplierPaymentDto = serde_json::from_str(&b3)?;

    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{}/dispute", p3.id),
        &env.admin_token,
        None,
        Some(json!({ "reason": "Vérification de reçu bancaire demandée" })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);

    let (st, r_sup_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{}/resolve-dispute", p3.id),
        &env.admin_token,
        None,
        Some(json!({
            "outcome": "pay_supplier",
            "reason": "Reçu Wave validé par la comptabilité"
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let resolved: SupplierPaymentDto = serde_json::from_str(&r_sup_body)?;
    assert_eq!(resolved.status, "paid");
    assert_eq!(resolved.sub_status, "resolved_supplier");

    let (st, list_body) = send_api(
        &env.router,
        Method::GET,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let summary: PurchaseOrderPaymentsResponse = serde_json::from_str(&list_body)?;
    assert_eq!(summary.paid_centimes, 10_000_000);
    assert_eq!(summary.remaining_due_centimes, 0);
    assert!(summary.is_fully_settled_for_po);

    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/settle", po.id),
        &env.admin_token,
        None,
        Some(json!({ "expected_version": po.version })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    Ok(())
}

// =============================================================================
// TEST 6 (Amendement 12) : RBAC Seller (403) & StockManager fail-closed user_warehouses
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn rbac_enforces_stock_manager_fail_closed_and_seller_forbidden(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 8, 14, 0, 0)
        .single()
        .ok_or("ts")?;
    let env = setup_env(
        &pool,
        Arc::new(MockGateway::new(TEST_WEBHOOK_SECRET, 300)),
        start,
        30,
    )
    .await?;

    let (_sa, po_a) = create_received_po(
        &pool,
        &env,
        "RBACA",
        env.warehouse_a,
        Some("+221775101001"),
        500_000,
        2,
    )
    .await?;
    let (_sb, po_b) = create_received_po(
        &pool,
        &env,
        "RBACB",
        env.warehouse_b,
        Some("+221775101002"),
        500_000,
        2,
    )
    .await?;

    let (_, pa_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po_a.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 1_000_000 })),
    )
    .await?;
    let pay_a: SupplierPaymentDto = serde_json::from_str(&pa_body)?;

    let (_, pb_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po_b.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 1_000_000 })),
    )
    .await?;
    let pay_b: SupplierPaymentDto = serde_json::from_str(&pb_body)?;

    // 1. Seller -> 403 partout (lecture & écriture)
    for (m, uri, payload) in [
        (
            Method::GET,
            format!("/api/v1/purchase-orders/{}/payments", po_a.id),
            None,
        ),
        (Method::GET, format!("/api/v1/payments/{}", pay_a.id), None),
        (
            Method::GET,
            format!("/api/v1/payments/{}/history", pay_a.id),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/purchase-orders/{}/payments", po_a.id),
            Some(json!({ "amount_centimes": 100_000 })),
        ),
        (
            Method::POST,
            format!("/api/v1/payments/{}/dispute", pay_a.id),
            Some(json!({ "reason": "interdit vendeur" })),
        ),
        (
            Method::POST,
            format!("/api/v1/payments/{}/reconcile", pay_a.id),
            None,
        ),
    ] {
        let (st, _) = send_api(
            &env.router,
            m,
            &uri,
            &env.seller_token,
            Some(&Uuid::now_v7().to_string()),
            payload,
        )
        .await?;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "Seller doit recevoir 403 sur {uri}"
        );
    }

    // 2. StockManager sans dépôt affecté -> fail-closed 403
    let (st, _) = send_api(
        &env.router,
        Method::GET,
        &format!("/api/v1/purchase-orders/{}/payments", po_a.id),
        &env.manager_unassigned_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 3. StockManager affecté uniquement au dépôt A -> 200 sur A, 403 sur B, 403 sur toute mutation
    let (st, _) = send_api(
        &env.router,
        Method::GET,
        &format!("/api/v1/purchase-orders/{}/payments", po_a.id),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_api(
        &env.router,
        Method::GET,
        &format!("/api/v1/payments/{}", pay_a.id),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_api(
        &env.router,
        Method::GET,
        &format!("/api/v1/payments/{}/history", pay_a.id),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_api(
        &env.router,
        Method::GET,
        &format!("/api/v1/purchase-orders/{}/payments", po_b.id),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = send_api(
        &env.router,
        Method::GET,
        &format!("/api/v1/payments/{}", pay_b.id),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po_a.id),
        &env.manager_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 100_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{}/dispute", pay_a.id),
        &env.manager_token,
        None,
        Some(json!({ "reason": "interdit manager" })),
    )
    .await?;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{}/reconcile", pay_a.id),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::FORBIDDEN);
    Ok(())
}

// =============================================================================
// TEST 7 : Concurrence (in-flight retry 409, double initiation, double webhook, tempête 0 deadlock)
// =============================================================================

struct BarrierGateway {
    inner: MockGateway,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

impl PaymentGateway for BarrierGateway {
    fn mode_name(&self) -> &'static str {
        "mock"
    }
    fn is_simulated(&self) -> bool {
        true
    }
    fn initiate(
        &self,
        req: &GatewayInitiateRequest,
    ) -> BoxFuture<'_, Result<GatewayInitiateResponse, PaymentGatewayError>> {
        let req = req.clone();
        let entered = self.entered.clone();
        let release = self.release.clone();
        Box::pin(async move {
            entered.notify_one();
            release.notified().await;
            self.inner.initiate(&req).await
        })
    }
    fn get_status(
        &self,
        wave_reference: Option<&PaymentReference>,
        client_reference: PaymentId,
    ) -> BoxFuture<'_, Result<GatewayPaymentStatusReport, PaymentGatewayError>> {
        self.inner.get_status(wave_reference, client_reference)
    }
    fn verify_webhook(
        &self,
        signature_header: Option<&str>,
        raw_body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<VerifiedWaveWebhookEvent, WebhookVerificationError> {
        self.inner.verify_webhook(signature_header, raw_body, now)
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrency_in_flight_retry_returns_409_and_storm_has_zero_deadlock(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 8, 15, 0, 0)
        .single()
        .ok_or("ts")?;

    // 7a. Amendement 7 : retry concurrent sur la même Idempotency-Key pendant l'appel Wave -> 409
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let barrier_gw = Arc::new(BarrierGateway {
        inner: MockGateway::new(TEST_WEBHOOK_SECRET, 300),
        entered: entered.clone(),
        release: release.clone(),
    });
    let env_b = setup_env(&pool, barrier_gw.clone(), start, 30).await?;
    let (_s, po_b) = create_received_po(
        &pool,
        &env_b,
        "INFLIGHT",
        env_b.warehouse_a,
        Some("+221775101006"),
        1_000_000,
        5,
    )
    .await?;

    let shared_key = Uuid::now_v7().to_string();
    let r1 = env_b.router.clone();
    let tok1 = env_b.admin_token.clone();
    let k1 = shared_key.clone();
    let first_task = tokio::spawn(async move {
        send_api(
            &r1,
            Method::POST,
            &format!("/api/v1/purchase-orders/{}/payments", po_b.id),
            &tok1,
            Some(&k1),
            Some(json!({ "amount_centimes": 5_000_000 })),
        )
        .await
        .map_or(StatusCode::INTERNAL_SERVER_ERROR, |(st, _)| st)
    });

    // Attend que la première requête soit en Phase 2 (appel Wave en vol, bail actif)
    entered.notified().await;

    // 2e requête concurrente avec la MÊME Idempotency-Key -> 409 Conflict propre (zéro second appel Wave)
    let (st_second, _) = send_api(
        &env_b.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po_b.id),
        &env_b.admin_token,
        Some(&shared_key),
        Some(json!({ "amount_centimes": 5_000_000 })),
    )
    .await?;
    assert_eq!(st_second, StatusCode::CONFLICT);

    release.notify_one();
    assert_eq!(first_task.await?, StatusCode::CREATED);
    assert_eq!(barrier_gw.inner.initiate_call_count(), 1);

    // 7b. 2 initiations simultanées (clés différentes) dépassant le total -> exactement 1 succès + 1 conflit 409
    let mock_gw = Arc::new(MockGateway::new(TEST_WEBHOOK_SECRET, 300));
    let env_c = setup_env(&pool, mock_gw.clone(), start, 100).await;
    // Réutilise un nouveau BC sur un routeur MockGateway rapide sans barrière
    drop(env_c);
    let po_c_id = {
        let (_sc, po_c) = create_received_po(
            &pool,
            &env_b,
            "STORM",
            env_b.warehouse_a,
            Some("+221775101007"),
            1_000_000,
            4,
        )
        .await?;
        po_c
    };

    // Désactive la barrière pour les tests suivants en créant un service MockGateway direct sur la même DB
    let fast_state = AppState::new(
        HealthService::new(SERVICE_NAME, SERVICE_VERSION, vec![]),
        AuthService::new(
            Arc::new(PgUserRepository::new(pool.clone())),
            Arc::new(PgRefreshTokenRepository::new(pool.clone())),
            Arc::new(PgAuditLogRepository::new(pool.clone())),
            Arc::new(Argon2PasswordHasher::owasp_default()),
            Arc::new(JwtTokenService::new(TEST_JWT_SECRET, 172_800, 604_800)?),
            Arc::new(env_b.clock.clone()),
        ),
        CatalogService::new(
            Arc::new(PgCategoryRepository::new(pool.clone())),
            Arc::new(PgProductRepository::new(pool.clone())),
            Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
            Arc::new(LocalDiskFileStorage::new(std::env::temp_dir())),
            Arc::new(ImagePhotoProcessor),
            Arc::new(env_b.clock.clone()),
        ),
        PurchasingService::new(
            Arc::new(PgSupplierRepository::new(pool.clone())),
            Arc::new(PgPurchaseOrderRepository::new(pool.clone())),
            Arc::new(PgPurchasingUnitOfWork::new(pool.clone())),
            Arc::new(PgPaymentStatusProvider::new(pool.clone())),
            Arc::new(env_b.clock.clone()),
        ),
        StockService::new(
            Arc::new(PgStockRepository::new(pool.clone())),
            Arc::new(PgTransferRepository::new(pool.clone())),
            Arc::new(PgInventoryRepository::new(pool.clone())),
            Arc::new(PgStockUnitOfWork::new(pool.clone())),
            Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
            Arc::new(env_b.clock.clone()),
        ),
        AuditService::new(
            Arc::new(PgAuditLogRepository::new(pool.clone())),
            Arc::new(PgAuditLogRepository::new(pool.clone())),
            Arc::new(env_b.clock.clone()),
        ),
        AlertService::new(
            Arc::new(PgAlertRuleRepository::new(pool.clone())),
            Arc::new(PgAlertRepository::new(pool.clone())),
            Arc::new(PgNotificationOutboxRepository::new(pool.clone())),
            Arc::new(PgRecipientResolver::new(pool.clone())),
            Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
            Arc::new(env_b.clock.clone()),
        ),
        AnalyticsService::new(
            Arc::new(PgAnalyticsRepository::new(pool.clone())),
            Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
            Arc::new(env_b.clock.clone()),
        ),
        SecurityHttpConfig::default(),
    )
    .with_payments(SupplierPaymentService::new(
        Arc::new(PgSupplierPaymentRepository::new(pool.clone())),
        Arc::new(PgSupplierPaymentUnitOfWork::new(pool.clone())),
        mock_gw.clone(),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(env_b.clock.clone()),
    ))
    .with_webhook_rate_limit(100, 100);
    let fast_router = build_router(fast_state);

    let pay_uri = format!("/api/v1/purchase-orders/{}/payments", po_c_id.id);
    let key_a = Uuid::now_v7().to_string();
    let key_b = Uuid::now_v7().to_string();
    let (res_a, res_b) = tokio::join!(
        send_api(
            &fast_router,
            Method::POST,
            &pay_uri,
            &env_b.admin_token,
            Some(&key_a),
            Some(json!({ "amount_centimes": 4_000_000 })),
        ),
        send_api(
            &fast_router,
            Method::POST,
            &pay_uri,
            &env_b.admin_token,
            Some(&key_b),
            Some(json!({ "amount_centimes": 4_000_000 })),
        )
    );
    let (st_a, body_a) = res_a?;
    let (st_b, body_b) = res_b?;
    let winner_body = match (st_a, st_b) {
        (StatusCode::CREATED, StatusCode::CONFLICT) => body_a,
        (StatusCode::CONFLICT, StatusCode::CREATED) => body_b,
        other => return Err(format!("attendu (201, 409) ou (409, 201), reçu {other:?}").into()),
    };
    let winning_pay: SupplierPaymentDto = serde_json::from_str(&winner_body)?;

    // 7c + 7d (Amendement 6) : 2 webhooks identiques + reconcile + settle + open_dispute SIMULTANÉS -> 0 deadlock / 0 erreur 500
    mock_gw.set_payment_status(
        PaymentId::from_uuid(winning_pay.id),
        GatewayPaymentStatus::Succeeded,
    );
    let wh_bytes = serde_json::to_vec(&json!({
        "id": "evt_storm_concurrent",
        "type": "payout.succeeded",
        "data": {
            "id": winning_pay.wave_reference,
            "client_reference": winning_pay.id.to_string(),
            "status": "succeeded",
            "receive_amount": "40000",
            "currency": "XOF"
        }
    }))?;
    let wh_sig = compute_wave_signature_header(
        TEST_WEBHOOK_SECRET,
        env_b.clock.now().timestamp(),
        &wh_bytes,
    );

    let reconcile_uri = format!("/api/v1/payments/{}/reconcile", winning_pay.id);
    let settle_uri = format!("/api/v1/purchase-orders/{}/settle", po_c_id.id);
    let dispute_uri = format!("/api/v1/payments/{}/dispute", winning_pay.id);
    let (w1, w2, rec, stl, disp) = tokio::join!(
        send_webhook(&fast_router, Some(&wh_sig), wh_bytes.clone()),
        send_webhook(&fast_router, Some(&wh_sig), wh_bytes),
        send_api(
            &fast_router,
            Method::POST,
            &reconcile_uri,
            &env_b.admin_token,
            None,
            None,
        ),
        send_api(
            &fast_router,
            Method::POST,
            &settle_uri,
            &env_b.admin_token,
            None,
            Some(json!({ "expected_version": po_c_id.version })),
        ),
        send_api(
            &fast_router,
            Method::POST,
            &dispute_uri,
            &env_b.admin_token,
            None,
            Some(json!({ "reason": "Litige concurrent de test anti-deadlock" })),
        )
    );
    for (label, res) in [
        ("webhook1", w1?),
        ("webhook2", w2?),
        ("reconcile", rec?),
        ("settle", stl?),
        ("dispute", disp?),
    ] {
        assert!(
            !res.0.is_server_error(),
            "deadlock ou erreur 500 détecté sur {label}: {} — {}",
            res.0,
            res.1
        );
    }

    let chain_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok);
    Ok(())
}

// =============================================================================
// TEST 8 : Réconciliation Worker (orphelin wave_reference=NULL + advisory lock) & manuelle wiremock
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn worker_reconciles_orphan_under_advisory_lock_and_manual_reconcile_wiremock(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 8, 16, 0, 0)
        .single()
        .ok_or("ts")?;
    let server = MockServer::start().await;
    let wave_gw = Arc::new(WaveSandboxGateway::new(WaveSandboxConfig {
        api_url: server.uri(),
        api_key: TEST_WAVE_API_KEY.to_owned(),
        webhook_secret: TEST_WEBHOOK_SECRET.to_owned(),
        webhook_tolerance_secs: 300,
        http_timeout_ms: 500,
        max_retries: 0,
    })?);
    let env = setup_env(&pool, wave_gw, start, 30).await?;

    let (_sup, po) = create_received_po(
        &pool,
        &env,
        "RECON",
        env.warehouse_a,
        Some("+221775101008"),
        1_000_000,
        6,
    )
    .await?;

    // 1. Crée un paiement orphelin (timeout Phase 2 -> wave_reference = NULL, bail libéré)
    let idem_orphan = Uuid::now_v7().to_string();
    Mock::given(method("POST"))
        .and(path("/v1/payout"))
        .and(wm_header("Idempotency-Key", idem_orphan.as_str()))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_millis(1_000))
                .set_body_json(json!({ "id": "pt-orphan-wave-01", "status": "succeeded" })),
        )
        .mount(&server)
        .await;

    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&idem_orphan),
        Some(json!({ "amount_centimes": 3_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::GATEWAY_TIMEOUT);

    let orphan_id: Uuid =
        sqlx::query_scalar("SELECT id FROM supplier_payments WHERE idempotency_key = $1")
            .bind(Uuid::parse_str(&idem_orphan)?)
            .fetch_one(&pool)
            .await?;

    // Wave connaît l'orphelin via `?client_reference=<orphan_id>` (Amendement 7)
    Mock::given(method("GET"))
        .and(path("/v1/payouts"))
        .and(query_param("client_reference", orphan_id.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [{
                "id": "pt-orphan-wave-01",
                "status": "succeeded",
                "receive_amount": "30000"
            }]
        })))
        .mount(&server)
        .await;

    // Avance l'horloge de 5 min pour dépasser `min_age_seconds = 120`
    env.clock.advance(Duration::minutes(5));
    let reconciler = PgPaymentReconciler::new(pool.clone(), env.payment_service.clone());

    // Si un autre worker détient le verrou consultatif, `run_cycle` retourne Ok(None)
    let mut lock_conn = pool.acquire().await?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(PAYMENT_RECONCILE_ADVISORY_LOCK_KEY)
        .fetch_one(&mut *lock_conn)
        .await?;
    assert!(locked);
    assert!(reconciler.run_cycle(120, 50).await?.is_none());

    // Libère le verrou -> le worker réconcilie l'orphelin `wave_reference = NULL` -> `paid/succeeded` !
    let _: bool = sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
        .bind(PAYMENT_RECONCILE_ADVISORY_LOCK_KEY)
        .fetch_one(&mut *lock_conn)
        .await?;
    drop(lock_conn);

    let sweep = reconciler
        .run_cycle(120, 50)
        .await?
        .ok_or("verrou consultatif non acquis")?;
    assert_eq!(sweep.inspected, 1);
    assert_eq!(sweep.confirmed, 1);

    let (st, orphan_after) = send_api(
        &env.router,
        Method::GET,
        &format!("/api/v1/payments/{orphan_id}"),
        &env.admin_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let orphan_dto: SupplierPaymentDto = serde_json::from_str(&orphan_after)?;
    assert_eq!(orphan_dto.status, "paid");
    assert_eq!(
        orphan_dto.wave_reference.as_deref(),
        Some("pt-orphan-wave-01")
    );

    // 2. Réconciliation manuelle Admin sur un 2e paiement (`GET /v1/payout/{id}` -> failed)
    let idem_man = Uuid::now_v7().to_string();
    Mock::given(method("POST"))
        .and(path("/v1/payout"))
        .and(wm_header("Idempotency-Key", idem_man.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "pt-manual-fail-02",
            "status": "processing"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/payout/pt-manual-fail-02"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "pt-manual-fail-02",
            "status": "failed",
            "payout_error": { "error_message": "Compte Wave suspendu" }
        })))
        .mount(&server)
        .await;

    let (st, p2_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&idem_man),
        Some(json!({ "amount_centimes": 3_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let p2: SupplierPaymentDto = serde_json::from_str(&p2_body)?;

    let (st, rec_body) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{}/reconcile", p2.id),
        &env.admin_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "manual reconcile failed: {rec_body}");
    let rec_res: PaymentReconcileResultDto = serde_json::from_str(&rec_body)?;
    assert!(rec_res.changed);
    assert_eq!(rec_res.gateway_status, "failed");
    assert_eq!(rec_res.payment.sub_status, "failed");
    assert!(rec_res.simulated);

    let chain_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok);
    Ok(())
}

// =============================================================================
// TEST 9 : Cas limites métier, webhook failed, conflit d'état, worker reference_attached et 404/502
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn missing_wave_phone_non_payable_po_webhook_failed_conflict_and_orphan_processing(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 12, 8, 17, 0, 0)
        .single()
        .ok_or("ts")?;
    let server = MockServer::start().await;
    let wave_gw = Arc::new(WaveSandboxGateway::new(WaveSandboxConfig {
        api_url: server.uri(),
        api_key: TEST_WAVE_API_KEY.to_owned(),
        webhook_secret: TEST_WEBHOOK_SECRET.to_owned(),
        webhook_tolerance_secs: 300,
        http_timeout_ms: 500,
        max_retries: 0,
    })?);
    let env = setup_env(&pool, wave_gw, start, 30).await?;

    // 1. Fournisseur sans wave_phone -> 422 MissingSupplierWavePhone
    let (_sup_no_wave, po_no_wave) =
        create_received_po(&pool, &env, "NOWAVE", env.warehouse_a, None, 500_000, 2).await?;
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po_no_wave.id),
        &env.admin_token,
        Some(&Uuid::now_v7().to_string()),
        Some(json!({ "amount_centimes": 1_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // 2. Fournisseur valide avec BC reçu
    let (_sup, po) = create_received_po(
        &pool,
        &env,
        "EDGE",
        env.warehouse_a,
        Some("+221775101009"),
        1_000_000,
        4,
    )
    .await?;

    // 3. Initiation processing -> webhook failed -> libère la capacité du BC
    let idem_fail = Uuid::now_v7().to_string();
    Mock::given(method("POST"))
        .and(path("/v1/payout"))
        .and(wm_header("Idempotency-Key", idem_fail.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "pt-will-fail-wh",
            "status": "processing"
        })))
        .mount(&server)
        .await;

    let (st, b_fail) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&idem_fail),
        Some(json!({ "amount_centimes": 4_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let p_fail: SupplierPaymentDto = serde_json::from_str(&b_fail)?;

    let fail_wh_body = serde_json::to_vec(&json!({
        "id": "evt_wh_failed_1",
        "type": "payout.failed",
        "data": {
            "id": "pt-will-fail-wh",
            "client_reference": p_fail.id.to_string(),
            "status": "failed",
            "payout_error": { "error_message": "Destinataire injoignable" }
        }
    }))?;
    let ts = env.clock.now().timestamp();
    let fail_sig = compute_wave_signature_header(TEST_WEBHOOK_SECRET, ts, &fail_wh_body);
    let (st, ack_f) = send_webhook(&env.router, Some(&fail_sig), fail_wh_body).await?;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<WaveWebhookAckResponse>(&ack_f)?.outcome,
        "processed"
    );

    // 4. Orphelin timeout -> worker découvre qu'il est encore `processing` -> reference_attached == 1
    let idem_proc = Uuid::now_v7().to_string();
    Mock::given(method("POST"))
        .and(path("/v1/payout"))
        .and(wm_header("Idempotency-Key", idem_proc.as_str()))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_millis(1_000))
                .set_body_json(json!({ "id": "pt-orphan-proc", "status": "processing" })),
        )
        .mount(&server)
        .await;

    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po.id),
        &env.admin_token,
        Some(&idem_proc),
        Some(json!({ "amount_centimes": 4_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::GATEWAY_TIMEOUT);

    let orphan_id: Uuid =
        sqlx::query_scalar("SELECT id FROM supplier_payments WHERE idempotency_key = $1")
            .bind(Uuid::parse_str(&idem_proc)?)
            .fetch_one(&pool)
            .await?;

    Mock::given(method("GET"))
        .and(path("/v1/payouts"))
        .and(query_param("client_reference", orphan_id.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [{ "id": "pt-orphan-proc", "status": "processing" }]
        })))
        .mount(&server)
        .await;

    env.clock.advance(Duration::minutes(5));
    let reconciler = PgPaymentReconciler::new(pool.clone(), env.payment_service.clone());
    let sweep = reconciler.run_cycle(120, 50).await?.ok_or("lock")?;
    assert_eq!(sweep.inspected, 1);
    assert_eq!(sweep.reference_attached, 1);

    // 5. Ouverture litige sur `orphan_id`, puis webhook `succeeded` tardif -> `state_conflict_logged`
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{orphan_id}/dispute"),
        &env.admin_token,
        None,
        Some(json!({ "reason": "Litige ouvert avant webhook tardif" })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);

    let late_body = serde_json::to_vec(&json!({
        "id": "evt_late_conflict",
        "type": "payout.succeeded",
        "data": {
            "id": "pt-orphan-proc",
            "client_reference": orphan_id.to_string(),
            "status": "succeeded",
            "receive_amount": "40000",
            "currency": "XOF"
        }
    }))?;
    let late_sig =
        compute_wave_signature_header(TEST_WEBHOOK_SECRET, env.clock.now().timestamp(), &late_body);
    let (st, late_ack) = send_webhook(&env.router, Some(&late_sig), late_body).await?;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<WaveWebhookAckResponse>(&late_ack)?.outcome,
        "state_conflict_logged"
    );

    // 6. Réconciliation avec HTTP 500 -> 502 Bad Gateway
    Mock::given(method("GET"))
        .and(path("/v1/payout/pt-orphan-proc"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    // Crée un 3e paiement sur un nouveau BC ou vérifie sur un 2e paiement 502
    let (_sup2, po2) = create_received_po(
        &pool,
        &env,
        "EDGE2",
        env.warehouse_a,
        Some("+221775101009"),
        1_000_000,
        2,
    )
    .await?;
    let idem_502 = Uuid::now_v7().to_string();
    Mock::given(method("POST"))
        .and(path("/v1/payout"))
        .and(wm_header("Idempotency-Key", idem_502.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "pt-get-500",
            "status": "processing"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/payout/pt-get-500"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let (st, b502) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/payments", po2.id),
        &env.admin_token,
        Some(&idem_502),
        Some(json!({ "amount_centimes": 2_000_000 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let p502: SupplierPaymentDto = serde_json::from_str(&b502)?;
    let (st, _) = send_api(
        &env.router,
        Method::POST,
        &format!("/api/v1/payments/{}/reconcile", p502.id),
        &env.admin_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::BAD_GATEWAY);

    Ok(())
}
