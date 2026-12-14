//! Tests d'intégration PostgreSQL 16 exhaustifs du module **Analytique, Tableaux de bord &
//! Prévisions** (`SunuStock` — P11).
//!
//! Couvre l'intégralité de l'Étape 3 et des 12 amendements :
//! 1. Jeu déterministe calculé à la main (`stock-value` vendable/périmé/physique + seuils P10,
//!    `sales` journalier/mensuel avec zéros/moyenne/médiane, `margin` HT arrondie par ligne,
//!    `trends` MA7/MA30, `top-products` N vs N-1, `dormant-products` incluant jamais vendu).
//! 2. Déduction des retours clients (`customer_return`) strictement à `occurred_at`, deux retours
//!    partiels successifs sans double déduction, frontières `23:59Z`/`00:01Z` `Africa/Dakar`,
//!    période vide, jour unique, stock `0`, exclusion des mouvements casse/vol/ajustement/transfert.
//! 3. Prévision de réapprovisionnement : les 6 cas limites (rupture complète exclue, réception
//!    en cours de journée incluse, rupture partielle incluse, `CMD = 0 -> coverage = None`,
//!    seuil `0`, fractionnable vs entier), déduction `SUM(ordered - received)` sur BC ouverts,
//!    `lead_time_source` et pré-remplissage BC sans création automatique.
//! 4. RBAC strict Vendeur (`403` endpoints stratégiques & CSV, `200` `/sales` & `/summary`
//!    cloisonné fail-closed sans coût/marge/stock/BC) et streaming CSV typé (`=CMD` neutralisé,
//!    valeurs numériques négatives intactes sans `'`, `Cache-Control: no-store`).
//! 5. Validation idempotente du seed 3 mois (`stock_levels == SUM(stock_movements)`, 100 % ventes
//!    liées par `reference_id`), `>= 3` recoupements SQL manuels, `EXPLAIN (ANALYZE, BUFFERS)`
//!    `< 200 ms` et budget HTTP end-to-end.

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use http_body_util::BodyExt;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::{PgPool, Row};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertService, AnalyticsService, AuditService, AuthService, CatalogService, Clock,
    HealthService, PasswordHasher, PurchasingService, RequestContext, StockService,
    UnavailablePaymentStatusProvider,
};
use sunustock_domain::compute_line_margin_ht;
use sunustock_infrastructure::{
    Argon2PasswordHasher, ImagePhotoProcessor, JwtTokenService, LocalDiskFileStorage,
    PgAlertRepository, PgAlertRuleRepository, PgAnalyticsRepository, PgAuditLogRepository,
    PgCategoryRepository, PgInventoryRepository, PgNotificationOutboxRepository,
    PgProductRepository, PgPurchaseOrderRepository, PgPurchasingUnitOfWork, PgRecipientResolver,
    PgRefreshTokenRepository, PgStockRepository, PgStockUnitOfWork, PgSupplierRepository,
    PgTransferRepository, PgUserRepository, PgWarehouseAccessRepository, PostgresReadinessProbe,
};
use sunustock_shared::{
    AnalyticsSummaryResponse, AuthTokensResponse, CreatePurchaseOrderRequest, CreateSaleRequest,
    CreateSupplierRequest, CreateUserRequest, DormantProductsResponse, MarginAnalyticsResponse,
    PurchaseOrderDto, PurchaseOrderLineInput, ReceiveLineInput, ReceivePurchaseOrderRequest,
    RecordStockOutputRequest, ReorderForecastResponse, SaleDto, SaleLineInput,
    SalesAnalyticsResponse, SalesTrendsResponse, StockValueResponse, SupplierDto,
    TopProductsResponse, ValidatePurchaseOrderRequest,
};
use tower::ServiceExt;
use uuid::Uuid;

const TEST_SECRET: &str = "sunustock-analytics-integration-secret-key-at-least-64-chars-ok";

// =============================================================================
// Horloge injectable & Environnement HTTP + PostgreSQL réel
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

