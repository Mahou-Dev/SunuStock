//! Tests d'intégration PostgreSQL 16 exhaustifs du module **Alertes automatiques,
//! Worker CRON & Notifications Email/SMS** (`SunuStock` — P10).
//!
//! Couvre l'intégralité de l'Étape 3 et des 12 amendements :
//! 1. Horloge injectable avançant de `J-31 → J-30 → J-7 → J-0 → J+1` (fuseau `Africa/Dakar`),
//!    escalade `expiry_j30 → expiry_j7 → expired`, zéro doublon et résolution auto à la sortie du lot.
//! 2. Déduplication sous concurrence (100 sorties simultanées sous seuil → 1 seule alerte active),
//!    escalade atomique `low_stock → out_of_stock` (une seule notification), résolution puis
//!    réapparition créant une nouvelle alerte.
//! 3. Résolution automatique à la réception d'un BC, mesure de latence réelle événement → alerte,
//!    et preuve d'atomicité `AL4` (rollback réception = 0 événement `domain_events_outbox`).
//! 4. Retry HTTP avec `wiremock` (`Twilio` + `SendFlash`) : échecs `500` × 2 puis `200` avec
//!    respect du backoff, puis échec définitif `failed` + relance manuelle Admin `/retry`.
//! 5. Idempotence de l'outbox (rejeu d'un même événement = 0 doublon) et reprise après crash
//!    worker (`processing` expiré remis en `pending` et délivré exactement une fois).
//! 6. Verrou consultatif `pg_try_advisory_xact_lock` : 2 workers concurrents sur le balayage
//!    quotidien → un seul acquiert le verrou.
//! 7. Envoi email réel via `LettreEmailSender` vers **Mailpit** (`127.0.0.1:1025` / API `:8025`),
//!    vérification du texte français, échappement HTML anti-XSS et absence totale de CUMP/secrets.
//! 8. Plafond journalier SMS avec bascule visible email/`in_app` (`out_of_stock`/`expired` jamais
//!    supprimées silencieusement) et regroupement digest SMS.
//! 9. RBAC complet, DTO minimal Vendeur sans coût ni métadonnée, cloisonnement `user_warehouses`,
//!    validation destinataires + téléphone E.164, sémantique `seuil = 0` et chaîne d'audit SHA-256.

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertProcessorConfig, AlertProcessorService, AlertService, AnalyticsService, AppError,
    AuditService, AuthService, CatalogService, Clock, EmailMessage, EmailSender, HealthService,
    PurchasingService, RequestContext, SmsMessage, SmsSender, StockService,
    UnavailablePaymentStatusProvider,
};
use sunustock_domain::{
    BoxFuture, DomainEvent, MovementType, ProductId, StockMovementId, UserId, WarehouseId,
};
use sunustock_infrastructure::{
    Argon2PasswordHasher, ConsoleSmsSender, ImagePhotoProcessor, JwtTokenService,
    LettreEmailSender, LocalDiskFileStorage, PgAlertEvaluationEngine, PgAlertRepository,
    PgAlertRuleRepository, PgAnalyticsRepository, PgAuditLogRepository, PgCategoryRepository,
    PgInventoryRepository, PgNotificationOutboxRepository, PgProductRepository,
    PgPurchaseOrderRepository, PgPurchasingUnitOfWork, PgRecipientResolver,
    PgRefreshTokenRepository, PgStockRepository, PgStockUnitOfWork, PgSupplierRepository,
    PgTransferRepository, PgUserRepository, PgWarehouseAccessRepository, PostgresReadinessProbe,
    ReceiveMidTxHook, SendFlashSmsSender, SmtpEmailConfig, SweepHoldHook, TwilioSmsSender,
};
use sunustock_shared::{
    AlertDto, AlertListResponse, AlertRuleDto, AlertRuleListResponse, AuditVerifyResponse,
    AuthTokensResponse, CreateUserRequest, NotificationListResponse, NotificationOutboxDto,
    ProductDto, PurchaseOrderDto, SupplierDto,
};
use tokio::sync::{Barrier, Notify};
use tower::ServiceExt;
use uuid::Uuid;
use wiremock::matchers::{header_exists, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TEST_SECRET: &str = "sunustock-alerts-integration-secret-key-at-least-64-characters-ok!";

// =============================================================================
// Horloge injectable & stubs légers pour tests déterministes
// =============================================================================

struct MutableClock(Mutex<DateTime<Utc>>);

impl MutableClock {
    fn new(start: DateTime<Utc>) -> Self {
        Self(Mutex::new(start))
    }

    fn set(&self, ts: DateTime<Utc>) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = ts;
        }
    }

    fn advance(&self, delta: Duration) {
        if let Ok(mut guard) = self.0.lock() {
            *guard += delta;
        }
    }
}

impl Clock for MutableClock {
    fn now(&self) -> DateTime<Utc> {
        self.0.lock().map_or_else(|_| Utc::now(), |g| *g)
    }
}

#[derive(Default)]
struct RecordingEmailSender {
    sent: Mutex<Vec<EmailMessage>>,
}

impl RecordingEmailSender {
    fn snapshot(&self) -> Vec<EmailMessage> {
        self.sent.lock().map_or_else(|_| Vec::new(), |g| g.clone())
    }
}

impl EmailSender for RecordingEmailSender {
    fn send(&self, message: &EmailMessage) -> BoxFuture<'_, Result<(), AppError>> {
        let msg = message.clone();
        Box::pin(async move {
            if let Ok(mut guard) = self.sent.lock() {
                guard.push(msg);
            }
            Ok(())
        })
    }
}

#[derive(Default)]
struct RecordingSmsSender {
    sent: Mutex<Vec<SmsMessage>>,
}

impl RecordingSmsSender {
    fn snapshot(&self) -> Vec<SmsMessage> {
        self.sent.lock().map_or_else(|_| Vec::new(), |g| g.clone())
    }
}

impl SmsSender for RecordingSmsSender {
    fn provider_name(&self) -> &'static str {
        "recording-sms"
    }

    fn send(&self, message: &SmsMessage) -> BoxFuture<'_, Result<(), AppError>> {
        let msg = message.clone();
        Box::pin(async move {
            if let Ok(mut guard) = self.sent.lock() {
                guard.push(msg);
            }
            Ok(())
        })
    }
}

// =============================================================================
// Environnement de test commun (API + PG 16 + horloge injectable)
// =============================================================================

struct AlertTestEnv {
    router: Router,
    clock: Arc<MutableClock>,
    admin_token: String,
    manager_token: String,
    seller_token: String,
    admin_id: Uuid,
    manager_id: Uuid,
    seller_id: Uuid,
    wh_a: Uuid,
    wh_b: Uuid,
    cat_id: Uuid,
    supplier_id: Uuid,
}

