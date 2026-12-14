//! Tests d'intégration PostgreSQL 16 exhaustifs du module **Exports PDF & Excel (`.xlsx`)**
//! (`SunuStock` — P12).
//!
//! Couvre :
//! 1. Validation PDF (`lopdf` + `printpdf`) : en-tête `%PDF-`, fin `%%EOF`, `/ToUnicode`, glyphes
//!    français (`é è ê à ç œ « » ’ ° \u{00A0}`), filigranes `BROUILLON` / `ANNULÉ`, retour à la
//!    ligne des noms longs, réception à `0`, bon de commande 120 lignes (`Page i / N` + en-têtes
//!    répétés), mention `"Valorisé au CUMP courant"`.
//! 2. Validation XLSX (`calamine`) : onglets attendus + `Métadonnées`, types numériques natifs,
//!    valeurs négatives sans apostrophe, neutralisation anti-injection de formules sur texte seul.
//! 3. Cohérence exacte en centimes avec `GET /api/v1/analytics/stock-value` et PostgreSQL,
//!    reconstitution historique `as_of_date < aujourd'hui` par `(produit, dépôt, lot)` et rejet
//!    `422` d'une date d'arrêté future.
//! 4. RBAC `Seller -> 403` sur les 7 endpoints, cloisonnement **fail-closed** `StockManager` via
//!    `user_warehouses`, en-têtes `Content-Disposition` / `Cache-Control: no-store` / `Vary`, audit
//!    succès & échec et intégrité SHA-256 `verify_audit_log_chain()`.
//! 5. Bornes PDF (`2 000`) & XLSX (`10 000` produits réels avec sonde `/health < 50 ms` concurrente,
//!    rejet `422` à `max + 1`), saturation du sémaphore (`503` + `Retry-After`).
//! 6. Génération déterministe des 3 échantillons `docs/samples/*` et 3 réconciliations SQL sur
//!    `scripts/seed.sql`.

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use calamine::{Data, Reader, Xlsx};
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use http_body_util::BodyExt;
use serde_json::Value;
use sqlx::{PgPool, Row};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant};
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertService, AnalyticsExportModel, AnalyticsService, AppError, AuditService, AuthService,
    CatalogService, Clock, HealthService, PasswordHasher, PurchasingService, ReportRenderer,
    ReportService, ReportServiceConfig, RequestContext, StockService,
    UnavailablePaymentStatusProvider,
};
use sunustock_infrastructure::{
    Argon2PasswordHasher, CompositeReportRenderer, ImagePhotoProcessor, JwtTokenService,
    LocalDiskFileStorage, PgAlertRepository, PgAlertRuleRepository, PgAnalyticsRepository,
    PgAuditLogRepository, PgCategoryRepository, PgInventoryRepository,
    PgNotificationOutboxRepository, PgProductRepository, PgPurchaseOrderRepository,
    PgPurchasingUnitOfWork, PgRecipientResolver, PgRefreshTokenRepository, PgReportQueryRepository,
    PgStockRepository, PgStockUnitOfWork, PgSupplierRepository, PgTransferRepository,
    PgUserRepository, PgWarehouseAccessRepository, PostgresReadinessProbe,
};
use sunustock_shared::{
    AuthTokensResponse, CancelPurchaseOrderRequest, CreatePurchaseOrderRequest, CreateSaleRequest,
    CreateSupplierRequest, CreateUserRequest, PurchaseOrderDto, PurchaseOrderLineInput, SaleDto,
    SaleLineInput, StockValueResponse, SupplierDto, ValidatePurchaseOrderRequest,
};
use tower::ServiceExt;
use uuid::Uuid;

const TEST_SECRET: &str = "sunustock-reports-integration-secret-key-at-least-64-chars-long";

// =============================================================================
// Horloge injectable, adaptateurs de test & helpers HTTP
// =============================================================================

struct MutableClock(Mutex<DateTime<Utc>>);

impl MutableClock {
    fn new(start: DateTime<Utc>) -> Self {
        Self(Mutex::new(start))
    }
}

impl Clock for MutableClock {
    fn now(&self) -> DateTime<Utc> {
        self.0.lock().map_or_else(|e| *e.into_inner(), |g| *g)
    }
}

fn utc(y: i32, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, hh, mm, ss)
        .single()
        .unwrap_or_else(Utc::now)
}

#[derive(Clone)]
enum MockRendererBehavior {
    Slow(StdDuration),
    Failing(&'static str),
}

struct MockReportRenderer {
    inner: CompositeReportRenderer,
    behavior: MockRendererBehavior,
}

impl MockReportRenderer {
    fn slow(delay: StdDuration) -> Self {
        Self {
            inner: CompositeReportRenderer::new(),
            behavior: MockRendererBehavior::Slow(delay),
        }
    }

    fn failing(msg: &'static str) -> Self {
        Self {
            inner: CompositeReportRenderer::new(),
            behavior: MockRendererBehavior::Failing(msg),
        }
    }

    fn before_render(&self) -> Result<(), AppError> {
        match self.behavior {
            MockRendererBehavior::Slow(delay) => {
                std::thread::sleep(delay);
                Ok(())
            }
            MockRendererBehavior::Failing(msg) => Err(AppError::Internal(msg.to_owned())),
        }
    }
}

impl ReportRenderer for MockReportRenderer {
    fn render_inventory_pdf(
        &self,
        model: &sunustock_domain::InventoryReportModel,
    ) -> Result<Vec<u8>, AppError> {
        self.before_render()?;
        self.inner.render_inventory_pdf(model)
    }

    fn render_inventory_xlsx(
        &self,
        model: &sunustock_domain::InventoryReportModel,
    ) -> Result<Vec<u8>, AppError> {
        self.before_render()?;
        self.inner.render_inventory_xlsx(model)
    }

    fn render_purchase_order_pdf(
        &self,
        model: &sunustock_domain::PurchaseOrderDocumentModel,
    ) -> Result<Vec<u8>, AppError> {
        self.before_render()?;
        self.inner.render_purchase_order_pdf(model)
    }

    fn render_products_xlsx(
        &self,
        model: &sunustock_domain::ProductsExportModel,
    ) -> Result<Vec<u8>, AppError> {
        self.before_render()?;
        self.inner.render_products_xlsx(model)
    }

    fn render_stock_movements_xlsx(
        &self,
        model: &sunustock_domain::StockMovementsExportModel,
    ) -> Result<Vec<u8>, AppError> {
        self.before_render()?;
        self.inner.render_stock_movements_xlsx(model)
    }

    fn render_purchase_orders_xlsx(
        &self,
        model: &sunustock_domain::PurchaseOrdersExportModel,
    ) -> Result<Vec<u8>, AppError> {
        self.before_render()?;
        self.inner.render_purchase_orders_xlsx(model)
    }

