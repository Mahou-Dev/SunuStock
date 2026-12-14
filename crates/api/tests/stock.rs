//! Tests d'intégration PostgreSQL 16 exhaustifs du module **Stock, Ventes comptoir,
//! Transferts & Inventaires** (`SunuStock`).
//!
//! Couvre intégralement l'Étape 3 :
//! - Concurrence : 50 ventes parallèles du dernier article (exactement 1 succès, stock 0)
//!   et 200 ventes concurrentes sur un stock de 100 (exactement 100 succès, stock 0)
//! - Non-deadlock : transferts croisés simultanés `A -> B` et `B -> A` sur les mêmes produits
//! - FEFO strict : 3 lots à péremptions distinctes + exclusion d'un lot périmé (+ destruction en casse)
//! - Atomicité : rollback total sur panne injectée au milieu d'un transfert et d'une validation d'inventaire
//! - Idempotence : même `Idempotency-Key` séquentiel et concurrent sur vente et sortie + conflit `409`
//! - Transactional Outbox : écriture atomique + consommation via `PgOutboxConsumer` (`SKIP LOCKED`)
//! - Cloisonnement RBAC : Vendeur limité à ses dépôts, CUMP absent, remise ≤ 10 %, produit archivé bloqué
//! - Invariant global (`stock_levels == SUM(stock_movements)`) après `scripts/seed.sql` + opérations variées
//!   et `EXPLAIN ANALYZE` de `GET /stock/movements` (< 150 ms, usage d'index).

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertService, AnalyticsService, AppError, AuditService, AuthService, CatalogService,
    DomainEventOutboxConsumer, HealthService, PurchasingService, RequestContext, StockService,
    UnavailablePaymentStatusProvider,
};
use sunustock_infrastructure::{
    Argon2PasswordHasher, ImagePhotoProcessor, JwtTokenService, LocalDiskFileStorage,
    PgAlertRepository, PgAlertRuleRepository, PgAnalyticsRepository, PgAuditLogRepository,
    PgCategoryRepository, PgInventoryRepository, PgNotificationOutboxRepository, PgOutboxConsumer,
    PgProductRepository, PgPurchaseOrderRepository, PgPurchasingUnitOfWork, PgRecipientResolver,
    PgRefreshTokenRepository, PgStockRepository, PgStockUnitOfWork, PgSupplierRepository,
    PgTransferRepository, PgUserRepository, PgWarehouseAccessRepository, PostgresReadinessProbe,
    StockMidTxHook, SystemClock,
};
use sunustock_shared::{
    AuthTokensResponse, CreateUserRequest, InventorySessionDto, SaleDto, StockLevelListResponse,
    StockMovementListResponse, StockMutationResponse, TransferDto, TransferListResponse,
};
use tokio::sync::Barrier;
use tower::ServiceExt;
use uuid::Uuid;

const TEST_SECRET: &str = "sunustock-stock-integration-secret-key-at-least-64-characters-ok";

struct StockTestEnv {
    router: Router,
    admin_token: String,
    manager_token: String,
    seller_token: String,
    wh_a: Uuid,
    wh_b: Uuid,
    cat_id: Uuid,
    admin_id: Uuid,
}

fn build_stock_router(
    pool: &PgPool,
    transfer_hook: Option<StockMidTxHook>,
    inventory_hook: Option<StockMidTxHook>,
) -> Result<(Router, AuthService), Box<dyn std::error::Error>> {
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
    let catalog = CatalogService::new(
        Arc::new(PgCategoryRepository::new(pool.clone())),
        Arc::new(PgProductRepository::new(pool.clone())),
        Arc::new(PgWarehouseAccessRepository::new(pool.clone())),
        Arc::new(LocalDiskFileStorage::new(
            std::env::temp_dir().join("sunustock-stock-test-media"),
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
    let mut stock_uow = PgStockUnitOfWork::new(pool.clone());
    if let Some(hook) = transfer_hook {
        stock_uow = stock_uow.with_transfer_mid_tx_hook(hook);
    }
    if let Some(hook) = inventory_hook {
        stock_uow = stock_uow.with_inventory_validate_mid_tx_hook(hook);
    }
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

async fn setup_env_with_hooks(
    pool: &PgPool,
    transfer_hook: Option<StockMidTxHook>,
    inventory_hook: Option<StockMidTxHook>,
) -> Result<StockTestEnv, Box<dyn std::error::Error>> {
    let (router, auth) = build_stock_router(pool, transfer_hook, inventory_hook)?;
    let ctx = RequestContext {
        actor_ip: Some("127.0.0.1".to_owned()),
        ..RequestContext::default()
    };

    let admin_dto = auth
        .create_initial_admin("Admin Stock", "admin@sunustock.sn", "Casamance#2026!Strong")
        .await?;
    let admin_login = auth
        .login("admin@sunustock.sn", "Casamance#2026!Strong", &ctx)
        .await?;
    let admin_principal = auth.authenticate_bearer(&admin_login.access_token).await?;

    let _mgr = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Manager Stock".to_owned(),
                email: "manager@sunustock.sn".to_owned(),
                phone: None,
                password: "Ziguinchor#2026!Strong".to_owned(),
                role: "stock_manager".to_owned(),
            },
            &ctx,
        )
        .await?;
    let seller = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Vendeur Boucotte".to_owned(),
                email: "seller@sunustock.sn".to_owned(),
                phone: None,
                password: "Boucotte#2026!Strong".to_owned(),
                role: "seller".to_owned(),
            },
            &ctx,
        )
        .await?;

    let mgr_login = auth
        .login("manager@sunustock.sn", "Ziguinchor#2026!Strong", &ctx)
        .await?;
    let seller_login = auth
        .login("seller@sunustock.sn", "Boucotte#2026!Strong", &ctx)
        .await?;

    let wh_a = Uuid::now_v7();
    let wh_b = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO warehouses (id, code, name, warehouse_type) VALUES \
         ($1, 'MAG-BOUCOTTE', 'Magasin Principal Boucotte', 'main_store'), \
         ($2, 'ENT-TILENE', 'Entrepôt Tilène', 'warehouse')",
    )
    .bind(wh_a)
    .bind(wh_b)
    .execute(pool)
    .await?;

    // Vendeur affecté UNIQUEMENT au dépôt A (Boucotte)
    sqlx::query("INSERT INTO user_warehouses (user_id, warehouse_id) VALUES ($1, $2)")
        .bind(seller.id)
        .bind(wh_a)
        .execute(pool)
        .await?;

    let cat_id = Uuid::now_v7();
    sqlx::query("INSERT INTO categories (id, code, name) VALUES ($1, 'FAM-STK', 'Stock Test')")
        .bind(cat_id)
        .execute(pool)
        .await?;

    Ok(StockTestEnv {
        router,
        admin_token: admin_login.access_token,
        manager_token: mgr_login.access_token,
        seller_token: seller_login.access_token,
        wh_a,
        wh_b,
        cat_id,
        admin_id: admin_dto.id,
    })
}

async fn setup_env(pool: &PgPool) -> Result<StockTestEnv, Box<dyn std::error::Error>> {
    setup_env_with_hooks(pool, None, None).await
}