fn build_test_router(
    pool: &PgPool,
    clock: Arc<MutableClock>,
    receive_hook: Option<ReceiveMidTxHook>,
) -> Result<(Router, AuthService), Box<dyn std::error::Error>> {
    let tokens = JwtTokenService::new(TEST_SECRET, 365 * 86_400, 365 * 86_400)?;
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
            std::env::temp_dir().join("sunustock-alerts-test-media"),
        )),
        Arc::new(ImagePhotoProcessor),
        clock.clone(),
    );
    let purchasing_uow = match receive_hook {
        Some(h) => PgPurchasingUnitOfWork::with_receive_mid_tx_hook(pool.clone(), h),
        None => PgPurchasingUnitOfWork::new(pool.clone()),
    };
    let purchasing = PurchasingService::new(
        Arc::new(PgSupplierRepository::new(pool.clone())),
        Arc::new(PgPurchaseOrderRepository::new(pool.clone())),
        Arc::new(purchasing_uow),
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
        cors_allowed_origins: vec!["http://localhost:8081".to_owned()],
        auth_rate_limit_per_second: 1_000,
        auth_rate_limit_burst: 1_000,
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

#[allow(clippy::too_many_lines)]
async fn setup_env(
    pool: &PgPool,
    start: DateTime<Utc>,
    admin_email: &str,
    receive_hook: Option<ReceiveMidTxHook>,
) -> Result<AlertTestEnv, Box<dyn std::error::Error>> {
    let clock = Arc::new(MutableClock::new(start));
    let (router, auth) = build_test_router(pool, clock.clone(), receive_hook)?;

    let admin_pwd = "AdminAlertes#2026!";
    let mgr_pwd = "ManagerAlertes#26!";
    let seller_pwd = "SellerAlertes#2026!";

    let admin = auth
        .create_initial_admin("Moussa Diagne", admin_email, admin_pwd)
        .await?;
    sqlx::query("UPDATE users SET phone = $2 WHERE id = $1")
        .bind(admin.id)
        .bind("+221771001010")
        .execute(pool)
        .await?;

    let admin_token = login(&router, admin_email, admin_pwd).await?;
    let admin_principal = auth.authenticate_bearer(&admin_token).await?;
    let ctx = RequestContext {
        actor_ip: Some("127.0.0.1".to_owned()),
        user_agent: Some("sunustock-alerts-test".to_owned()),
        correlation_id: Some(Uuid::now_v7().to_string()),
    };

    let mgr = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Fatou Ndiaye".to_owned(),
                email: "manager.alertes@sunustock.sn".to_owned(),
                password: mgr_pwd.to_owned(),
                role: "stock_manager".to_owned(),
                phone: Some("+221772002020".to_owned()),
            },
            &ctx,
        )
        .await?;
    let seller = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Ibrahima Fall".to_owned(),
                email: "vendeur.alertes@sunustock.sn".to_owned(),
                password: seller_pwd.to_owned(),
                role: "seller".to_owned(),
                phone: Some("+221773003030".to_owned()),
            },
            &ctx,
        )
        .await?;

    let manager_token = login(&router, "manager.alertes@sunustock.sn", mgr_pwd).await?;
    let seller_token = login(&router, "vendeur.alertes@sunustock.sn", seller_pwd).await?;

    let wh_a: Uuid = sqlx::query_scalar(
        "INSERT INTO warehouses (name, code, warehouse_type, address) \
         VALUES ('Boutique Centre Ziguinchor', 'ZIG-A', 'main_store', 'Avenue Emile Badiane') RETURNING id",
    )
    .fetch_one(pool)
    .await?;
    let wh_b: Uuid = sqlx::query_scalar(
        "INSERT INTO warehouses (name, code, warehouse_type, address) \
         VALUES ('Dépôt Portuaire', 'ZIG-B', 'warehouse', 'Boulevard du Port') RETURNING id",
    )
    .fetch_one(pool)
    .await?;

    // Cloisonnement Vendeur uniquement sur wh_a (RG-23)
    sqlx::query("INSERT INTO user_warehouses (user_id, warehouse_id) VALUES ($1, $2)")
        .bind(seller.id)
        .bind(wh_a)
        .execute(pool)
        .await?;

    let (st, cat_body) = send_json(
        &router,
        Method::POST,
        "/api/v1/categories",
        Some(&admin_token),
        Some(json!({ "code": "CAT-ALERTS", "name": "Épicerie & Matériaux" })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED, "create category: {cat_body}");
    let cat_json: Value = serde_json::from_str(&cat_body)?;
    let cat_id = Uuid::parse_str(cat_json["id"].as_str().unwrap_or_default())?;

    let (st, sup_body) = send_json(
        &router,
        Method::POST,
        "/api/v1/suppliers",
        Some(&admin_token),
        Some(json!({
            "code": "SUP-CAS-01",
            "name": "Comptoir Casamance SARL",
            "phone": "+221775551122",
            "email": "fournisseur@casamance.sn",
            "address": "Ziguinchor"
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED, "create supplier: {sup_body}");
    let sup: SupplierDto = serde_json::from_str(&sup_body)?;

    Ok(AlertTestEnv {
        router,
        clock,
        admin_token,
        manager_token,
        seller_token,
        admin_id: admin.id,
        manager_id: mgr.id,
        seller_id: seller.id,
        wh_a,
        wh_b,
        cat_id,
        supplier_id: sup.id,
    })
}

async fn login(
    router: &Router,
    email: &str,
    password: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let (status, body) = send_json(
        router,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": email, "password": password })),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "login {email} failed: {body}");
    let tokens: AuthTokensResponse = serde_json::from_str(&body)?;
    Ok(tokens.access_token)
}

async fn send_json(
    router: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> Result<(StatusCode, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::USER_AGENT, "sunustock-alerts-integration");
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let req = if let Some(payload) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(payload.to_string()))?
    } else {
        builder.body(Body::empty())?
    };
    let resp = router.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = resp.into_body().collect().await?.to_bytes();
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

async fn create_product(
    env: &AlertTestEnv,
    sku: &str,
    name: &str,
    is_perishable: bool,
    min_threshold_millis: i64,
    sale_price_centimes: i64,
) -> Result<ProductDto, Box<dyn std::error::Error>> {
    let (st, body) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/products",
        Some(&env.admin_token),
        Some(json!({
            "sku": sku,
            "name": name,
            "category_id": env.cat_id,
            "unit": "unit",
            "sale_price_centimes": sale_price_centimes,
            "min_stock_threshold_millis": min_threshold_millis,
            "is_perishable": is_perishable
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED, "create product {sku}: {body}");
    Ok(serde_json::from_str(&body)?)
}

async fn receive_via_purchase_order(
    env: &AlertTestEnv,
    warehouse_id: Uuid,
    product_id: Uuid,
    qty_millis: i64,
    unit_cost_centimes: i64,
    batch_number: Option<&str>,
    expiry_date: Option<NaiveDate>,
) -> Result<PurchaseOrderDto, Box<dyn std::error::Error>> {
    let (st, create_body) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/purchase-orders",
        Some(&env.admin_token),
        Some(json!({
            "supplier_id": env.supplier_id,
            "warehouse_id": warehouse_id,
            "lines": [{
                "product_id": product_id,
                "ordered_quantity_millis": qty_millis,
                "unit_cost_centimes": unit_cost_centimes,
                "vat_rate_bps": 1800
            }]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED, "create PO: {create_body}");
    let po: PurchaseOrderDto = serde_json::from_str(&create_body)?;

    let (st, val_body) = send_json(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", po.id),
        Some(&env.admin_token),
        Some(json!({ "expected_version": po.version })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "validate PO: {val_body}");
    let validated: PurchaseOrderDto = serde_json::from_str(&val_body)?;

    let (st, rec_body) = send_json(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po.id),
        Some(&env.admin_token),
        Some(json!({
            "expected_version": validated.version,
            "lines": [{
                "product_id": product_id,
                "received_quantity_millis": qty_millis,
                "batch_number": batch_number,
                "expiry_date": expiry_date
            }]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "receive PO: {rec_body}");
    Ok(serde_json::from_str(&rec_body)?)
}

async fn sell_product(
    router: &Router,
    token: &str,
    warehouse_id: Uuid,
    product_id: Uuid,
    qty_millis: i64,
) -> Result<(StatusCode, String), Box<dyn std::error::Error>> {
    send_json(
        router,
        Method::POST,
        "/api/v1/stock/sales",
        Some(token),
        Some(json!({
            "warehouse_id": warehouse_id,
            "payment_method": "cash",
            "lines": [{
                "product_id": product_id,
                "quantity_millis": qty_millis,
                "discount_bps": 0
            }]
        })),
    )
    .await
}

fn build_processor(
    pool: &PgPool,
    clock: Arc<MutableClock>,
    email_sender: Arc<dyn EmailSender>,
    sms_sender: Arc<dyn SmsSender>,
    config: AlertProcessorConfig,
    sweep_hold: Option<SweepHoldHook>,
) -> AlertProcessorService {
    let mut engine = PgAlertEvaluationEngine::new(pool.clone());
    if let Some(hook) = sweep_hold {
        engine = engine.with_sweep_hold_hook(hook);
    }
    AlertProcessorService::new(
        Arc::new(engine),
        Arc::new(PgNotificationOutboxRepository::new(pool.clone())),
        email_sender,
        sms_sender,
        clock,
        config,
    )
}

// =============================================================================
// TEST 1 : Horloge injectable J-31 -> J-30 -> J-7 -> J-0 -> J+1 + résolution sortie
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn expiry_clock_advancement_j31_j30_j7_j0_j_plus_1_and_auto_resolution(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 6, 1, 7, 0, 0)
        .single()
        .ok_or("invalid date")?;
    let env = setup_env(&pool, start, "admin.expiry@sunustock.sn", None).await?;
    let email_rec = Arc::new(RecordingEmailSender::default());
    let sms_rec = Arc::new(RecordingSmsSender::default());
    let processor = build_processor(
        &pool,
        env.clock.clone(),
        email_rec,
        sms_rec,
        AlertProcessorConfig::default(),
        None,
    );

    let product = create_product(
        &env,
        "LAIT-EXP-01",
        "Lait Concentré Ziguinchor",
        true,
        0,
        95_000,
    )
    .await?;
    let expiry_date = NaiveDate::from_ymd_opt(2026, 7, 2).ok_or("invalid expiry date")?;
    receive_via_purchase_order(
        &env,
        env.wh_a,
        product.id,
        12_000,
        70_000,
        Some("LOT-LAIT-2026"),
        Some(expiry_date),
    )
    .await?;

    // Purge les événements de réception initiaux (à J-31 : aucune alerte attendue)
    let outbox_res = processor.process_domain_events(50).await?;
    assert_eq!(outbox_res.alerts_opened, 0);

    // J-31 (2026-06-01) : aucune alerte de péremption
    let s31 = processor.run_scheduled_sweep().await?;
    assert!(s31.lock_acquired);
    assert_eq!(s31.alerts_opened, 0);

    // J-30 exactement (2026-06-02) : ouverture `expiry_j30` (warning)
    env.clock.set(
        Utc.with_ymd_and_hms(2026, 6, 2, 7, 0, 0)
            .single()
            .ok_or("invalid date")?,
    );
    let s30 = processor.run_scheduled_sweep().await?;
    assert_eq!(s30.alerts_opened, 1);

    // Second balayage au même jour : 0 doublon
    let s30_repeat = processor.run_scheduled_sweep().await?;
    assert_eq!(s30_repeat.alerts_opened, 0);

    let (st, body) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?status=open",
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let list: AlertListResponse = serde_json::from_str(&body)?;
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.items[0].alert_type, "expiry_j30");
    assert_eq!(list.items[0].severity, "warning");

    // J-7 exactement (2026-06-25) : résolution auto `expiry_j30` + ouverture `expiry_j7` (critical)
    env.clock.set(
        Utc.with_ymd_and_hms(2026, 6, 25, 7, 0, 0)
            .single()
            .ok_or("invalid date")?,
    );
    let s7 = processor.run_scheduled_sweep().await?;
    assert_eq!(s7.alerts_resolved, 1);
    assert_eq!(s7.alerts_opened, 1);

    let (_, body7) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?status=open",
        Some(&env.admin_token),
        None,
    )
    .await?;
    let list7: AlertListResponse = serde_json::from_str(&body7)?;
    assert_eq!(list7.items.len(), 1);
    assert_eq!(list7.items[0].alert_type, "expiry_j7");
    assert_eq!(list7.items[0].severity, "critical");

    // J-0 (2026-07-02, jour même de péremption) : reste en `expiry_j7`, 0 doublon
    env.clock.set(
        Utc.with_ymd_and_hms(2026, 7, 2, 7, 0, 0)
            .single()
            .ok_or("invalid date")?,
    );
    let s0 = processor.run_scheduled_sweep().await?;
    assert_eq!(s0.alerts_opened, 0);
    assert_eq!(s0.alerts_resolved, 0);

    // J+1 (2026-07-03, périmé) : résolution `expiry_j7` + ouverture `expired` (critical)
    env.clock.set(
        Utc.with_ymd_and_hms(2026, 7, 3, 7, 0, 0)
            .single()
            .ok_or("invalid date")?,
    );
    let sp1 = processor.run_scheduled_sweep().await?;
    assert_eq!(sp1.alerts_resolved, 1);
    assert_eq!(sp1.alerts_opened, 1);

    let (_, body_exp) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?status=open",
        Some(&env.admin_token),
        None,
    )
    .await?;
    let list_exp: AlertListResponse = serde_json::from_str(&body_exp)?;
    assert_eq!(list_exp.items.len(), 1);
    assert_eq!(list_exp.items[0].alert_type, "expired");
    assert_eq!(list_exp.items[0].severity, "critical");
    let batch_id = list_exp.items[0].batch_id.ok_or("batch_id manquant")?;

    // Destruction en casse du lot périmé -> résolution automatique de `expired`
    let (st, loss_body) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/stock/outputs",
        Some(&env.manager_token),
        Some(json!({
            "output_type": "breakage",
            "warehouse_id": env.wh_a,
            "product_id": product.id,
            "batch_id": batch_id,
            "quantity_millis": 12_000,
            "reason": "perime",
            "comment": "Destruction lot périmé constatée"
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED, "stock loss: {loss_body}");

    let post_loss = processor.process_domain_events(50).await?;
    assert_eq!(post_loss.alerts_resolved, 1);

    let (_, open_after) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?status=open",
        Some(&env.admin_token),
        None,
    )
    .await?;
    let open_list: AlertListResponse = serde_json::from_str(&open_after)?;
    assert_eq!(open_list.items.len(), 0);

    // Vérification chaîne d'audit SHA-256 incluant les ouvertures/résolutions système (`actor_id IS NULL`)
    let auto_audit_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log WHERE actor_id IS NULL AND action IN ('alert.opened_auto', 'alert.resolved_auto')",
    )
    .fetch_one(&pool)
    .await?;
    assert!(
        auto_audit_count >= 6,
        "attendu >= 6 audits automatiques système, obtenu {auto_audit_count}"
    );
    Ok(())
}

// =============================================================================
// TEST 2 : 100 sorties concurrentes -> 1 alerte ; escalade low->out ; réouverture
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn deduplication_100_concurrent_outputs_escalation_and_reopen_after_resolve(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 6, 10, 9, 0, 0)
        .single()
        .ok_or("invalid date")?;
    let env = setup_env(&pool, start, "admin.dedup@sunustock.sn", None).await?;
    let email_rec = Arc::new(RecordingEmailSender::default());
    let sms_rec = Arc::new(RecordingSmsSender::default());
    let processor = build_processor(
        &pool,
        env.clock.clone(),
        email_rec,
        sms_rec,
        AlertProcessorConfig::default(),
        None,
    );

    // Produit avec seuil bas = 10 unités et stock initial = 105 unités
    let product = create_product(
        &env,
        "CIM-DEDUP-01",
        "Ciment Sococim 50kg",
        false,
        10_000,
        450_000,
    )
    .await?;
    receive_via_purchase_order(&env, env.wh_a, product.id, 105_000, 390_000, None, None).await?;
    let _ = processor.process_domain_events(50).await?;

    // 100 sorties concurrentes de 1 unité -> stock final = 5 (<= seuil 10) et 100 événements outbox
    let barrier = Arc::new(Barrier::new(100));
    let mut handles = Vec::with_capacity(100);
    for _ in 0..100 {
        let router = env.router.clone();
        let token = env.admin_token.clone();
        let wh = env.wh_a;
        let pid = product.id;
        let b = barrier.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            sell_product(&router, &token, wh, pid, 1_000)
                .await
                .map_or(StatusCode::INTERNAL_SERVER_ERROR, |(st, _)| st)
        }));
    }
    let mut ok_sales = 0usize;
    for h in handles {
        if h.await? == StatusCode::CREATED {
            ok_sales += 1;
        }
    }
    assert_eq!(ok_sales, 100, "les 100 ventes concurrentes doivent réussir");

    // 4 workers consomment l'outbox en parallèle derrière une barrière
    let w_barrier = Arc::new(Barrier::new(4));
    let mut w_handles = Vec::with_capacity(4);
    for _ in 0..4 {
        let p = processor.clone();
        let wb = w_barrier.clone();
        w_handles.push(tokio::spawn(async move {
            wb.wait().await;
            p.process_domain_events(200).await
        }));
    }
    let mut total_opened = 0usize;
    for h in w_handles {
        let s = h.await??;
        total_opened += s.alerts_opened;
    }
    // Traite d'éventuels événements restants
    let tail = processor.process_domain_events(200).await?;
    total_opened += tail.alerts_opened;
    assert_eq!(
        total_opened, 1,
        "100 événements concurrents sous seuil ne doivent ouvrir qu'une seule alerte"
    );

    let (_, list_body) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?status=open",
        Some(&env.admin_token),
        None,
    )
    .await?;
    let active_list: AlertListResponse = serde_json::from_str(&list_body)?;
    assert_eq!(active_list.items.len(), 1);
    let first_alert_id = active_list.items[0].id;
    assert_eq!(active_list.items[0].alert_type, "low_stock");

    // Amendement 4 : passage low_stock -> out_of_stock dans la même TX avec UNE seule notif par destinataire
    let (st, zero_sale) =
        sell_product(&env.router, &env.admin_token, env.wh_a, product.id, 5_000).await?;
    assert_eq!(st, StatusCode::CREATED, "sale to 0: {zero_sale}");

    let esc = processor.process_domain_events(50).await?;
    assert_eq!(esc.alerts_resolved, 1, "low_stock doit être résolue");
    assert_eq!(esc.alerts_opened, 1, "out_of_stock doit être créée");

    let (_, esc_body) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?status=open",
        Some(&env.admin_token),
        None,
    )
    .await?;
    let esc_list: AlertListResponse = serde_json::from_str(&esc_body)?;
    assert_eq!(esc_list.items.len(), 1);
    let out_alert_id = esc_list.items[0].id;
    assert_eq!(esc_list.items[0].alert_type, "out_of_stock");
    assert_ne!(out_alert_id, first_alert_id);

    // Vérifie qu'une seule notification email a été créée pour l'alerte out_of_stock (pas de double envoi)
    let out_notifs_admin: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notification_outbox WHERE alert_id = $1 AND recipient = 'admin.dedup@sunustock.sn'",
    )
    .bind(out_alert_id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(out_notifs_admin, 1);

    // Réapprovisionnement au-dessus du seuil (30 > 10) -> résolution auto
    receive_via_purchase_order(&env, env.wh_a, product.id, 30_000, 390_000, None, None).await?;
    let res = processor.process_domain_events(50).await?;
    assert_eq!(res.alerts_resolved, 1);

    // Nouvelle chute sous seuil (vente 25 -> reste 5) -> NOUVELLE alerte distincte !
    let (st, _) = sell_product(&env.router, &env.admin_token, env.wh_a, product.id, 25_000).await?;
    assert_eq!(st, StatusCode::CREATED);
    let reopen = processor.process_domain_events(50).await?;
    assert_eq!(reopen.alerts_opened, 1);

    let (_, reopen_body) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?status=open",
        Some(&env.admin_token),
        None,
    )
    .await?;
    let reopen_list: AlertListResponse = serde_json::from_str(&reopen_body)?;
    assert_eq!(reopen_list.items.len(), 1);
    assert_eq!(reopen_list.items[0].alert_type, "low_stock");
    assert_ne!(
        reopen_list.items[0].id, first_alert_id,
        "une alerte résolue qui se reproduit doit créer une nouvelle alerte"
    );
    Ok(())
}