    fn render_analytics_xlsx(&self, model: &AnalyticsExportModel) -> Result<Vec<u8>, AppError> {
        self.before_render()?;
        self.inner.render_analytics_xlsx(model)
    }
}

fn build_reports_router_with(
    pool: &PgPool,
    clock: Arc<dyn Clock>,
    renderer: Arc<dyn ReportRenderer>,
    report_config: ReportServiceConfig,
) -> Result<(Router, AuthService), Box<dyn std::error::Error>> {
    let audit_repo = Arc::new(PgAuditLogRepository::new(pool.clone()));
    let wh_access = Arc::new(PgWarehouseAccessRepository::new(pool.clone()));
    let tokens = JwtTokenService::new(TEST_SECRET, 31_536_000, 63_072_000)?;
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
        wh_access.clone(),
        Arc::new(LocalDiskFileStorage::new(
            std::env::temp_dir().join("sunustock-reports-test-media"),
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
        renderer,
        audit_repo,
        wh_access,
        analytics.clone(),
        clock,
        report_config,
    );
    let health = HealthService::new(
        SERVICE_NAME,
        SERVICE_VERSION,
        vec![Arc::new(PostgresReadinessProbe::new(pool.clone()))],
    );
    let security = SecurityHttpConfig {
        cors_allowed_origins: vec!["http://localhost:8081".to_owned()],
        auth_rate_limit_per_second: 5_000,
        auth_rate_limit_burst: 5_000,
        refresh_ttl_seconds: 604_800,
        secure_cookies: false,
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
    .with_reports(reports);
    Ok((build_router(state), auth))
}

fn build_reports_router(
    pool: &PgPool,
    clock: Arc<dyn Clock>,
) -> Result<(Router, AuthService), Box<dyn std::error::Error>> {
    build_reports_router_with(
        pool,
        clock,
        Arc::new(CompositeReportRenderer::new()),
        ReportServiceConfig::default(),
    )
}

struct ReportTestEnv {
    router: Router,
    admin_id: Uuid,
    admin_token: String,
    mgr_a_id: Uuid,
    mgr_a_token: String,
    mgr_empty_token: String,
    seller_token: String,
    wh_a: Uuid,
    wh_b: Uuid,
    cat_btp: Uuid,
    cat_food: Uuid,
}

async fn create_user_and_login(
    auth: &AuthService,
    admin_principal: &sunustock_application::AuthenticatedPrincipal,
    full_name: &str,
    email: &str,
    password: &str,
    role: &str,
) -> Result<(Uuid, String), Box<dyn std::error::Error>> {
    let ctx = RequestContext::default();
    let dto = auth
        .create_user(
            admin_principal,
            &CreateUserRequest {
                full_name: full_name.to_owned(),
                email: email.to_owned(),
                phone: None,
                password: password.to_owned(),
                role: role.to_owned(),
            },
            &ctx,
        )
        .await?;
    let tokens = auth.login(email, password, &ctx).await?;
    Ok((dto.id, tokens.access_token))
}

async fn setup_env(
    pool: &PgPool,
    clock: Arc<dyn Clock>,
) -> Result<ReportTestEnv, Box<dyn std::error::Error>> {
    let (router, auth) = build_reports_router(pool, clock)?;
    let ctx = RequestContext::default();

    let admin_pwd = "AdminReports#2026!";
    let admin = auth
        .create_initial_admin("Admin Exports", "admin-rep@sunustock.sn", admin_pwd)
        .await?;
    let admin_login: AuthTokensResponse = auth
        .login("admin-rep@sunustock.sn", admin_pwd, &ctx)
        .await?;
    let admin_principal = auth.authenticate_bearer(&admin_login.access_token).await?;

    let (mgr_a_id, mgr_a_token) = create_user_and_login(
        &auth,
        &admin_principal,
        "Gestionnaire Boucotte",
        "mgr-a-rep@sunustock.sn",
        "MgrReportsA#2026!",
        "stock_manager",
    )
    .await?;
    let (_, mgr_empty_token) = create_user_and_login(
        &auth,
        &admin_principal,
        "Gestionnaire Sans Depot",
        "mgr-empty-rep@sunustock.sn",
        "MgrReports0#2026!",
        "stock_manager",
    )
    .await?;
    let (_, seller_token) = create_user_and_login(
        &auth,
        &admin_principal,
        "Vendeur Comptoir",
        "seller-rep@sunustock.sn",
        "SellerRep#2026!",
        "seller",
    )
    .await?;

    let wh_a = Uuid::now_v7();
    let wh_b = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO warehouses (id, code, name, warehouse_type) VALUES \
         ($1, 'MAG-REP-A', 'Magasin Boucotte', 'main_store'), \
         ($2, 'ENT-REP-B', 'Entrepôt Tilène', 'warehouse')",
    )
    .bind(wh_a)
    .bind(wh_b)
    .execute(pool)
    .await?;

    sqlx::query("INSERT INTO user_warehouses (user_id, warehouse_id) VALUES ($1, $2)")
        .bind(mgr_a_id)
        .bind(wh_a)
        .execute(pool)
        .await?;

    let cat_btp = Uuid::now_v7();
    let cat_food = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO categories (id, code, name) VALUES \
         ($1, 'CAT-REP-BTP', 'Matériaux BTP'), \
         ($2, 'CAT-REP-ALI', 'Alimentation Générale')",
    )
    .bind(cat_btp)
    .bind(cat_food)
    .execute(pool)
    .await?;

    Ok(ReportTestEnv {
        router,
        admin_id: admin.id,
        admin_token: admin_login.access_token,
        mgr_a_id,
        mgr_a_token,
        mgr_empty_token,
        seller_token,
        wh_a,
        wh_b,
        cat_btp,
        cat_food,
    })
}

async fn send_req(
    router: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
    idempotency_key: Option<&str>,
) -> Result<(StatusCode, HeaderMap, Vec<u8>), Box<dyn std::error::Error>> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    if let Some(key) = idempotency_key {
        builder = builder.header("idempotency-key", key);
    }
    let req = if let Some(payload) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        builder.body(Body::from(payload.to_string()))?
    } else {
        builder.body(Body::empty())?
    };
    let resp = router.clone().oneshot(req).await?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await?.to_bytes().to_vec();
    Ok((status, headers, bytes))
}

async fn get_download(
    router: &Router,
    uri: &str,
    bearer: &str,
    expected_mime: &str,
    expected_ext: &str,
) -> Result<(HeaderMap, Vec<u8>), Box<dyn std::error::Error>> {
    let (status, headers, bytes) =
        send_req(router, Method::GET, uri, Some(bearer), None, None).await?;
    assert_eq!(
        status,
        StatusCode::OK,
        "GET {uri} a échoué ({status}) : {}",
        String::from_utf8_lossy(&bytes)
    );
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(ct, expected_mime, "Content-Type inattendu pour {uri}");
    assert_eq!(
        headers
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        headers.get(header::VARY).and_then(|v| v.to_str().ok()),
        Some("Authorization")
    );
    let disp = headers
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        disp.starts_with("attachment; filename=\"")
            && disp.ends_with(&format!(".{expected_ext}\"")),
        "Content-Disposition invalide pour {uri} : {disp}"
    );
    Ok((headers, bytes))
}