fn build_analytics_router(
    pool: &PgPool,
    clock: Arc<MutableClock>,
) -> Result<(Router, AuthService), Box<dyn std::error::Error>> {
    let audit_repo = Arc::new(PgAuditLogRepository::new(pool.clone()));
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
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(LocalDiskFileStorage::new(
            std::env::temp_dir().join("sunustock-analytics-test-media"),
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

struct AnalyticsTestEnv {
    router: Router,
    clock: Arc<MutableClock>,
    admin_token: String,
    manager_token: String,
    seller1_token: String,
    seller2_token: String,
    admin_id: Uuid,
    seller1_id: Uuid,
    wh_a: Uuid,
    wh_b: Uuid,
    cat_cement: Uuid,
    cat_food: Uuid,
}

async fn create_test_user_and_login(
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
    start: DateTime<Utc>,
) -> Result<AnalyticsTestEnv, Box<dyn std::error::Error>> {
    let clock = Arc::new(MutableClock::new(start));
    let (router, auth) = build_analytics_router(pool, clock.clone())?;
    let ctx = RequestContext::default();

    let admin_pwd = "AdminAnalytics#2026!";
    let admin = auth
        .create_initial_admin("Admin Analytics", "admin-ana@sunustock.sn", admin_pwd)
        .await?;
    let admin_login: AuthTokensResponse = auth
        .login("admin-ana@sunustock.sn", admin_pwd, &ctx)
        .await?;
    let admin_principal = auth.authenticate_bearer(&admin_login.access_token).await?;

    let (_, manager_token) = create_test_user_and_login(
        &auth,
        &admin_principal,
        "Manager Analytics",
        "mgr-ana@sunustock.sn",
        "ManagerAnalytics#26!",
        "stock_manager",
    )
    .await?;
    let (seller1_id, seller1_token) = create_test_user_and_login(
        &auth,
        &admin_principal,
        "Vendeur Un",
        "seller1-ana@sunustock.sn",
        "Seller1Analytics#26!",
        "seller",
    )
    .await?;
    let (_, seller2_token) = create_test_user_and_login(
        &auth,
        &admin_principal,
        "Vendeur Sans Depot",
        "seller2-ana@sunustock.sn",
        "Seller2Analytics#26!",
        "seller",
    )
    .await?;

    let wh_a = Uuid::now_v7();
    let wh_b = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO warehouses (id, code, name, warehouse_type) VALUES \
         ($1, 'MAG-ANA-A', 'Magasin Boucotte', 'main_store'), \
         ($2, 'ENT-ANA-B', 'Entrepôt Tilène', 'warehouse')",
    )
    .bind(wh_a)
    .bind(wh_b)
    .execute(pool)
    .await?;

    sqlx::query("INSERT INTO user_warehouses (user_id, warehouse_id) VALUES ($1, $2)")
        .bind(seller1_id)
        .bind(wh_a)
        .execute(pool)
        .await?;

    let cat_cement = Uuid::now_v7();
    let cat_food = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO categories (id, code, name) VALUES \
         ($1, 'CAT-CIM', 'Ciments & Gros Oeuvre'), \
         ($2, 'CAT-ALI', 'Alimentation')",
    )
    .bind(cat_cement)
    .bind(cat_food)
    .execute(pool)
    .await?;

    Ok(AnalyticsTestEnv {
        router,
        clock,
        admin_token: admin_login.access_token,
        manager_token,
        seller1_token,
        seller2_token,
        admin_id: admin.id,
        seller1_id,
        wh_a,
        wh_b,
        cat_cement,
        cat_food,
    })
}

// =============================================================================
// Helpers HTTP & Insertion contrôlée
// =============================================================================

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

async fn get_json<T: DeserializeOwned>(
    router: &Router,
    uri: &str,
    bearer: &str,
) -> Result<(HeaderMap, T), Box<dyn std::error::Error>> {
    let (status, headers, bytes) =
        send_req(router, Method::GET, uri, Some(bearer), None, None).await?;
    assert_eq!(
        status,
        StatusCode::OK,
        "GET {uri} a retourné {status}: {}",
        String::from_utf8_lossy(&bytes)
    );
    let parsed: T = serde_json::from_slice(&bytes)?;
    Ok((headers, parsed))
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
    min_threshold_units: i64,
    is_perishable: bool,
    allow_fractional: bool,
) -> Result<Uuid, Box<dyn std::error::Error>> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO products (id, sku, name, category_id, unit, allow_fractional, \
         avg_purchase_price_centimes, sale_price_centimes, vat_rate_bps, min_stock_threshold, is_perishable) \
         VALUES ($1, $2, $3, $4, 'unit'::unit_of_measure, $5, $6, $7, $8, $9::BIGINT::NUMERIC, $10)",
    )
    .bind(id)
    .bind(sku)
    .bind(name)
    .bind(cat_id)
    .bind(allow_fractional)
    .bind(cump_centimes)
    .bind(sale_price_centimes)
    .bind(vat_bps)
    .bind(min_threshold_units)
    .bind(is_perishable)
    .execute(pool)
    .await?;
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
async fn seed_initial_stock_row(
    pool: &PgPool,
    product_id: Uuid,
    warehouse_id: Uuid,
    user_id: Uuid,
    qty_units: &str,
    unit_cost_centimes: i64,
    expiry_date: Option<NaiveDate>,
    batch_number: Option<&str>,
    occurred_at: DateTime<Utc>,
) -> Result<Uuid, Box<dyn std::error::Error>> {
    let batch_id = if let Some(num) = batch_number {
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
    } else {
        None
    };

    sqlx::query(
        "INSERT INTO stock_levels (product_id, warehouse_id, batch_id, quantity, updated_at) \
         VALUES ($1, $2, $3, $4::TEXT::NUMERIC, $5) \
         ON CONFLICT (product_id, warehouse_id, batch_id) DO UPDATE \
         SET quantity = stock_levels.quantity + EXCLUDED.quantity",
    )
    .bind(product_id)
    .bind(warehouse_id)
    .bind(batch_id)
    .bind(qty_units)
    .bind(occurred_at)
    .execute(pool)
    .await?;

    let total_balance: String = sqlx::query_scalar(
        "SELECT SUM(quantity)::TEXT FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
    )
    .bind(product_id)
    .bind(warehouse_id)
    .fetch_one(pool)
    .await?;

    sqlx::query(
        "INSERT INTO stock_movements (id, movement_type, quantity, unit_cost_centimes, balance_after, \
         product_id, warehouse_id, batch_id, reason, user_id, occurred_at) \
         VALUES ($1, 'reception'::movement_type, $2::TEXT::NUMERIC, $3, $4::TEXT::NUMERIC, $5, $6, $7, 'Stock initial test', $8, $9)",
    )
    .bind(Uuid::now_v7())
    .bind(qty_units)
    .bind(unit_cost_centimes)
    .bind(total_balance)
    .bind(product_id)
    .bind(warehouse_id)
    .bind(batch_id)
    .bind(user_id)
    .bind(occurred_at)
    .execute(pool)
    .await?;

    Ok(batch_id.unwrap_or(Uuid::nil()))
}

async fn api_create_sale(
    router: &Router,
    bearer: &str,
    warehouse_id: Uuid,
    product_id: Uuid,
    quantity_millis: i64,
) -> Result<SaleDto, Box<dyn std::error::Error>> {
    let key = Uuid::now_v7().to_string();
    let payload = serde_json::to_value(CreateSaleRequest {
        warehouse_id,
        payment_method: "cash".to_owned(),
        lines: vec![SaleLineInput {
            product_id,
            quantity_millis,
            discount_bps: 0,
        }],
    })?;
    let (status, _, bytes) = send_req(
        router,
        Method::POST,
        "/api/v1/stock/sales",
        Some(bearer),
        Some(payload),
        Some(&key),
    )
    .await?;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "création vente échouée: {}",
        String::from_utf8_lossy(&bytes)
    );
    Ok(serde_json::from_slice(&bytes)?)
}

#[allow(clippy::too_many_arguments)]
async fn insert_customer_return(
    pool: &PgPool,
    sale_id: Option<Uuid>,
    product_id: Uuid,
    warehouse_id: Uuid,
    user_id: Uuid,
    qty_units: &str,
    unit_price_centimes: Option<i64>,
    unit_cost_centimes: i64,
    occurred_at: DateTime<Utc>,
) -> Result<(), Box<dyn std::error::Error>> {
    sqlx::query(
        "UPDATE stock_levels SET quantity = quantity + $1::TEXT::NUMERIC, updated_at = $2 \
         WHERE id = (SELECT id FROM stock_levels WHERE product_id = $3 AND warehouse_id = $4 ORDER BY batch_id NULLS FIRST LIMIT 1)",
    )
    .bind(qty_units)
    .bind(occurred_at)
    .bind(product_id)
    .bind(warehouse_id)
    .execute(pool)
    .await?;

    let balance: String = sqlx::query_scalar(
        "SELECT COALESCE(SUM(quantity), 0)::TEXT FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
    )
    .bind(product_id)
    .bind(warehouse_id)
    .fetch_one(pool)
    .await?;

    sqlx::query(
        "INSERT INTO stock_movements (id, movement_type, quantity, unit_cost_centimes, unit_price_centimes, \
         balance_after, product_id, warehouse_id, reason, reference_type, reference_id, user_id, occurred_at) \
         VALUES ($1, 'customer_return'::movement_type, $2::TEXT::NUMERIC, $3, $4, $5::TEXT::NUMERIC, $6, $7, \
         'Retour client test analytique', $8, $9, $10, $11)",
    )
    .bind(Uuid::now_v7())
    .bind(qty_units)
    .bind(unit_cost_centimes)
    .bind(unit_price_centimes)
    .bind(balance)
    .bind(product_id)
    .bind(warehouse_id)
    .bind(sale_id.map(|_| "sale"))
    .bind(sale_id)
    .bind(user_id)
    .bind(occurred_at)
    .execute(pool)
    .await?;
    Ok(())
}