#[allow(clippy::too_many_arguments)]
async fn insert_product(
    pool: &PgPool,
    cat_id: Uuid,
    sku: &str,
    name: &str,
    is_perishable: bool,
    allow_fractional: bool,
    cump_centimes: i64,
    sale_price_centimes: i64,
    min_threshold_units: i64,
    is_archived: bool,
) -> Result<Uuid, Box<dyn std::error::Error>> {
    let pid = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO products ( \
            id, sku, name, category_id, unit, allow_fractional, \
            avg_purchase_price_centimes, sale_price_centimes, vat_rate_bps, \
            min_stock_threshold, is_perishable, is_archived \
         ) VALUES ($1, $2, $3, $4, 'unit', $5, $6, $7, 1800, $8, $9, $10)",
    )
    .bind(pid)
    .bind(sku)
    .bind(name)
    .bind(cat_id)
    .bind(allow_fractional)
    .bind(cump_centimes)
    .bind(sale_price_centimes)
    .bind(min_threshold_units)
    .bind(is_perishable)
    .bind(is_archived)
    .execute(pool)
    .await?;
    Ok(pid)
}

async fn seed_stock_with_reception(
    pool: &PgPool,
    actor_id: Uuid,
    product_id: Uuid,
    warehouse_id: Uuid,
    batch_id: Option<Uuid>,
    qty_millis: i64,
    unit_cost_centimes: i64,
) -> Result<(), Box<dyn std::error::Error>> {
    sqlx::query(
        "INSERT INTO stock_levels (product_id, warehouse_id, batch_id, quantity) \
         VALUES ($1, $2, $3, ($4::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3)) \
         ON CONFLICT (product_id, warehouse_id, batch_id) \
         DO UPDATE SET quantity = stock_levels.quantity + EXCLUDED.quantity",
    )
    .bind(product_id)
    .bind(warehouse_id)
    .bind(batch_id)
    .bind(qty_millis)
    .execute(pool)
    .await?;

    let bal: i64 = sqlx::query_scalar(
        "SELECT (quantity * 1000)::BIGINT FROM stock_levels \
         WHERE product_id = $1 AND warehouse_id = $2 AND batch_id IS NOT DISTINCT FROM $3",
    )
    .bind(product_id)
    .bind(warehouse_id)
    .bind(batch_id)
    .fetch_one(pool)
    .await?;

    sqlx::query(
        "INSERT INTO stock_movements ( \
            movement_type, quantity, unit_cost_centimes, balance_after, \
            product_id, warehouse_id, batch_id, reference_type, user_id \
         ) VALUES ( \
            'reception'::movement_type, ($1::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3), \
            $2, ($3::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3), \
            $4, $5, $6, 'test_init', $7 \
         )",
    )
    .bind(qty_millis)
    .bind(unit_cost_centimes)
    .bind(bal)
    .bind(product_id)
    .bind(warehouse_id)
    .bind(batch_id)
    .bind(actor_id)
    .execute(pool)
    .await?;
    Ok(())
}

async fn insert_batch(
    pool: &PgPool,
    product_id: Uuid,
    batch_number: &str,
    expiry_date: chrono::NaiveDate,
    received_millis: i64,
    unit_cost_centimes: i64,
) -> Result<Uuid, Box<dyn std::error::Error>> {
    let bid = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO product_batches (id, product_id, batch_number, expiry_date, received_quantity, unit_cost_centimes) \
         VALUES ($1, $2, $3, $4, ($5::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3), $6)",
    )
    .bind(bid)
    .bind(product_id)
    .bind(batch_number)
    .bind(expiry_date)
    .bind(received_millis)
    .bind(unit_cost_centimes)
    .execute(pool)
    .await?;
    Ok(bid)
}

async fn send_req(
    app: &Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
    idem_key: Option<&str>,
) -> Result<(StatusCode, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(key) = idem_key {
        builder = builder.header("idempotency-key", key);
    }
    let req = if let Some(val) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&val)?))?
    } else {
        builder.body(Body::empty())?
    };

    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = resp.into_body().collect().await?.to_bytes();
    let text = String::from_utf8(bytes.to_vec())?;
    Ok((status, text))
}

async fn assert_global_stock_equals_movements(
    pool: &PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let mismatches: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ( \
            SELECT product_id, warehouse_id, batch_id, quantity FROM stock_levels \
         ) sl FULL OUTER JOIN ( \
            SELECT product_id, warehouse_id, batch_id, SUM(quantity) AS sum_qty \
            FROM stock_movements GROUP BY 1, 2, 3 \
         ) sm ON sl.product_id = sm.product_id \
             AND sl.warehouse_id = sm.warehouse_id \
             AND sl.batch_id IS NOT DISTINCT FROM sm.batch_id \
         WHERE COALESCE(sl.quantity, 0) <> COALESCE(sm.sum_qty, 0)",
    )
    .fetch_one(pool)
    .await?;
    assert_eq!(
        mismatches, 0,
        "Invariant global violé : stock_levels != SUM(stock_movements)"
    );

    let negatives: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stock_levels WHERE quantity < 0")
        .fetch_one(pool)
        .await?;
    assert_eq!(negatives, 0, "Aucun niveau de stock ne peut être négatif");
    Ok(())
}

// =============================================================================
// 1. Concurrence : 50 ventes du dernier article & 200 ventes sur stock de 100
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn fifty_concurrent_sales_of_last_item_yield_exactly_one_success_and_zero_stock(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let pid = insert_product(
        &pool,
        env.cat_id,
        "CONC-LAST-1",
        "Dernier Sac de Ciment",
        false,
        false,
        400_000,
        465_000,
        5,
        false,
    )
    .await?;
    seed_stock_with_reception(&pool, env.admin_id, pid, env.wh_a, None, 1_000, 400_000).await?;

    let barrier = Arc::new(Barrier::new(50));
    let mut handles = Vec::with_capacity(50);
    for _ in 0..50 {
        let app = env.router.clone();
        let tok = env.seller_token.clone();
        let wh = env.wh_a;
        let b = barrier.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            let (st, _) = send_req(
                &app,
                Method::POST,
                "/api/v1/stock/sales",
                &tok,
                Some(json!({
                    "warehouse_id": wh,
                    "payment_method": "cash",
                    "lines": [{ "product_id": pid, "quantity_millis": 1000 }]
                })),
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok::<StatusCode, String>(st)
        }));
    }

    let mut created = 0usize;
    let mut conflicts = 0usize;
    for h in handles {
        let st = h.await??;
        match st {
            StatusCode::CREATED => created += 1,
            StatusCode::CONFLICT => conflicts += 1,
            other => return Err(format!("statut HTTP inattendu sous concurrence: {other}").into()),
        }
    }

    assert_eq!(created, 1, "Exactement 1 vente sur 50 doit réussir");
    assert_eq!(conflicts, 49, "Les 49 autres doivent recevoir 409 Conflict");

    let final_qty: i64 = sqlx::query_scalar(
        "SELECT (quantity * 1000)::BIGINT FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
    )
    .bind(pid)
    .bind(env.wh_a)
    .fetch_one(&pool)
    .await?;
    assert_eq!(final_qty, 0);
    assert_global_stock_equals_movements(&pool).await?;
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn two_hundred_concurrent_sales_on_stock_100_yield_exactly_100_successes(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let pid = insert_product(
        &pool,
        env.cat_id,
        "CONC-200",
        "Fer à béton 12mm",
        false,
        false,
        300_000,
        390_000,
        10,
        false,
    )
    .await?;
    seed_stock_with_reception(&pool, env.admin_id, pid, env.wh_a, None, 100_000, 300_000).await?;

    let barrier = Arc::new(Barrier::new(200));
    let mut handles = Vec::with_capacity(200);
    for _ in 0..200 {
        let app = env.router.clone();
        let tok = env.seller_token.clone();
        let wh = env.wh_a;
        let b = barrier.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            let (st, body) = send_req(
                &app,
                Method::POST,
                "/api/v1/stock/sales",
                &tok,
                Some(json!({
                    "warehouse_id": wh,
                    "payment_method": "wave",
                    "lines": [{ "product_id": pid, "quantity_millis": 1000 }]
                })),
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok::<(StatusCode, String), String>((st, body))
        }));
    }

    let mut created = 0usize;
    let mut conflicts = 0usize;
    for h in handles {
        let (st, body) = h.await??;
        match st {
            StatusCode::CREATED => created += 1,
            StatusCode::CONFLICT => conflicts += 1,
            other => {
                return Err(format!(
                    "statut HTTP inattendu sur 200 ventes concurrentes: {other} ({body})"
                )
                .into());
            }
        }
    }

    assert_eq!(
        created, 100,
        "Exactement 100 ventes sur 200 doivent réussir"
    );
    assert_eq!(conflicts, 100, "Exactement 100 ventes doivent recevoir 409");

    let final_qty: i64 = sqlx::query_scalar(
        "SELECT (quantity * 1000)::BIGINT FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
    )
    .bind(pid)
    .bind(env.wh_a)
    .fetch_one(&pool)
    .await?;
    assert_eq!(final_qty, 0);
    assert_global_stock_equals_movements(&pool).await?;
    Ok(())
}