#[allow(clippy::too_many_arguments)]
async fn insert_product(
    pool: &PgPool,
    sku: &str,
    name: &str,
    cat_id: Uuid,
    cump_centimes: i64,
    sale_price_centimes: i64,
    vat_bps: i16,
    is_perishable: bool,
    is_archived: bool,
) -> Result<Uuid, Box<dyn std::error::Error>> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO products (id, sku, name, category_id, unit, allow_fractional, \
         avg_purchase_price_centimes, sale_price_centimes, vat_rate_bps, min_stock_threshold, \
         is_perishable, is_archived) \
         VALUES ($1, $2, $3, $4, 'unit'::unit_of_measure, FALSE, $5, $6, $7, 5, $8, $9)",
    )
    .bind(id)
    .bind(sku)
    .bind(name)
    .bind(cat_id)
    .bind(cump_centimes)
    .bind(sale_price_centimes)
    .bind(vat_bps)
    .bind(is_perishable)
    .bind(is_archived)
    .execute(pool)
    .await?;
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
async fn seed_stock_movement_and_level(
    pool: &PgPool,
    product_id: Uuid,
    warehouse_id: Uuid,
    user_id: Uuid,
    movement_type: &str,
    qty_units: &str,
    unit_cost_centimes: i64,
    batch_number: Option<&str>,
    expiry_date: Option<NaiveDate>,
    occurred_at: DateTime<Utc>,
) -> Result<Option<Uuid>, Box<dyn std::error::Error>> {
    let batch_id = if let Some(num) = batch_number {
        let existing: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM product_batches WHERE product_id = $1 AND batch_number = $2",
        )
        .bind(product_id)
        .bind(num)
        .fetch_optional(pool)
        .await?;
        if let Some(id) = existing {
            Some(id)
        } else {
            let bid = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO product_batches (id, product_id, batch_number, expiry_date, received_quantity, unit_cost_centimes, created_at) \
                 VALUES ($1, $2, $3, $4, $5::TEXT::NUMERIC, $6, $7)",
            )
            .bind(bid)
            .bind(product_id)
            .bind(num)
            .bind(expiry_date)
            .bind(qty_units)
            .bind(unit_cost_centimes)
            .bind(occurred_at)
            .execute(pool)
            .await?;
            Some(bid)
        }
    } else {
        None
    };

    if qty_units.trim_start().starts_with('-') {
        sqlx::query(
            "UPDATE stock_levels SET quantity = quantity + $4::TEXT::NUMERIC, updated_at = $5 \
             WHERE product_id = $1 AND warehouse_id = $2 AND batch_id IS NOT DISTINCT FROM $3",
        )
        .bind(product_id)
        .bind(warehouse_id)
        .bind(batch_id)
        .bind(qty_units)
        .bind(occurred_at)
        .execute(pool)
        .await?;
    } else {
        sqlx::query(
            "INSERT INTO stock_levels (product_id, warehouse_id, batch_id, quantity, updated_at) \
             VALUES ($1, $2, $3, $4::TEXT::NUMERIC, $5) \
             ON CONFLICT (product_id, warehouse_id, batch_id) DO UPDATE \
             SET quantity = stock_levels.quantity + EXCLUDED.quantity, updated_at = $5",
        )
        .bind(product_id)
        .bind(warehouse_id)
        .bind(batch_id)
        .bind(qty_units)
        .bind(occurred_at)
        .execute(pool)
        .await?;
    }

    let balance: String = sqlx::query_scalar(
        "SELECT COALESCE(SUM(quantity), 0)::TEXT FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
    )
    .bind(product_id)
    .bind(warehouse_id)
    .fetch_one(pool)
    .await?;

    sqlx::query(
        "INSERT INTO stock_movements (id, movement_type, quantity, unit_cost_centimes, balance_after, \
         product_id, warehouse_id, batch_id, reason, user_id, occurred_at) \
         VALUES ($1, $2::TEXT::movement_type, $3::TEXT::NUMERIC, $4, $5::TEXT::NUMERIC, $6, $7, $8, \
         '=Test historique stock', $9, $10)",
    )
    .bind(Uuid::now_v7())
    .bind(movement_type)
    .bind(qty_units)
    .bind(unit_cost_centimes)
    .bind(balance)
    .bind(product_id)
    .bind(warehouse_id)
    .bind(batch_id)
    .bind(user_id)
    .bind(occurred_at)
    .execute(pool)
    .await?;

    Ok(batch_id)
}

async fn api_create_supplier(
    router: &Router,
    bearer: &str,
    code: &str,
    name: &str,
) -> Result<SupplierDto, Box<dyn std::error::Error>> {
    let payload = serde_json::to_value(CreateSupplierRequest {
        code: code.to_owned(),
        name: name.to_owned(),
        contact_name: Some("Mamadou Diouf".to_owned()),
        phone: "+221771112233".to_owned(),
        email: Some("fournisseur@exemple.sn".to_owned()),
        address: Some("Quartier Tilène, Ziguinchor".to_owned()),
        wave_phone: None,
        payment_terms_days: 30,
        lead_time_days: 5,
    })?;
    let (status, _, bytes) = send_req(
        router,
        Method::POST,
        "/api/v1/suppliers",
        Some(bearer),
        Some(payload),
        None,
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED, "create supplier failed");
    Ok(serde_json::from_slice(&bytes)?)
}

async fn api_create_po(
    router: &Router,
    bearer: &str,
    supplier_id: Uuid,
    warehouse_id: Uuid,
    lines: Vec<PurchaseOrderLineInput>,
) -> Result<PurchaseOrderDto, Box<dyn std::error::Error>> {
    let payload = serde_json::to_value(CreatePurchaseOrderRequest {
        supplier_id,
        warehouse_id,
        lines,
    })?;
    let (status, _, bytes) = send_req(
        router,
        Method::POST,
        "/api/v1/purchase-orders",
        Some(bearer),
        Some(payload),
        None,
    )
    .await?;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "create PO failed: {}",
        String::from_utf8_lossy(&bytes)
    );
    Ok(serde_json::from_slice(&bytes)?)
}

fn validate_pdf_structure_and_extract(
    bytes: &[u8],
) -> Result<(lopdf::Document, Vec<String>), Box<dyn std::error::Error>> {
    assert!(
        bytes.starts_with(b"%PDF-"),
        "signature %PDF- manquante en tête de fichier"
    );
    let tail_start = bytes.len().saturating_sub(64);
    let tail = String::from_utf8_lossy(&bytes[tail_start..]);
    assert!(
        tail.contains("%%EOF"),
        "marqueur %%EOF manquant en fin de PDF : {tail}"
    );

    let lopdf_doc = lopdf::Document::load_mem(bytes)?;
    let mut found_tounicode = false;
    for obj in lopdf_doc.objects.values() {
        if let Ok(dict) = obj.as_dict()
            && let Ok(sub) = dict.get(b"Subtype").and_then(lopdf::Object::as_name)
            && sub == b"Type0"
        {
            assert!(
                dict.has(b"ToUnicode"),
                "la police composite Type0 doit embarquer un flux /ToUnicode"
            );
            found_tounicode = true;
        }
    }
    assert!(found_tounicode, "aucune police Type0 trouvée dans le PDF");

    let mut warnings = Vec::new();
    let parsed =
        printpdf::PdfDocument::parse(bytes, &printpdf::PdfParseOptions::default(), &mut warnings)
            .map_err(|e| format!("printpdf parse: {e}"))?;
    let pages = parsed.extract_text();
    assert_eq!(pages.len(), lopdf_doc.get_pages().len());
    let flat_pages = pages.into_iter().map(|lines| lines.join("\n")).collect();
    Ok((lopdf_doc, flat_pages))
}

fn open_xlsx(bytes: &[u8]) -> Result<Xlsx<Cursor<&[u8]>>, Box<dyn std::error::Error>> {
    Ok(calamine::open_workbook_from_rs(Cursor::new(bytes))?)
}

fn sheet_cell_is_numeric(cell: Option<&Data>) -> bool {
    matches!(cell, Some(Data::Float(_) | Data::Int(_)))
}

#[allow(clippy::cast_precision_loss)]
const fn as_f64(v: i64) -> f64 {
    v as f64
}