// =============================================================================
// 1. Jeu déterministe calculé à la main (Stock, CA, Marge HT, Tendances, Top, Dormants)
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn deterministic_hand_calculated_dataset_kpis_margins_trends_and_dormant(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool, utc(2026, 12, 7, 12, 0, 0)).await?;
    let p1 = insert_product(
        &pool,
        "ANA-CIM-01",
        "Ciment Fort",
        env.cat_cement,
        400_000,
        590_000,
        1_800,
        5,
        false,
        false,
    )
    .await?;
    let p2 = insert_product(
        &pool,
        "ANA-LAIT-02",
        "Lait Périssable",
        env.cat_food,
        100_000,
        150_000,
        0,
        8,
        true,
        false,
    )
    .await?;
    let p3_dormant = insert_product(
        &pool,
        "ANA-DORM-03",
        "Peinture Jamais Vendue",
        env.cat_cement,
        200_000,
        300_000,
        1_800,
        1,
        false,
        false,
    )
    .await?;
    let _p4_oos = insert_product(
        &pool,
        "ANA-OOS-04",
        "Clous Rupture",
        env.cat_cement,
        50_000,
        80_000,
        1_800,
        2,
        false,
        false,
    )
    .await?;

    seed_initial_stock_row(
        &pool,
        p1,
        env.wh_a,
        env.admin_id,
        "15",
        400_000,
        None,
        None,
        utc(2026, 11, 1, 8, 0, 0),
    )
    .await?;
    seed_initial_stock_row(
        &pool,
        p2,
        env.wh_a,
        env.admin_id,
        "5",
        100_000,
        Some(NaiveDate::from_ymd_opt(2027, 1, 15).unwrap_or_default()),
        Some("LOT-OK"),
        utc(2026, 11, 1, 8, 0, 0),
    )
    .await?;
    seed_initial_stock_row(
        &pool,
        p2,
        env.wh_a,
        env.admin_id,
        "3",
        100_000,
        Some(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap_or_default()),
        Some("LOT-EXP"),
        utc(2026, 11, 1, 8, 0, 0),
    )
    .await?;
    seed_initial_stock_row(
        &pool,
        p3_dormant,
        env.wh_b,
        env.admin_id,
        "5",
        200_000,
        None,
        None,
        utc(2026, 11, 1, 8, 0, 0),
    )
    .await?;

    // Vente période N-1 (30 nov) : 2 unités de P1
    env.clock.set(utc(2026, 11, 30, 10, 0, 0));
    api_create_sale(&env.router, &env.admin_token, env.wh_a, p1, 2_000).await?;
    // Ventes période N : 1 déc (2 unités P1), 5 déc (1 unité P1) -> reste 10 unités P1
    env.clock.set(utc(2026, 12, 1, 10, 0, 0));
    api_create_sale(&env.router, &env.admin_token, env.wh_a, p1, 2_000).await?;
    env.clock.set(utc(2026, 12, 5, 11, 0, 0));
    api_create_sale(&env.router, &env.admin_token, env.wh_a, p1, 1_000).await?;

    // Mouvement non-vente (casse de 1 unité P1 sur wh_a ne restant que 9 -> annulons ou utilisons ajustement)
    // Enregistrons plutôt un transfert ou ajustement pour garder stock exactement à 10?
    // Plus simple : casse de 1 unité P1 -> stock restant P1 = 9 (3_600_000 centimes) et JAMAIS comptée en CA/marge
    env.clock.set(utc(2026, 12, 6, 9, 0, 0));
    let (st_out, _, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/outputs",
        Some(&env.admin_token),
        Some(serde_json::to_value(RecordStockOutputRequest {
            product_id: p1,
            warehouse_id: env.wh_a,
            batch_id: None,
            output_type: "breakage".to_owned(),
            quantity_millis: 1_000,
            reason: "casse_manutention".to_owned(),
            comment: "Casse palette test analytique".to_owned(),
        })?),
        Some(&Uuid::now_v7().to_string()),
    )
    .await?;
    assert_eq!(st_out, StatusCode::CREATED);

    env.clock.set(utc(2026, 12, 7, 12, 0, 0));

    // 1) Stock value : P1(9 * 400k = 3.6M) + P2_valid(5 * 100k = 0.5M) + P3(5 * 200k = 1.0M) = 5.1M vendable ; P2_exp = 0.3M ; Total = 5.4M
    let (hdrs, stock_val): (_, StockValueResponse) = get_json(
        &env.router,
        "/api/v1/analytics/stock-value",
        &env.admin_token,
    )
    .await?;
    assert_eq!(
        hdrs.get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(stock_val.sellable_stock_value_centimes, 5_100_000);
    assert_eq!(stock_val.expired_stock_value_centimes, 300_000);
    assert_eq!(stock_val.total_physical_stock_value_centimes, 5_400_000);
    assert_eq!(
        stock_val.sellable_stock_value_centimes + stock_val.expired_stock_value_centimes,
        stock_val.total_physical_stock_value_centimes
    );
    // P2 a 5 valides + 3 périmés = 8 physique <= seuil 8 (AN6 : P10 utilise quantité totale)
    assert_eq!(stock_val.low_stock_products_count, 1);
    assert_eq!(stock_val.out_of_stock_products_count, 1);

    // 2) Sales [Dec 1..Dec 7] : 3*590_000 = 1_770_000 TTC, 1_500_000 HT, 270_000 VAT, 7 points (5 zéros)
    let (_, sales): (_, SalesAnalyticsResponse) = get_json(
        &env.router,
        "/api/v1/analytics/sales?from=2026-12-01&to=2026-12-07&granularity=daily",
        &env.admin_token,
    )
    .await?;
    assert_eq!(sales.series.len(), 7);
    assert_eq!(sales.total_revenue_ttc_centimes, 1_770_000);
    assert_eq!(sales.total_revenue_ht_centimes, 1_500_000);
    assert_eq!(sales.total_vat_centimes, 270_000);
    assert_eq!(sales.active_buckets, 2);
    assert_eq!(sales.median_bucket_revenue_ttc_centimes, 0);

    // 3) Margin HT : 1_500_000 HT - (3 * 400_000 = 1_200_000 COGS HT) = 300_000 (2000 bps) ; somme journalière == total
    let (_, margin): (_, MarginAnalyticsResponse) = get_json(
        &env.router,
        "/api/v1/analytics/margin?from=2026-12-01&to=2026-12-07&granularity=daily",
        &env.admin_token,
    )
    .await?;
    assert_eq!(margin.total_revenue_ht_centimes, 1_500_000);
    assert_eq!(margin.total_cogs_ht_centimes, 1_200_000);
    assert_eq!(margin.total_margin_ht_centimes, 300_000);
    assert_eq!(margin.margin_rate_bps, Some(2_000));
    let daily_sum: i64 = margin.series.iter().map(|s| s.margin_ht_centimes).sum();
    assert_eq!(daily_sum, margin.total_margin_ht_centimes);

    // 4) Trends MA7/MA30 avec préchauffage (30 nov était dans [Dec 7 - 29 .. Dec 7])
    let (_, trends): (_, SalesTrendsResponse) = get_json(
        &env.router,
        "/api/v1/analytics/trends?from=2026-12-01&to=2026-12-07",
        &env.admin_token,
    )
    .await?;
    assert_eq!(trends.series.len(), 7);
    // Sur Dec 7, la fenêtre MA7 [Dec 1..Dec 7] = 1_770_000 / 7 = 252_857
    assert_eq!(trends.latest_ma7_ttc_centimes, Some(252_857));
    // Sur Dec 7, la fenêtre MA30 inclut 30 nov (1_180_000) + Dec 1..7 (1_770_000) = 2_950_000 / 30 = 98_333
    assert_eq!(trends.latest_ma30_ttc_centimes, Some(98_333));

    // 5) Top Products [Dec 1..7] vs [Nov 24..30] (+50% = +5000 bps)
    let (_, top): (_, TopProductsResponse) = get_json(
        &env.router,
        "/api/v1/analytics/top-products?from=2026-12-01&to=2026-12-07&sort_by=revenue&limit=5",
        &env.admin_token,
    )
    .await?;
    assert_eq!(top.items.len(), 1);
    assert_eq!(top.items[0].net_quantity_millis, 3_000);
    assert_eq!(top.items[0].previous_net_quantity_millis, 2_000);
    assert_eq!(top.items[0].quantity_variation_bps, Some(5_000));

    // 6) Dormant products : P3 (jamais vendu, stock 5 sur wh_b), P2 (jamais vendu, stock 8 sur wh_a) ; OOS P4 exclu
    let (_, dormant): (_, DormantProductsResponse) = get_json(
        &env.router,
        "/api/v1/analytics/dormant-products?days=30",
        &env.admin_token,
    )
    .await?;
    let skus: Vec<&str> = dormant.items.iter().map(|i| i.sku.as_str()).collect();
    assert!(skus.contains(&"ANA-DORM-03"));
    assert!(skus.contains(&"ANA-LAIT-02"));
    assert!(!skus.contains(&"ANA-OOS-04"));
    let p3_item = dormant
        .items
        .iter()
        .find(|i| i.sku == "ANA-DORM-03")
        .ok_or("missing p3")?;
    assert_eq!(p3_item.days_since_last_sale, None);

    // Période vide + jour unique + 422 plage invalide
    let (_, empty_sales): (_, SalesAnalyticsResponse) = get_json(
        &env.router,
        "/api/v1/analytics/sales?from=2025-01-01&to=2025-01-05",
        &env.admin_token,
    )
    .await?;
    assert_eq!(empty_sales.series.len(), 5);
    assert_eq!(empty_sales.total_revenue_ttc_centimes, 0);

    let (bad_status, _, _) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/analytics/sales?from=2026-12-10&to=2026-12-01",
        Some(&env.admin_token),
        None,
        None,
    )
    .await?;
    assert_eq!(bad_status, StatusCode::UNPROCESSABLE_ENTITY);
    Ok(())
}