// =============================================================================
// 2. Non-deadlock : transferts croisés simultanés A -> B et B -> A
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn crossed_transfers_a_to_b_and_b_to_a_simultaneously_zero_deadlock(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let p1 = insert_product(
        &pool,
        env.cat_id,
        "XTRF-01",
        "Produit Croisé 1",
        false,
        false,
        100_000,
        150_000,
        5,
        false,
    )
    .await?;
    let p2 = insert_product(
        &pool,
        env.cat_id,
        "XTRF-02",
        "Produit Croisé 2",
        false,
        false,
        100_000,
        150_000,
        5,
        false,
    )
    .await?;

    // Stock initial dans A et B pour P1 et P2
    for pid in [p1, p2] {
        seed_stock_with_reception(&pool, env.admin_id, pid, env.wh_a, None, 100_000, 100_000)
            .await?;
        seed_stock_with_reception(&pool, env.admin_id, pid, env.wh_b, None, 100_000, 100_000)
            .await?;
    }

    // 20 tâches concurrentes : 10 transferts A->B sur [p1, p2] et 10 transferts B->A sur [p2, p1] + réception immédiate
    let barrier = Arc::new(Barrier::new(20));
    let mut handles = Vec::with_capacity(20);
    for i in 0..20 {
        let app = env.router.clone();
        let tok = env.manager_token.clone();
        let (src, dst, first_p, second_p) = if i % 2 == 0 {
            (env.wh_a, env.wh_b, p1, p2)
        } else {
            (env.wh_b, env.wh_a, p2, p1)
        };
        let b = barrier.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            let (st, body) = send_req(
                &app,
                Method::POST,
                "/api/v1/transfers",
                &tok,
                Some(json!({
                    "source_warehouse_id": src,
                    "destination_warehouse_id": dst,
                    "notes": format!("Transfert croisé #{i}"),
                    "lines": [
                        { "product_id": first_p, "quantity_millis": 2000 },
                        { "product_id": second_p, "quantity_millis": 2000 }
                    ]
                })),
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
            if st != StatusCode::CREATED {
                return Err(format!("create_transfer #{i} échoué: {st} {body}"));
            }
            let trf: TransferDto = serde_json::from_str(&body).map_err(|e| e.to_string())?;
            let (st_rec, body_rec) = send_req(
                &app,
                Method::POST,
                &format!("/api/v1/transfers/{}/receive", trf.id),
                &tok,
                Some(json!({ "notes": "Réception croisée OK" })),
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
            if st_rec != StatusCode::OK {
                return Err(format!("receive_transfer #{i} échoué: {st_rec} {body_rec}"));
            }
            Ok::<(), String>(())
        }));
    }

    for h in handles {
        h.await??;
    }

    // 10×2000 de A->B et 10×2000 de B->A se compensent exactement : chaque dépôt revient à 100_000
    for pid in [p1, p2] {
        for wh in [env.wh_a, env.wh_b] {
            let qty: i64 = sqlx::query_scalar(
                "SELECT (quantity * 1000)::BIGINT FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
            )
            .bind(pid)
            .bind(wh)
            .fetch_one(&pool)
            .await?;
            assert_eq!(qty, 100_000);
        }
    }
    assert_global_stock_equals_movements(&pool).await?;
    Ok(())
}

// =============================================================================
// 3. FEFO : 3 lots + lot périmé exclu (vente) + lot périmé détruit (casse)
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn fefo_consumes_earliest_lot_first_and_excludes_expired_batch(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let today = Utc::now().date_naive();
    let pid = insert_product(
        &pool,
        env.cat_id,
        "FEFO-COL-01",
        "Colle Néoprène Périssable",
        true,
        false,
        220_000,
        300_000,
        5,
        false,
    )
    .await?;

    let lot_exp = insert_batch(
        &pool,
        pid,
        "LOT-EXP-01",
        today - Duration::days(3),
        10_000,
        220_000,
    )
    .await?;
    let lot_1 = insert_batch(
        &pool,
        pid,
        "LOT-J10",
        today + Duration::days(10),
        3_000,
        220_000,
    )
    .await?;
    let lot_2 = insert_batch(
        &pool,
        pid,
        "LOT-J30",
        today + Duration::days(30),
        4_000,
        220_000,
    )
    .await?;
    let lot_3 = insert_batch(
        &pool,
        pid,
        "LOT-J90",
        today + Duration::days(90),
        5_000,
        220_000,
    )
    .await?;

    // Insertion volontairement dans le désordre
    seed_stock_with_reception(
        &pool,
        env.admin_id,
        pid,
        env.wh_a,
        Some(lot_3),
        5_000,
        220_000,
    )
    .await?;
    seed_stock_with_reception(
        &pool,
        env.admin_id,
        pid,
        env.wh_a,
        Some(lot_exp),
        10_000,
        220_000,
    )
    .await?;
    seed_stock_with_reception(
        &pool,
        env.admin_id,
        pid,
        env.wh_a,
        Some(lot_2),
        4_000,
        220_000,
    )
    .await?;
    seed_stock_with_reception(
        &pool,
        env.admin_id,
        pid,
        env.wh_a,
        Some(lot_1),
        3_000,
        220_000,
    )
    .await?;

    // Vente de 6 unités -> doit consommer 3 sur LOT-J10 puis 3 sur LOT-J30 (jamais LOT-EXP-01)
    let (st, body) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.seller_token,
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": pid, "quantity_millis": 6000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED, "body={body}");
    let sale: SaleDto = serde_json::from_str(&body)?;
    assert_eq!(sale.lines[0].allocations.len(), 2);
    assert_eq!(sale.lines[0].allocations[0].batch_id, Some(lot_1));
    assert_eq!(sale.lines[0].allocations[0].quantity_millis, 3_000);
    assert_eq!(sale.lines[0].allocations[1].batch_id, Some(lot_2));
    assert_eq!(sale.lines[0].allocations[1].quantity_millis, 3_000);

    // Il reste 1 sur LOT-J30 + 5 sur LOT-J90 = 6 valides (+ 10 périmés) -> vente de 7 refusée 409 !
    let (st_insuff, body_insuff) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.seller_token,
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": pid, "quantity_millis": 7000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_insuff, StatusCode::CONFLICT, "body={body_insuff}");
    assert!(body_insuff.contains("6000") && body_insuff.contains("10000"));

    // La mise au rebut (breakage) du lot périmé LOT-EXP-01 EST autorisée pour le Gestionnaire
    let (st_brk, body_brk) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/outputs",
        &env.manager_token,
        Some(json!({
            "product_id": pid,
            "warehouse_id": env.wh_a,
            "batch_id": lot_exp,
            "output_type": "breakage",
            "quantity_millis": 10000,
            "reason": "perime",
            "comment": "Destruction réglementaire du lot expiré LOT-EXP-01"
        })),
        None,
    )
    .await?;
    assert_eq!(st_brk, StatusCode::CREATED, "body={body_brk}");
    assert_global_stock_equals_movements(&pool).await?;
    Ok(())
}

