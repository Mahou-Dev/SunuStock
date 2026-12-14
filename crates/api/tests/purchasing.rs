//! Tests d'intégration PostgreSQL 16 complets du module **Approvisionnement** (`SunuStock`).
//!
//! Couvre :
//! - CRUD fournisseurs, recherche `pg_trgm`, pagination keyset, `DELETE` suppression vs archivage (`RG-25`), RBAC Vendeur (`403`)
//! - Cycle complet BC (`draft -> edit -> validated -> partially_received -> received`), recalcul CUMP (`RG-10`),
//!   lots périssables (`RG-08`), `stock_levels == SUM(stock_movements)`, `GET /history` et chaîne SHA-256 `audit_log`
//! - Transitions illégales (`409` RFC 7807), annulation (`draft`/`validated` sans réception),
//!   clôture de reliquat `close_remainder` réservée à l'Admin (`P4`) et garde-fou `/settle` Admin + paiement `paid` (`P8`)
//! - Atomicité de réception : rollback total sur erreur métier ligne 2 (périssable sans péremption / expiré)
//!   ET sur panne injectée au milieu de la transaction SQL après crédit ligne 1
//! - Verrouillage optimiste `expected_version` obligatoire + double réception identique (séquentielle & concurrente)
//! - Concurrence : 20 créations simultanées -> numérotation sans trou `BC-AAAA-NNNN`
//! - Non-deadlock `ADR-0004` : réceptions et ventes concurrentes sur les mêmes produits `[P2, P1]` -> 0 deadlock `40P01`

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::collections::HashSet;
use std::sync::Arc;
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertService, AnalyticsService, AppError, AuditService, AuthService, CatalogService,
    HealthService, PaymentStatusProvider, PurchasingService, RequestContext, StockService,
    UnavailablePaymentStatusProvider,
};
use sunustock_domain::{BoxFuture, PurchaseOrderId};
use sunustock_infrastructure::{
    Argon2PasswordHasher, ImagePhotoProcessor, JwtTokenService, LocalDiskFileStorage,
    PgAlertRepository, PgAlertRuleRepository, PgAnalyticsRepository, PgAuditLogRepository,
    PgCategoryRepository, PgInventoryRepository, PgNotificationOutboxRepository,
    PgPaymentStatusProvider, PgProductRepository, PgPurchaseOrderRepository,
    PgPurchasingUnitOfWork, PgRecipientResolver, PgRefreshTokenRepository, PgStockRepository,
    PgStockUnitOfWork, PgSupplierRepository, PgTransferRepository, PgUserRepository,
    PgWarehouseAccessRepository, PostgresReadinessProbe, ReceiveMidTxHook, SystemClock,
};
use sunustock_shared::{
    CreateUserRequest, PurchaseOrderDto, PurchaseOrderHistoryResponse, PurchaseOrderListResponse,
    SupplierDeletionResponse, SupplierDto, SupplierListResponse,
};
use tower::ServiceExt;
use uuid::Uuid;

const TEST_SECRET: &str = "sunustock-purchasing-integration-test-jwt-secret-64-chars-ok!!";

struct AlwaysPaidPaymentProvider;
impl PaymentStatusProvider for AlwaysPaidPaymentProvider {
    fn is_purchase_order_paid(
        &self,
        _id: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<bool, AppError>> {
        Box::pin(async { Ok(true) })
    }
}

struct TestApp {
    router: Router,
    admin_token: String,
    manager_token: String,
    seller_token: String,
    admin_id: Uuid,
    warehouse_main_id: Uuid,
    warehouse_depot_id: Uuid,
    category_id: Uuid,
}

fn build_purchasing_router(
    pool: &PgPool,
    payment_provider: Arc<dyn PaymentStatusProvider>,
    mid_tx_hook: Option<ReceiveMidTxHook>,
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
            std::env::temp_dir().join("sunustock-purchasing-test-media"),
        )),
        Arc::new(ImagePhotoProcessor),
        clock.clone(),
    );
    let uow = match mid_tx_hook {
        Some(hook) => PgPurchasingUnitOfWork::with_receive_mid_tx_hook(pool.clone(), hook),
        None => PgPurchasingUnitOfWork::new(pool.clone()),
    };
    let purchasing = PurchasingService::new(
        Arc::new(PgSupplierRepository::new(pool.clone())),
        Arc::new(PgPurchaseOrderRepository::new(pool.clone())),
        Arc::new(uow),
        payment_provider,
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
        auth_rate_limit_per_second: 100,
        auth_rate_limit_burst: 200,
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

async fn setup_app(pool: &PgPool) -> Result<TestApp, Box<dyn std::error::Error>> {
    setup_app_with_options(pool, Arc::new(UnavailablePaymentStatusProvider), None).await
}

async fn setup_app_with_options(
    pool: &PgPool,
    payment_provider: Arc<dyn PaymentStatusProvider>,
    mid_tx_hook: Option<ReceiveMidTxHook>,
) -> Result<TestApp, Box<dyn std::error::Error>> {
    let (router, auth) = build_purchasing_router(pool, payment_provider, mid_tx_hook)?;

    let admin_pwd = "AdminZiguinchor#2026!";
    let mgr_pwd = "ManagerCasamance#26!";
    let seller_pwd = "VendeurBoucotte#2026!";

    let admin = auth
        .create_initial_admin("Mamadou Admin", "admin-po@sunustock.sn", admin_pwd)
        .await?;
    let admin_login = auth
        .login(
            "admin-po@sunustock.sn",
            admin_pwd,
            &RequestContext::default(),
        )
        .await?;
    let admin_principal = auth.authenticate_bearer(&admin_login.access_token).await?;

    let _ = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Aissatou Manager".to_owned(),
                email: "manager-po@sunustock.sn".to_owned(),
                phone: Some("+221771001002".to_owned()),
                password: mgr_pwd.to_owned(),
                role: "stock_manager".to_owned(),
            },
            &RequestContext::default(),
        )
        .await?;
    let mgr_login = auth
        .login(
            "manager-po@sunustock.sn",
            mgr_pwd,
            &RequestContext::default(),
        )
        .await?;

    let _ = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Ousmane Seller".to_owned(),
                email: "seller-po@sunustock.sn".to_owned(),
                phone: Some("+221771001003".to_owned()),
                password: seller_pwd.to_owned(),
                role: "seller".to_owned(),
            },
            &RequestContext::default(),
        )
        .await?;
    let seller_login = auth
        .login(
            "seller-po@sunustock.sn",
            seller_pwd,
            &RequestContext::default(),
        )
        .await?;

    let warehouse_main_id = Uuid::now_v7();
    let warehouse_depot_id = Uuid::now_v7();
    sqlx::query(
        r"INSERT INTO warehouses (id, code, name, warehouse_type, address) VALUES
          ($1, 'MAG-MAIN', 'Magasin Principal Boucotte', 'main_store', 'Boucotte, Ziguinchor'),
          ($2, 'ENT-TILENE', 'Entrepôt Central Tilène', 'warehouse', 'Tilène, Ziguinchor')",
    )
    .bind(warehouse_main_id)
    .bind(warehouse_depot_id)
    .execute(pool)
    .await?;

    let category_id = Uuid::now_v7();
    sqlx::query("INSERT INTO categories (id, code, name) VALUES ($1, 'FAM-TEST', 'Matériaux BTP')")
        .bind(category_id)
        .execute(pool)
        .await?;

    Ok(TestApp {
        router,
        admin_token: admin_login.access_token,
        manager_token: mgr_login.access_token,
        seller_token: seller_login.access_token,
        admin_id: admin.id,
        warehouse_main_id,
        warehouse_depot_id,
        category_id,
    })
}