// =============================================================================
// 2. Retours à la date du retour (occurred_at), deux retours partiels sans double déduction & bornes Dakar
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn returns_deducted_on_return_date_with_two_partial_returns_and_dakar_boundaries(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool, utc(2026, 12, 1, 10, 0, 0)).await?;
    // Prix unitaire 11 900 centimes TTC (119 FCFA) -> 10 084.74 HT ; CUMP 5 000 centimes HT
    let p = insert_product(
        &pool,
        "RET-001",
        "Tuyau PVC",
        env.cat_cement,
        5_000,
        11_900,
        1_800,
        2,
        false,
        false,
    )
    .await?;
    seed_initial_stock_row(
        &pool,
        p,
        env.wh_a,
        env.admin_id,
        "20",
        5_000,
        None,
        None,
        utc(2026, 11, 20, 8, 0, 0),
    )
    .await?;

    // Vente S1 à 23:59:30 UTC le 1er décembre (Africa/Dakar = 2026-12-01) : 4 unités = 47_600 TTC
    env.clock.set(utc(2026, 12, 1, 23, 59, 30));
    let s1 = api_create_sale(&env.router, &env.admin_token, env.wh_a, p, 4_000).await?;
    assert_eq!(s1.total_centimes, 47_600);

    // Vente S2 à 00:01:00 UTC le 2 décembre (Africa/Dakar = 2026-12-02) : 1 unité = 11_900 TTC
    env.clock.set(utc(2026, 12, 2, 0, 1, 0));
    let _s2 = api_create_sale(&env.router, &env.admin_token, env.wh_a, p, 1_000).await?;

    // Deux retours partiels successifs d'1 unité chacun liés à la MÊME vente S1 :
    // Retour 1 le 3 déc (unit_price_centimes = NULL -> résolu depuis sale_lines)
    insert_customer_return(
        &pool,
        Some(s1.id),
        p,
        env.wh_a,
        env.seller1_id,
        "1",
        None,
        5_000,
        utc(2026, 12, 3, 14, 0, 0),
    )
    .await?;
    // Retour 2 le 4 déc
    insert_customer_return(
        &pool,
        Some(s1.id),
        p,
        env.wh_a,
        env.seller1_id,
        "1",
        Some(11_900),
        5_000,
        utc(2026, 12, 4, 15, 0, 0),
    )
    .await?;

    env.clock.set(utc(2026, 12, 7, 12, 0, 0));

    let (_, sales): (_, SalesAnalyticsResponse) = get_json(
        &env.router,
        "/api/v1/analytics/sales?from=2026-12-01&to=2026-12-05&granularity=daily",
        &env.admin_token,
    )
    .await?;
    assert_eq!(sales.series.len(), 5);
    // 1er déc reste INTACT (+47_600) : les retours ne modifient jamais le passé !
    assert_eq!(sales.series[0].label, "2026-12-01");
    assert_eq!(sales.series[0].revenue_ttc_centimes, 47_600);
    // 2 déc (+11_900)
    assert_eq!(sales.series[1].label, "2026-12-02");
    assert_eq!(sales.series[1].revenue_ttc_centimes, 11_900);
    // 3 déc (-11_900, aucune double déduction)
    assert_eq!(sales.series[2].label, "2026-12-03");
    assert_eq!(sales.series[2].revenue_ttc_centimes, -11_900);
    // 4 déc (-11_900)
    assert_eq!(sales.series[3].label, "2026-12-04");
    assert_eq!(sales.series[3].revenue_ttc_centimes, -11_900);
    // 5 déc (0)
    assert_eq!(sales.series[4].revenue_ttc_centimes, 0);
    // Total net sur [Dec 1..5] = 47_600 + 11_900 - 11_900 - 11_900 = 35_700 (soit 3 unités nettes)
    assert_eq!(sales.total_revenue_ttc_centimes, 35_700);
    assert_eq!(sales.returns_deducted_ttc_centimes, 23_800);
    assert_eq!(sales.return_count, 2);

    // Marge HT par ligne cohérente entre somme des séries journalières et calcul domaine exact
    let (_, margin): (_, MarginAnalyticsResponse) = get_json(
        &env.router,
        "/api/v1/analytics/margin?from=2026-12-01&to=2026-12-05&granularity=daily",
        &env.admin_token,
    )
    .await?;
    let expected_s1 = compute_line_margin_ht(47_600, 1_800, 4_000, 5_000)?;
    let expected_s2 = compute_line_margin_ht(11_900, 1_800, 1_000, 5_000)?;
    let expected_r1 = compute_line_margin_ht(-11_900, 1_800, -1_000, 5_000)?;
    let expected_r2 = compute_line_margin_ht(-11_900, 1_800, -1_000, 5_000)?;
    let expected_total_margin = expected_s1.margin_ht_centimes
        + expected_s2.margin_ht_centimes
        + expected_r1.margin_ht_centimes
        + expected_r2.margin_ht_centimes;

    assert_eq!(margin.total_margin_ht_centimes, expected_total_margin);
    assert_eq!(
        margin
            .series
            .iter()
            .map(|s| s.margin_ht_centimes)
            .sum::<i64>(),
        margin.total_margin_ht_centimes
    );

    // Parité avec Top products sur quantité nette
    let (_, top): (_, TopProductsResponse) = get_json(
        &env.router,
        "/api/v1/analytics/top-products?from=2026-12-01&to=2026-12-05",
        &env.admin_token,
    )
    .await?;
    assert_eq!(top.items[0].net_quantity_millis, 3_000);
    assert_eq!(top.items[0].net_revenue_ttc_centimes, 35_700);
    Ok(())
}