// =============================================================================
// 4. Atomicité : panne au milieu d'un transfert ET d'une validation d'inventaire
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn atomicity_rollback_mid_transfer_and_mid_inventory_validation_leaves_zero_trace(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let failing_hook: StockMidTxHook = Arc::new(|| {
        Err(AppError::Internal(
            "panne simulée au milieu de la transaction".to_owned(),
        ))
    });
    let env = setup_env_with_hooks(&pool, Some(failing_hook.clone()), Some(failing_hook)).await?;

    let p1 = insert_product(
        &pool,
        env.cat_id,
        "ATOM-01",
        "Article Atomique 1",
        false,
        false,
        100_000,
        150_000,
        2,
        false,
    )
    .await?;
    let p2 = insert_product(
        &pool,
        env.cat_id,
        "ATOM-02",
        "Article Atomique 2",
        false,
        false,
        100_000,
        150_000,
        2,
        false,
    )
    .await?;
    seed_stock_with_reception(&pool, env.admin_id, p1, env.wh_a, None, 20_000, 100_000).await?;
    seed_stock_with_reception(&pool, env.admin_id, p2, env.wh_a, None, 20_000, 100_000).await?;

    let outbox = PgOutboxConsumer::new(pool.clone());
    assert_eq!(outbox.count_pending().await?, 0);

    // 1. Transfert 2 lignes qui échoue après ligne 1 -> rollback total (0 mouvement, 0 transfert, 0 outbox)
    let (st_trf, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/transfers",
        &env.manager_token,
        Some(json!({
            "source_warehouse_id": env.wh_a,
            "destination_warehouse_id": env.wh_b,
            "lines": [
                { "product_id": p1, "quantity_millis": 5000 },
                { "product_id": p2, "quantity_millis": 5000 }
            ]
        })),
        None,
    )
    .await?;
    assert_eq!(st_trf, StatusCode::INTERNAL_SERVER_ERROR);

    let trf_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM transfers")
        .fetch_one(&pool)
        .await?;
    assert_eq!(trf_count, 0, "Aucun transfert partiel ne doit subsister");
    assert_eq!(
        outbox.count_pending().await?,
        0,
        "Aucun événement outbox sur rollback"
    );

    // 2. Inventaire 2 lignes qui échoue après ajustement ligne 1 -> rollback total
    let (st_open, body_open) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/inventories",
        &env.manager_token,
        Some(json!({ "warehouse_id": env.wh_a, "notes": "Test atomicité" })),
        None,
    )
    .await?;
    assert_eq!(st_open, StatusCode::CREATED);
    let session: InventorySessionDto = serde_json::from_str(&body_open)?;

    let (st_cnt, _) = send_req(
        &env.router,
        Method::PUT,
        &format!("/api/v1/inventories/{}/counts", session.id),
        &env.manager_token,
        Some(json!({
            "lines": [
                { "product_id": p1, "counted_quantity_millis": 18000 },
                { "product_id": p2, "counted_quantity_millis": 22000 }
            ]
        })),
        None,
    )
    .await?;
    assert_eq!(st_cnt, StatusCode::OK);

    let (st_val, _) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/inventories/{}/validate", session.id),
        &env.manager_token,
        Some(json!({})),
        None,
    )
    .await?;
    assert_eq!(st_val, StatusCode::INTERNAL_SERVER_ERROR);

    // Session toujours 'counting', stocks inchangés à 20_000, 0 événement outbox !
    let (st_get, body_get) = send_req(
        &env.router,
        Method::GET,
        &format!("/api/v1/inventories/{}", session.id),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st_get, StatusCode::OK);
    let after: InventorySessionDto = serde_json::from_str(&body_get)?;
    assert_eq!(after.status, "counting");
    assert_eq!(outbox.count_pending().await?, 0);

    for pid in [p1, p2] {
        let q: i64 = sqlx::query_scalar(
            "SELECT (quantity * 1000)::BIGINT FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
        )
        .bind(pid)
        .bind(env.wh_a)
        .fetch_one(&pool)
        .await?;
        assert_eq!(q, 20_000);
    }
    assert_global_stock_equals_movements(&pool).await?;
    Ok(())
}

// =============================================================================
// 5. Idempotence (ventes & sorties : séquentiel, concurrent, payload différent)
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn idempotency_key_on_sales_and_outputs_prevents_duplicates_and_rejects_mismatch(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let pid = insert_product(
        &pool,
        env.cat_id,
        "IDEM-01",
        "Produit Idempotence",
        false,
        false,
        100_000,
        150_000,
        5,
        false,
    )
    .await?;
    seed_stock_with_reception(&pool, env.admin_id, pid, env.wh_a, None, 50_000, 100_000).await?;

    let sale_payload = json!({
        "warehouse_id": env.wh_a,
        "payment_method": "cash",
        "lines": [{ "product_id": pid, "quantity_millis": 3000 }]
    });

    // 10 requêtes concurrentes avec la MÊME Idempotency-Key -> 1 seule vente et réponses identiques
    let barrier = Arc::new(Barrier::new(10));
    let mut handles = Vec::with_capacity(10);
    for _ in 0..10 {
        let app = env.router.clone();
        let tok = env.seller_token.clone();
        let payload = sale_payload.clone();
        let b = barrier.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            send_req(
                &app,
                Method::POST,
                "/api/v1/stock/sales",
                &tok,
                Some(payload),
                Some("pwa-sale-key-001"),
            )
            .await
            .map_err(|e| e.to_string())
        }));
    }

    let mut sale_ids = HashSet::new();
    let mut receipts = HashSet::new();
    for h in handles {
        let (st, body) = h.await??;
        assert_eq!(st, StatusCode::CREATED, "body={body}");
        let dto: SaleDto = serde_json::from_str(&body)?;
        sale_ids.insert(dto.id);
        receipts.insert(dto.receipt_number);
    }
    assert_eq!(sale_ids.len(), 1, "Un seul SaleId doit avoir été créé");
    assert_eq!(receipts.len(), 1, "Un seul reçu doit avoir été émis");

    // Même clé avec un payload différent -> 409 Conflict
    let (st_diff, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.seller_token,
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": pid, "quantity_millis": 4000 }]
        })),
        Some("pwa-sale-key-001"),
    )
    .await?;
    assert_eq!(st_diff, StatusCode::CONFLICT);

    // Même Idempotency-Key deux fois sur POST /stock/outputs -> 1 seul mouvement
    let output_payload = json!({
        "product_id": pid,
        "warehouse_id": env.wh_a,
        "output_type": "theft",
        "quantity_millis": 2000,
        "reason": "vol_rayon",
        "comment": "2 articles manquants constatés en caisse"
    });
    let (st_o1, body_o1) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/outputs",
        &env.manager_token,
        Some(output_payload.clone()),
        Some("output-idem-001"),
    )
    .await?;
    let (st_o2, body_o2) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/outputs",
        &env.manager_token,
        Some(output_payload),
        Some("output-idem-001"),
    )
    .await?;
    assert_eq!(st_o1, StatusCode::CREATED);
    assert_eq!(st_o2, StatusCode::CREATED);
    assert_eq!(body_o1, body_o2);

    // Stock final : 50 - 3 (vente unique) - 2 (vol unique) = 45
    let final_qty: i64 = sqlx::query_scalar(
        "SELECT (quantity * 1000)::BIGINT FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
    )
    .bind(pid)
    .bind(env.wh_a)
    .fetch_one(&pool)
    .await?;
    assert_eq!(final_qty, 45_000);
    assert_global_stock_equals_movements(&pool).await?;
    Ok(())
}