async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    bearer: &str,
    body: Option<Value>,
) -> Result<(StatusCode, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    let req = if let Some(val) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        builder.body(Body::from(serde_json::to_vec(&val)?))?
    } else {
        builder.body(Body::empty())?
    };

    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = resp.into_body().collect().await?.to_bytes();
    Ok((status, String::from_utf8(bytes.to_vec())?))
}

#[allow(clippy::too_many_arguments)]
async fn insert_product_sql(
    pool: &PgPool,
    id: Uuid,
    sku: &str,
    name: &str,
    category_id: Uuid,
    is_perishable: bool,
    is_archived: bool,
    initial_cump: i64,
    sale_price: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r"INSERT INTO products (
            id, sku, name, category_id, unit, avg_purchase_price_centimes,
            sale_price_centimes, vat_rate_bps, min_stock_threshold, is_perishable, is_archived
        ) VALUES ($1, $2, $3, $4, 'bag', $5, $6, 1800, 10.000, $7, $8)",
    )
    .bind(id)
    .bind(sku)
    .bind(name)
    .bind(category_id)
    .bind(initial_cump)
    .bind(sale_price)
    .bind(is_perishable)
    .bind(is_archived)
    .execute(pool)
    .await?;
    Ok(())
}

async fn seed_initial_stock(
    pool: &PgPool,
    product_id: Uuid,
    warehouse_id: Uuid,
    actor_id: Uuid,
    qty_millis: i64,
    unit_cost: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r"INSERT INTO stock_levels (product_id, warehouse_id, batch_id, quantity)
          VALUES ($1, $2, NULL, ($3::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3))",
    )
    .bind(product_id)
    .bind(warehouse_id)
    .bind(qty_millis)
    .execute(pool)
    .await?;

    sqlx::query(
        r"INSERT INTO stock_movements (
            movement_type, quantity, unit_cost_centimes, balance_after,
            product_id, warehouse_id, batch_id, reference_type, user_id
          ) VALUES (
            'reception'::movement_type,
            ($1::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
            $2,
            ($1::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
            $3, $4, NULL, 'test_init', $5
          )",
    )
    .bind(qty_millis)
    .bind(unit_cost)
    .bind(product_id)
    .bind(warehouse_id)
    .bind(actor_id)
    .execute(pool)
    .await?;
    Ok(())
}

async fn assert_stock_equals_movements_sum(
    pool: &PgPool,
    product_id: Uuid,
    expected_millis: i64,
) -> Result<(), sqlx::Error> {
    let level_row = sqlx::query(
        r"SELECT COALESCE(SUM(quantity), 0) * 1000 AS total_millis
          FROM stock_levels WHERE product_id = $1",
    )
    .bind(product_id)
    .fetch_one(pool)
    .await?;
    let level_millis: i64 = sqlx::query_scalar(
        "SELECT (COALESCE(SUM(quantity), 0) * 1000)::BIGINT FROM stock_levels WHERE product_id = $1",
    )
    .bind(product_id)
    .fetch_one(pool)
    .await?;
    let _ = level_row;

    let mov_millis: i64 = sqlx::query_scalar(
        "SELECT (COALESCE(SUM(quantity), 0) * 1000)::BIGINT FROM stock_movements WHERE product_id = $1",
    )
    .bind(product_id)
    .fetch_one(pool)
    .await?;

    assert_eq!(
        level_millis, expected_millis,
        "stock_levels ({level_millis}) != attendu ({expected_millis}) pour {product_id}"
    );
    assert_eq!(
        level_millis, mov_millis,
        "stock_levels ({level_millis}) != SUM(stock_movements) ({mov_millis}) pour {product_id}"
    );
    Ok(())
}

async fn create_supplier_api(
    app: &TestApp,
    code: &str,
    name: &str,
) -> Result<SupplierDto, Box<dyn std::error::Error>> {
    let (status, body) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/suppliers",
        &app.manager_token,
        Some(json!({
            "code": code,
            "name": name,
            "contact_name": "Ibrahima Ndiaye",
            "phone": "+221 77 510 10 01",
            "email": "ventes@sococim.sn",
            "address": "Ziguinchor",
            "wave_phone": "+221775101001",
            "payment_terms_days": 30
        })),
    )
    .await?;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "create supplier failed: {body}"
    );
    Ok(serde_json::from_str(&body)?)
}