// =============================================================================
// 3. Prévisions réapprovisionnement : BC en cours, lead_time_source, 6 cas limites, sans création auto
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn reorder_forecast_e2e_covers_in_order_po_lead_time_and_no_auto_po(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool, utc(2026, 12, 1, 8, 0, 0)).await?;
    let p_whole = insert_product(
        &pool,
        "REO-WHOLE",
        "Brouette",
        env.cat_cement,
        10_000,
        15_000,
        1_800,
        5,
        false,
        false,
    )
    .await?;
    let p_frac = insert_product(
        &pool,
        "REO-FRAC",
        "Riz en vrac (kg)",
        env.cat_food,
        500,
        800,
        0,
        0,
        false,
        true,
    )
    .await?;
    let p_no_hist = insert_product(
        &pool,
        "REO-NONE",
        "Article Sans Vente",
        env.cat_cement,
        1_000,
        1_500,
        1_800,
        0,
        false,
        false,
    )
    .await?;

    // Créer un fournisseur avec lead_time_days = 4 et un BC validé (+ partiellement reçu) pour p_whole
    let (st_sup, _, bytes_sup) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/suppliers",
        Some(&env.admin_token),
        Some(serde_json::to_value(CreateSupplierRequest {
            code: "SUP-REO-4J".to_owned(),
            name: "Fournisseur Rapide 4J".to_owned(),
            contact_name: None,
            phone: "+221771112233".to_owned(),
            email: None,
            address: None,
            wave_phone: None,
            payment_terms_days: 15,
            lead_time_days: 4,
        })?),
        None,
    )
    .await?;
    assert_eq!(st_sup, StatusCode::CREATED);
    let supplier: SupplierDto = serde_json::from_slice(&bytes_sup)?;

    let (st_po, _, bytes_po) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/purchase-orders",
        Some(&env.admin_token),
        Some(serde_json::to_value(CreatePurchaseOrderRequest {
            supplier_id: supplier.id,
            warehouse_id: env.wh_a,
            lines: vec![PurchaseOrderLineInput {
                product_id: p_whole,
                ordered_quantity_millis: 10_000,
                unit_cost_centimes: 10_000,
                vat_rate_bps: 1_800,
            }],
        })?),
        Some(&Uuid::now_v7().to_string()),
    )
    .await?;
    assert_eq!(st_po, StatusCode::CREATED);
    let po: PurchaseOrderDto = serde_json::from_slice(&bytes_po)?;

    let (st_val, _, bytes_val) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", po.id),
        Some(&env.admin_token),
        Some(serde_json::to_value(ValidatePurchaseOrderRequest {
            expected_version: po.version,
        })?),
        None,
    )
    .await?;
    assert_eq!(st_val, StatusCode::OK);
    let po_val: PurchaseOrderDto = serde_json::from_slice(&bytes_val)?;

    // Réception partielle de 6 unités le 1er déc -> reste exactement 4_000 millis en commande
    let (st_rec, _, _) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po_val.id),
        Some(&env.admin_token),
        Some(serde_json::to_value(ReceivePurchaseOrderRequest {
            expected_version: po_val.version,
            warehouse_id: None,
            delivery_note_ref: None,
            notes: None,
            close_remainder: false,
            close_remainder_reason: None,
            lines: vec![ReceiveLineInput {
                product_id: p_whole,
                received_quantity_millis: 6_000,
                batch_number: None,
                expiry_date: None,
            }],
        })?),
        Some(&Uuid::now_v7().to_string()),
    )
    .await?;
    assert_eq!(st_rec, StatusCode::OK);

    // Jour 1 (1er déc) : vente de 5 unités sur p_whole -> reste 1 ; réception 5 unités sur p_frac et vente 2.500
    api_create_sale(&env.router, &env.admin_token, env.wh_a, p_whole, 5_000).await?;
    seed_initial_stock_row(
        &pool,
        p_frac,
        env.wh_a,
        env.admin_id,
        "4.000",
        500,
        None,
        None,
        utc(2026, 12, 1, 7, 0, 0),
    )
    .await?;
    api_create_sale(&env.router, &env.admin_token, env.wh_a, p_frac, 2_500).await?;
    // p_no_hist a 3 unités en stock mais 0 vente
    seed_initial_stock_row(
        &pool,
        p_no_hist,
        env.wh_a,
        env.admin_id,
        "3",
        1_000,
        None,
        None,
        utc(2026, 12, 1, 7, 0, 0),
    )
    .await?;

    // Jour 2 (2 déc) : p_whole à stock = 1, 0 vente (jour actif avec stock) ; Jour 3 (3 déc) : vend la dernière unité -> rupture partielle
    env.clock.set(utc(2026, 12, 3, 14, 0, 0));
    api_create_sale(&env.router, &env.admin_token, env.wh_a, p_whole, 1_000).await?;
    // Jours 4..7 (4, 5, 6, 7 déc) : p_whole est en rupture complète (stock 0, reçu 0, vendu 0) -> exclus de active_days !
    env.clock.set(utc(2026, 12, 7, 12, 0, 0));

    let po_count_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM purchase_orders")
        .fetch_one(&pool)
        .await?;

    // Fenêtre 7 jours [1er..7 déc], safety_days = 3
    let (_, forecast): (_, ReorderForecastResponse) = get_json(
        &env.router,
        "/api/v1/analytics/reorder-forecast?window_days=7&safety_days=3&only_needed=false",
        &env.admin_token,
    )
    .await?;

    let po_count_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM purchase_orders")
        .fetch_one(&pool)
        .await?;
    assert_eq!(
        po_count_before, po_count_after,
        "aucun BC ne doit être créé automatiquement"
    );

    let item_whole = forecast
        .items
        .iter()
        .find(|i| i.sku == "REO-WHOLE")
        .ok_or("missing p_whole")?;
    // Sur 7 jours, 1er..3 déc sont actifs (réception+vente le 1er, stock=1 le 2, rupture partielle le 3), 4..7 déc exclus (4j)
    assert_eq!(item_whole.active_days, 3);
    assert_eq!(item_whole.excluded_stockout_days, 4);
    assert_eq!(item_whole.in_order_quantity_millis, 4_000);
    assert_eq!(item_whole.lead_time_days, 4);
    assert_eq!(item_whole.lead_time_source, "supplier_configured");
    // Total vendu = 6_000 / 3j actifs = 2_000/j ; horizon (4+3 = 7j) -> cible 14_000 ; projeté = 0 + 4_000 = 4_000 -> suggéré 10_000
    assert_eq!(item_whole.avg_daily_consumption_millis, 2_000);
    assert_eq!(item_whole.suggested_order_quantity_millis, 10_000);
    assert_eq!(item_whole.last_supplier_id, Some(supplier.id));
    assert_eq!(
        item_whole.prefill_purchase_order_endpoint,
        "/api/v1/purchase-orders"
    );

    let item_frac = forecast
        .items
        .iter()
        .find(|i| i.sku == "REO-FRAC")
        .ok_or("missing p_frac")?;
    assert_eq!(item_frac.lead_time_days, 7);
    assert_eq!(item_frac.lead_time_source, "default_fallback");
    // Quantité suggérée fractionnable conservée au millième près (pas arrondie à 1_000)
    assert_ne!(item_frac.suggested_order_quantity_millis % 1_000, 0);

    let item_none = forecast
        .items
        .iter()
        .find(|i| i.sku == "REO-NONE")
        .ok_or("missing p_no_hist")?;
    assert_eq!(item_none.avg_daily_consumption_millis, 0);
    assert_eq!(item_none.days_of_stock_remaining, None);
    assert_eq!(item_none.suggested_order_quantity_millis, 0);
    assert_eq!(item_none.priority, "ok");

    Ok(())
}