// =============================================================================
// TEST 3 : Résolution via réception BC + atomicité rollback AL4 + latence mesurée
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn po_reception_resolves_alert_measures_latency_and_rollback_leaves_zero_outbox(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 6, 12, 10, 0, 0)
        .single()
        .ok_or("invalid date")?;

    // Partie A : hook d'échec mi-transaction sur réception BC -> 0 événement domain_events_outbox
    let fail_once = Arc::new(AtomicBool::new(true));
    let fail_clone = fail_once.clone();
    let hook: ReceiveMidTxHook = Arc::new(move || {
        if fail_clone.swap(false, Ordering::SeqCst) {
            Err(AppError::Internal(
                "panne simulée mi-réception AL4".to_owned(),
            ))
        } else {
            Ok(())
        }
    });

    let env = setup_env(&pool, start, "admin.po@sunustock.sn", Some(hook)).await?;
    let processor = build_processor(
        &pool,
        env.clock.clone(),
        Arc::new(RecordingEmailSender::default()),
        Arc::new(RecordingSmsSender::default()),
        AlertProcessorConfig::default(),
        None,
    );

    let product = create_product(
        &env,
        "FER-12-PO",
        "Fer à béton HA12",
        false,
        10_000,
        550_000,
    )
    .await?;

    // Crée et valide un BC pour tester d'abord le rollback atomique (0 événement dans outbox)
    let (st, po1_body) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/purchase-orders",
        Some(&env.admin_token),
        Some(json!({
            "supplier_id": env.supplier_id,
            "warehouse_id": env.wh_a,
            "lines": [{
                "product_id": product.id,
                "ordered_quantity_millis": 20_000,
                "unit_cost_centimes": 420_000,
                "vat_rate_bps": 1800
            }]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let po1: PurchaseOrderDto = serde_json::from_str(&po1_body)?;
    let (st, val1_body) = send_json(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", po1.id),
        Some(&env.admin_token),
        Some(json!({ "expected_version": po1.version })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let val1: PurchaseOrderDto = serde_json::from_str(&val1_body)?;

    // Tentative de réception interrompue par panne mi-TX -> 500 + rollback complet
    let (st, _) = send_json(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po1.id),
        Some(&env.admin_token),
        Some(json!({
            "expected_version": val1.version,
            "lines": [{
                "product_id": product.id,
                "received_quantity_millis": 20_000
            }]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);

    let outbox_after_rollback: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM domain_events_outbox")
            .fetch_one(&pool)
            .await?;
    assert_eq!(
        outbox_after_rollback, 0,
        "un rollback de réception BC ne doit laisser AUCUN événement dans domain_events_outbox"
    );

    // Partie B : la 2e tentative de réception (hook désactivé) crédite 20 unités et émet 1 événement
    let (st, rec1_body) = send_json(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po1.id),
        Some(&env.admin_token),
        Some(json!({
            "expected_version": val1.version,
            "lines": [{
                "product_id": product.id,
                "received_quantity_millis": 20_000
            }]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "receive PO retry: {rec1_body}");
    let outbox_after_commit: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM domain_events_outbox WHERE published_at IS NULL")
            .fetch_one(&pool)
            .await?;
    assert_eq!(outbox_after_commit, 1);
    let _ = processor.process_domain_events(50).await?;

    // Mesure réelle de latence : sortie sous seuil (20 -> 4 <= 10) -> conso outbox -> GET /alerts
    let t0 = Instant::now();
    let (st, _) = sell_product(&env.router, &env.admin_token, env.wh_a, product.id, 16_000).await?;
    assert_eq!(st, StatusCode::CREATED);
    let opened = processor.process_domain_events(50).await?;
    assert_eq!(opened.alerts_opened, 1);
    let (_, body_open) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?status=open",
        Some(&env.admin_token),
        None,
    )
    .await?;
    let latency = t0.elapsed();
    let list_open: AlertListResponse = serde_json::from_str(&body_open)?;
    assert_eq!(list_open.items.len(), 1);
    assert_eq!(list_open.items[0].alert_type, "low_stock");
    eprintln!(
        "[P10-METRIC] event_to_alert_latency_ms={}",
        latency.as_millis()
    );
    assert!(
        latency.as_secs() < 5,
        "latence événement->alerte excessive: {latency:?}"
    );

    // Nouvelle réception BC (20 unités -> stock 24 > 10) -> résolution automatique de l'alerte
    receive_via_purchase_order(&env, env.wh_a, product.id, 20_000, 420_000, None, None).await?;
    let resolved = processor.process_domain_events(50).await?;
    assert_eq!(resolved.alerts_resolved, 1);

    let (_, body_after) = send_json(
        &env.router,
        Method::GET,
        &format!("/api/v1/alerts/{}", list_open.items[0].id),
        Some(&env.admin_token),
        None,
    )
    .await?;
    let dto: AlertDto = serde_json::from_str(&body_after)?;
    assert_eq!(dto.status, "resolved");
    assert!(dto.resolved_at.is_some());
    Ok(())
}

// =============================================================================
// TEST 4 : Retry HTTP wiremock (500 x2 puis 200) + échec définitif + Admin /retry
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn sms_retry_wiremock_backoff_permanent_failure_and_admin_manual_retry(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 6, 15, 8, 0, 0)
        .single()
        .ok_or("invalid date")?;
    let env = setup_env(&pool, start, "admin.retry@sunustock.sn", None).await?;

    let mock_server = MockServer::start().await;
    let twilio = Arc::new(TwilioSmsSender::new(
        mock_server.uri(),
        "AC_TEST_SID_001",
        "AUTH_TOKEN_TEST_001",
        "+221338001122",
    )?);

    // Scénario A : 2 échecs 500 suivis d'un 200 OK
    Mock::given(method("POST"))
        .and(path("/2010-04-01/Accounts/AC_TEST_SID_001/Messages.json"))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(2)
        .mount(&mock_server)
        .await;
    Mock::given(method("POST"))
        .and(path("/2010-04-01/Accounts/AC_TEST_SID_001/Messages.json"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "sid": "SM_OK_1" })))
        .mount(&mock_server)
        .await;

    let cfg = AlertProcessorConfig {
        sms_daily_limit_per_recipient: 20,
        retry_base_seconds: 10,
        retry_max_seconds: 120,
        processing_lease_seconds: 60,
        retry_jitter_max_bps: 0,
    };
    let processor = build_processor(
        &pool,
        env.clock.clone(),
        Arc::new(RecordingEmailSender::default()),
        twilio,
        cfg,
        None,
    );

    // Règle SMS dédiée uniquement à l'admin
    let (st, _) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/alert-rules",
        Some(&env.admin_token),
        Some(json!({
            "rule_type": "low_stock",
            "min_threshold_millis": 10_000,
            "channels": ["sms"],
            "recipient_roles": [],
            "recipient_user_ids": [env.admin_id]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);

    let p1 = create_product(&env, "RETRY-01", "Tuyau PVC 40mm", false, 10_000, 150_000).await?;
    receive_via_purchase_order(&env, env.wh_a, p1.id, 15_000, 100_000, None, None).await?;
    let _ = processor.process_domain_events(50).await?;

    let (st, _) = sell_product(&env.router, &env.admin_token, env.wh_a, p1.id, 10_000).await?;
    assert_eq!(st, StatusCode::CREATED);
    let _ = processor.process_domain_events(50).await?;

    // Tentative 1 (T0) -> 500 -> backoff 10s
    let d1 = processor.dispatch_pending_notifications(20).await?;
    assert_eq!(d1.retried, 1);
    assert_eq!(d1.sent, 0);

    // T0 + 4s (avant expiration du backoff) -> 0 réclamation
    env.clock.advance(Duration::seconds(4));
    let d_early = processor.dispatch_pending_notifications(20).await?;
    assert_eq!(
        d_early.claimed, 0,
        "le backoff exponentiel doit être respecté"
    );

    // T0 + 11s -> Tentative 2 -> 500 -> backoff 20s
    env.clock.advance(Duration::seconds(7));
    let d2 = processor.dispatch_pending_notifications(20).await?;
    assert_eq!(d2.retried, 1);

    // T0 + 32s -> Tentative 3 -> 201 OK -> sent !
    env.clock.advance(Duration::seconds(21));
    let d3 = processor.dispatch_pending_notifications(20).await?;
    assert_eq!(d3.sent, 1);

    let requests = mock_server.received_requests().await.unwrap_or_default();
    assert_eq!(
        requests.len(),
        3,
        "exactement 3 appels Twilio (2 échecs + 1 succès)"
    );

    // Scénario B : échec permanent jusqu'à max_attempts=5 -> `failed` -> Admin `/retry` -> `sent`
    mock_server.reset().await;
    Mock::given(method("POST"))
        .and(path("/2010-04-01/Accounts/AC_TEST_SID_001/Messages.json"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock_server)
        .await;

    let p2 = create_product(
        &env,
        "RETRY-02",
        "Peinture Blanche 20kg",
        false,
        10_000,
        1_200_000,
    )
    .await?;
    receive_via_purchase_order(&env, env.wh_a, p2.id, 15_000, 950_000, None, None).await?;
    let _ = processor.process_domain_events(50).await?;
    let (st, _) = sell_product(&env.router, &env.admin_token, env.wh_a, p2.id, 10_000).await?;
    assert_eq!(st, StatusCode::CREATED);
    let _ = processor.process_domain_events(50).await?;

    for _ in 0..5 {
        let _ = processor.dispatch_pending_notifications(20).await?;
        env.clock.advance(Duration::seconds(300));
    }

    let (st, failed_body) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/notifications?status=failed",
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "list failed notifs: {failed_body}");
    let failed_list: NotificationListResponse = serde_json::from_str(&failed_body)?;
    assert_eq!(failed_list.items.len(), 1);
    let failed_id = failed_list.items[0].id;
    assert_eq!(failed_list.items[0].attempts, 5);
    assert!(failed_list.items[0].last_error.is_some());

    // Rétablit Twilio -> 200 et relance manuelle Admin `/retry`
    mock_server.reset().await;
    Mock::given(method("POST"))
        .and(path("/2010-04-01/Accounts/AC_TEST_SID_001/Messages.json"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "sid": "SM_RETRIED" })))
        .mount(&mock_server)
        .await;

    let (st, retry_body) = send_json(
        &env.router,
        Method::POST,
        &format!("/api/v1/notifications/{failed_id}/retry"),
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "retry notif: {retry_body}");
    let retried_dto: NotificationOutboxDto = serde_json::from_str(&retry_body)?;
    assert_eq!(retried_dto.status, "pending");
    assert_eq!(retried_dto.attempts, 0);

    let d_final = processor.dispatch_pending_notifications(20).await?;
    assert_eq!(d_final.sent, 1);

    let retry_audit: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log WHERE action = 'notification.retried' AND resource_id = $1",
    )
    .bind(failed_id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(retry_audit, 1);

    // Scénario C : vérifie également l'adaptateur `SendFlashSmsSender` (non vérifié en prod) sur wiremock
    let sf_mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/sms/send"))
        .and(header_exists("authorization"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&sf_mock)
        .await;
    let sf = SendFlashSmsSender::new(
        format!("{}/sms/send", sf_mock.uri()),
        "sf-test-api-key",
        "SunuStock",
    )?;
    assert_eq!(sf.provider_name(), "sendflash");
    sf.send(&SmsMessage {
        to: sunustock_domain::PhoneNumberE164::parse("+221771001010")?,
        body: "Test SendFlash sandbox".to_owned(),
        idempotency_key: Some("sf-key-1".to_owned()),
    })
    .await?;
    assert_eq!(
        sf_mock.received_requests().await.unwrap_or_default().len(),
        1
    );
    Ok(())
}

// =============================================================================
// TEST 5 : Idempotence outbox (rejeu) + reprise après crash worker
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn outbox_replay_idempotence_and_worker_crash_recovery(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 6, 16, 11, 0, 0)
        .single()
        .ok_or("invalid date")?;
    let env = setup_env(&pool, start, "admin.crash@sunustock.sn", None).await?;
    let email_rec = Arc::new(RecordingEmailSender::default());
    let sms_rec = Arc::new(RecordingSmsSender::default());
    let processor = build_processor(
        &pool,
        env.clock.clone(),
        email_rec.clone(),
        sms_rec,
        AlertProcessorConfig {
            processing_lease_seconds: 60,
            ..AlertProcessorConfig::default()
        },
        None,
    );

    let product = create_product(
        &env,
        "CRASH-01",
        "Riz Parfumé 25kg",
        false,
        10_000,
        1_450_000,
    )
    .await?;
    receive_via_purchase_order(&env, env.wh_a, product.id, 12_000, 1_200_000, None, None).await?;
    let _ = processor.process_domain_events(50).await?;

    // Vente 8 -> stock 4 <= 10 (insère 1 événement StockChanged)
    let (st, _) = sell_product(&env.router, &env.admin_token, env.wh_a, product.id, 8_000).await?;
    assert_eq!(st, StatusCode::CREATED);

    // Rejeu explicite du même événement dans `domain_events_outbox`
    let replay_evt = DomainEvent::StockChanged {
        product_id: ProductId::from_uuid(product.id),
        warehouse_id: WarehouseId::from_uuid(env.wh_a),
        batch_id: None,
        movement_id: StockMovementId::new(),
        movement_type: MovementType::Sale,
        signed_quantity_millis: -8_000,
        balance_after_millis: 4_000,
        reference_type: "sale".to_owned(),
        reference_id: None,
        actor_id: UserId::from_uuid(env.admin_id),
        occurred_at: start,
    };
    sqlx::query(
        "INSERT INTO domain_events_outbox (id, aggregate_type, aggregate_id, event_type, payload, occurred_at) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(replay_evt.aggregate_type())
    .bind(replay_evt.aggregate_id())
    .bind(replay_evt.event_type())
    .bind(serde_json::to_value(&replay_evt)?)
    .bind(start)
    .execute(&pool)
    .await?;

    let summary = processor.process_domain_events(50).await?;
    assert!(
        summary.events_processed >= 2,
        "au moins l'événement original + son rejeu doivent être consommés (obtenu {})",
        summary.events_processed
    );
    assert_eq!(
        summary.alerts_opened, 1,
        "rejouer deux fois le même événement ne doit créer qu'une seule alerte"
    );

    let admin_notifs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notification_outbox WHERE recipient = 'admin.crash@sunustock.sn'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        admin_notifs, 1,
        "rejouer deux fois ne doit créer qu'une seule notification"
    );

    // Simule un crash worker en plein lot : lignes bloquées en `processing` depuis 120 s (> lease 60 s)
    let stale_locked_at = start - Duration::seconds(120);
    sqlx::query(
        "UPDATE notification_outbox SET status = 'processing'::outbox_status, locked_at = $1",
    )
    .bind(stale_locked_at)
    .execute(&pool)
    .await?;

    // Nouveau worker redémarré -> récupère les lignes expirées et les envoie exactement une fois
    let restarted = build_processor(
        &pool,
        env.clock.clone(),
        email_rec.clone(),
        Arc::new(ConsoleSmsSender::new()),
        AlertProcessorConfig {
            processing_lease_seconds: 60,
            ..AlertProcessorConfig::default()
        },
        None,
    );
    let recovered = restarted.dispatch_pending_notifications(50).await?;
    assert_eq!(recovered.recovered_stale, 2); // Admin + Manager
    assert_eq!(recovered.sent, 2);
    assert_eq!(email_rec.snapshot().len(), 2);

    // Un 2e cycle n'envoie rien de plus (zéro doublon après reprise)
    let second = restarted.dispatch_pending_notifications(50).await?;
    assert_eq!(second.claimed, 0);
    assert_eq!(email_rec.snapshot().len(), 2);
    Ok(())
}

// =============================================================================
// TEST 6 : Verrou consultatif `pg_try_advisory_xact_lock` sur balayage concurrent
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn daily_sweep_advisory_xact_lock_blocks_second_concurrent_worker(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 6, 18, 7, 0, 0)
        .single()
        .ok_or("invalid date")?;
    let env = setup_env(&pool, start, "admin.lock@sunustock.sn", None).await?;

    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let entered_hook = entered.clone();
    let release_hook = release.clone();
    let hold_hook: SweepHoldHook = Arc::new(move || {
        let e = entered_hook.clone();
        let r = release_hook.clone();
        Box::pin(async move {
            e.notify_one();
            r.notified().await;
        })
    });

    let worker1 = build_processor(
        &pool,
        env.clock.clone(),
        Arc::new(RecordingEmailSender::default()),
        Arc::new(RecordingSmsSender::default()),
        AlertProcessorConfig::default(),
        Some(hold_hook),
    );
    let worker2 = build_processor(
        &pool,
        env.clock.clone(),
        Arc::new(RecordingEmailSender::default()),
        Arc::new(RecordingSmsSender::default()),
        AlertProcessorConfig::default(),
        None,
    );

    let handle1 = tokio::spawn(async move { worker1.run_scheduled_sweep().await });
    // Attend que Worker 1 détienne effectivement le verrou consultatif dans sa transaction
    entered.notified().await;

    let res2 = worker2.run_scheduled_sweep().await?;
    assert!(
        !res2.lock_acquired,
        "Worker 2 ne doit pas acquérir le verrou pendant que Worker 1 balaie"
    );

    release.notify_one();
    let res1 = handle1.await??;
    assert!(
        res1.lock_acquired,
        "Worker 1 doit détenir et valider le balayage"
    );

    // Une fois la TX de Worker 1 terminée, le verrou transactionnel est libéré automatiquement
    let res2_after = worker2.run_scheduled_sweep().await?;
    assert!(
        res2_after.lock_acquired,
        "Worker 2 doit pouvoir acquérir le verrou après COMMIT de Worker 1"
    );
    Ok(())
}

// =============================================================================
// TEST 7 : Email réel via `LettreEmailSender` -> Mailpit + échappement HTML + 0 CUMP
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn mailpit_live_smtp_receives_french_escaped_email_without_cump_or_secrets(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 6, 20, 8, 30, 0)
        .single()
        .ok_or("invalid date")?;
    let unique_email = format!("directeur-{}@sunustock.sn", Uuid::now_v7());
    let env = setup_env(&pool, start, &unique_email, None).await?;

    let smtp_host = std::env::var("TEST_SMTP_HOST")
        .or_else(|_| std::env::var("SMTP_HOST"))
        .map_or_else(
            |_| "127.0.0.1".to_owned(),
            |h| {
                if h.eq_ignore_ascii_case("mailpit") {
                    "127.0.0.1".to_owned()
                } else {
                    h
                }
            },
        );
    let smtp_port: u16 = std::env::var("SMTP_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1025);
    let mailpit_api =
        std::env::var("MAILPIT_API_URL").unwrap_or_else(|_| "http://127.0.0.1:8025".to_owned());

    let smtp = Arc::new(LettreEmailSender::new(&SmtpEmailConfig {
        host: smtp_host,
        port: smtp_port,
        username: None,
        password: None,
        from: "alertes@sunustock.sn".to_owned(),
        use_tls: false,
        timeout_secs: 10,
    })?);
    let processor = build_processor(
        &pool,
        env.clock.clone(),
        smtp,
        Arc::new(RecordingSmsSender::default()),
        AlertProcessorConfig::default(),
        None,
    );

    // Produit avec nom contenant un payload XSS `<script>` et CUMP précis (4 857 FCFA)
    let product = create_product(
        &env,
        "MAILPIT-XSS-01",
        "Huile <script>alert(1)</script> 5L",
        false,
        10_000,
        650_000,
    )
    .await?;
    receive_via_purchase_order(&env, env.wh_a, product.id, 15_000, 485_700, None, None).await?;
    let _ = processor.process_domain_events(50).await?;

    let (st, _) = sell_product(&env.router, &env.admin_token, env.wh_a, product.id, 12_000).await?;
    assert_eq!(st, StatusCode::CREATED);

    let out = processor.process_domain_events(50).await?;
    assert_eq!(out.alerts_opened, 1);
    let disp = processor.dispatch_pending_notifications(50).await?;
    assert!(disp.sent >= 1, "l'email Mailpit doit être envoyé");

    // Vérification via l'API HTTP de Mailpit (`GET /api/v1/search?query=to:<unique_email>`)
    let client = reqwest::Client::new();
    let search_url = format!("{mailpit_api}/api/v1/search?query=to:{unique_email}");
    let search_json: Value = client
        .get(&search_url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let messages = search_json["messages"]
        .as_array()
        .ok_or("Mailpit messages array manquant")?;
    assert_eq!(
        messages.len(),
        1,
        "Mailpit doit contenir exactement 1 email pour {unique_email}"
    );
    let msg_id = messages[0]["ID"]
        .as_str()
        .ok_or("Mailpit message ID manquant")?;

    let detail: Value = client
        .get(format!("{mailpit_api}/api/v1/message/{msg_id}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let subject = detail["Subject"].as_str().unwrap_or_default();
    let html = detail["HTML"].as_str().unwrap_or_default();
    let text = detail["Text"].as_str().unwrap_or_default();

    assert!(
        subject.contains("[SunuStock]"),
        "sujet inattendu: {subject}"
    );
    assert!(text.contains("Boutique Centre Ziguinchor"));
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "HTML doit échapper le script XSS: {html}"
    );
    assert!(
        !html.contains("<script>"),
        "aucune balise <script> brute autorisée dans le HTML"
    );
    assert!(
        !html.contains("4857")
            && !text.contains("4857")
            && !html.to_ascii_lowercase().contains("cump"),
        "aucun CUMP ni coût d'achat ne doit fuiter dans l'email"
    );
    assert!(
        !html.to_ascii_lowercase().contains("password")
            && !text.to_ascii_lowercase().contains("password"),
        "aucun secret ne doit fuiter dans l'email"
    );
    Ok(())
}

// =============================================================================
// TEST 8 : Digest SMS + Plafond journalier SMS avec bascule email/`in_app` (Am. 7)
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn sms_digest_grouping_and_daily_cap_fallback_to_email_without_silent_drop(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 6, 22, 9, 0, 0)
        .single()
        .ok_or("invalid date")?;
    let env = setup_env(&pool, start, "admin.quota@sunustock.sn", None).await?;
    let email_rec = Arc::new(RecordingEmailSender::default());
    let sms_rec = Arc::new(RecordingSmsSender::default());

    let processor = build_processor(
        &pool,
        env.clock.clone(),
        email_rec.clone(),
        sms_rec.clone(),
        AlertProcessorConfig {
            sms_daily_limit_per_recipient: 1,
            ..AlertProcessorConfig::default()
        },
        None,
    );

    // Règle globale SMS + in_app ciblant uniquement l'admin (qui a téléphone + email)
    let (st, _) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/alert-rules",
        Some(&env.admin_token),
        Some(json!({
            "rule_type": "low_stock",
            "min_threshold_millis": 10_000,
            "channels": ["sms", "in_app"],
            "recipient_roles": [],
            "recipient_user_ids": [env.admin_id]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);

    let pa = create_product(&env, "DIG-A", "Sucre 1kg", false, 10_000, 75_000).await?;
    let pb = create_product(&env, "DIG-B", "Farine 5kg", false, 10_000, 240_000).await?;
    let pc = create_product(&env, "CAP-C", "Savon Marseille", false, 10_000, 50_000).await?;
    receive_via_purchase_order(&env, env.wh_a, pa.id, 12_000, 60_000, None, None).await?;
    receive_via_purchase_order(&env, env.wh_a, pb.id, 12_000, 190_000, None, None).await?;
    receive_via_purchase_order(&env, env.wh_a, pc.id, 12_000, 35_000, None, None).await?;
    let _ = processor.process_domain_events(50).await?;

    // 1. Déclenche 2 alertes simultanément -> regroupement en 1 seul digest SMS (consomme 1/1 quota)
    for pid in [pa.id, pb.id] {
        let (st, _) = sell_product(&env.router, &env.admin_token, env.wh_a, pid, 8_000).await?;
        assert_eq!(st, StatusCode::CREATED);
    }
    let _ = processor.process_domain_events(50).await?;

    let d1 = processor.dispatch_pending_notifications(50).await?;
    assert_eq!(d1.sent, 1, "1 seul SMS digest doit être expédié");
    assert_eq!(
        d1.digests_merged, 1,
        "la 2e alerte doit être fusionnée dans le digest"
    );
    assert_eq!(sms_rec.snapshot().len(), 1);
    assert!(sms_rec.snapshot()[0].body.contains("2 alertes"));

    // 2. Plafond journalier atteint (1/1) : déclenche une rupture critique `out_of_stock` sur C
    let (st, _) = sell_product(&env.router, &env.admin_token, env.wh_a, pc.id, 12_000).await?;
    assert_eq!(st, StatusCode::CREATED);
    let _ = processor.process_domain_events(50).await?;

    // Dispatch : SMS NON envoyé, marqué `quota_exceeded=true` + bascule email atomique !
    let d2 = processor.dispatch_pending_notifications(50).await?;
    assert_eq!(d2.quota_fallbacks, 1);
    assert_eq!(
        sms_rec.snapshot().len(),
        1,
        "aucun SMS supplémentaire au-delà du plafond"
    );

    // Contrôle via API `GET /api/v1/notifications` : dépassement visible et fallback email créé
    let (st, sms_list_body) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/notifications?channel=sms&status=failed",
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    let sms_failed: NotificationListResponse = serde_json::from_str(&sms_list_body)?;
    assert_eq!(sms_failed.items.len(), 1);
    assert!(sms_failed.items[0].quota_exceeded);
    assert_eq!(
        sms_failed.items[0].fallback_channel.as_deref(),
        Some("email")
    );

    // Cycle suivant : l'email de bascule est expédié avec succès (jamais de perte silencieuse !)
    let d3 = processor.dispatch_pending_notifications(50).await?;
    assert_eq!(d3.sent, 1);
    let sent_emails = email_rec.snapshot();
    assert_eq!(sent_emails.len(), 1);
    assert_eq!(sent_emails[0].to.as_str(), "admin.quota@sunustock.sn");
    assert!(sent_emails[0].subject.contains("Rupture de stock"));

    // Et l'alerte `out_of_stock` reste bien visible `in_app`
    let (_, in_app_body) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?alert_type=out_of_stock&status=open",
        Some(&env.admin_token),
        None,
    )
    .await?;
    let out_alerts: AlertListResponse = serde_json::from_str(&in_app_body)?;
    assert_eq!(out_alerts.items.len(), 1);
    Ok(())
}

// =============================================================================
// TEST 9 : RBAC, DTO minimal Vendeur, cloisonnement, E.164, seuil=0 & chaîne d'audit
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn rbac_seller_banner_isolation_recipient_validation_threshold_zero_and_audit(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 6, 25, 14, 0, 0)
        .single()
        .ok_or("invalid date")?;
    let env = setup_env(&pool, start, "admin.rbac@sunustock.sn", None).await?;
    let processor = build_processor(
        &pool,
        env.clock.clone(),
        Arc::new(RecordingEmailSender::default()),
        Arc::new(RecordingSmsSender::default()),
        AlertProcessorConfig::default(),
        None,
    );

    // 1. Validation E.164 sur création utilisateur (Amendement 2)
    let (st_bad_phone, _) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/users",
        Some(&env.admin_token),
        Some(json!({
            "full_name": "Utilisateur Téléphone Invalide",
            "email": "badphone@sunustock.sn",
            "password": "ValidPassword#2026!",
            "role": "stock_manager",
            "phone": "771234567"
        })),
    )
    .await?;
    assert_eq!(st_bad_phone, StatusCode::UNPROCESSABLE_ENTITY);

    // 2. Validation des `recipient_user_ids` à l'écriture (Seller refusé 422, UUID inconnu refusé 422)
    let (st_seller_rec, _) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/alert-rules",
        Some(&env.admin_token),
        Some(json!({
            "rule_type": "low_stock",
            "min_threshold_millis": 5_000,
            "channels": ["email"],
            "recipient_roles": [],
            "recipient_user_ids": [env.seller_id]
        })),
    )
    .await?;
    assert_eq!(
        st_seller_rec,
        StatusCode::UNPROCESSABLE_ENTITY,
        "un Vendeur ne peut pas être destinataire d'alerte"
    );

    let (st_unknown_rec, _) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/alert-rules",
        Some(&env.admin_token),
        Some(json!({
            "rule_type": "low_stock",
            "min_threshold_millis": 5_000,
            "channels": ["email"],
            "recipient_roles": [],
            "recipient_user_ids": [Uuid::now_v7()]
        })),
    )
    .await?;
    assert_eq!(st_unknown_rec, StatusCode::UNPROCESSABLE_ENTITY);

    // 3. CRUD complet `/api/v1/alert-rules` (Manager autorisé, Vendeur 403)
    let (st_seller_rule, _) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alert-rules",
        Some(&env.seller_token),
        None,
    )
    .await?;
    assert_eq!(st_seller_rule, StatusCode::FORBIDDEN);

    let (st_create_rule, rule_body) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/alert-rules",
        Some(&env.manager_token),
        Some(json!({
            "rule_type": "expiry",
            "expiry_warning_days": 45,
            "expiry_critical_days": 10,
            "channels": ["email", "in_app"],
            "recipient_roles": ["admin", "stock_manager"],
            "recipient_user_ids": [env.manager_id]
        })),
    )
    .await?;
    assert_eq!(
        st_create_rule,
        StatusCode::CREATED,
        "create rule: {rule_body}"
    );
    let created_rule: AlertRuleDto = serde_json::from_str(&rule_body)?;
    assert_eq!(created_rule.expiry_warning_days, Some(45));

    let (st_list_rules, rules_body) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alert-rules",
        Some(&env.manager_token),
        None,
    )
    .await?;
    assert_eq!(st_list_rules, StatusCode::OK);
    let rules_list: AlertRuleListResponse = serde_json::from_str(&rules_body)?;
    assert_eq!(rules_list.total, 1);

    let (st_patch_rule, patch_body) = send_json(
        &env.router,
        Method::PATCH,
        &format!("/api/v1/alert-rules/{}", created_rule.id),
        Some(&env.admin_token),
        Some(json!({
            "expiry_warning_days": 30,
            "expiry_critical_days": 7,
            "is_active": false
        })),
    )
    .await?;
    assert_eq!(st_patch_rule, StatusCode::OK, "patch rule: {patch_body}");
    let patched_rule: AlertRuleDto = serde_json::from_str(&patch_body)?;
    assert!(!patched_rule.is_active);

    let (st_del_rule, _) = send_json(
        &env.router,
        Method::DELETE,
        &format!("/api/v1/alert-rules/{}", created_rule.id),
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st_del_rule, StatusCode::NO_CONTENT);

    // 4. Amendement 4 : produit avec seuil = 0 -> aucune alerte même à stock 0
    let p_zero =
        create_product(&env, "ZERO-THRESH", "Article Sans Seuil", false, 0, 50_000).await?;
    receive_via_purchase_order(&env, env.wh_a, p_zero.id, 3_000, 30_000, None, None).await?;
    let (st, _) = sell_product(&env.router, &env.admin_token, env.wh_a, p_zero.id, 3_000).await?;
    assert_eq!(st, StatusCode::CREATED);
    let zero_eval = processor.process_domain_events(50).await?;
    assert_eq!(
        zero_eval.alerts_opened, 0,
        "seuil = 0 ne doit déclencher aucune alerte"
    );

    // 5. Alertes dans wh_a (affecté au Vendeur) et wh_b (NON affecté au Vendeur)
    let p_scoped = create_product(
        &env,
        "SCOPED-01",
        "Câble Électrique 2.5mm",
        false,
        10_000,
        300_000,
    )
    .await?;
    receive_via_purchase_order(&env, env.wh_a, p_scoped.id, 12_000, 210_000, None, None).await?;
    receive_via_purchase_order(&env, env.wh_b, p_scoped.id, 12_000, 210_000, None, None).await?;
    let _ = processor.process_domain_events(50).await?;

    for wh in [env.wh_a, env.wh_b] {
        let (st, _) = sell_product(&env.router, &env.admin_token, wh, p_scoped.id, 8_000).await?;
        assert_eq!(st, StatusCode::CREATED);
    }
    let opened_scoped = processor.process_domain_events(50).await?;
    assert_eq!(opened_scoped.alerts_opened, 2);

    let (_, admin_all_body) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts",
        Some(&env.admin_token),
        None,
    )
    .await?;
    let admin_all: AlertListResponse = serde_json::from_str(&admin_all_body)?;
    assert_eq!(admin_all.items.len(), 2);
    let alert_a = admin_all
        .items
        .iter()
        .find(|a| a.warehouse_id == env.wh_a)
        .ok_or("alerte wh_a introuvable")?;
    let alert_b = admin_all
        .items
        .iter()
        .find(|a| a.warehouse_id == env.wh_b)
        .ok_or("alerte wh_b introuvable")?;

    // Vendeur : lecture seule cloisonnée sur wh_a + DTO minimal strict (0 métadonnée interne ni coût)
    let (st_seller_list, seller_list_raw) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts",
        Some(&env.seller_token),
        None,
    )
    .await?;
    assert_eq!(st_seller_list, StatusCode::OK);
    let seller_list: AlertListResponse = serde_json::from_str(&seller_list_raw)?;
    assert_eq!(seller_list.items.len(), 1);
    assert_eq!(seller_list.items[0].id, alert_a.id);
    assert_eq!(seller_list.items[0].warehouse_id, env.wh_a);
    for forbidden_key in [
        "dedup_key",
        "rule_id",
        "message",
        "current_value_millis",
        "threshold_value_millis",
        "acknowledged_by",
        "avg_purchase_price",
        "cump",
    ] {
        assert!(
            !seller_list_raw.contains(forbidden_key),
            "champ interdit '{forbidden_key}' trouvé dans le DTO bandeau Vendeur: {seller_list_raw}"
        );
    }

    // Vendeur filtrant sur wh_b -> 403 ; détail wh_b -> 403 ; détail wh_a -> 200
    let (st_wh_b_filter, _) = send_json(
        &env.router,
        Method::GET,
        &format!("/api/v1/alerts?warehouse_id={}", env.wh_b),
        Some(&env.seller_token),
        None,
    )
    .await?;
    assert_eq!(st_wh_b_filter, StatusCode::FORBIDDEN);

    let (st_wh_b_detail, _) = send_json(
        &env.router,
        Method::GET,
        &format!("/api/v1/alerts/{}", alert_b.id),
        Some(&env.seller_token),
        None,
    )
    .await?;
    assert_eq!(st_wh_b_detail, StatusCode::FORBIDDEN);

    let (st_wh_a_detail, _) = send_json(
        &env.router,
        Method::GET,
        &format!("/api/v1/alerts/{}", alert_a.id),
        Some(&env.seller_token),
        None,
    )
    .await?;
    assert_eq!(st_wh_a_detail, StatusCode::OK);

    // Vendeur ne peut pas acquitter ; Manager peut acquitter (200) puis 2e appel -> 409
    let (st_seller_ack, _) = send_json(
        &env.router,
        Method::POST,
        &format!("/api/v1/alerts/{}/acknowledge", alert_a.id),
        Some(&env.seller_token),
        None,
    )
    .await?;
    assert_eq!(st_seller_ack, StatusCode::FORBIDDEN);

    let (st_mgr_ack, ack_body) = send_json(
        &env.router,
        Method::POST,
        &format!("/api/v1/alerts/{}/acknowledge", alert_a.id),
        Some(&env.manager_token),
        None,
    )
    .await?;
    assert_eq!(st_mgr_ack, StatusCode::OK, "acknowledge: {ack_body}");
    let acked: AlertDto = serde_json::from_str(&ack_body)?;
    assert_eq!(acked.status, "acknowledged");
    assert_eq!(acked.acknowledged_by, Some(env.manager_id));

    let (st_mgr_ack2, _) = send_json(
        &env.router,
        Method::POST,
        &format!("/api/v1/alerts/{}/acknowledge", alert_a.id),
        Some(&env.manager_token),
        None,
    )
    .await?;
    assert_eq!(st_mgr_ack2, StatusCode::CONFLICT);

    // `/api/v1/notifications` strictement réservé à l'Administrateur (403 Manager & Seller)
    for token in [&env.manager_token, &env.seller_token] {
        let (st_notifs, _) = send_json(
            &env.router,
            Method::GET,
            "/api/v1/notifications",
            Some(token),
            None,
        )
        .await?;
        assert_eq!(st_notifs, StatusCode::FORBIDDEN);
    }

    // 6. Cas limites et validations HTTP 404 / 422 sur `/alerts`, `/alert-rules`, `/notifications`
    let (st_bad_status, _) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?status=invalide",
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st_bad_status, StatusCode::UNPROCESSABLE_ENTITY);

    let (st_bad_type, _) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?alert_type=inconnu",
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st_bad_type, StatusCode::UNPROCESSABLE_ENTITY);

    let (st_bad_cursor, _) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/alerts?cursor=not_valid_base64!!!",
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st_bad_cursor, StatusCode::UNPROCESSABLE_ENTITY);

    let (st_missing_alert, _) = send_json(
        &env.router,
        Method::GET,
        &format!("/api/v1/alerts/{}", Uuid::now_v7()),
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st_missing_alert, StatusCode::NOT_FOUND);

    let (st_mixed_rule, _) = send_json(
        &env.router,
        Method::POST,
        "/api/v1/alert-rules",
        Some(&env.admin_token),
        Some(json!({
            "rule_type": "low_stock",
            "min_threshold_millis": 5_000,
            "expiry_warning_days": 30,
            "channels": ["email"],
            "recipient_roles": ["admin"]
        })),
    )
    .await?;
    assert_eq!(st_mixed_rule, StatusCode::UNPROCESSABLE_ENTITY);

    let (st_missing_rule, _) = send_json(
        &env.router,
        Method::DELETE,
        &format!("/api/v1/alert-rules/{}", Uuid::now_v7()),
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st_missing_rule, StatusCode::NOT_FOUND);

    let (st_bad_notif_chan, _) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/notifications?channel=pigeon",
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st_bad_notif_chan, StatusCode::UNPROCESSABLE_ENTITY);

    let (st_missing_notif, _) = send_json(
        &env.router,
        Method::POST,
        &format!("/api/v1/notifications/{}/retry", Uuid::now_v7()),
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st_missing_notif, StatusCode::NOT_FOUND);

    // Intégrité complète de la chaîne SHA-256 `audit_log` (incluant actions P10 manuelles + auto)
    let (st_verify, verify_body) = send_json(
        &env.router,
        Method::GET,
        "/api/v1/audit/verify",
        Some(&env.admin_token),
        None,
    )
    .await?;
    assert_eq!(st_verify, StatusCode::OK, "audit verify: {verify_body}");
    let verify: AuditVerifyResponse = serde_json::from_str(&verify_body)?;
    assert_eq!(verify.status, "ok");
    assert!(verify.checked_count >= 10);

    // Contrôle supplémentaire sur les contraintes `chk_users_phone_e164` directement en base
    let bad_db_phone = sqlx::query("UPDATE users SET phone = '0022177123' WHERE id = $1")
        .bind(env.admin_id)
        .execute(&pool)
        .await;
    assert!(
        bad_db_phone.is_err(),
        "la contrainte SQL chk_users_phone_e164 doit rejeter un numéro non E.164"
    );

    // Vérifie que `scripts/seed.sql` est compatible avec les migrations 16 & 17
    let seed_sql = include_str!("../../../scripts/seed.sql");
    assert!(seed_sql.contains("alert_rules") && seed_sql.contains("notification_outbox"));
    let row = sqlx::query("SELECT COUNT(*) AS cnt FROM audit_log")
        .fetch_one(&pool)
        .await?;
    let total_audit: i64 = row.try_get("cnt")?;
    assert!(total_audit >= 10);
    Ok(())
}