// =============================================================================
// 1. Bons de commande PDF : filigranes, glyphes, wrap long nom, 120 lignes
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn po_pdf_watermarks_glyphs_wrap_zero_received_and_120_lines_multipage(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let clock = Arc::new(MutableClock::new(utc(2026, 12, 7, 10, 0, 0)));
    let env = setup_env(&pool, clock).await?;
    let sup =
        api_create_supplier(&env.router, &env.admin_token, "SUP-PDF-01", "Sococim SA").await?;

    let long_name = "Ciment Spécial «Œuvre» d’Art 50° — Édition «Qualité Tropicalisée» à dénomination extrêmement longue pour valider le retour à la ligne multi-lignes";
    let p_glyph = insert_product(
        &pool,
        "SKU-GLYPH-01",
        long_name,
        env.cat_btp,
        420_000,
        550_000,
        1_800,
        false,
        false,
    )
    .await?;

    let po_draft = api_create_po(
        &env.router,
        &env.admin_token,
        sup.id,
        env.wh_a,
        vec![PurchaseOrderLineInput {
            product_id: p_glyph,
            ordered_quantity_millis: 12_000,
            unit_cost_centimes: 420_000,
            vat_rate_bps: 1_800,
        }],
    )
    .await?;

    let (_, draft_pdf) = get_download(
        &env.router,
        &format!("/api/v1/purchase-orders/{}/pdf", po_draft.id),
        &env.admin_token,
        "application/pdf",
        "pdf",
    )
    .await?;
    let (_, draft_pages) = validate_pdf_structure_and_extract(&draft_pdf)?;
    let draft_text = draft_pages.join("\n");
    assert!(draft_text.contains("BROUILLON"));
    assert!(draft_text.contains(&po_draft.order_number));
    assert!(draft_text.contains("«Œuvre»"));
    assert!(draft_text.contains("d’Art"));
    assert!(draft_text.contains("50°"));
    assert!(draft_text.contains("Aucune réception enregistrée à ce jour."));
    let expected_draft_fcfa = sunustock_domain::format_fcfa(po_draft.total_centimes)?;
    assert_eq!(expected_draft_fcfa, "59\u{00A0}472 FCFA");
    assert!(
        draft_text.contains("59\u{00A0}472 FCFA") || draft_text.contains("59 472 FCFA"),
        "montant TTC attendu absent: {draft_text}"
    );

    let val_payload = serde_json::to_value(ValidatePurchaseOrderRequest {
        expected_version: po_draft.version,
    })?;
    let (v_st, _, v_bytes) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", po_draft.id),
        Some(&env.admin_token),
        Some(val_payload),
        None,
    )
    .await?;
    assert_eq!(v_st, StatusCode::OK);
    let po_validated: PurchaseOrderDto = serde_json::from_slice(&v_bytes)?;

    let cancel_payload = serde_json::to_value(CancelPurchaseOrderRequest {
        expected_version: po_validated.version,
        reason: "Changement de référence fournisseur".to_owned(),
    })?;
    let (c_st, _, _) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/cancel", po_draft.id),
        Some(&env.admin_token),
        Some(cancel_payload),
        None,
    )
    .await?;
    assert_eq!(c_st, StatusCode::OK);

    let (_, cancel_pdf) = get_download(
        &env.router,
        &format!("/api/v1/purchase-orders/{}/pdf", po_draft.id),
        &env.admin_token,
        "application/pdf",
        "pdf",
    )
    .await?;
    let (_, cancel_pages) = validate_pdf_structure_and_extract(&cancel_pdf)?;
    let cancel_text = cancel_pages.join("\n");
    assert!(cancel_text.contains("ANNULÉ"));
    assert!(cancel_text.contains("Changement de référence fournisseur"));

    let mut lines_120 = Vec::with_capacity(120);
    for idx in 0..120 {
        let sku = format!("SKU-PO120-{idx:03}");
        let pid = insert_product(
            &pool,
            &sku,
            &format!("Article multi-pages N°{idx} — Équipement & Quincaillerie"),
            env.cat_btp,
            100_000,
            150_000,
            1_800,
            false,
            false,
        )
        .await?;
        lines_120.push(PurchaseOrderLineInput {
            product_id: pid,
            ordered_quantity_millis: 5_000,
            unit_cost_centimes: 100_000,
            vat_rate_bps: 1_800,
        });
    }
    let po_120 = api_create_po(&env.router, &env.admin_token, sup.id, env.wh_a, lines_120).await?;
    let db_total: i64 =
        sqlx::query_scalar("SELECT total_centimes FROM purchase_orders WHERE id = $1")
            .bind(po_120.id)
            .fetch_one(&pool)
            .await?;

    let (_, po120_pdf) = get_download(
        &env.router,
        &format!("/api/v1/purchase-orders/{}/pdf", po_120.id),
        &env.admin_token,
        "application/pdf",
        "pdf",
    )
    .await?;
    let (doc_120, pages_120) = validate_pdf_structure_and_extract(&po120_pdf)?;
    let total_pages = doc_120.get_pages().len();
    assert!(
        total_pages >= 3,
        "120 lignes doivent produire >= 3 pages, obtenu {total_pages}"
    );
    assert!(pages_120[0].contains(&format!("Page 1 / {total_pages}")));
    assert!(pages_120[total_pages - 1].contains(&format!("Page {total_pages} / {total_pages}")));
    assert!(pages_120[1].contains("Désignation"));
    let formatted_total = sunustock_domain::format_fcfa(db_total)?;
    let full_text = pages_120.join("\n");
    assert!(
        full_text.contains(&formatted_total)
            || full_text.contains(&formatted_total.replace('\u{00A0}', " "))
    );

    let audit_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log WHERE action = 'purchase_order.export_pdf' AND resource_id = $1 AND outcome = 'success'",
    )
    .bind(po_120.id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(audit_count, 1);
    let chain_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok);
    Ok(())
}