// =============================================================================
// 6. Transactional Outbox : StockChanged, StockBelowThreshold, LotNearExpiry
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn transactional_outbox_writes_events_atomically_and_test_consumer_claims_them(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let today = Utc::now().date_naive();
    let pid = insert_product(
        &pool,
        env.cat_id,
        "OUTBOX-01",
        "Mastic J-5",
        true,
        false,
        200_000,
        280_000,
        5, // seuil = 5 unités
        false,
    )
    .await?;
    let lot_near = insert_batch(
        &pool,
        pid,
        "LOT-J5",
        today + Duration::days(5),
        8_000,
        200_000,
    )
    .await?;
    seed_stock_with_reception(
        &pool,
        env.admin_id,
        pid,
        env.wh_a,
        Some(lot_near),
        8_000,
        200_000,
    )
    .await?;

    let consumer = PgOutboxConsumer::new(pool.clone());
    assert_eq!(consumer.count_pending().await?, 0);

    // Vente qui échoue (stock insuffisant 10 > 8) -> 0 événement dans l'outbox
    let (st_fail, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.seller_token,
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": pid, "quantity_millis": 10000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_fail, StatusCode::CONFLICT);
    assert_eq!(consumer.count_pending().await?, 0);

    // Vente valide de 4 unités -> reste 4 (<= seuil 5) sur lot J+5 -> 3 types d'événements publiés !
    let (st_ok, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.seller_token,
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": pid, "quantity_millis": 4000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_ok, StatusCode::CREATED);

    assert!(consumer.count_pending().await? >= 3);
    let claimed = consumer.claim_and_mark_published(50).await?;
    let types: HashSet<String> = claimed.iter().map(|e| e.event_type.clone()).collect();
    assert!(types.contains("stock.changed"));
    assert!(types.contains("stock.below_threshold"));
    assert!(types.contains("stock.lot_near_expiry"));
    assert_eq!(consumer.count_pending().await?, 0);
    Ok(())
}

// =============================================================================
// 7. Cloisonnement RBAC Vendeur, masquage CUMP, remises & produit archivé
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn rbac_seller_warehouse_isolation_cump_hidden_discount_limit_and_archived_product(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let p_active = insert_product(
        &pool,
        env.cat_id,
        "RBAC-ACT",
        "Produit Actif",
        false,
        false,
        400_000,
        500_000,
        5,
        false,
    )
    .await?;
    let p_arch = insert_product(
        &pool,
        env.cat_id,
        "RBAC-ARCH",
        "Produit Archivé",
        false,
        false,
        400_000,
        500_000,
        5,
        true,
    )
    .await?;
    seed_stock_with_reception(
        &pool,
        env.admin_id,
        p_active,
        env.wh_a,
        None,
        20_000,
        400_000,
    )
    .await?;
    seed_stock_with_reception(
        &pool,
        env.admin_id,
        p_active,
        env.wh_b,
        None,
        30_000,
        400_000,
    )
    .await?;
    seed_stock_with_reception(&pool, env.admin_id, p_arch, env.wh_a, None, 10_000, 400_000).await?;

    // 1. GET /stock/levels par Vendeur -> uniquement wh_a, ZERO champ CUMP ou valeur
    let (st_lvl, body_lvl) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/stock/levels",
        &env.seller_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st_lvl, StatusCode::OK);
    assert!(!body_lvl.contains("avg_purchase_price_centimes"));
    assert!(!body_lvl.contains("stock_value_centimes"));
    let levels: StockLevelListResponse = serde_json::from_str(&body_lvl)?;
    assert_eq!(levels.total, 1);
    assert_eq!(levels.items[0].warehouse_id, env.wh_a);

    // 2. GET /stock/levels?warehouse_id=wh_b par Vendeur -> 403
    let (st_forb_wh, _) = send_req(
        &env.router,
        Method::GET,
        &format!("/api/v1/stock/levels?warehouse_id={}", env.wh_b),
        &env.seller_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st_forb_wh, StatusCode::FORBIDDEN);

    // 3. POST /stock/sales sur wh_b par Vendeur -> 403
    let (st_forb_sale, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.seller_token,
        Some(json!({
            "warehouse_id": env.wh_b,
            "payment_method": "cash",
            "lines": [{ "product_id": p_active, "quantity_millis": 1000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_forb_sale, StatusCode::FORBIDDEN);

    // 4. Vendeur remise 15 % -> 403 ; Gestionnaire remise 30 % (net 3500 < CUMP 4000) -> 201 + below_cump_warning
    let (st_disc_forb, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.seller_token,
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": p_active, "quantity_millis": 1000, "discount_bps": 1500 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_disc_forb, StatusCode::FORBIDDEN);

    let (st_mgr_disc, body_mgr_disc) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.manager_token,
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "card",
            "lines": [{ "product_id": p_active, "quantity_millis": 1000, "discount_bps": 3000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_mgr_disc, StatusCode::CREATED);
    let mgr_sale: SaleDto = serde_json::from_str(&body_mgr_disc)?;
    assert_eq!(mgr_sale.lines[0].below_cump_warning, Some(true));

    // 5. Vendeur refusé 403 sur movements, outputs, adjustments, transfers, inventories
    for (method, path, payload) in [
        (Method::GET, "/api/v1/stock/movements", None),
        (
            Method::POST,
            "/api/v1/stock/outputs",
            Some(json!({
                "product_id": p_active, "warehouse_id": env.wh_a,
                "output_type": "breakage", "quantity_millis": 1000,
                "reason": "casse", "comment": "Test refus vendeur"
            })),
        ),
        (
            Method::POST,
            "/api/v1/stock/adjustments",
            Some(json!({
                "product_id": p_active, "warehouse_id": env.wh_a,
                "quantity_delta_millis": 1000, "reason": "Test refus vendeur"
            })),
        ),
        (Method::GET, "/api/v1/transfers", None),
        (
            Method::POST,
            "/api/v1/inventories",
            Some(json!({ "warehouse_id": env.wh_a })),
        ),
    ] {
        let (st, _) = send_req(&env.router, method, path, &env.seller_token, payload, None).await?;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "Vendeur doit être refusé sur {path}"
        );
    }

    // 6. Produit archivé interdit à tout mouvement -> 409 Conflict
    let (st_arch, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.admin_token,
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": p_arch, "quantity_millis": 1000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_arch, StatusCode::CONFLICT);
    Ok(())
}

// =============================================================================
// 8. Scénario complet sur seed 3 mois + EXPLAIN ANALYZE < 150 ms + Invariant global
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
#[allow(clippy::too_many_lines)]
async fn full_lifecycle_seed_explain_analyze_and_global_stock_movements_invariant(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    // Charge le seed réaliste 3 mois (150 produits, 753 mouvements, 2 dépôts Ziguinchor)
    let seed_sql = include_str!("../../../scripts/seed.sql");
    sqlx::raw_sql(seed_sql).execute(&pool).await?;
    sqlx::query("ANALYZE stock_movements, stock_levels, product_batches, products")
        .execute(&pool)
        .await?;

    let (router, _) = build_stock_router(&pool, None, None)?;

    // Login Gestionnaire & Admin depuis le seed (déclenche aussi migration transparente Argon2id)
    let (_, mgr_body) = send_req(
        &router,
        Method::POST,
        "/api/v1/auth/login",
        "",
        Some(json!({ "email": "gestionnaire@sunustock.sn", "password": "GestSunuStock#2026" })),
        None,
    )
    .await?;
    let mgr_tokens: AuthTokensResponse = serde_json::from_str(&mgr_body)?;
    let mgr_tok = mgr_tokens.access_token;

    let wh_store = Uuid::parse_str("01930000-0000-7000-8100-000000000001")?;
    let wh_depot = Uuid::parse_str("01930000-0000-7000-8100-000000000002")?;
    let prod_ciment = Uuid::parse_str("01930000-0000-7000-8400-000000000001")?;
    let prod_colle = Uuid::parse_str("01930000-0000-7000-8400-000000000091")?;

    // 1. EXPLAIN ANALYZE de GET /stock/movements sur le seed 3 mois : index utilisé + < 150 ms
    let t0 = Instant::now();
    let explain_rows = sqlx::query(
        "EXPLAIN (ANALYZE, BUFFERS) \
         SELECT sm.id, sm.movement_type, sm.quantity, sm.occurred_at \
         FROM stock_movements sm \
         JOIN products p ON p.id = sm.product_id \
         JOIN warehouses w ON w.id = sm.warehouse_id \
         LEFT JOIN product_batches pb ON pb.id = sm.batch_id \
         ORDER BY sm.occurred_at DESC, sm.id DESC \
         LIMIT 26",
    )
    .fetch_all(&pool)
    .await?;
    let explain_elapsed = t0.elapsed();
    let plan: String = explain_rows
        .iter()
        .map(|r| r.get::<String, _>(0))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        plan.contains("idx_stock_movements_occurred_id"),
        "L'index keyset idx_stock_movements_occurred_id doit être utilisé:\n{plan}"
    );
    let exec_line = plan
        .lines()
        .find(|l| l.contains("Execution Time:"))
        .ok_or("Execution Time absent du plan EXPLAIN ANALYZE")?;
    let exec_ms: f64 = exec_line
        .split("Execution Time:")
        .nth(1)
        .and_then(|s| s.trim().split(' ').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(999.0);
    assert!(
        exec_ms < 150.0,
        "La requête PostgreSQL doit s'exécuter en < 150 ms (observé={exec_ms} ms)\n{plan}"
    );
    assert!(
        explain_elapsed.as_millis() < 1_000,
        "L'exécution complète côté client doit rester < 1000 ms (observé={explain_elapsed:?})"
    );

    // 2. Vente + Casse + Ajustement positif & négatif
    let (st_s, _) = send_req(
        &router,
        Method::POST,
        "/api/v1/stock/sales",
        &mgr_tok,
        Some(json!({
            "warehouse_id": wh_store,
            "payment_method": "cash",
            "lines": [
                { "product_id": prod_ciment, "quantity_millis": 2000 },
                { "product_id": prod_colle, "quantity_millis": 1000 }
            ]
        })),
        Some("seed-scenario-sale-1"),
    )
    .await?;
    assert_eq!(st_s, StatusCode::CREATED);

    let (st_out, _) = send_req(
        &router,
        Method::POST,
        "/api/v1/stock/outputs",
        &mgr_tok,
        Some(json!({
            "product_id": prod_ciment,
            "warehouse_id": wh_store,
            "output_type": "breakage",
            "quantity_millis": 1000,
            "reason": "casse_rayon",
            "comment": "Sac percé pendant le rangement magasin"
        })),
        Some("seed-scenario-out-1"),
    )
    .await?;
    assert_eq!(st_out, StatusCode::CREATED);

    let (st_adj, body_adj) = send_req(
        &router,
        Method::POST,
        "/api/v1/stock/adjustments",
        &mgr_tok,
        Some(json!({
            "product_id": prod_ciment,
            "warehouse_id": wh_depot,
            "quantity_delta_millis": 5000,
            "reason": "Régularisation comptage réserve Tilène"
        })),
        None,
    )
    .await?;
    assert_eq!(st_adj, StatusCode::CREATED, "body={body_adj}");
    let adj_res: StockMutationResponse = serde_json::from_str(&body_adj)?;
    assert_eq!(adj_res.total_signed_quantity_millis, 5_000);

    // 3. Transfert périssable Tilène -> Boucotte avec conservation du lot + réception + 2e transfert annulé
    let (st_t1, body_t1) = send_req(
        &router,
        Method::POST,
        "/api/v1/transfers",
        &mgr_tok,
        Some(json!({
            "source_warehouse_id": wh_depot,
            "destination_warehouse_id": wh_store,
            "notes": "Réappro colle Boucotte",
            "lines": [{ "product_id": prod_colle, "quantity_millis": 5000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_t1, StatusCode::CREATED, "body={body_t1}");
    let trf1: TransferDto = serde_json::from_str(&body_t1)?;
    assert_eq!(trf1.status, "in_transit");
    let preserved_batch_id = trf1.lines[0].batch_id;
    assert!(
        preserved_batch_id.is_some(),
        "Le lot périssable doit être conservé en transit"
    );

    let (st_rec, body_rec) = send_req(
        &router,
        Method::POST,
        &format!("/api/v1/transfers/{}/receive", trf1.id),
        &mgr_tok,
        Some(json!({ "notes": "Colis conforme" })),
        None,
    )
    .await?;
    assert_eq!(st_rec, StatusCode::OK, "body={body_rec}");
    let trf1_rec: TransferDto = serde_json::from_str(&body_rec)?;
    assert_eq!(trf1_rec.status, "received");
    assert_eq!(trf1_rec.lines[0].batch_id, preserved_batch_id);

    // Transition illégale : annuler un transfert déjà reçu -> 409
    let (st_bad_cancel, _) = send_req(
        &router,
        Method::POST,
        &format!("/api/v1/transfers/{}/cancel", trf1.id),
        &mgr_tok,
        Some(json!({ "reason": "Tentative annulation après réception" })),
        None,
    )
    .await?;
    assert_eq!(st_bad_cancel, StatusCode::CONFLICT);

    // Second transfert annulé en transit -> recrédite la source
    let (st_t2, body_t2) = send_req(
        &router,
        Method::POST,
        "/api/v1/transfers",
        &mgr_tok,
        Some(json!({
            "source_warehouse_id": wh_depot,
            "destination_warehouse_id": wh_store,
            "lines": [{ "product_id": prod_ciment, "quantity_millis": 4000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_t2, StatusCode::CREATED);
    let trf2: TransferDto = serde_json::from_str(&body_t2)?;
    let (st_c2, body_c2) = send_req(
        &router,
        Method::POST,
        &format!("/api/v1/transfers/{}/cancel", trf2.id),
        &mgr_tok,
        Some(json!({ "reason": "Camion indisponible aujourd'hui" })),
        None,
    )
    .await?;
    assert_eq!(st_c2, StatusCode::OK, "body={body_c2}");
    let trf2_canc: TransferDto = serde_json::from_str(&body_c2)?;
    assert_eq!(trf2_canc.status, "cancelled");

    let (st_list_trf, body_list_trf) = send_req(
        &router,
        Method::GET,
        "/api/v1/transfers",
        &mgr_tok,
        None,
        None,
    )
    .await?;
    assert_eq!(st_list_trf, StatusCode::OK);
    let trf_list: TransferListResponse = serde_json::from_str(&body_list_trf)?;
    assert!(trf_list.total >= 3);

    // 4. Inventaire physique complet (ouverture, comptage avec écart, valorisation CUMP, validation)
    let (st_inv_open, body_inv_open) = send_req(
        &router,
        Method::POST,
        "/api/v1/inventories",
        &mgr_tok,
        Some(json!({ "warehouse_id": wh_store, "notes": "Inventaire mensuel Boucotte" })),
        None,
    )
    .await?;
    assert_eq!(st_inv_open, StatusCode::CREATED);
    let inv: InventorySessionDto = serde_json::from_str(&body_inv_open)?;

    // Une 2e session ouverte simultanément sur le même dépôt -> 409 Conflict
    let (st_dup_inv, _) = send_req(
        &router,
        Method::POST,
        "/api/v1/inventories",
        &mgr_tok,
        Some(json!({ "warehouse_id": wh_store })),
        None,
    )
    .await?;
    assert_eq!(st_dup_inv, StatusCode::CONFLICT);

    let (st_cnt, body_cnt) = send_req(
        &router,
        Method::PUT,
        &format!("/api/v1/inventories/{}/counts", inv.id),
        &mgr_tok,
        Some(json!({
            "lines": [{
                "product_id": prod_ciment,
                "counted_quantity_millis": 10000,
                "reason": "Comptage physique sacs de ciment"
            }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_cnt, StatusCode::OK, "body={body_cnt}");
    let inv_cnt: InventorySessionDto = serde_json::from_str(&body_cnt)?;
    assert_eq!(inv_cnt.status, "counting");
    assert_ne!(inv_cnt.total_variance_value_centimes, 0);

    let (st_val, body_val) = send_req(
        &router,
        Method::POST,
        &format!("/api/v1/inventories/{}/validate", inv.id),
        &mgr_tok,
        Some(json!({ "notes": "Validation officielle" })),
        None,
    )
    .await?;
    assert_eq!(st_val, StatusCode::OK, "body={body_val}");
    let inv_val: InventorySessionDto = serde_json::from_str(&body_val)?;
    assert_eq!(inv_val.status, "validated");

    // 5. Pagination complète par curseur de GET /stock/movements (zéro doublon, tri strict)
    let mut seen_ids = HashSet::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0usize;
    loop {
        let uri = match &cursor {
            Some(c) => format!("/api/v1/stock/movements?limit=100&cursor={c}"),
            None => "/api/v1/stock/movements?limit=100".to_owned(),
        };
        let (st_m, body_m) = send_req(&router, Method::GET, &uri, &mgr_tok, None, None).await?;
        assert_eq!(st_m, StatusCode::OK);
        let page: StockMovementListResponse = serde_json::from_str(&body_m)?;
        pages += 1;
        for m in &page.items {
            assert!(
                seen_ids.insert(m.id),
                "Doublon détecté dans la pagination curseur"
            );
        }
        if !page.has_more {
            break;
        }
        cursor = page.next_cursor;
        assert!(cursor.is_some());
    }
    assert!(pages >= 8 && seen_ids.len() > 750);

    // 6. Invariant global final : stock_levels == SUM(stock_movements) partout + audit_log valide !
    assert_global_stock_equals_movements(&pool).await?;
    let chain_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok, "Chaîne SHA-256 audit_log intacte");
    Ok(())
}

// =============================================================================
// 10. Ajustements (+/- et périssable), annulations transfert & inventaire,
//     filtres levels/movements, fractions et documentation OpenAPI
// =============================================================================

async fn stock_qty(
    pool: &PgPool,
    product_id: Uuid,
    warehouse_id: Uuid,
) -> Result<i64, Box<dyn std::error::Error>> {
    let qty: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM((quantity * 1000)::BIGINT), 0)::BIGINT \
         FROM stock_levels WHERE product_id = $1 AND warehouse_id = $2",
    )
    .bind(product_id)
    .bind(warehouse_id)
    .fetch_one(pool)
    .await?;
    Ok(qty)
}

#[sqlx::test(migrations = "../../migrations")]
async fn adjustments_cancellations_filters_fractional_guard_and_openapi(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let env = setup_env(&pool).await?;
    let p_std = insert_product(
        &pool,
        env.cat_id,
        "SUNU-ADJ-001",
        "Fer à béton 12mm",
        false,
        false,
        400_000,
        520_000,
        5,
        false,
    )
    .await?;
    let p_frac = insert_product(
        &pool,
        env.cat_id,
        "SUNU-FRC-001",
        "Sucre en vrac kg",
        false,
        true,
        55_000,
        75_000,
        2,
        false,
    )
    .await?;
    let p_perish = insert_product(
        &pool,
        env.cat_id,
        "SUNU-PER-ADJ",
        "Yaourt frais",
        true,
        false,
        30_000,
        50_000,
        3,
        false,
    )
    .await?;

    seed_stock_with_reception(&pool, env.admin_id, p_std, env.wh_a, None, 10_000, 400_000).await?;
    seed_stock_with_reception(&pool, env.admin_id, p_frac, env.wh_a, None, 5_000, 55_000).await?;

    // 1. Fraction interdite sur p_std (allow_fractional = false) -> 422
    let (st_frac_err, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.seller_token,
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "cash",
            "lines": [{ "product_id": p_std, "quantity_millis": 1500 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_frac_err, StatusCode::UNPROCESSABLE_ENTITY);

    // Fraction autorisée sur p_frac (1.5 kg) -> 201
    let (st_frac_ok, body_frac_ok) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/sales",
        &env.seller_token,
        Some(json!({
            "warehouse_id": env.wh_a,
            "payment_method": "wave",
            "lines": [{ "product_id": p_frac, "quantity_millis": 1500 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_frac_ok, StatusCode::CREATED, "body={body_frac_ok}");

    // 2. Ajustements manuels : validation motif & delta nul -> 422
    let (st_zero, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/adjustments",
        &env.manager_token,
        Some(json!({
            "product_id": p_std,
            "warehouse_id": env.wh_a,
            "quantity_delta_millis": 0,
            "reason": "Delta nul invalide"
        })),
        None,
    )
    .await?;
    assert_eq!(st_zero, StatusCode::UNPROCESSABLE_ENTITY);

    // Ajustement positif périssable créant un nouveau lot
    let exp_new = (Utc::now() + Duration::days(12)).date_naive().to_string();
    let (st_adj_p, body_adj_p) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/adjustments",
        &env.manager_token,
        Some(json!({
            "product_id": p_perish,
            "warehouse_id": env.wh_a,
            "batch_number": "LOT-ADJ-YAO-01",
            "expiry_date": exp_new,
            "quantity_delta_millis": 4000,
            "reason": "Régularisation entrée lot yaourts réceptionnés hors BC"
        })),
        None,
    )
    .await?;
    assert_eq!(st_adj_p, StatusCode::CREATED, "body={body_adj_p}");
    let adj_p: StockMutationResponse = serde_json::from_str(&body_adj_p)?;
    assert_eq!(adj_p.warehouse_balance_after_millis, 4_000);
    assert_eq!(adj_p.movements.len(), 1);
    assert!(adj_p.movements[0].batch_id.is_some());

    // Ajustement négatif sur p_std (-8 -> passe de 10 à 2, statut low car seuil = 5)
    let (st_adj_n, body_adj_n) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/stock/adjustments",
        &env.manager_token,
        Some(json!({
            "product_id": p_std,
            "warehouse_id": env.wh_a,
            "quantity_delta_millis": -8000,
            "reason": "Correction comptage physique rayon ferraille"
        })),
        None,
    )
    .await?;
    assert_eq!(st_adj_n, StatusCode::CREATED, "body={body_adj_n}");
    let adj_n: StockMutationResponse = serde_json::from_str(&body_adj_n)?;
    assert_eq!(adj_n.warehouse_balance_after_millis, 2_000);
    assert_eq!(adj_n.stock_status, "low");

    // 3. Transfert A -> B puis annulation (recrédit automatique de A)
    let (st_trf, body_trf) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/transfers",
        &env.manager_token,
        Some(json!({
            "source_warehouse_id": env.wh_a,
            "destination_warehouse_id": env.wh_b,
            "lines": [{ "product_id": p_std, "quantity_millis": 2000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_trf, StatusCode::CREATED, "body={body_trf}");
    let trf: TransferDto = serde_json::from_str(&body_trf)?;
    assert_eq!(trf.status, "in_transit");
    assert_eq!(stock_qty(&pool, p_std, env.wh_a).await?, 0);

    // Transfert vers le même dépôt -> 422
    let (st_same_wh, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/transfers",
        &env.manager_token,
        Some(json!({
            "source_warehouse_id": env.wh_a,
            "destination_warehouse_id": env.wh_a,
            "lines": [{ "product_id": p_std, "quantity_millis": 1000 }]
        })),
        None,
    )
    .await?;
    assert_eq!(st_same_wh, StatusCode::UNPROCESSABLE_ENTITY);

    // Annulation du transfert en transit -> stock recrédité sur A
    let (st_can, body_can) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/transfers/{}/cancel", trf.id),
        &env.manager_token,
        Some(json!({ "reason": "Camion indisponible pour Tilène" })),
        None,
    )
    .await?;
    assert_eq!(st_can, StatusCode::OK, "body={body_can}");
    let trf_can: TransferDto = serde_json::from_str(&body_can)?;
    assert_eq!(trf_can.status, "cancelled");
    assert_eq!(stock_qty(&pool, p_std, env.wh_a).await?, 2_000);
    assert_eq!(stock_qty(&pool, p_std, env.wh_b).await?, 0);

    // Double annulation / réception d'un transfert annulé -> 409 Conflict
    let (st_can2, _) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/transfers/{}/cancel", trf.id),
        &env.manager_token,
        Some(json!({ "reason": "Deuxième tentative annulation" })),
        None,
    )
    .await?;
    assert_eq!(st_can2, StatusCode::CONFLICT);

    let (st_rec_can, _) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/transfers/{}/receive", trf.id),
        &env.manager_token,
        Some(json!({})),
        None,
    )
    .await?;
    assert_eq!(st_rec_can, StatusCode::CONFLICT);

    // GET /transfers filtré par status=cancelled et warehouse_id + GET /transfers/{id}
    let (st_tlist, body_tlist) = send_req(
        &env.router,
        Method::GET,
        &format!(
            "/api/v1/transfers?status=cancelled&warehouse_id={}",
            env.wh_a
        ),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st_tlist, StatusCode::OK, "body={body_tlist}");
    let tlist: TransferListResponse = serde_json::from_str(&body_tlist)?;
    assert_eq!(tlist.total, 1);
    assert_eq!(tlist.items[0].id, trf.id);

    // 4. Inventaire : ouverture -> annulation -> réouverture immédiate possible
    let (st_inv1, body_inv1) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/inventories",
        &env.manager_token,
        Some(json!({ "warehouse_id": env.wh_a, "notes": "Session erreur dépôt" })),
        None,
    )
    .await?;
    assert_eq!(st_inv1, StatusCode::CREATED, "body={body_inv1}");
    let inv1: InventorySessionDto = serde_json::from_str(&body_inv1)?;

    // Validation impossible depuis 'open' (aucun comptage saisi) -> 409
    let (st_val_open, _) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/inventories/{}/validate", inv1.id),
        &env.manager_token,
        Some(json!({})),
        None,
    )
    .await?;
    assert_eq!(st_val_open, StatusCode::CONFLICT);

    let (st_ican, body_ican) = send_req(
        &env.router,
        Method::POST,
        &format!("/api/v1/inventories/{}/cancel", inv1.id),
        &env.manager_token,
        Some(json!({ "reason": "Mauvais dépôt sélectionné à l'ouverture" })),
        None,
    )
    .await?;
    assert_eq!(st_ican, StatusCode::OK, "body={body_ican}");
    let inv1_can: InventorySessionDto = serde_json::from_str(&body_ican)?;
    assert_eq!(inv1_can.status, "cancelled");

    let (st_iget, body_iget) = send_req(
        &env.router,
        Method::GET,
        &format!("/api/v1/inventories/{}", inv1.id),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st_iget, StatusCode::OK, "body={body_iget}");

    // Nouvelle ouverture autorisée sur wh_a après annulation
    let (st_inv2, _) = send_req(
        &env.router,
        Method::POST,
        "/api/v1/inventories",
        &env.manager_token,
        Some(json!({ "warehouse_id": env.wh_a })),
        None,
    )
    .await?;
    assert_eq!(st_inv2, StatusCode::CREATED);

    // 5. Filtres GET /stock/levels (category_id, product_id, status=low, status invalide -> 422)
    let (st_lvl_low, body_lvl_low) = send_req(
        &env.router,
        Method::GET,
        &format!(
            "/api/v1/stock/levels?warehouse_id={}&category_id={}&status=low",
            env.wh_a, env.cat_id
        ),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st_lvl_low, StatusCode::OK, "body={body_lvl_low}");
    let lvl_low: StockLevelListResponse = serde_json::from_str(&body_lvl_low)?;
    assert!(lvl_low.items.iter().any(|i| i.product_id == p_std));

    let (st_lvl_bad, _) = send_req(
        &env.router,
        Method::GET,
        "/api/v1/stock/levels?status=invalid_status",
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st_lvl_bad, StatusCode::UNPROCESSABLE_ENTITY);

    // 6. Filtres GET /stock/movements (movement_type, product_id, warehouse_id, from, to)
    let from = (Utc::now() - Duration::hours(1))
        .to_rfc3339()
        .replace('+', "%2B");
    let to = (Utc::now() + Duration::hours(1))
        .to_rfc3339()
        .replace('+', "%2B");
    let (st_mv, body_mv) = send_req(
        &env.router,
        Method::GET,
        &format!(
            "/api/v1/stock/movements?movement_type=adjustment&product_id={}&warehouse_id={}&from={}&to={}&limit=10",
            p_std, env.wh_a, from, to
        ),
        &env.manager_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st_mv, StatusCode::OK, "body={body_mv}");
    let mv_list: StockMovementListResponse = serde_json::from_str(&body_mv)?;
    assert_eq!(mv_list.items.len(), 1);
    assert_eq!(mv_list.items[0].movement_type, "adjustment");

    // 7. Documentation OpenAPI complète de toutes les routes P8
    let (st_oas, body_oas) = send_req(
        &env.router,
        Method::GET,
        "/api-docs/openapi.json",
        &env.admin_token,
        None,
        None,
    )
    .await?;
    assert_eq!(st_oas, StatusCode::OK);
    let oas: Value = serde_json::from_str(&body_oas)?;
    let paths = oas
        .get("paths")
        .and_then(Value::as_object)
        .ok_or("paths OpenAPI absents")?;
    for expected in [
        "/api/v1/stock/sales",
        "/api/v1/stock/outputs",
        "/api/v1/stock/adjustments",
        "/api/v1/stock/levels",
        "/api/v1/stock/movements",
        "/api/v1/transfers",
        "/api/v1/transfers/{id}/receive",
        "/api/v1/transfers/{id}/cancel",
        "/api/v1/inventories",
        "/api/v1/inventories/{id}",
        "/api/v1/inventories/{id}/counts",
        "/api/v1/inventories/{id}/validate",
        "/api/v1/inventories/{id}/cancel",
    ] {
        assert!(
            paths.contains_key(expected),
            "Route OpenAPI manquante : {expected}"
        );
    }

    assert_global_stock_equals_movements(&pool).await?;
    Ok(())
}