// =============================================================================
// Test 1 : Fournisseurs CRUD, recherche pg_trgm, keyset, delete vs archive, RBAC
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn suppliers_crud_search_pagination_delete_vs_archive_and_rbac(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool).await?;

    // RBAC : Vendeur interdit sur fournisseurs et bons de commande (403)
    for (method, path) in [
        (Method::GET, "/api/v1/suppliers"),
        (Method::GET, "/api/v1/purchase-orders"),
    ] {
        let (st, _) = send_json(&app.router, method, path, &app.seller_token, None).await?;
        assert_eq!(st, StatusCode::FORBIDDEN);
    }

    // Création de 3 fournisseurs
    let s1 = create_supplier_api(&app, "sup-sococim", "SOCOCIM Industries Distribution").await?;
    let s2 = create_supplier_api(&app, "sup-dangote", "Dangote Cement Sénégal").await?;
    let s3 = create_supplier_api(&app, "sup-casamance", "Casamance Matériaux SARL").await?;

    // Code dupliqué -> 409 Conflict
    let (dup_st, _) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/suppliers",
        &app.manager_token,
        Some(json!({
            "code": "SUP-SOCOCIM",
            "name": "Autre Nom",
            "phone": "+221771112233"
        })),
    )
    .await?;
    assert_eq!(dup_st, StatusCode::CONFLICT);

    // Recherche tolérante aux fautes pg_trgm (`q=sococm`)
    let (search_st, search_body) = send_json(
        &app.router,
        Method::GET,
        "/api/v1/suppliers?q=sococm",
        &app.manager_token,
        None,
    )
    .await?;
    assert_eq!(search_st, StatusCode::OK, "search failed: {search_body}");
    let search_page: SupplierListResponse = serde_json::from_str(&search_body)?;
    assert!(
        search_page.items.iter().any(|s| s.id == s1.id),
        "pg_trgm devrait retrouver SOCOCIM pour q=sococm"
    );

    // Pagination keyset sur limit=2 -> 2 pages sans doublon ni trou
    let (p1_st, p1_body) = send_json(
        &app.router,
        Method::GET,
        "/api/v1/suppliers?limit=2",
        &app.manager_token,
        None,
    )
    .await?;
    assert_eq!(p1_st, StatusCode::OK);
    let page1: SupplierListResponse = serde_json::from_str(&p1_body)?;
    assert_eq!(page1.items.len(), 2);
    assert!(page1.has_more);
    let cursor = page1.next_cursor.as_deref().ok_or("next_cursor attendu")?;

    let (p2_st, p2_body) = send_json(
        &app.router,
        Method::GET,
        &format!("/api/v1/suppliers?limit=2&cursor={cursor}"),
        &app.manager_token,
        None,
    )
    .await?;
    assert_eq!(p2_st, StatusCode::OK);
    let page2: SupplierListResponse = serde_json::from_str(&p2_body)?;
    assert_eq!(page2.items.len(), 1);
    assert!(!page2.has_more);
    let all_ids: HashSet<Uuid> = page1
        .items
        .iter()
        .chain(page2.items.iter())
        .map(|s| s.id)
        .collect();
    assert_eq!(all_ids.len(), 3);

    // Mise à jour partielle PATCH
    let (upd_st, upd_body) = send_json(
        &app.router,
        Method::PATCH,
        &format!("/api/v1/suppliers/{}", s2.id),
        &app.manager_token,
        Some(json!({ "payment_terms_days": 45, "clear_email": true })),
    )
    .await?;
    assert_eq!(upd_st, StatusCode::OK);
    let updated_s2: SupplierDto = serde_json::from_str(&upd_body)?;
    assert_eq!(updated_s2.payment_terms_days, 45);
    assert!(updated_s2.email.is_none());

    // Suppression physique lorsque aucun BC n'est rattaché (s3)
    let (del3_st, del3_body) = send_json(
        &app.router,
        Method::DELETE,
        &format!("/api/v1/suppliers/{}", s3.id),
        &app.manager_token,
        None,
    )
    .await?;
    assert_eq!(del3_st, StatusCode::OK);
    let del3: SupplierDeletionResponse = serde_json::from_str(&del3_body)?;
    assert_eq!(del3.mode, "deleted");
    assert!(del3.deleted_at.is_none());

    let (get3_st, _) = send_json(
        &app.router,
        Method::GET,
        &format!("/api/v1/suppliers/{}", s3.id),
        &app.manager_token,
        None,
    )
    .await?;
    assert_eq!(get3_st, StatusCode::NOT_FOUND);

    // Création d'un BC pour s1 -> DELETE sur s1 doit ARCHIVER et non supprimer (RG-25)
    let (po_st, _) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/purchase-orders",
        &app.manager_token,
        Some(json!({
            "supplier_id": s1.id,
            "warehouse_id": app.warehouse_main_id,
            "lines": []
        })),
    )
    .await?;
    assert_eq!(po_st, StatusCode::CREATED);

    let (del1_st, del1_body) = send_json(
        &app.router,
        Method::DELETE,
        &format!("/api/v1/suppliers/{}", s1.id),
        &app.manager_token,
        None,
    )
    .await?;
    assert_eq!(del1_st, StatusCode::OK);
    let del1: SupplierDeletionResponse = serde_json::from_str(&del1_body)?;
    assert_eq!(del1.mode, "archived");
    assert!(del1.deleted_at.is_some());

    // Créer un BC sur fournisseur archivé -> 409 Conflict
    let (archived_po_st, _) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/purchase-orders",
        &app.manager_token,
        Some(json!({
            "supplier_id": s1.id,
            "warehouse_id": app.warehouse_main_id,
            "lines": []
        })),
    )
    .await?;
    assert_eq!(archived_po_st, StatusCode::CONFLICT);
    Ok(())
}