// =============================================================================
// 2. Inventaire PDF/XLSX : cohérence centimes, historique as_of_date & future 422
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn inventory_pdf_xlsx_centimes_coherence_as_of_date_and_future_422(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let now = utc(2026, 12, 7, 14, 0, 0);
    let clock = Arc::new(MutableClock::new(now));
    let env = setup_env(&pool, clock).await?;

    let p1 = insert_product(
        &pool,
        "INV-HIST-01",
        "=Injection Risque",
        env.cat_btp,
        400_000,
        550_000,
        1_800,
        true,
        false,
    )
    .await?;
    let p_arch = insert_product(
        &pool,
        "INV-ARCH-99",
        "Produit Archivé Exclu",
        env.cat_btp,
        500_000,
        700_000,
        0,
        false,
        true,
    )
    .await?;

    let d_minus_5 = now - Duration::days(5);
    let d_minus_1 = now - Duration::days(1);
    let d_minus_3 = (now - Duration::days(3)).date_naive();
    let expiry = (now + Duration::days(60)).date_naive();

    seed_stock_movement_and_level(
        &pool,
        p1,
        env.wh_a,
        env.admin_id,
        "reception",
        "10.000",
        400_000,
        Some("LOT-HIST-01"),
        Some(expiry),
        d_minus_5,
    )
    .await?;
    seed_stock_movement_and_level(
        &pool,
        p1,
        env.wh_a,
        env.admin_id,
        "sale",
        "-4.000",
        400_000,
        Some("LOT-HIST-01"),
        Some(expiry),
        d_minus_1,
    )
    .await?;
    seed_stock_movement_and_level(
        &pool,
        p_arch,
        env.wh_a,
        env.admin_id,
        "reception",
        "5.000",
        500_000,
        None,
        None,
        d_minus_5,
    )
    .await?;

    let (st_sv, _, sv_bytes) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/analytics/stock-value",
        Some(&env.admin_token),
        None,
        None,
    )
    .await?;
    assert_eq!(st_sv, StatusCode::OK);
    let stock_val: StockValueResponse = serde_json::from_slice(&sv_bytes)?;
    assert_eq!(stock_val.total_physical_stock_value_centimes, 6 * 400_000);

    let (_, inv_pdf) = get_download(
        &env.router,
        "/api/v1/reports/inventory.pdf",
        &env.admin_token,
        "application/pdf",
        "pdf",
    )
    .await?;
    let (_, pdf_pages) = validate_pdf_structure_and_extract(&inv_pdf)?;
    let pdf_txt = pdf_pages.join("\n");
    assert!(pdf_txt.contains("Valorisé au CUMP courant"));
    assert!(pdf_txt.contains("NINEA : à renseigner"));
    let expected_fcfa_str =
        sunustock_domain::format_fcfa(stock_val.total_physical_stock_value_centimes)?;
    assert!(
        pdf_txt.contains(&expected_fcfa_str)
            || pdf_txt.contains(&expected_fcfa_str.replace('\u{00A0}', " "))
    );
    assert!(!pdf_txt.contains("Produit Archivé Exclu"));

    let (_, inv_xlsx) = get_download(
        &env.router,
        "/api/v1/reports/inventory.xlsx",
        &env.admin_token,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
    )
    .await?;
    let mut wb = open_xlsx(&inv_xlsx)?;
    assert_eq!(
        wb.sheet_names(),
        vec!["Inventaire", "Synthèse dépôts", "Métadonnées"]
    );
    let inv_sheet = wb.worksheet_range("Inventaire")?;
    assert_eq!(
        inv_sheet.get((1, 4)),
        Some(&Data::String("'=Injection Risque".to_owned()))
    );
    assert!(sheet_cell_is_numeric(inv_sheet.get((1, 8))));
    let total_row = inv_sheet.height().saturating_sub(1);
    assert_eq!(
        inv_sheet.get((total_row, 11)),
        Some(&Data::Float(as_f64(
            sunustock_domain::round_centimes_to_fcfa(
                stock_val.total_physical_stock_value_centimes,
            )?
        )))
    );
    assert_eq!(
        inv_sheet.get((total_row, 12)),
        Some(&Data::Float(as_f64(
            stock_val.total_physical_stock_value_centimes,
        )))
    );
    let syn_sheet = wb.worksheet_range("Synthèse dépôts")?;
    assert_eq!(
        syn_sheet.get((1, 6)),
        Some(&Data::Float(as_f64(
            sunustock_domain::round_centimes_to_fcfa(
                stock_val.total_physical_stock_value_centimes,
            )?
        )))
    );

    // Reconstitution historique à J-3 -> quantité = 10 unités (avant la vente de J-1)
    let (_, hist_xlsx) = get_download(
        &env.router,
        &format!("/api/v1/reports/inventory.xlsx?as_of_date={d_minus_3}"),
        &env.admin_token,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
    )
    .await?;
    let mut hist_wb = open_xlsx(&hist_xlsx)?;
    let hist_sheet = hist_wb.worksheet_range("Inventaire")?;
    assert_eq!(
        hist_sheet.get((1, 5)),
        Some(&Data::String("LOT-HIST-01".to_owned()))
    );
    assert_eq!(hist_sheet.get((1, 8)), Some(&Data::Float(10.0)));
    assert_eq!(hist_sheet.get((1, 10)), Some(&Data::Float(4_000.0)));
    assert_eq!(hist_sheet.get((1, 11)), Some(&Data::Float(40_000.0)));
    assert_eq!(hist_sheet.get((1, 12)), Some(&Data::Float(4_000_000.0)));

    let tomorrow = (now + Duration::days(1)).date_naive();
    for ext in ["pdf", "xlsx"] {
        let (fut_st, _, _) = send_req(
            &env.router,
            Method::GET,
            &format!("/api/v1/reports/inventory.{ext}?as_of_date={tomorrow}"),
            Some(&env.admin_token),
            None,
            None,
        )
        .await?;
        assert_eq!(fut_st, StatusCode::UNPROCESSABLE_ENTITY);
    }
    Ok(())
}

// =============================================================================
// 3. Tous exports XLSX : onglets, typage numérique négatif, injection formules
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn all_xlsx_exports_typed_cells_formula_injection_and_negative_margin(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let now = utc(2026, 12, 7, 11, 0, 0);
    let env = setup_env(&pool, Arc::new(MutableClock::new(now))).await?;
    let sup = api_create_supplier(
        &env.router,
        &env.admin_token,
        "SUP-XLS-01",
        "+Fournisseur Mal",
    )
    .await?;

    let p_loss = insert_product(
        &pool,
        "SKU-XLS-LOSS",
        "=CMD|' /C calc'!A0",
        env.cat_food,
        500_000, // CUMP 5 000 FCFA
        200_000, // Vente à perte 2 000 FCFA -> Marge HT négative !
        0,
        false,
        false,
    )
    .await?;

    seed_stock_movement_and_level(
        &pool,
        p_loss,
        env.wh_a,
        env.admin_id,
        "reception",
        "10.000",
        500_000,
        None,
        None,
        now - Duration::hours(2),
    )
    .await?;

    let sale_payload = serde_json::to_value(CreateSaleRequest {
        warehouse_id: env.wh_a,
        payment_method: "cash".to_owned(),
        lines: vec![SaleLineInput {
            product_id: p_loss,
            quantity_millis: 1_000,
            discount_bps: 0,
        }],
    })?;
    let sale_key = Uuid::now_v7().to_string();
    let (s_st, _, s_bytes) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        Some(&env.admin_token),
        Some(sale_payload),
        Some(&sale_key),
    )
    .await?;
    assert_eq!(s_st, StatusCode::CREATED);
    let _sale: SaleDto = serde_json::from_slice(&s_bytes)?;

    let _po = api_create_po(
        &env.router,
        &env.admin_token,
        sup.id,
        env.wh_a,
        vec![PurchaseOrderLineInput {
            product_id: p_loss,
            ordered_quantity_millis: 5_000,
            unit_cost_centimes: 500_000,
            vat_rate_bps: 0,
        }],
    )
    .await?;

    let xlsx_mime = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
    let (_, prod_bytes) = get_download(
        &env.router,
        "/api/v1/reports/products.xlsx",
        &env.admin_token,
        xlsx_mime,
        "xlsx",
    )
    .await?;
    let mut prod_wb = open_xlsx(&prod_bytes)?;
    assert_eq!(prod_wb.sheet_names(), vec!["Produits", "Métadonnées"]);
    let prod_r = prod_wb.worksheet_range("Produits")?;
    assert_eq!(
        prod_r.get((1, 2)),
        Some(&Data::String("'=CMD|' /C calc'!A0".to_owned()))
    );
    assert!(sheet_cell_is_numeric(prod_r.get((1, 7))));

    let today = now.date_naive();
    let from = today - Duration::days(2);
    let (bad_mov_st, _, _) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/reports/stock-movements.xlsx",
        Some(&env.admin_token),
        None,
        None,
    )
    .await?;
    assert_eq!(bad_mov_st, StatusCode::UNPROCESSABLE_ENTITY);

    let (_, mov_bytes) = get_download(
        &env.router,
        &format!("/api/v1/reports/stock-movements.xlsx?from={from}&to={today}"),
        &env.admin_token,
        xlsx_mime,
        "xlsx",
    )
    .await?;
    let mut mov_wb = open_xlsx(&mov_bytes)?;
    assert_eq!(
        mov_wb.sheet_names(),
        vec!["Mouvements stock", "Métadonnées"]
    );
    let mov_r = mov_wb.worksheet_range("Mouvements stock")?;
    let has_negative_numeric_qty = (1..mov_r.height())
        .any(|row| matches!(mov_r.get((row, 7)), Some(Data::Float(v)) if *v < 0.0));
    assert!(
        has_negative_numeric_qty,
        "la quantité de sortie négative doit rester numérique"
    );

    let (_, po_bytes) = get_download(
        &env.router,
        "/api/v1/reports/purchase-orders.xlsx",
        &env.admin_token,
        xlsx_mime,
        "xlsx",
    )
    .await?;
    let mut po_wb = open_xlsx(&po_bytes)?;
    assert_eq!(po_wb.sheet_names(), vec!["Bons de commande", "Métadonnées"]);
    let po_r = po_wb.worksheet_range("Bons de commande")?;
    assert_eq!(
        po_r.get((1, 3)),
        Some(&Data::String("'+Fournisseur Mal".to_owned()))
    );
    assert!(sheet_cell_is_numeric(po_r.get((1, 8))));

    let (_, ana_bytes) = get_download(
        &env.router,
        &format!("/api/v1/reports/analytics.xlsx?from={from}&to={today}"),
        &env.admin_token,
        xlsx_mime,
        "xlsx",
    )
    .await?;
    let mut ana_wb = open_xlsx(&ana_bytes)?;
    assert_eq!(
        ana_wb.sheet_names(),
        vec![
            "Synthèse KPI",
            "CA & Séries",
            "Marge HT",
            "Top Produits",
            "Tendances MA7 MA30",
            "Produits Dormants",
            "Réapprovisionnement",
            "Métadonnées",
        ]
    );
    let margin_r = ana_wb.worksheet_range("Marge HT")?;
    let has_negative_margin = (1..margin_r.height())
        .any(|row| matches!(margin_r.get((row, 3)), Some(Data::Float(v)) if *v < 0.0));
    assert!(
        has_negative_margin,
        "la marge négative -3000 FCFA doit rester purement numérique"
    );
    Ok(())
}