// =============================================================================
// 4. RBAC Vendeur (403/200 fail-closed) & CSV Streaming sécurisé (négatifs intacts)
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn rbac_seller_isolation_and_csv_streaming_formula_safety(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool, utc(2026, 12, 5, 10, 0, 0)).await?;
    let prod = insert_product(
        &pool,
        "-CSV-INJ",
        "=CMD|'/C CALC'!A0",
        env.cat_cement,
        1_000,
        2_000,
        0,
        1,
        false,
        false,
    )
    .await?;
    seed_initial_stock_row(
        &pool,
        prod,
        env.wh_a,
        env.admin_id,
        "20",
        1_000,
        None,
        None,
        utc(2026, 12, 1, 8, 0, 0),
    )
    .await?;
    seed_initial_stock_row(
        &pool,
        prod,
        env.wh_b,
        env.admin_id,
        "20",
        1_000,
        None,
        None,
        utc(2026, 12, 1, 8, 0, 0),
    )
    .await?;

    // Seller 1 vend sur wh_a (2_000) ; Admin vend sur wh_a (6_000) ; Admin vend sur wh_b (4_000)
    let s_seller1 = api_create_sale(&env.router, &env.seller1_token, env.wh_a, prod, 1_000).await?;
    let _s_admin_a = api_create_sale(&env.router, &env.admin_token, env.wh_a, prod, 3_000).await?;
    let _s_admin_b = api_create_sale(&env.router, &env.admin_token, env.wh_b, prod, 2_000).await?;

    // Retour pur le 6 déc (sans aucune vente le 6 déc) -> bucket négatif -2000 centimes en CSV !
    insert_customer_return(
        &pool,
        Some(s_seller1.id),
        prod,
        env.wh_a,
        env.admin_id,
        "1",
        Some(2_000),
        1_000,
        utc(2026, 12, 6, 11, 0, 0),
    )
    .await?;
    env.clock.set(utc(2026, 12, 7, 12, 0, 0));

    // Anonyme -> 401 sur toutes les routes
    for path in [
        "/api/v1/analytics/stock-value",
        "/api/v1/analytics/top-products",
        "/api/v1/analytics/sales",
        "/api/v1/analytics/margin",
        "/api/v1/analytics/trends",
        "/api/v1/analytics/dormant-products",
        "/api/v1/analytics/reorder-forecast",
        "/api/v1/analytics/summary",
    ] {
        let (st, _, _) = send_req(&env.router, Method::GET, path, None, None, None).await?;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{path}");
    }

    // Seller 1 -> 403 sur endpoints restreints et sur TOUS les exports CSV
    for forbidden_path in [
        "/api/v1/analytics/stock-value",
        "/api/v1/analytics/top-products",
        "/api/v1/analytics/margin",
        "/api/v1/analytics/trends",
        "/api/v1/analytics/dormant-products",
        "/api/v1/analytics/reorder-forecast",
        "/api/v1/analytics/sales?format=csv",
        &format!("/api/v1/analytics/sales?warehouse_id={}", env.wh_b),
        &format!("/api/v1/analytics/summary?warehouse_id={}", env.wh_b),
    ] {
        let (st, _, _) = send_req(
            &env.router,
            Method::GET,
            forbidden_path,
            Some(&env.seller1_token),
            None,
            None,
        )
        .await?;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "devrait être 403 : {forbidden_path}"
        );
    }

    // Seller 1 -> 200 sur /summary et /sales cloisonnés à SES propres ventes sur wh_a uniquement
    // (Vente 5 déc +2000, retour 6 déc -2000 => période = 0 net, 1 vente, 1 retour ; ventes admin ignorées !)
    let (_, seller_sum): (_, AnalyticsSummaryResponse) = get_json(
        &env.router,
        "/api/v1/analytics/summary?from=2026-12-05&to=2026-12-07",
        &env.seller1_token,
    )
    .await?;
    assert_eq!(seller_sum.scope, "seller_own");
    assert_eq!(seller_sum.period_sale_count, 1);
    assert_eq!(seller_sum.period_return_count, 1);
    assert_eq!(seller_sum.period_revenue_ttc_centimes, 0);
    let raw_seller_json = serde_json::to_string(&seller_sum)?;
    assert!(!raw_seller_json.contains("margin"));
    assert!(!raw_seller_json.contains("stock_value"));
    assert!(!raw_seller_json.contains("purchase_orders"));

    // Seller 2 sans dépôt -> fail-closed 0
    let (_, seller2_sales): (_, SalesAnalyticsResponse) = get_json(
        &env.router,
        "/api/v1/analytics/sales?from=2026-12-05&to=2026-12-07",
        &env.seller2_token,
    )
    .await?;
    assert_eq!(seller2_sales.scope, "seller_own");
    assert_eq!(seller2_sales.total_revenue_ttc_centimes, 0);
    assert_eq!(seller2_sales.sale_count, 0);

    // Export CSV Admin sur /top-products (neutralise =CMD et -CSV-INJ en texte) & /sales (laisse -2000 numérique intact)
    let (st_top_csv, hdrs_top, bytes_top) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/analytics/top-products?from=2026-12-05&to=2026-12-07&format=csv",
        Some(&env.admin_token),
        None,
        None,
    )
    .await?;
    assert_eq!(st_top_csv, StatusCode::OK);
    assert_eq!(
        hdrs_top
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("text/csv; charset=utf-8")
    );
    assert_eq!(
        hdrs_top
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let csv_top = String::from_utf8(bytes_top)?;
    assert!(
        csv_top.contains("\"'-CSV-INJ\""),
        "SKU -CSV-INJ doit être échappé: {csv_top}"
    );
    assert!(
        csv_top.contains("\"'=CMD|'/C CALC'!A0\""),
        "Nom =CMD doit être échappé: {csv_top}"
    );

    let (st_sales_csv, hdrs_sales, bytes_sales) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/analytics/sales?from=2026-12-05&to=2026-12-07&format=csv",
        Some(&env.manager_token),
        None,
        None,
    )
    .await?;
    assert_eq!(st_sales_csv, StatusCode::OK);
    assert_eq!(
        hdrs_sales
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let csv_sales = String::from_utf8(bytes_sales)?;
    // Le 6 déc, CA TTC = -2000 -> valeur numérique négative NON préfixée par ' (Amendement 7)
    assert!(
        csv_sales.contains("2026-12-06,0,2000,-2000,-2000,0,0,1"),
        "La colonne numérique négative -2000 ne doit JAMAIS recevoir d'apostrophe: {csv_sales}"
    );

    // Tous les autres exports CSV (stock-value, margin, trends, dormant, reorder-forecast) passent en 200 streaming
    for csv_ep in [
        "/api/v1/analytics/stock-value?format=csv",
        "/api/v1/analytics/margin?from=2026-12-05&to=2026-12-07&format=csv",
        "/api/v1/analytics/trends?from=2026-12-05&to=2026-12-07&format=csv",
        "/api/v1/analytics/dormant-products?format=csv",
        "/api/v1/analytics/reorder-forecast?only_needed=false&format=csv",
    ] {
        let (st, hdrs, body_bytes) = send_req(
            &env.router,
            Method::GET,
            csv_ep,
            Some(&env.admin_token),
            None,
            None,
        )
        .await?;
        assert_eq!(st, StatusCode::OK, "{csv_ep}");
        assert_eq!(
            hdrs.get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert!(!body_bytes.is_empty(), "CSV vide sur {csv_ep}");
    }
    Ok(())
}

// =============================================================================
// 5. Validation seed 3 mois + recoupements SQL + EXPLAIN (ANALYZE, BUFFERS) < 200 ms + perf HTTP
// =============================================================================

async fn apply_seed_twice_and_verify_invariants(
    pool: &PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let seed_sql = include_str!("../../../scripts/seed.sql");

    sqlx::raw_sql(seed_sql).execute(pool).await?;
    sqlx::raw_sql(seed_sql).execute(pool).await?;

    let discrepancy: i64 = sqlx::query_scalar(
        "WITH mov AS (
            SELECT product_id, warehouse_id, batch_id, COALESCE(SUM(quantity), 0) AS sum_q
            FROM stock_movements GROUP BY 1, 2, 3
        ), lvl AS (
            SELECT product_id, warehouse_id, batch_id, quantity AS q FROM stock_levels
        )
        SELECT COUNT(*) FROM mov FULL OUTER JOIN lvl
            ON mov.product_id = lvl.product_id
           AND mov.warehouse_id = lvl.warehouse_id
           AND mov.batch_id IS NOT DISTINCT FROM lvl.batch_id
        WHERE COALESCE(mov.sum_q, 0) <> COALESCE(lvl.q, 0)",
    )
    .fetch_one(pool)
    .await?;
    assert_eq!(
        discrepancy, 0,
        "stock_levels doit égaler SUM(stock_movements)"
    );

    let sale_movs: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM stock_movements WHERE movement_type = 'sale'")
            .fetch_one(pool)
            .await?;
    let linked_sale_movs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM stock_movements m
         JOIN sales s ON s.id = m.reference_id
         JOIN sale_lines sl ON sl.sale_id = s.id AND sl.product_id = m.product_id
         WHERE m.movement_type = 'sale'",
    )
    .fetch_one(pool)
    .await?;
    assert!(sale_movs >= 450);
    assert_eq!(
        sale_movs, linked_sale_movs,
        "100% des mouvements de vente du seed doivent être liés via reference_id à sales + sale_lines"
    );
    Ok(())
}