// =============================================================================
// Test 2 : Cycle complet BC, CUMP, lots périssables, filtres, historique, audit
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn full_purchase_order_lifecycle_cump_batches_history_and_audit_chain(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool).await?;
    let supplier = create_supplier_api(&app, "SUP-SOCO", "SOCOCIM Sénégal").await?;

    let p_cement = Uuid::now_v7();
    let p_glue = Uuid::now_v7();
    let p_archived = Uuid::now_v7();
    insert_product_sql(
        &pool,
        p_cement,
        "SKU-CIM-50",
        "Ciment 50kg",
        app.category_id,
        false,
        false,
        400_000,
        465_000,
    )
    .await?;
    insert_product_sql(
        &pool,
        p_glue,
        "SKU-COL-01",
        "Colle Carrelage Périssable",
        app.category_id,
        true,
        false,
        0,
        350_000,
    )
    .await?;
    insert_product_sql(
        &pool,
        p_archived,
        "SKU-ARC-01",
        "Article Archivé",
        app.category_id,
        false,
        true,
        100_000,
        150_000,
    )
    .await?;

    // Stock initial sur Ciment : 10 sacs @ 400_000 c
    seed_initial_stock(
        &pool,
        p_cement,
        app.warehouse_main_id,
        app.admin_id,
        10_000,
        400_000,
    )
    .await?;

    // Produit archivé interdit à la commande -> 409
    let (arc_st, _) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/purchase-orders",
        &app.manager_token,
        Some(json!({
            "supplier_id": supplier.id,
            "warehouse_id": app.warehouse_main_id,
            "lines": [{ "product_id": p_archived, "ordered_quantity_millis": 5000, "unit_cost_centimes": 100_000, "vat_rate_bps": 1800 }]
        })),
    )
    .await?;
    assert_eq!(arc_st, StatusCode::CONFLICT);

    // Création brouillon (1 ligne initialement)
    let (st, body) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/purchase-orders",
        &app.manager_token,
        Some(json!({
            "supplier_id": supplier.id,
            "warehouse_id": app.warehouse_main_id,
            "lines": [
                { "product_id": p_cement, "ordered_quantity_millis": 30000, "unit_cost_centimes": 430_000, "vat_rate_bps": 1800 }
            ]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED, "create draft failed: {body}");
    let draft: PurchaseOrderDto = serde_json::from_str(&body)?;
    assert_eq!(draft.status, "draft");
    assert_eq!(draft.version, 1);
    assert!(draft.order_number.starts_with("BC-"));

    // Édition brouillon : ajout de la ligne périssable (version 1 -> 2)
    let (st, body) = send_json(
        &app.router,
        Method::PATCH,
        &format!("/api/v1/purchase-orders/{}", draft.id),
        &app.manager_token,
        Some(json!({
            "expected_version": 1,
            "lines": [
                { "product_id": p_cement, "ordered_quantity_millis": 30000, "unit_cost_centimes": 430_000, "vat_rate_bps": 1800 },
                { "product_id": p_glue, "ordered_quantity_millis": 20000, "unit_cost_centimes": 250_000, "vat_rate_bps": 0 }
            ]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "patch draft failed: {body}");
    let edited: PurchaseOrderDto = serde_json::from_str(&body)?;
    assert_eq!(edited.version, 2);
    assert_eq!(edited.lines.len(), 2);
    // HT = 30*430_000 + 20*250_000 = 12_900_000 + 5_000_000 = 17_900_000
    // TVA = 18% de 12_900_000 = 2_322_000 ; TTC = 20_222_000
    assert_eq!(edited.subtotal_centimes, 17_900_000);
    assert_eq!(edited.vat_centimes, 2_322_000);
    assert_eq!(edited.total_centimes, 20_222_000);

    // Validation (draft -> validated, version 2 -> 3)
    let (st, body) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", draft.id),
        &app.manager_token,
        Some(json!({ "expected_version": 2 })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "validate failed: {body}");
    let validated: PurchaseOrderDto = serde_json::from_str(&body)?;
    assert_eq!(validated.status, "validated");
    assert_eq!(validated.version, 3);
    assert!(validated.validated_at.is_some());

    // Édition interdite après validation -> 409 Conflict
    let (lock_st, _) = send_json(
        &app.router,
        Method::PATCH,
        &format!("/api/v1/purchase-orders/{}", draft.id),
        &app.manager_token,
        Some(json!({ "expected_version": 3, "warehouse_id": app.warehouse_depot_id })),
    )
    .await?;
    assert_eq!(lock_st, StatusCode::CONFLICT);

    // Filtre GET /purchase-orders?status=validated&supplier_id=...
    let (list_st, list_body) = send_json(
        &app.router,
        Method::GET,
        &format!(
            "/api/v1/purchase-orders?status=validated&supplier_id={}",
            supplier.id
        ),
        &app.manager_token,
        None,
    )
    .await?;
    assert_eq!(list_st, StatusCode::OK);
    let list_res: PurchaseOrderListResponse = serde_json::from_str(&list_body)?;
    assert_eq!(list_res.items.len(), 1);
    assert_eq!(list_res.items[0].id, draft.id);

    // Réception partielle #1 : 20/30 ciment + 10/20 colle périssable (lot + date future)
    let expiry_future = (Utc::now() + Duration::days(240))
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    let (st, body) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", draft.id),
        &app.manager_token,
        Some(json!({
            "expected_version": 3,
            "delivery_note_ref": "BL-SOCO-001",
            "notes": "Première livraison conforme",
            "lines": [
                { "product_id": p_cement, "received_quantity_millis": 20000 },
                {
                    "product_id": p_glue,
                    "received_quantity_millis": 10000,
                    "batch_number": "LOT-COL-2026-A",
                    "expiry_date": expiry_future
                }
            ]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "partial receive failed: {body}");
    let partial: PurchaseOrderDto = serde_json::from_str(&body)?;
    assert_eq!(partial.status, "partially_received");
    assert_eq!(partial.version, 4);
    assert_eq!(partial.receipts.len(), 1);
    assert_eq!(partial.receipts[0].warehouse_id, app.warehouse_main_id);

    // Vérifier recalcul CUMP Ciment : (10*400_000 + 20*430_000) / 30 = 420_000 c
    let new_cement_cump: i64 =
        sqlx::query_scalar("SELECT avg_purchase_price_centimes FROM products WHERE id = $1")
            .bind(p_cement)
            .fetch_one(&pool)
            .await?;
    assert_eq!(new_cement_cump, 420_000);

    // Vérifier CUMP Colle (stock initial 0 -> 250_000 c)
    let new_glue_cump: i64 =
        sqlx::query_scalar("SELECT avg_purchase_price_centimes FROM products WHERE id = $1")
            .bind(p_glue)
            .fetch_one(&pool)
            .await?;
    assert_eq!(new_glue_cump, 250_000);

    // Sur-réception interdite (demande 15 alors qu'il reste 10 sur ciment) -> 409
    let (over_st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", draft.id),
        &app.manager_token,
        Some(json!({
            "expected_version": 4,
            "lines": [{ "product_id": p_cement, "received_quantity_millis": 15000 }]
        })),
    )
    .await?;
    assert_eq!(over_st, StatusCode::CONFLICT);

    // Même lot avec date de péremption différente -> 409 Conflict
    let other_expiry = (Utc::now() + Duration::days(300))
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    let (bad_batch_st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", draft.id),
        &app.manager_token,
        Some(json!({
            "expected_version": 4,
            "lines": [{
                "product_id": p_glue,
                "received_quantity_millis": 5000,
                "batch_number": "LOT-COL-2026-A",
                "expiry_date": other_expiry
            }]
        })),
    )
    .await?;
    assert_eq!(bad_batch_st, StatusCode::CONFLICT);

    // Réception finale #2 sur l'entrepôt secondaire Tilène -> status = received
    let (st, body) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", draft.id),
        &app.manager_token,
        Some(json!({
            "expected_version": 4,
            "warehouse_id": app.warehouse_depot_id,
            "delivery_note_ref": "BL-SOCO-002",
            "lines": [
                { "product_id": p_cement, "received_quantity_millis": 10000 },
                {
                    "product_id": p_glue,
                    "received_quantity_millis": 10000,
                    "batch_number": "LOT-COL-2026-A",
                    "expiry_date": expiry_future
                }
            ]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "final receive failed: {body}");
    let received: PurchaseOrderDto = serde_json::from_str(&body)?;
    assert_eq!(received.status, "received");
    assert_eq!(received.version, 5);
    assert!(received.received_at.is_some());
    assert_eq!(received.receipts.len(), 2);
    assert_eq!(received.receipts[1].warehouse_id, app.warehouse_depot_id);

    // Invariant stock_levels == SUM(stock_movements) pour chaque produit
    assert_stock_equals_movements_sum(&pool, p_cement, 40_000).await?;
    assert_stock_equals_movements_sum(&pool, p_glue, 20_000).await?;

    // Historique complet des transitions
    let (h_st, h_body) = send_json(
        &app.router,
        Method::GET,
        &format!("/api/v1/purchase-orders/{}/history", draft.id),
        &app.manager_token,
        None,
    )
    .await?;
    assert_eq!(h_st, StatusCode::OK);
    let history: PurchaseOrderHistoryResponse = serde_json::from_str(&h_body)?;
    let states: Vec<&str> = history.items.iter().map(|h| h.to_status.as_str()).collect();
    assert_eq!(
        states,
        vec!["draft", "validated", "partially_received", "received"]
    );

    // Chaîne SHA-256 audit_log 100 % valide
    let chain_ok: bool = sqlx::query_scalar("SELECT verify_audit_log_chain()")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok, "La chaîne SHA-256 audit_log doit rester valide");
    Ok(())
}

// =============================================================================
// Test 3 : Transitions illégales, close_remainder Admin-only (P4), /settle (P8)
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn illegal_transitions_close_remainder_admin_only_and_settle_sod_guard(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool).await?;
    let supplier = create_supplier_api(&app, "SUP-TEST-T3", "Fournisseur Transitions").await?;
    let prod_id = Uuid::now_v7();
    insert_product_sql(
        &pool,
        prod_id,
        "SKU-T3-01",
        "Fer à béton 12mm",
        app.category_id,
        false,
        false,
        320_000,
        390_000,
    )
    .await?;

    // Brouillon vide -> validation refusée (422)
    let (_, empty_body) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/purchase-orders",
        &app.manager_token,
        Some(json!({
            "supplier_id": supplier.id,
            "warehouse_id": app.warehouse_main_id,
            "lines": []
        })),
    )
    .await?;
    let empty_po: PurchaseOrderDto = serde_json::from_str(&empty_body)?;
    let (val_empty_st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", empty_po.id),
        &app.manager_token,
        Some(json!({ "expected_version": 1 })),
    )
    .await?;
    assert_eq!(val_empty_st, StatusCode::UNPROCESSABLE_ENTITY);

    // draft -> receive (409), draft -> settle (409)
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", empty_po.id),
        &app.manager_token,
        Some(json!({
            "expected_version": 1,
            "lines": [{ "product_id": prod_id, "received_quantity_millis": 1000 }]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/settle", empty_po.id),
        &app.admin_token,
        Some(json!({ "expected_version": 1 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);

    // Annulation brouillon avec motif trop court (422) puis valide (200) -> validate après cancel (409)
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/cancel", empty_po.id),
        &app.manager_token,
        Some(json!({ "expected_version": 1, "reason": "non" })),
    )
    .await?;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    let (st, body) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/cancel", empty_po.id),
        &app.manager_token,
        Some(json!({ "expected_version": 1, "reason": "Commande créée par erreur" })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "cancel failed: {body}");
    let cancelled: PurchaseOrderDto = serde_json::from_str(&body)?;
    assert_eq!(cancelled.status, "cancelled");

    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", empty_po.id),
        &app.manager_token,
        Some(json!({ "expected_version": 2 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);

    // Nouveau BC 10 unités -> valider -> réception partielle 6 unités
    let (_, po_body) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/purchase-orders",
        &app.manager_token,
        Some(json!({
            "supplier_id": supplier.id,
            "warehouse_id": app.warehouse_main_id,
            "lines": [{ "product_id": prod_id, "ordered_quantity_millis": 10000, "unit_cost_centimes": 320_000, "vat_rate_bps": 1800 }]
        })),
    )
    .await?;
    let po: PurchaseOrderDto = serde_json::from_str(&po_body)?;
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", po.id),
        &app.manager_token,
        Some(json!({ "expected_version": 1 })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po.id),
        &app.manager_token,
        Some(json!({
            "expected_version": 2,
            "lines": [{ "product_id": prod_id, "received_quantity_millis": 6000 }]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);

    // Annulation impossible après réception partielle -> 409
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/cancel", po.id),
        &app.manager_token,
        Some(json!({ "expected_version": 3, "reason": "Tentative annulation tardive" })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);

    // Amendement P4 : close_remainder refusé au Gestionnaire (403)
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po.id),
        &app.manager_token,
        Some(json!({
            "expected_version": 3,
            "lines": [],
            "close_remainder": true,
            "close_remainder_reason": "Reliquat annulé par le fournisseur"
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Admin avec motif trop court -> 422
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po.id),
        &app.admin_token,
        Some(json!({
            "expected_version": 3,
            "lines": [],
            "close_remainder": true,
            "close_remainder_reason": "ok"
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // Admin avec motif valide -> 200 received + traçabilité commandée vs reçue dans history & audit_log
    let (st, body) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po.id),
        &app.admin_token,
        Some(json!({
            "expected_version": 3,
            "lines": [],
            "close_remainder": true,
            "close_remainder_reason": "Solde fournisseur abandonné définitivement"
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "admin close_remainder failed: {body}");
    let closed: PurchaseOrderDto = serde_json::from_str(&body)?;
    assert_eq!(closed.status, "received");
    assert_eq!(closed.version, 4);

    let (_, h_body) = send_json(
        &app.router,
        Method::GET,
        &format!("/api/v1/purchase-orders/{}/history", po.id),
        &app.admin_token,
        None,
    )
    .await?;
    let history: PurchaseOrderHistoryResponse = serde_json::from_str(&h_body)?;
    let last_entry = history.items.last().ok_or("entrée historique attendue")?;
    assert_eq!(
        last_entry.reason.as_deref(),
        Some("Solde fournisseur abandonné définitivement")
    );
    let meta = last_entry.metadata.as_ref().ok_or("metadata attendue")?;
    assert_eq!(meta["close_remainder"], json!(true));
    assert_eq!(
        meta["lines_summary"][0]["ordered_quantity_millis"],
        json!(10_000)
    );
    assert_eq!(
        meta["lines_summary"][0]["received_quantity_millis"],
        json!(6_000)
    );

    let audit_after: Value = sqlx::query_scalar(
        "SELECT after_state FROM audit_log WHERE resource_id = $1 AND action = 'purchase_order.receive_close_remainder' ORDER BY seq DESC LIMIT 1",
    )
    .bind(po.id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        audit_after["lines_summary"][0]["ordered_quantity_millis"],
        json!(10_000)
    );
    assert_eq!(
        audit_after["lines_summary"][0]["received_quantity_millis"],
        json!(6_000)
    );

    // Amendement P8 : /settle interdit au Gestionnaire (403), et refusé à l'Admin sans paiement paid (409)
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/settle", po.id),
        &app.manager_token,
        Some(json!({ "expected_version": 4 })),
    )
    .await?;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, body) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/settle", po.id),
        &app.admin_token,
        Some(json!({ "expected_version": 4 })),
    )
    .await?;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "settle sans paiement paid doit retourner 409: {body}"
    );

    // Amendement P13-8 : même avec un PaymentStatusProvider optimiste, la vérification autoritaire
    // en transaction sous verrous ADR-0004 bloque `/settle` tant qu'aucun paiement `paid` ne couvre le total.
    let (optimistic_router, _) =
        build_purchasing_router(&pool, Arc::new(AlwaysPaidPaymentProvider), None)?;
    let (st, _) = send_json(
        &optimistic_router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/settle", po.id),
        &app.admin_token,
        Some(json!({ "expected_version": 4 })),
    )
    .await?;
    assert_eq!(st, StatusCode::CONFLICT);

    // Une fois le règlement confirmé en base (`paid/succeeded`) pour le montant exact du BC,
    // `PgPaymentStatusProvider` + transaction `/settle` autorisent le passage à `settled`.
    sqlx::query(
        r"
        INSERT INTO supplier_payments (
            id, purchase_order_id, supplier_id, amount_centimes, status, sub_status,
            recipient_phone, wave_reference, idempotency_key, initiated_by, settled_at
        )
        VALUES (
            $1, $2, $3, $4, 'paid'::payment_status, 'succeeded'::payment_sub_status,
            '+221775101001', 'wave_test_settle_t3', $5, $6, now()
        )
        ",
    )
    .bind(Uuid::now_v7())
    .bind(po.id)
    .bind(supplier.id)
    .bind(po.total_centimes)
    .bind(Uuid::now_v7())
    .bind(app.admin_id)
    .execute(&pool)
    .await?;

    let (paid_router, _) = build_purchasing_router(
        &pool,
        Arc::new(PgPaymentStatusProvider::new(pool.clone())),
        None,
    )?;
    let (st, body) = send_json(
        &paid_router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/settle", po.id),
        &app.admin_token,
        Some(json!({ "expected_version": 4 })),
    )
    .await?;
    assert_eq!(
        st,
        StatusCode::OK,
        "settle avec paiement confirmé échoué: {body}"
    );
    let settled: PurchaseOrderDto = serde_json::from_str(&body)?;
    assert_eq!(settled.status, "settled");
    assert!(settled.settled_at.is_some());
    Ok(())
}

// =============================================================================
// Test 4 : Atomicité (rollback réel sur erreur ligne 2 ET panne injectée mid-TX)
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn reception_atomicity_rollback_on_line2_domain_error_and_mid_tx_fault(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool).await?;
    let supplier = create_supplier_api(&app, "SUP-ATOM", "Fournisseur Atomicité").await?;

    // UUID ordonnés garantissant p1 < p2 afin que p1 soit créditée AVANT l'échec de p2
    let p1 = Uuid::parse_str("01930000-0000-7000-8000-000000000001")?;
    let p2 = Uuid::parse_str("01930000-0000-7000-8000-000000000002")?;
    insert_product_sql(
        &pool,
        p1,
        "SKU-ATOM-1",
        "Produit Non Périssable 1",
        app.category_id,
        false,
        false,
        300_000,
        400_000,
    )
    .await?;
    insert_product_sql(
        &pool,
        p2,
        "SKU-ATOM-2",
        "Produit Périssable 2",
        app.category_id,
        true,
        false,
        200_000,
        300_000,
    )
    .await?;

    let (_, po_body) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/purchase-orders",
        &app.manager_token,
        Some(json!({
            "supplier_id": supplier.id,
            "warehouse_id": app.warehouse_main_id,
            "lines": [
                { "product_id": p1, "ordered_quantity_millis": 10000, "unit_cost_centimes": 350_000, "vat_rate_bps": 1800 },
                { "product_id": p2, "ordered_quantity_millis": 10000, "unit_cost_centimes": 250_000, "vat_rate_bps": 1800 }
            ]
        })),
    )
    .await?;
    let po: PurchaseOrderDto = serde_json::from_str(&po_body)?;
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", po.id),
        &app.manager_token,
        Some(json!({ "expected_version": 1 })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);

    // Cas A : Ligne 1 valide + Ligne 2 périssable SANS date de péremption -> 422 et ROLLBACK complet
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po.id),
        &app.manager_token,
        Some(json!({
            "expected_version": 2,
            "lines": [
                { "product_id": p1, "received_quantity_millis": 5000 },
                { "product_id": p2, "received_quantity_millis": 5000, "batch_number": "LOT-BAD-1" }
            ]
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    assert_zero_reception_side_effects(&pool, po.id, p1, 300_000).await?;

    // Cas B : Panne injectée en plein milieu de la transaction SQL (après crédit SQL de la ligne 1)
    let hook: ReceiveMidTxHook =
        Arc::new(|| Err(AppError::Internal("panne simulée après ligne 1".to_owned())));
    let (faulty_router, _) = build_purchasing_router(
        &pool,
        Arc::new(UnavailablePaymentStatusProvider),
        Some(hook),
    )?;
    let future_date = (Utc::now() + Duration::days(180))
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    let (fault_st, _) = send_json(
        &faulty_router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/receive", po.id),
        &app.manager_token,
        Some(json!({
            "expected_version": 2,
            "lines": [
                { "product_id": p1, "received_quantity_millis": 5000 },
                {
                    "product_id": p2,
                    "received_quantity_millis": 5000,
                    "batch_number": "LOT-FAULT-1",
                    "expiry_date": future_date
                }
            ]
        })),
    )
    .await?;
    assert_eq!(fault_st, StatusCode::INTERNAL_SERVER_ERROR);

    assert_zero_reception_side_effects(&pool, po.id, p1, 300_000).await?;
    Ok(())
}

async fn assert_zero_reception_side_effects(
    pool: &PgPool,
    po_id: Uuid,
    p1: Uuid,
    expected_cump: i64,
) -> Result<(), sqlx::Error> {
    let stock_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stock_levels")
        .fetch_one(pool)
        .await?;
    let mov_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stock_movements")
        .fetch_one(pool)
        .await?;
    let receipt_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM goods_receipts WHERE purchase_order_id = $1")
            .bind(po_id)
            .fetch_one(pool)
            .await?;
    let batch_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM product_batches")
        .fetch_one(pool)
        .await?;
    let cump_p1: i64 =
        sqlx::query_scalar("SELECT avg_purchase_price_centimes FROM products WHERE id = $1")
            .bind(p1)
            .fetch_one(pool)
            .await?;
    let po_row =
        sqlx::query("SELECT status::TEXT AS status, version FROM purchase_orders WHERE id = $1")
            .bind(po_id)
            .fetch_one(pool)
            .await?;
    let po_status: String = po_row.try_get("status")?;
    let po_version: i64 = po_row.try_get("version")?;

    assert_eq!(
        stock_count, 0,
        "stock_levels doit être intact après rollback"
    );
    assert_eq!(
        mov_count, 0,
        "stock_movements doit être intact après rollback"
    );
    assert_eq!(
        receipt_count, 0,
        "goods_receipts doit être intact après rollback"
    );
    assert_eq!(
        batch_count, 0,
        "product_batches doit être intact après rollback"
    );
    assert_eq!(
        cump_p1, expected_cump,
        "CUMP doit être intact après rollback"
    );
    assert_eq!(po_status, "validated");
    assert_eq!(po_version, 2);
    Ok(())
}

// =============================================================================
// Test 5 : Double réception identique (Amendement 7) + 20 créations concurrentes
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn optimistic_lock_double_reception_and_concurrent_gapless_numbering(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool).await?;
    let supplier = create_supplier_api(&app, "SUP-CONC", "Fournisseur Concurrence").await?;
    let prod_id = Uuid::now_v7();
    insert_product_sql(
        &pool,
        prod_id,
        "SKU-CONC-01",
        "Sac Ciment Concurrence",
        app.category_id,
        false,
        false,
        400_000,
        460_000,
    )
    .await?;

    // 1. 20 créations simultanées de brouillons -> 20 numéros BC-AAAA-NNNN consécutifs sans trou
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let router = app.router.clone();
        let token = app.manager_token.clone();
        let sup_id = supplier.id;
        let wh_id = app.warehouse_main_id;
        set.spawn(async move {
            send_json(
                &router,
                Method::POST,
                "/api/v1/purchase-orders",
                &token,
                Some(json!({
                    "supplier_id": sup_id,
                    "warehouse_id": wh_id,
                    "lines": [{ "product_id": prod_id, "ordered_quantity_millis": 10000, "unit_cost_centimes": 410_000, "vat_rate_bps": 1800 }]
                })),
            )
            .await
            .map_err(|e| e.to_string())
        });
    }

    let mut po_ids = Vec::with_capacity(20);
    let mut sequences = Vec::with_capacity(20);
    while let Some(joined) = set.join_next().await {
        let (st, body) = joined??;
        assert_eq!(st, StatusCode::CREATED, "concurrent create failed: {body}");
        let dto: PurchaseOrderDto = serde_json::from_str(&body)?;
        let seq: u32 = dto
            .order_number
            .split('-')
            .nth(2)
            .ok_or("format BC invalide")?
            .parse()?;
        sequences.push(seq);
        po_ids.push(dto.id);
    }
    sequences.sort_unstable();
    let expected_seq: Vec<u32> = (1..=20).collect();
    assert_eq!(
        sequences, expected_seq,
        "Numérotation BC doit être sans trou 1..=20"
    );

    // 2. Double réception du même payload (séquentielle puis concurrente) sur po_ids[0]
    let target_po = po_ids[0];
    let (st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{target_po}/validate"),
        &app.manager_token,
        Some(json!({ "expected_version": 1 })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);

    let payload_v2 = json!({
        "expected_version": 2,
        "delivery_note_ref": "BL-DOUBLE-1",
        "lines": [{ "product_id": prod_id, "received_quantity_millis": 5000 }]
    });

    // Séquentielle : 1re -> 200, 2e avec même expected_version -> 409
    let (r1_st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{target_po}/receive"),
        &app.manager_token,
        Some(payload_v2.clone()),
    )
    .await?;
    assert_eq!(r1_st, StatusCode::OK);

    let (r2_st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{target_po}/receive"),
        &app.manager_token,
        Some(payload_v2),
    )
    .await?;
    assert_eq!(r2_st, StatusCode::CONFLICT);
    assert_stock_equals_movements_sum(&pool, prod_id, 5_000).await?;

    // Concurrente : deux appels simultanés avec le même payload (expected_version: 3, 5000 millis)
    let payload_v3 = json!({
        "expected_version": 3,
        "delivery_note_ref": "BL-DOUBLE-CONC",
        "lines": [{ "product_id": prod_id, "received_quantity_millis": 5000 }]
    });
    let receive_uri = format!("/api/v1/purchase-orders/{target_po}/receive");
    let (res_a, res_b) = tokio::join!(
        send_json(
            &app.router,
            Method::POST,
            &receive_uri,
            &app.manager_token,
            Some(payload_v3.clone()),
        ),
        send_json(
            &app.router,
            Method::POST,
            &receive_uri,
            &app.manager_token,
            Some(payload_v3),
        )
    );
    let (st_a, _) = res_a?;
    let (st_b, _) = res_b?;
    let mut statuses = [st_a, st_b];
    statuses.sort_by_key(StatusCode::as_u16);
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::CONFLICT],
        "Exactement une réception doit réussir (200) et l'autre échouer (409)"
    );

    // Stock crédité exactement 10_000 millis (5 + 5), jamais 15_000 !
    assert_stock_equals_movements_sum(&pool, prod_id, 10_000).await?;
    Ok(())
}

// =============================================================================
// Test 6 : Non-deadlock ADR-0004 (réception + ventes concurrentes mêmes produits)
// =============================================================================

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_reception_and_sale_same_products_zero_deadlock(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool).await?;
    let supplier = create_supplier_api(&app, "SUP-DEADLOCK", "Fournisseur ADR-0004").await?;

    let p1 = Uuid::parse_str("01930000-0000-7000-8900-000000000001")?;
    let p2 = Uuid::parse_str("01930000-0000-7000-8900-000000000002")?;
    insert_product_sql(
        &pool,
        p1,
        "SKU-DL-01",
        "Produit Concurrence 1",
        app.category_id,
        false,
        false,
        400_000,
        460_000,
    )
    .await?;
    insert_product_sql(
        &pool,
        p2,
        "SKU-DL-02",
        "Produit Concurrence 2",
        app.category_id,
        false,
        false,
        300_000,
        360_000,
    )
    .await?;

    // Stock initial : 50 unités de p1 et 50 unités de p2
    seed_initial_stock(
        &pool,
        p1,
        app.warehouse_main_id,
        app.admin_id,
        50_000,
        400_000,
    )
    .await?;
    seed_initial_stock(
        &pool,
        p2,
        app.warehouse_main_id,
        app.admin_id,
        50_000,
        300_000,
    )
    .await?;

    // BC validé portant sur 100 unités de p1 et 100 unités de p2
    let (_, po_body) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/purchase-orders",
        &app.manager_token,
        Some(json!({
            "supplier_id": supplier.id,
            "warehouse_id": app.warehouse_main_id,
            "lines": [
                { "product_id": p2, "ordered_quantity_millis": 100_000, "unit_cost_centimes": 310_000, "vat_rate_bps": 1800 },
                { "product_id": p1, "ordered_quantity_millis": 100_000, "unit_cost_centimes": 420_000, "vat_rate_bps": 1800 }
            ]
        })),
    )
    .await?;
    let po: PurchaseOrderDto = serde_json::from_str(&po_body)?;
    let (val_st, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/purchase-orders/{}/validate", po.id),
        &app.manager_token,
        Some(json!({ "expected_version": 1 })),
    )
    .await?;
    assert_eq!(val_st, StatusCode::OK);

    // 10 rounds simultanés : réception HTTP [p2, p1] (+5) + vente SQL [p2, p1] (-3) + vente SQL [p1, p2] (-2)
    let rounds: i64 = 10;
    let receive_uri = format!("/api/v1/purchase-orders/{}/receive", po.id);
    let sale_a_items = [(p2, 3_000), (p1, 3_000)];
    let sale_b_items = [(p1, 2_000), (p2, 2_000)];
    for round in 0..rounds {
        let expected_version = 2 + round;
        let receive_fut = send_json(
            &app.router,
            Method::POST,
            &receive_uri,
            &app.manager_token,
            Some(json!({
                "expected_version": expected_version,
                "lines": [
                    { "product_id": p2, "received_quantity_millis": 5000 },
                    { "product_id": p1, "received_quantity_millis": 5000 }
                ]
            })),
        );
        let sale_a_fut =
            execute_adr0004_sale_tx(&pool, app.warehouse_main_id, app.admin_id, &sale_a_items);
        let sale_b_fut =
            execute_adr0004_sale_tx(&pool, app.warehouse_main_id, app.admin_id, &sale_b_items);

        let (rec_res, sale_a_res, sale_b_res) = tokio::join!(receive_fut, sale_a_fut, sale_b_fut);
        let (rec_st, rec_body) = rec_res?;
        assert_eq!(
            rec_st,
            StatusCode::OK,
            "Round {round} reception failed (deadlock?): {rec_body}"
        );
        sale_a_res.map_err(|e| format!("Round {round} sale A failed (deadlock?): {e}"))?;
        sale_b_res.map_err(|e| format!("Round {round} sale B failed (deadlock?): {e}"))?;
    }

    // Stock net attendu : 50 + 10*5 - 10*3 - 10*2 = 50.000 pour p1 et p2, strictement égal à SUM(stock_movements)
    assert_stock_equals_movements_sum(&pool, p1, 50_000).await?;
    assert_stock_equals_movements_sum(&pool, p2, 50_000).await?;
    Ok(())
}

/// Simule une transaction de vente concurrente respectant l'ordre global de verrouillage `ADR-0004` :
/// tri déterministe par `product_id ASC` -> verrou `products (FOR KEY SHARE)` -> verrou `stock_levels (FOR UPDATE)`.
async fn execute_adr0004_sale_tx(
    pool: &PgPool,
    warehouse_id: Uuid,
    seller_id: Uuid,
    unsorted_items: &[(Uuid, i64)],
) -> Result<(), sqlx::Error> {
    let mut items = unsorted_items.to_vec();
    items.sort_by_key(|(pid, _)| *pid);
    let product_ids: Vec<Uuid> = items.iter().map(|(pid, _)| *pid).collect();

    let mut tx = pool.begin().await?;

    // ADR-0004 : verrou products (id ASC) puis stock_levels (product_id ASC, warehouse_id ASC, batch_id ASC NULLS FIRST)
    let _ = sqlx::query("SELECT id FROM products WHERE id = ANY($1) ORDER BY id ASC FOR KEY SHARE")
        .bind(&product_ids)
        .fetch_all(&mut *tx)
        .await?;

    let _ = sqlx::query(
        r"SELECT id FROM stock_levels
          WHERE product_id = ANY($1)
          ORDER BY product_id ASC, warehouse_id ASC, batch_id ASC NULLS FIRST
          FOR UPDATE",
    )
    .bind(&product_ids)
    .fetch_all(&mut *tx)
    .await?;

    for (pid, qty_millis) in items {
        let balance_after: i64 = sqlx::query_scalar(
            r"UPDATE stock_levels
              SET quantity = quantity - ($1::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                  version = version + 1
              WHERE product_id = $2 AND warehouse_id = $3 AND batch_id IS NULL
              RETURNING (quantity * 1000)::BIGINT",
        )
        .bind(qty_millis)
        .bind(pid)
        .bind(warehouse_id)
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            r"INSERT INTO stock_movements (
                movement_type, quantity, unit_cost_centimes, balance_after,
                product_id, warehouse_id, batch_id, reference_type, user_id
              ) VALUES (
                'sale'::movement_type,
                -($1::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                0,
                ($2::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                $3, $4, NULL, 'concurrent_sale_test', $5
              )",
        )
        .bind(qty_millis)
        .bind(balance_after)
        .bind(pid)
        .bind(warehouse_id)
        .bind(seller_id)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(())
}