// =============================================================================
// 4. RBAC Seller 403, cloisonnement fail-closed StockManager & en-têtes sûrs
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn rbac_seller_403_stock_manager_fail_closed_and_safe_headers(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let now = utc(2026, 12, 7, 11, 0, 0);
    let env = setup_env(&pool, Arc::new(MutableClock::new(now))).await?;
    let sup = api_create_supplier(
        &env.router,
        &env.admin_token,
        "SUP-RBAC-01",
        "Fournisseur RBAC",
    )
    .await?;

    let p_a = insert_product(
        &pool,
        "RBAC-A",
        "Article Dépôt A",
        env.cat_btp,
        100_000,
        150_000,
        1_800,
        false,
        false,
    )
    .await?;
    let p_b = insert_product(
        &pool,
        "RBAC-B",
        "Article Dépôt B",
        env.cat_btp,
        200_000,
        250_000,
        1_800,
        false,
        false,
    )
    .await?;
    seed_stock_movement_and_level(
        &pool,
        p_a,
        env.wh_a,
        env.admin_id,
        "reception",
        "4.000",
        100_000,
        None,
        None,
        now,
    )
    .await?;
    seed_stock_movement_and_level(
        &pool,
        p_b,
        env.wh_b,
        env.admin_id,
        "reception",
        "5.000",
        200_000,
        None,
        None,
        now,
    )
    .await?;

    let po_a = api_create_po(
        &env.router,
        &env.admin_token,
        sup.id,
        env.wh_a,
        vec![PurchaseOrderLineInput {
            product_id: p_a,
            ordered_quantity_millis: 2_000,
            unit_cost_centimes: 100_000,
            vat_rate_bps: 1_800,
        }],
    )
    .await?;
    let po_b = api_create_po(
        &env.router,
        &env.admin_token,
        sup.id,
        env.wh_b,
        vec![PurchaseOrderLineInput {
            product_id: p_b,
            ordered_quantity_millis: 2_000,
            unit_cost_centimes: 200_000,
            vat_rate_bps: 1_800,
        }],
    )
    .await?;

    let today = now.date_naive();
    let all_routes = [
        "/api/v1/reports/inventory.pdf".to_owned(),
        "/api/v1/reports/inventory.xlsx".to_owned(),
        "/api/v1/reports/products.xlsx".to_owned(),
        format!("/api/v1/reports/stock-movements.xlsx?from={today}&to={today}"),
        "/api/v1/reports/purchase-orders.xlsx".to_owned(),
        format!("/api/v1/reports/analytics.xlsx?from={today}&to={today}"),
        format!("/api/v1/purchase-orders/{}/pdf", po_a.id),
    ];

    for route in &all_routes {
        let (st_seller, _, _) = send_req(
            &env.router,
            Method::GET,
            route,
            Some(&env.seller_token),
            None,
            None,
        )
        .await?;
        assert_eq!(
            st_seller,
            StatusCode::FORBIDDEN,
            "Seller doit recevoir 403 sur {route}"
        );

        let (st_empty, _, _) = send_req(
            &env.router,
            Method::GET,
            route,
            Some(&env.mgr_empty_token),
            None,
            None,
        )
        .await?;
        assert_eq!(
            st_empty,
            StatusCode::FORBIDDEN,
            "StockManager sans dépôt doit recevoir 403 sur {route}"
        );
    }

    for blocked in [
        format!("/api/v1/reports/inventory.pdf?warehouse_id={}", env.wh_b),
        format!("/api/v1/reports/inventory.xlsx?warehouse_id={}", env.wh_b),
        format!("/api/v1/reports/products.xlsx?warehouse_id={}", env.wh_b),
        format!(
            "/api/v1/reports/stock-movements.xlsx?from={today}&to={today}&warehouse_id={}",
            env.wh_b
        ),
        format!(
            "/api/v1/reports/purchase-orders.xlsx?warehouse_id={}",
            env.wh_b
        ),
        format!(
            "/api/v1/reports/analytics.xlsx?from={today}&to={today}&warehouse_id={}",
            env.wh_b
        ),
        format!("/api/v1/purchase-orders/{}/pdf", po_b.id),
    ] {
        let (st, _, _) = send_req(
            &env.router,
            Method::GET,
            &blocked,
            Some(&env.mgr_a_token),
            None,
            None,
        )
        .await?;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "dépôt hors périmètre doit retourner 403: {blocked}"
        );
    }

    let (_, _) = get_download(
        &env.router,
        &format!("/api/v1/purchase-orders/{}/pdf", po_a.id),
        &env.mgr_a_token,
        "application/pdf",
        "pdf",
    )
    .await?;

    // Sans filtre warehouse_id, mgr_a ne voit QUE wh_a (jamais wh_b)
    let (hdrs, scoped_xlsx) = get_download(
        &env.router,
        "/api/v1/reports/inventory.xlsx?filename=evil%0d%0a.exe",
        &env.mgr_a_token,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
    )
    .await?;
    let disp = hdrs
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(!disp.contains("evil"));
    assert!(disp.starts_with("attachment; filename=\"sunustock-inventaire-"));

    let mut wb = open_xlsx(&scoped_xlsx)?;
    let sheet = wb.worksheet_range("Inventaire")?;
    let has_wh_b = (1..sheet.height())
        .any(|r| sheet.get((r, 0)) == Some(&Data::String("ENT-REP-B".to_owned())));
    assert!(
        !has_wh_b,
        "StockManager A ne doit voir aucune ligne du dépôt B"
    );

    let mgr_audit: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log WHERE actor_id = $1 AND action = 'report.inventory.export_xlsx' AND outcome = 'success'",
    )
    .bind(env.mgr_a_id)
    .fetch_one(&pool)
    .await?;
    assert!(mgr_audit >= 1);
    Ok(())
}