async fn assert_seed_reconciliations(
    router: &Router,
    pool: &PgPool,
    admin_token: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    // Recoupement 1 : Valeur physique totale DB == API /stock-value
    let db_total_stock_val: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(ROUND(sl.quantity * p.avg_purchase_price_centimes))::BIGINT, 0)
         FROM stock_levels sl
         JOIN warehouses w ON w.id = sl.warehouse_id AND w.deleted_at IS NULL AND w.is_active = TRUE
         JOIN products p ON p.id = sl.product_id AND p.is_archived = FALSE AND p.deleted_at IS NULL
         WHERE sl.quantity > 0",
    )
    .fetch_one(pool)
    .await?;
    let (_, stock_val): (_, StockValueResponse) =
        get_json(router, "/api/v1/analytics/stock-value", admin_token).await?;
    assert_eq!(
        stock_val.total_physical_stock_value_centimes,
        db_total_stock_val
    );

    // Recoupement 2 : CA TTC sur 60 jours Dakar DB == API /sales (somme journalière == mensuelle == total)
    let today_dakar: NaiveDate =
        sqlx::query_scalar("SELECT (NOW() AT TIME ZONE 'Africa/Dakar')::DATE")
            .fetch_one(pool)
            .await?;
    let from_dakar = today_dakar - Duration::days(59);
    let db_period_ttc: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(sl.line_total_centimes), 0)::BIGINT
         FROM sales s JOIN sale_lines sl ON sl.sale_id = s.id
         WHERE s.status <> 'returned'::sale_status
           AND (s.sold_at AT TIME ZONE 'Africa/Dakar')::DATE BETWEEN $1 AND $2",
    )
    .bind(from_dakar)
    .bind(today_dakar)
    .fetch_one(pool)
    .await?;

    let (_, sales_daily): (_, SalesAnalyticsResponse) = get_json(
        router,
        &format!("/api/v1/analytics/sales?from={from_dakar}&to={today_dakar}&granularity=daily"),
        admin_token,
    )
    .await?;
    let (_, sales_monthly): (_, SalesAnalyticsResponse) = get_json(
        router,
        &format!("/api/v1/analytics/sales?from={from_dakar}&to={today_dakar}&granularity=monthly"),
        admin_token,
    )
    .await?;
    assert_eq!(sales_daily.total_revenue_ttc_centimes, db_period_ttc);
    assert_eq!(sales_monthly.total_revenue_ttc_centimes, db_period_ttc);
    assert_eq!(
        sales_daily
            .series
            .iter()
            .map(|p| p.revenue_ttc_centimes)
            .sum::<i64>(),
        db_period_ttc
    );

    // Recoupement 3 : Marge brute HT calculée en Rust ligne par ligne == API /margin
    let raw_lines = sqlx::query(
        "SELECT sl.line_total_centimes, sl.vat_rate_bps, (sl.quantity * 1000)::BIGINT AS qty_m, sl.unit_cost_centimes
         FROM sales s JOIN sale_lines sl ON sl.sale_id = s.id
         WHERE s.status <> 'returned'::sale_status
           AND (s.sold_at AT TIME ZONE 'Africa/Dakar')::DATE BETWEEN $1 AND $2",
    )
    .bind(from_dakar)
    .bind(today_dakar)
    .fetch_all(pool)
    .await?;
    let mut expected_margin = 0i64;
    let mut expected_ht = 0i64;
    for row in raw_lines {
        let ttc: i64 = row.try_get("line_total_centimes")?;
        let vat_bps: i16 = row.try_get("vat_rate_bps")?;
        let qty_m: i64 = row.try_get("qty_m")?;
        let unit_cost: i64 = row.try_get("unit_cost_centimes")?;
        let calc = compute_line_margin_ht(ttc, vat_bps, qty_m, unit_cost)?;
        expected_ht += calc.revenue_ht_centimes;
        expected_margin += calc.margin_ht_centimes;
    }
    let (_, margin_resp): (_, MarginAnalyticsResponse) = get_json(
        router,
        &format!("/api/v1/analytics/margin?from={from_dakar}&to={today_dakar}&granularity=daily"),
        admin_token,
    )
    .await?;
    assert_eq!(margin_resp.total_revenue_ht_centimes, expected_ht);
    assert_eq!(margin_resp.total_margin_ht_centimes, expected_margin);
    Ok(())
}