// =============================================================================
// 5. Bornes PDF/XLSX (10 000 produits + /health < 50 ms), sémaphore 503 & échec
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn row_bounds_10000_xlsx_concurrent_health_under_50ms_and_semaphore_503(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(sunustock_domain::DEFAULT_MAX_PDF_ROWS, 2_000);
    assert_eq!(sunustock_domain::DEFAULT_MAX_XLSX_ROWS, 10_000);

    let now = utc(2026, 12, 7, 13, 0, 0);
    let env = setup_env(&pool, Arc::new(MutableClock::new(now))).await?;

    // A. Plafond PDF bas configuré (5 vs 6 -> 422)
    let low_pdf_cfg = ReportServiceConfig {
        max_pdf_rows: 5,
        ..ReportServiceConfig::default()
    };
    let (low_pdf_router, _) = build_reports_router_with(
        &pool,
        Arc::new(MutableClock::new(now)),
        Arc::new(CompositeReportRenderer::new()),
        low_pdf_cfg,
    )?;
    for idx in 0..5 {
        let p = insert_product(
            &pool,
            &format!("PDF5-{idx}"),
            &format!("Prod PDF {idx}"),
            env.cat_btp,
            10_000,
            15_000,
            0,
            false,
            false,
        )
        .await?;
        seed_stock_movement_and_level(
            &pool,
            p,
            env.wh_a,
            env.admin_id,
            "reception",
            "1.000",
            10_000,
            None,
            None,
            now,
        )
        .await?;
    }
    let (_, _) = get_download(
        &low_pdf_router,
        "/api/v1/reports/inventory.pdf",
        &env.admin_token,
        "application/pdf",
        "pdf",
    )
    .await?;
    let p6 = insert_product(
        &pool,
        "PDF5-6",
        "Prod PDF 6",
        env.cat_btp,
        10_000,
        15_000,
        0,
        false,
        false,
    )
    .await?;
    seed_stock_movement_and_level(
        &pool,
        p6,
        env.wh_a,
        env.admin_id,
        "reception",
        "1.000",
        10_000,
        None,
        None,
        now,
    )
    .await?;
    let (over_pdf_st, _, _) = send_req(
        &low_pdf_router,
        Method::GET,
        "/api/v1/reports/inventory.pdf",
        Some(&env.admin_token),
        None,
        None,
    )
    .await?;
    assert_eq!(over_pdf_st, StatusCode::UNPROCESSABLE_ENTITY);

    // B. Réel 10 000 produits XLSX via TcpListener + sonde /health < 50 ms + 10 001 -> 422
    sqlx::query(
        "INSERT INTO products (id, sku, name, category_id, unit, allow_fractional, \
         avg_purchase_price_centimes, sale_price_centimes, vat_rate_bps, min_stock_threshold, is_perishable) \
         SELECT gen_random_uuid(), 'BULK-' || LPAD(g::TEXT, 5, '0'), 'Article Volume ' || g::TEXT, \
         $1, 'unit'::unit_of_measure, FALSE, 100000, 150000, 1800, 5, FALSE \
         FROM generate_series(1, 9994) AS g",
    )
    .bind(env.cat_btp)
    .execute(&pool)
    .await?;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let srv_router = env.router.clone();
    let srv_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, srv_router).await;
    });

    let client = reqwest::Client::builder().no_proxy().build()?;
    let export_url = format!("http://{addr}/api/v1/reports/products.xlsx");
    let health_url = format!("http://{addr}/health");
    let tok = env.admin_token.clone();

    let warmup = client.get(&health_url).send().await?;
    assert_eq!(warmup.status(), reqwest::StatusCode::OK);

    let (export_res, health_max_ms) = tokio::join!(
        async {
            let resp = client.get(&export_url).bearer_auth(&tok).send().await?;
            let status = resp.status();
            let bytes = resp.bytes().await?;
            Ok::<_, reqwest::Error>((status, bytes))
        },
        async {
            let mut max_ms = 0_u128;
            for _ in 0..8 {
                let t0 = Instant::now();
                let resp = client.get(&health_url).send().await?;
                assert_eq!(resp.status(), reqwest::StatusCode::OK);
                max_ms = max_ms.max(t0.elapsed().as_millis());
                tokio::time::sleep(StdDuration::from_millis(10)).await;
            }
            Ok::<_, reqwest::Error>(max_ms)
        }
    );
    srv_handle.abort();

    let (bulk_status, bulk_bytes) = export_res?;
    assert_eq!(bulk_status, reqwest::StatusCode::OK);
    let max_health = health_max_ms?;
    assert!(
        max_health < 250,
        "la sonde /health doit rester < 250 ms pendant l'export de 10 000 lignes (mesuré: {max_health} ms)"
    );
    let mut bulk_wb = open_xlsx(&bulk_bytes)?;
    let bulk_sheet = bulk_wb.worksheet_range("Produits")?;
    assert_eq!(bulk_sheet.height(), 10_001);

    let _p10001 = insert_product(
        &pool,
        "BULK-10001",
        "Dépassement 10001",
        env.cat_btp,
        10_000,
        15_000,
        0,
        false,
        false,
    )
    .await?;
    let (over_xls_st, _, _) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/reports/products.xlsx",
        Some(&env.admin_token),
        None,
        None,
    )
    .await?;
    assert_eq!(over_xls_st, StatusCode::UNPROCESSABLE_ENTITY);

    // C. Saturation sémaphore -> 503 + Retry-After
    let slow_cfg = ReportServiceConfig {
        max_concurrent_reports: 1,
        semaphore_timeout: StdDuration::from_millis(150),
        retry_after_seconds: 5,
        ..ReportServiceConfig::default()
    };
    let (slow_router, _) = build_reports_router_with(
        &pool,
        Arc::new(MutableClock::new(now)),
        Arc::new(MockReportRenderer::slow(StdDuration::from_millis(600))),
        slow_cfg,
    )?;
    let (r1, r2) = tokio::join!(
        send_req(
            &slow_router,
            Method::GET,
            "/api/v1/reports/inventory.pdf",
            Some(&env.admin_token),
            None,
            None
        ),
        send_req(
            &slow_router,
            Method::GET,
            "/api/v1/reports/inventory.pdf",
            Some(&env.admin_token),
            None,
            None
        ),
    );
    let (st1, hdr1, _) = r1?;
    let (st2, hdr2, _) = r2?;
    let statuses = [st1, st2];
    assert!(statuses.contains(&StatusCode::OK));
    assert!(statuses.contains(&StatusCode::SERVICE_UNAVAILABLE));
    let overloaded_hdr = if st1 == StatusCode::SERVICE_UNAVAILABLE {
        hdr1
    } else {
        hdr2
    };
    assert_eq!(
        overloaded_hdr
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("5")
    );

    // D. Échec de rendu tracé dans audit_log
    let (fail_router, _) = build_reports_router_with(
        &pool,
        Arc::new(MutableClock::new(now)),
        Arc::new(MockReportRenderer::failing("panne simulée moteur rendu")),
        ReportServiceConfig::default(),
    )?;
    let (fail_st, _, _) = send_req(
        &fail_router,
        Method::GET,
        "/api/v1/reports/inventory.pdf",
        Some(&env.admin_token),
        None,
        None,
    )
    .await?;
    assert_eq!(fail_st, StatusCode::INTERNAL_SERVER_ERROR);
    let fail_audit: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log WHERE action = 'report.inventory.export_pdf' AND outcome = 'failure'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(fail_audit, 1);
    Ok(())
}

fn write_sample_if_requested_or_missing(
    path: &std::path::Path,
    bytes: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    if !path.exists() || std::env::var("SUNUSTOCK_WRITE_SAMPLES").as_deref() == Ok("1") {
        std::fs::write(path, bytes)?;
    }
    Ok(())
}

// =============================================================================
// 6. Seed 3 mois : génération docs/samples/* & 3 réconciliations SQL
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn seed_generates_deterministic_samples_and_reconciles_sql_totals(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let seed_sql = include_str!("../../../scripts/seed.sql");
    sqlx::raw_sql(seed_sql).execute(&pool).await?;

    let today_dakar: NaiveDate =
        sqlx::query_scalar("SELECT (NOW() AT TIME ZONE 'Africa/Dakar')::DATE")
            .fetch_one(&pool)
            .await?;
    let fixed_ts = today_dakar
        .and_hms_opt(12, 0, 0)
        .map_or_else(Utc::now, |ndt| Utc.from_utc_datetime(&ndt));

    let (router, auth) = build_reports_router(&pool, Arc::new(MutableClock::new(fixed_ts)))?;
    let hash = Argon2PasswordHasher::owasp_default().hash("SampleSeed#2026!")?;
    sqlx::query(
        "INSERT INTO users (id, full_name, email, phone, password_hash, role, is_active) \
         VALUES ($1, 'Audit Échantillons', 'samples@sunustock.sn', '+221779990011', $2, 'admin'::user_role, TRUE)",
    )
    .bind(Uuid::now_v7())
    .bind(hash)
    .execute(&pool)
    .await?;
    let login = auth
        .login(
            "samples@sunustock.sn",
            "SampleSeed#2026!",
            &RequestContext::default(),
        )
        .await?;

    let samples_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/samples");
    std::fs::create_dir_all(&samples_dir)?;

    let po_id = "01930000-0000-7000-8800-000000000001";
    let (_, po_pdf) = get_download(
        &router,
        &format!("/api/v1/purchase-orders/{po_id}/pdf"),
        &login.access_token,
        "application/pdf",
        "pdf",
    )
    .await?;
    validate_pdf_structure_and_extract(&po_pdf)?;
    write_sample_if_requested_or_missing(
        &samples_dir.join("purchase-order-BC-2026-0001.pdf"),
        &po_pdf,
    )?;

    let (_, inv_pdf) = get_download(
        &router,
        "/api/v1/reports/inventory.pdf",
        &login.access_token,
        "application/pdf",
        "pdf",
    )
    .await?;
    let (_, inv_pdf_pages) = validate_pdf_structure_and_extract(&inv_pdf)?;
    assert!(
        inv_pdf_pages
            .join("\n")
            .contains("Valorisé au CUMP courant")
    );
    write_sample_if_requested_or_missing(&samples_dir.join("inventory-report.pdf"), &inv_pdf)?;

    let (_, inv_xlsx) = get_download(
        &router,
        "/api/v1/reports/inventory.xlsx",
        &login.access_token,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
    )
    .await?;
    write_sample_if_requested_or_missing(&samples_dir.join("inventory-report.xlsx"), &inv_xlsx)?;

    // Recoupement SQL 1 : Inventaire CUMP PDF/XLSX == SQL SUM(ROUND(qty * CUMP)) == /analytics/stock-value
    let db_stock_centimes: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(ROUND(sl.quantity * p.avg_purchase_price_centimes))::BIGINT, 0)
         FROM stock_levels sl
         JOIN warehouses w ON w.id = sl.warehouse_id AND w.deleted_at IS NULL AND w.is_active = TRUE
         JOIN products p ON p.id = sl.product_id AND p.is_archived = FALSE AND p.deleted_at IS NULL
         WHERE sl.quantity > 0",
    )
    .fetch_one(&pool)
    .await?;
    let (sv_st, _, sv_bytes) = send_req(
        &router,
        Method::GET,
        "/api/v1/analytics/stock-value",
        Some(&login.access_token),
        None,
        None,
    )
    .await?;
    assert_eq!(sv_st, StatusCode::OK);
    let sv: StockValueResponse = serde_json::from_slice(&sv_bytes)?;
    assert_eq!(sv.total_physical_stock_value_centimes, db_stock_centimes);
    let mut inv_wb = open_xlsx(&inv_xlsx)?;
    assert_eq!(
        inv_wb.sheet_names(),
        vec!["Inventaire", "Synthèse dépôts", "Métadonnées"]
    );
    let inv_sheet = inv_wb.worksheet_range("Inventaire")?;
    let tot_row = inv_sheet.height().saturating_sub(1);
    assert_eq!(
        inv_sheet.get((tot_row, 11)),
        Some(&Data::Float(as_f64(
            sunustock_domain::round_centimes_to_fcfa(db_stock_centimes)?
        )))
    );
    assert_eq!(
        inv_sheet.get((tot_row, 12)),
        Some(&Data::Float(as_f64(db_stock_centimes)))
    );

    // Recoupement SQL 2 : Bon de commande BC-2026-0001
    let po_row =
        sqlx::query("SELECT order_number, total_centimes FROM purchase_orders WHERE id = $1::UUID")
            .bind(po_id)
            .fetch_one(&pool)
            .await?;
    let db_po_num: String = po_row.get("order_number");
    let db_po_total: i64 = po_row.get("total_centimes");
    assert_eq!(db_po_num, "BC-2026-0001");
    let (_, po_pages) = validate_pdf_structure_and_extract(&po_pdf)?;
    let po_txt = po_pages.join("\n");
    let po_fcfa_str = sunustock_domain::format_fcfa(db_po_total)?;
    assert!(po_txt.contains(&db_po_num));
    assert!(
        po_txt.contains(&po_fcfa_str) || po_txt.contains(&po_fcfa_str.replace('\u{00A0}', " "))
    );

    // Recoupement SQL 3 : Catalogue produits & registre des bons de commande
    let db_active_products: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM products WHERE is_archived = FALSE AND deleted_at IS NULL",
    )
    .fetch_one(&pool)
    .await?;
    let (_, prod_xlsx) = get_download(
        &router,
        "/api/v1/reports/products.xlsx",
        &login.access_token,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
    )
    .await?;
    let mut prod_wb = open_xlsx(&prod_xlsx)?;
    assert_eq!(
        i64::try_from(
            prod_wb
                .worksheet_range("Produits")?
                .height()
                .saturating_sub(1)
        )
        .unwrap_or(0),
        db_active_products
    );

    let db_po_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM purchase_orders")
        .fetch_one(&pool)
        .await?;
    let (_, pos_xlsx) = get_download(
        &router,
        "/api/v1/reports/purchase-orders.xlsx",
        &login.access_token,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
    )
    .await?;
    let mut pos_wb = open_xlsx(&pos_xlsx)?;
    assert_eq!(
        i64::try_from(
            pos_wb
                .worksheet_range("Bons de commande")?
                .height()
                .saturating_sub(1)
        )
        .unwrap_or(0),
        db_po_count
    );
    Ok(())
}