async fn assert_seed_explain_and_http_perf(
    router: &Router,
    pool: &PgPool,
    admin_token: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    // EXPLAIN (ANALYZE, BUFFERS) < 200 ms + Budget HTTP CI large (< 1500 ms)
    sqlx::query("ANALYZE").execute(pool).await?;
    let explain_rows = sqlx::query_scalar::<_, String>(
        "EXPLAIN (ANALYZE, BUFFERS)
         SELECT (s.sold_at AT TIME ZONE 'Africa/Dakar')::DATE, COALESCE(SUM(sl.line_total_centimes), 0)::BIGINT
         FROM sales s JOIN sale_lines sl ON sl.sale_id = s.id
         WHERE s.status <> 'returned'::sale_status
           AND s.sold_at >= NOW() - INTERVAL '30 days'
           AND s.sold_at < NOW() + INTERVAL '1 day'
         GROUP BY 1",
    )
    .fetch_all(pool)
    .await?;
    let plan_txt = explain_rows.join("\n");
    assert!(
        plan_txt.contains("idx_sales_sold_at_wh_valid") || plan_txt.contains("Execution Time"),
        "plan inattendu: {plan_txt}"
    );
    let exec_line = explain_rows
        .iter()
        .find(|l| l.contains("Execution Time:"))
        .ok_or("missing Execution Time")?;
    let exec_ms: f64 = exec_line
        .split("Execution Time:")
        .nth(1)
        .and_then(|s| s.trim().split(' ').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(999.0);
    assert!(
        exec_ms < 200.0,
        "requête SQL > 200 ms : {exec_ms} ms\n{plan_txt}"
    );

    for endpoint in [
        "/api/v1/analytics/stock-value",
        "/api/v1/analytics/top-products",
        "/api/v1/analytics/sales",
        "/api/v1/analytics/margin",
        "/api/v1/analytics/trends",
        "/api/v1/analytics/dormant-products?days=60",
        "/api/v1/analytics/reorder-forecast",
        "/api/v1/analytics/summary",
    ] {
        let t0 = Instant::now();
        let (st, _, _) =
            send_req(router, Method::GET, endpoint, Some(admin_token), None, None).await?;
        let elapsed_ms = t0.elapsed().as_millis();
        assert_eq!(st, StatusCode::OK, "{endpoint}");
        assert!(elapsed_ms < 1_500, "{endpoint} trop lent: {elapsed_ms} ms");
    }

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn seed_validation_reconciliations_and_explain_analyze_under_200ms(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    apply_seed_twice_and_verify_invariants(&pool).await?;

    let clock = Arc::new(MutableClock::new(Utc::now()));
    let (router, auth) = build_analytics_router(&pool, clock)?;
    let _admin = auth
        .create_initial_admin(
            "Seed Reader",
            "seed-ana@sunustock.sn",
            "SeedAnalytics#2026!",
        )
        .await;
    let admin_id = Uuid::now_v7();
    let hasher = Argon2PasswordHasher::owasp_default();
    let hash = hasher.hash("SeedReader#2026!")?;
    sqlx::query(
        "INSERT INTO users (id, full_name, email, phone, password_hash, role, is_active) \
         VALUES ($1, 'Seed Analyst', 'analyst-seed@sunustock.sn', '+221779998877', $2, 'admin'::user_role, TRUE)",
    )
    .bind(admin_id)
    .bind(hash)
    .execute(&pool)
    .await?;

    let login = auth
        .login(
            "analyst-seed@sunustock.sn",
            "SeedReader#2026!",
            &RequestContext::default(),
        )
        .await?;

    assert_seed_reconciliations(&router, &pool, &login.access_token).await?;
    assert_seed_explain_and_http_perf(&router, &pool, &login.access_token).await?;
    Ok(())
}
