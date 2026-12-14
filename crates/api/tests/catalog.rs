//! Tests d'intégration PostgreSQL 16 complets du module **Catalogue** (`SunuStock`).
//!
//! Couvre :
//! - CRUD complet catégories (arbre 2 niveaux, cycle, `DELETE` 409 / archivage / suppression) et produits
//! - Doublons SKU / EAN-13 (`409`), validation métier (`422`), archivage / restauration + collision EAN (`K5`)
//! - Masquage du CUMP pour le Vendeur sur **chaque** endpoint (liste, détail, by-barcode — amendement `K3`)
//! - RBAC Vendeur refusé en écriture + cloisonnement `user_warehouses` (`RG-23`)
//! - Recherche tolérante aux fautes (`q=cimant`) & accents (`q=edition`) avec preuve `EXPLAIN ANALYZE` (`K2`)
//! - Pagination keyset complète sur > 150 produits (zéro doublon, zéro trou) et filtres combinés
//! - Upload photo multipart : > 2 Mo (`413`), faux JPEG exécutable (`415`), bombe pixels `10000×10000` (`422`),
//!   remplacement supprimant l'ancien fichier disque, `GET /photo` protégé JWT + `Cache-Control` (`K7`)

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, Utc};
use http_body_util::BodyExt;
use image::{DynamicImage, ImageFormat, RgbImage};
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::collections::HashSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router};
use sunustock_application::{
    AlertService, AnalyticsService, AuditService, AuthService, CatalogService, HealthService,
    PurchasingService, RequestContext, StockService, UnavailablePaymentStatusProvider,
};
use sunustock_infrastructure::{
    Argon2PasswordHasher, ImagePhotoProcessor, JwtTokenService, LocalDiskFileStorage,
    MAX_PHOTO_UPLOAD_BYTES, MAX_STORED_DIMENSION, PgAlertRepository, PgAlertRuleRepository,
    PgAnalyticsRepository, PgAuditLogRepository, PgCategoryRepository, PgInventoryRepository,
    PgNotificationOutboxRepository, PgProductRepository, PgPurchaseOrderRepository,
    PgPurchasingUnitOfWork, PgRecipientResolver, PgRefreshTokenRepository, PgStockRepository,
    PgStockUnitOfWork, PgSupplierRepository, PgTransferRepository, PgUserRepository,
    PgWarehouseAccessRepository, PostgresReadinessProbe, SystemClock,
};
use sunustock_shared::{
    AuthTokensResponse, CategoryDeletionResponse, CategoryDto, CategoryTreeResponse,
    CreateUserRequest, ProductDto, ProductListResponse, ProductPhotoResponse,
};
use tower::ServiceExt;
use uuid::Uuid;

const TEST_SECRET: &str = "sunustock-catalog-integration-test-jwt-secret-64-chars-minimum!";

struct TempMediaDir(PathBuf);

impl TempMediaDir {
    fn new(prefix: &str) -> Self {
        Self(std::env::temp_dir().join(format!("sunustock-{prefix}-{}", Uuid::now_v7())))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempMediaDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct TestApp {
    router: Router,
    admin_token: String,
    manager_token: String,
    seller_token: String,
    seller_id: Uuid,
    _media_dir: TempMediaDir,
    media_root: PathBuf,
}

fn build_catalog_test_router(
    pool: &PgPool,
    media_root: &Path,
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
        Arc::new(LocalDiskFileStorage::new(media_root)),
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

async fn setup_app(pool: &PgPool, prefix: &str) -> Result<TestApp, Box<dyn std::error::Error>> {
    let media_dir = TempMediaDir::new(prefix);
    let media_root = media_dir.path().to_path_buf();
    let (router, auth) = build_catalog_test_router(pool, &media_root)?;

    let admin_pwd = "AdminCasamance#2026!";
    let mgr_pwd = "ManagerZiguinchor#26!";
    let seller_pwd = "VendeurBoucotte#2026!";

    let _ = auth
        .create_initial_admin("Admin Test", "admin-cat@sunustock.sn", admin_pwd)
        .await?;
    let admin_login = auth
        .login(
            "admin-cat@sunustock.sn",
            admin_pwd,
            &RequestContext::default(),
        )
        .await?;
    let admin_principal = auth.authenticate_bearer(&admin_login.access_token).await?;

    let _ = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Gestionnaire Test".to_owned(),
                email: "manager-cat@sunustock.sn".to_owned(),
                phone: None,
                password: mgr_pwd.to_owned(),
                role: "stock_manager".to_owned(),
            },
            &RequestContext::default(),
        )
        .await?;
    let seller_user = auth
        .create_user(
            &admin_principal,
            &CreateUserRequest {
                full_name: "Vendeur Test".to_owned(),
                email: "seller-cat@sunustock.sn".to_owned(),
                phone: None,
                password: seller_pwd.to_owned(),
                role: "seller".to_owned(),
            },
            &RequestContext::default(),
        )
        .await?;

    let mgr_login: AuthTokensResponse = auth
        .login(
            "manager-cat@sunustock.sn",
            mgr_pwd,
            &RequestContext::default(),
        )
        .await?;
    let seller_login: AuthTokensResponse = auth
        .login(
            "seller-cat@sunustock.sn",
            seller_pwd,
            &RequestContext::default(),
        )
        .await?;

    Ok(TestApp {
        router,
        admin_token: admin_login.access_token,
        manager_token: mgr_login.access_token,
        seller_token: seller_login.access_token,
        seller_id: seller_user.id,
        _media_dir: media_dir,
        media_root,
    })
}

async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> Result<(StatusCode, HeaderMap, String), Box<dyn std::error::Error>> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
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
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await?.to_bytes();
    Ok((status, headers, String::from_utf8(bytes.to_vec())?))
}

async fn send_raw(
    app: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> Result<(StatusCode, HeaderMap, Vec<u8>), Box<dyn std::error::Error>> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(ct) = content_type {
        builder = builder.header(header::CONTENT_TYPE, ct);
    }
    let resp = app.clone().oneshot(builder.body(Body::from(body))?).await?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await?.to_bytes().to_vec();
    Ok((status, headers, bytes))
}

fn build_multipart_body(
    boundary: &str,
    field_name: &str,
    filename: &str,
    content_type: &str,
    file_bytes: &[u8],
) -> Vec<u8> {
    let mut body = Vec::with_capacity(file_bytes.len() + 256);
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"{field_name}\"; filename=\"{filename}\"\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
    body.extend_from_slice(file_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn generate_image(width: u32, height: u32, fmt: ImageFormat) -> Result<Vec<u8>, String> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
        let r = u8::try_from((x * 13) % 256).unwrap_or(0);
        let g = u8::try_from((y * 17) % 256).unwrap_or(0);
        image::Rgb([r, g, 90])
    }));
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), fmt)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// Construit un PNG minimal valide déclarant `width × height` pixels (< 100 octets) pour tester
/// la protection anti-bombe de décompression pixels/RAM.
fn craft_pixel_bomb_png(width: u32, height: u32) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }
    fn push_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], payload: &[u8]) {
        let len = u32::try_from(payload.len()).unwrap_or(0);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&chunk_type);
        out.extend_from_slice(payload);
        let mut crc_in = Vec::with_capacity(4 + payload.len());
        crc_in.extend_from_slice(&chunk_type);
        crc_in.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&crc_in).to_be_bytes());
    }
    let mut png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    push_chunk(&mut png, *b"IHDR", &ihdr);
    push_chunk(&mut png, *b"IEND", &[]);
    png
}

fn valid_ean13(prefix12: u64) -> String {
    let base = format!("{prefix12:012}");
    let sum: u32 = base
        .bytes()
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0');
            if i % 2 == 0 { d } else { d * 3 }
        })
        .sum();
    let check = (10 - (sum % 10)) % 10;
    format!("{base}{check}")
}

async fn seed_category_and_product(
    app: &TestApp,
    sku: &str,
    barcode: &str,
    cump: i64,
    sale_price: i64,
) -> Result<(CategoryDto, ProductDto), Box<dyn std::error::Error>> {
    let (s_cat, _, b_cat) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/categories",
        Some(&app.manager_token),
        Some(json!({
            "code": format!("CAT-{}", &sku[sku.len().saturating_sub(4)..]),
            "name": format!("Catégorie {sku}")
        })),
    )
    .await?;
    assert_eq!(s_cat, StatusCode::CREATED, "cat create failed: {b_cat}");
    let cat: CategoryDto = serde_json::from_str(&b_cat)?;

    let (s_prod, _, b_prod) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/products",
        Some(&app.manager_token),
        Some(json!({
            "sku": sku,
            "barcode": barcode,
            "name": format!("Produit {sku}"),
            "category_id": cat.id,
            "unit": "bag",
            "avg_purchase_price_centimes": cump,
            "sale_price_centimes": sale_price,
            "vat_rate_bps": 1800,
            "min_stock_threshold_millis": 10000
        })),
    )
    .await?;
    assert_eq!(s_prod, StatusCode::CREATED, "prod create failed: {b_prod}");
    let prod: ProductDto = serde_json::from_str(&b_prod)?;
    Ok((cat, prod))
}

#[sqlx::test(migrations = "../../migrations")]
async fn catalog_categories_crud_tree_hierarchy_and_delete_vs_archive_semantics(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool, "cats").await?;

    // 1. Créer Famille + Sous-famille
    let (s1, _, b1) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/categories",
        Some(&app.manager_token),
        Some(json!({ "code": "fam-gros", "name": "Gros Oeuvre" })),
    )
    .await?;
    assert_eq!(s1, StatusCode::CREATED);
    let fam: CategoryDto = serde_json::from_str(&b1)?;
    assert_eq!(fam.code, "FAM-GROS");

    let (s2, _, b2) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/categories",
        Some(&app.manager_token),
        Some(json!({ "code": "cat-cim", "name": "Ciments", "parent_id": fam.id })),
    )
    .await?;
    assert_eq!(s2, StatusCode::CREATED);
    let sub: CategoryDto = serde_json::from_str(&b2)?;

    // Doublon code -> 409 Conflict RFC 7807
    let (s_dup, h_dup, _) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/categories",
        Some(&app.manager_token),
        Some(json!({ "code": "CAT-CIM", "name": "Doublon" })),
    )
    .await?;
    assert_eq!(s_dup, StatusCode::CONFLICT);
    assert_eq!(
        h_dup
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );

    // Profondeur 3 interdite -> 422
    let (s_depth3, _, _) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/categories",
        Some(&app.manager_token),
        Some(json!({ "code": "cat-3", "name": "Niveau 3", "parent_id": sub.id })),
    )
    .await?;
    assert_eq!(s_depth3, StatusCode::UNPROCESSABLE_ENTITY);

    // Cycle via PATCH (auto-parentalité et rattachement sous son enfant) -> 422
    let (s_self, _, _) = send_json(
        &app.router,
        Method::PATCH,
        &format!("/api/v1/categories/{}", fam.id),
        Some(&app.manager_token),
        Some(json!({ "parent_id": fam.id })),
    )
    .await?;
    assert_eq!(s_self, StatusCode::UNPROCESSABLE_ENTITY);

    let (s_cyc, _, _) = send_json(
        &app.router,
        Method::PATCH,
        &format!("/api/v1/categories/{}", fam.id),
        Some(&app.manager_token),
        Some(json!({ "parent_id": sub.id })),
    )
    .await?;
    assert_eq!(s_cyc, StatusCode::UNPROCESSABLE_ENTITY);

    // Modification nom + GET arbre
    let (s_upd, _, b_upd) = send_json(
        &app.router,
        Method::PATCH,
        &format!("/api/v1/categories/{}", sub.id),
        Some(&app.manager_token),
        Some(json!({ "name": "Ciments & Mortiers" })),
    )
    .await?;
    assert_eq!(s_upd, StatusCode::OK);
    let sub_upd: CategoryDto = serde_json::from_str(&b_upd)?;
    assert_eq!(sub_upd.name, "Ciments & Mortiers");

    let (s_tree, _, b_tree) = send_json(
        &app.router,
        Method::GET,
        "/api/v1/categories",
        Some(&app.seller_token),
        None,
    )
    .await?;
    assert_eq!(s_tree, StatusCode::OK);
    let tree: CategoryTreeResponse = serde_json::from_str(&b_tree)?;
    assert_eq!(tree.items.len(), 1);
    assert_eq!(tree.items[0].children.len(), 1);
    assert_eq!(tree.items[0].children[0].name, "Ciments & Mortiers");

    // 2. DELETE famille contenant une sous-catégorie active -> 409 Conflict
    let (s_del_parent, _, _) = send_json(
        &app.router,
        Method::DELETE,
        &format!("/api/v1/categories/{}", fam.id),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_del_parent, StatusCode::CONFLICT);

    // 3. Attacher un produit à `sub` -> DELETE `sub` refusé (409)
    let (s_p, _, b_p) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/products",
        Some(&app.manager_token),
        Some(json!({
            "sku": "SUNU-DEL-01",
            "name": "Ciment Test Suppression",
            "category_id": sub.id,
            "unit": "bag",
            "sale_price_centimes": 465_000
        })),
    )
    .await?;
    assert_eq!(s_p, StatusCode::CREATED);
    let prod: ProductDto = serde_json::from_str(&b_p)?;

    let (s_del_with_prod, _, _) = send_json(
        &app.router,
        Method::DELETE,
        &format!("/api/v1/categories/{}", sub.id),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_del_with_prod, StatusCode::CONFLICT);

    // 4. Archiver le produit -> DELETE `sub` doit ARCHIVER (et non supprimer) car historique présent (Amendement 7)
    let (s_arch_p, _, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/products/{}/archive", prod.id),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_arch_p, StatusCode::OK);

    let (s_arch_cat, _, b_arch_cat) = send_json(
        &app.router,
        Method::DELETE,
        &format!("/api/v1/categories/{}", sub.id),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_arch_cat, StatusCode::OK);
    let del_res: CategoryDeletionResponse = serde_json::from_str(&b_arch_cat)?;
    assert_eq!(del_res.mode, "archived");
    assert!(del_res.deleted_at.is_some());

    // Ligne toujours présente en base avec deleted_at non nul (historique produit préservé)
    let row_archived: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT deleted_at FROM categories WHERE id = $1")
            .bind(sub.id)
            .fetch_one(&pool)
            .await?;
    assert!(row_archived.is_some());

    // 5. Catégorie vierge (jamais aucun produit ni enfant) -> suppression physique (`mode == "deleted"`)
    let (s_empty, _, b_empty) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/categories",
        Some(&app.manager_token),
        Some(json!({ "code": "CAT-TEMP", "name": "Catégorie Temporaire" })),
    )
    .await?;
    assert_eq!(s_empty, StatusCode::CREATED);
    let temp_cat: CategoryDto = serde_json::from_str(&b_empty)?;

    let (s_phys, _, b_phys) = send_json(
        &app.router,
        Method::DELETE,
        &format!("/api/v1/categories/{}", temp_cat.id),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_phys, StatusCode::OK);
    let phys_res: CategoryDeletionResponse = serde_json::from_str(&b_phys)?;
    assert_eq!(phys_res.mode, "deleted");
    assert!(phys_res.deleted_at.is_none());

    let still_exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM categories WHERE id = $1")
        .bind(temp_cat.id)
        .fetch_one(&pool)
        .await?;
    assert_eq!(still_exists, 0);

    // Vérifier audit_log
    let audit_actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE resource_type = 'category' ORDER BY seq ASC",
    )
    .fetch_all(&pool)
    .await?;
    assert!(audit_actions.contains(&"category.created".to_owned()));
    assert!(audit_actions.contains(&"category.updated".to_owned()));
    assert!(audit_actions.contains(&"category.archived".to_owned()));
    assert!(audit_actions.contains(&"category.deleted".to_owned()));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn catalog_products_crud_duplicates_validation_archive_restore_and_audit(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool, "prod-crud").await?;
    let ean1 = valid_ean13(604_100_000_001);

    let (cat, created) =
        seed_category_and_product(&app, "SUNU-CRUD-01", &ean1, 410_000, 465_000).await?;
    assert_eq!(created.sku, "SUNU-CRUD-01");
    assert_eq!(created.barcode.as_deref(), Some(ean1.as_str()));
    assert_eq!(created.avg_purchase_price_centimes, Some(410_000));

    // Doublon code-barres EAN-13 actif -> 409 Conflict RFC 7807
    let (s_dup_ean, _, _) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/products",
        Some(&app.manager_token),
        Some(json!({
            "sku": "SUNU-CRUD-02",
            "barcode": ean1,
            "name": "Autre Ciment",
            "category_id": cat.id,
            "unit": "bag",
            "sale_price_centimes": 470_000
        })),
    )
    .await?;
    assert_eq!(s_dup_ean, StatusCode::CONFLICT);

    // Doublon SKU -> 409 Conflict
    let (s_dup_sku, _, _) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/products",
        Some(&app.manager_token),
        Some(json!({
            "sku": "SUNU-CRUD-01",
            "name": "Doublon SKU",
            "category_id": cat.id,
            "unit": "bag",
            "sale_price_centimes": 470_000
        })),
    )
    .await?;
    assert_eq!(s_dup_sku, StatusCode::CONFLICT);

    // Validations 422 : EAN invalide, prix négatif, seuil négatif
    for invalid_payload in [
        json!({ "sku": "SUNU-V1", "barcode": "4006381333932", "name": "Bad EAN", "category_id": cat.id, "unit": "unit", "sale_price_centimes": 1000 }),
        json!({ "sku": "SUNU-V2", "name": "Prix Negatif", "category_id": cat.id, "unit": "unit", "sale_price_centimes": -50 }),
        json!({ "sku": "SUNU-V3", "name": "Seuil Negatif", "category_id": cat.id, "unit": "unit", "sale_price_centimes": 1000, "min_stock_threshold_millis": -1 }),
    ] {
        let (st, _, _) = send_json(
            &app.router,
            Method::POST,
            "/api/v1/products",
            Some(&app.manager_token),
            Some(invalid_payload),
        )
        .await?;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    }

    // PATCH produit
    let (s_patch, _, b_patch) = send_json(
        &app.router,
        Method::PATCH,
        &format!("/api/v1/products/{}", created.id),
        Some(&app.manager_token),
        Some(json!({
            "name": "Ciment Portland Modifié",
            "sale_price_centimes": 480_000,
            "purchase_pack_label": "Palette 40",
            "purchase_pack_factor_millis": 40_000
        })),
    )
    .await?;
    assert_eq!(s_patch, StatusCode::OK);
    let patched: ProductDto = serde_json::from_str(&b_patch)?;
    assert_eq!(patched.name, "Ciment Portland Modifié");
    assert_eq!(patched.sale_price_centimes, 480_000);
    assert_eq!(patched.purchase_pack_factor_millis, Some(40_000));

    // Archive -> masqué par défaut, visible avec archived=true
    let (s_arch, _, b_arch) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/products/{}/archive", created.id),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_arch, StatusCode::OK);
    let archived: ProductDto = serde_json::from_str(&b_arch)?;
    assert!(archived.is_archived);
    assert!(archived.deleted_at.is_some());

    let (_, _, b_active) = send_json(
        &app.router,
        Method::GET,
        "/api/v1/products",
        Some(&app.manager_token),
        None,
    )
    .await?;
    let active_list: ProductListResponse = serde_json::from_str(&b_active)?;
    assert_eq!(active_list.items.len(), 0);

    let (_, _, b_only_arch) = send_json(
        &app.router,
        Method::GET,
        "/api/v1/products?archived=true",
        Some(&app.manager_token),
        None,
    )
    .await?;
    let arch_list: ProductListResponse = serde_json::from_str(&b_only_arch)?;
    assert_eq!(arch_list.items.len(), 1);

    // Un nouveau produit actif peut reprendre l'EAN-13 d'un produit archivé (RG-03/RG-25) ->
    // puis la restauration du premier doit échouer en 409 Conflict (K5) !
    let (s_reuse, _, b_reuse) = send_json(
        &app.router,
        Method::POST,
        "/api/v1/products",
        Some(&app.manager_token),
        Some(json!({
            "sku": "SUNU-CRUD-REUSE",
            "barcode": ean1,
            "name": "Nouveau Produit Même EAN",
            "category_id": cat.id,
            "unit": "bag",
            "sale_price_centimes": 500_000
        })),
    )
    .await?;
    assert_eq!(s_reuse, StatusCode::CREATED);
    let reused: ProductDto = serde_json::from_str(&b_reuse)?;

    let (s_restore_conflict, _, _) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/products/{}/restore", created.id),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_restore_conflict, StatusCode::CONFLICT);

    // Libère l'EAN sur le second produit -> restauration réussit !
    let (s_clear, _, _) = send_json(
        &app.router,
        Method::PATCH,
        &format!("/api/v1/products/{}", reused.id),
        Some(&app.manager_token),
        Some(json!({ "clear_barcode": true })),
    )
    .await?;
    assert_eq!(s_clear, StatusCode::OK);

    let (s_restore_ok, _, b_restored) = send_json(
        &app.router,
        Method::POST,
        &format!("/api/v1/products/{}/restore", created.id),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_restore_ok, StatusCode::OK);
    let restored: ProductDto = serde_json::from_str(&b_restored)?;
    assert!(!restored.is_archived);
    assert!(restored.deleted_at.is_none());

    // Piste d'audit complète avec before_state / after_state
    let audit_rows = sqlx::query(
        "SELECT action, before_state, after_state FROM audit_log WHERE resource_type = 'product' AND resource_id = $1 ORDER BY seq ASC",
    )
    .bind(created.id)
    .fetch_all(&pool)
    .await?;
    let actions: Vec<String> = audit_rows
        .iter()
        .map(|r| r.get::<String, _>("action"))
        .collect();
    assert_eq!(
        actions,
        vec![
            "product.created",
            "product.updated",
            "product.archived",
            "product.restored"
        ]
    );
    assert!(
        audit_rows[1]
            .get::<Option<Value>, _>("before_state")
            .is_some()
    );
    assert!(
        audit_rows[1]
            .get::<Option<Value>, _>("after_state")
            .is_some()
    );
    Ok(())
}

/// Amendement 3 (K3) — Test dédié #1 : masquage du CUMP pour le Vendeur sur `GET /api/v1/products` (liste).
#[sqlx::test(migrations = "../../migrations")]
async fn seller_cump_is_hidden_on_list_endpoint(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool, "cump-list").await?;
    let ean = valid_ean13(604_200_000_001);
    let _ = seed_category_and_product(&app, "SUNU-CUMP-L1", &ean, 325_000, 450_000).await?;

    // Vendeur : la clé JSON `avg_purchase_price_centimes` est TOTALEMENT absente
    let (s_sel, _, raw_sel) = send_json(
        &app.router,
        Method::GET,
        "/api/v1/products",
        Some(&app.seller_token),
        None,
    )
    .await?;
    assert_eq!(s_sel, StatusCode::OK);
    assert!(
        !raw_sel.contains("avg_purchase_price_centimes"),
        "CUMP exposé au Vendeur sur GET /products: {raw_sel}"
    );
    assert!(!raw_sel.contains("325000"));

    // Gestionnaire & Admin : CUMP bien présent
    for token in [&app.manager_token, &app.admin_token] {
        let (st, _, raw) = send_json(
            &app.router,
            Method::GET,
            "/api/v1/products",
            Some(token),
            None,
        )
        .await?;
        assert_eq!(st, StatusCode::OK);
        let page: ProductListResponse = serde_json::from_str(&raw)?;
        assert_eq!(page.items[0].avg_purchase_price_centimes, Some(325_000));
    }
    Ok(())
}

/// Amendement 3 (K3) — Test dédié #2 : masquage du CUMP pour le Vendeur sur `GET /api/v1/products/{id}` (détail).
#[sqlx::test(migrations = "../../migrations")]
async fn seller_cump_is_hidden_on_detail_endpoint(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool, "cump-detail").await?;
    let ean = valid_ean13(604_200_000_002);
    let (_, prod) = seed_category_and_product(&app, "SUNU-CUMP-D1", &ean, 287_500, 390_000).await?;
    let uri = format!("/api/v1/products/{}", prod.id);

    let (s_sel, _, raw_sel) = send_json(
        &app.router,
        Method::GET,
        &uri,
        Some(&app.seller_token),
        None,
    )
    .await?;
    assert_eq!(s_sel, StatusCode::OK);
    assert!(
        !raw_sel.contains("avg_purchase_price_centimes"),
        "CUMP exposé au Vendeur sur GET /products/{{id}}: {raw_sel}"
    );
    assert!(!raw_sel.contains("287500"));

    let (s_mgr, _, raw_mgr) = send_json(
        &app.router,
        Method::GET,
        &uri,
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_mgr, StatusCode::OK);
    let dto: ProductDto = serde_json::from_str(&raw_mgr)?;
    assert_eq!(dto.avg_purchase_price_centimes, Some(287_500));
    Ok(())
}

/// Amendement 3 (K3) — Test dédié #3 : masquage du CUMP pour le Vendeur sur `GET /api/v1/products/by-barcode/{code}`.
#[sqlx::test(migrations = "../../migrations")]
async fn seller_cump_is_hidden_on_by_barcode_endpoint(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool, "cump-barcode").await?;
    let ean = valid_ean13(604_200_000_003);
    let _ = seed_category_and_product(&app, "SUNU-CUMP-B1", &ean, 199_900, 295_000).await?;
    let uri = format!("/api/v1/products/by-barcode/{ean}");

    let (s_sel, _, raw_sel) = send_json(
        &app.router,
        Method::GET,
        &uri,
        Some(&app.seller_token),
        None,
    )
    .await?;
    assert_eq!(s_sel, StatusCode::OK);
    assert!(
        !raw_sel.contains("avg_purchase_price_centimes"),
        "CUMP exposé au Vendeur sur GET /products/by-barcode/{{code}}: {raw_sel}"
    );
    assert!(!raw_sel.contains("199900"));

    let (s_adm, _, raw_adm) =
        send_json(&app.router, Method::GET, &uri, Some(&app.admin_token), None).await?;
    assert_eq!(s_adm, StatusCode::OK);
    let dto: ProductDto = serde_json::from_str(&raw_adm)?;
    assert_eq!(dto.avg_purchase_price_centimes, Some(199_900));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn rbac_denies_seller_writes_and_scopes_seller_warehouses(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool, "rbac-scope").await?;
    let ean = valid_ean13(604_300_000_001);
    let (cat, prod) =
        seed_category_and_product(&app, "SUNU-RBAC-01", &ean, 100_000, 150_000).await?;

    // Créer 2 dépôts et n'affecter que le premier au Vendeur (RG-23)
    let wh_boucotte = Uuid::now_v7();
    let wh_tilene = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO warehouses (id, code, name, warehouse_type) VALUES ($1, 'WH-BOU', 'Magasin Boucotte', 'main_store'), ($2, 'WH-TIL', 'Entrepôt Tilène', 'warehouse')",
    )
    .bind(wh_boucotte)
    .bind(wh_tilene)
    .execute(&pool)
    .await?;
    sqlx::query("INSERT INTO user_warehouses (user_id, warehouse_id) VALUES ($1, $2)")
        .bind(app.seller_id)
        .bind(wh_boucotte)
        .execute(&pool)
        .await?;
    sqlx::query(
        "INSERT INTO stock_levels (product_id, warehouse_id, quantity) VALUES ($1, $2, 6.000), ($1, $3, 40.000)",
    )
    .bind(prod.id)
    .bind(wh_boucotte)
    .bind(wh_tilene)
    .execute(&pool)
    .await?;

    // 1. Vendeur voit 6.000 (Boucotte -> low car seuil 10.000), Gestionnaire voit 46.000 (ok)
    let (_, _, b_sel) = send_json(
        &app.router,
        Method::GET,
        &format!("/api/v1/products/{}", prod.id),
        Some(&app.seller_token),
        None,
    )
    .await?;
    let sel_dto: ProductDto = serde_json::from_str(&b_sel)?;
    assert_eq!(sel_dto.stock_quantity_millis, 6_000);
    assert_eq!(sel_dto.stock_status, "low");

    let (_, _, b_mgr) = send_json(
        &app.router,
        Method::GET,
        &format!("/api/v1/products/{}", prod.id),
        Some(&app.manager_token),
        None,
    )
    .await?;
    let mgr_dto: ProductDto = serde_json::from_str(&b_mgr)?;
    assert_eq!(mgr_dto.stock_quantity_millis, 46_000);
    assert_eq!(mgr_dto.stock_status, "ok");

    // 2. Vendeur demandant un dépôt non affecté -> 403 Forbidden
    let (s_wh_forb, _, _) = send_json(
        &app.router,
        Method::GET,
        &format!("/api/v1/products?warehouse_id={wh_tilene}"),
        Some(&app.seller_token),
        None,
    )
    .await?;
    assert_eq!(s_wh_forb, StatusCode::FORBIDDEN);

    // 3. Vendeur refusé (403) sur toutes les écritures catalogue
    let forbidden_calls = [
        (
            Method::POST,
            "/api/v1/categories".to_owned(),
            Some(json!({ "code": "CAT-NO", "name": "Interdit" })),
        ),
        (
            Method::PATCH,
            format!("/api/v1/categories/{}", cat.id),
            Some(json!({ "name": "Interdit" })),
        ),
        (
            Method::DELETE,
            format!("/api/v1/categories/{}", cat.id),
            None,
        ),
        (
            Method::POST,
            "/api/v1/products".to_owned(),
            Some(
                json!({ "sku": "NO-1", "name": "Interdit", "category_id": cat.id, "unit": "unit", "sale_price_centimes": 1000 }),
            ),
        ),
        (
            Method::PATCH,
            format!("/api/v1/products/{}", prod.id),
            Some(json!({ "name": "Interdit" })),
        ),
        (
            Method::POST,
            format!("/api/v1/products/{}/archive", prod.id),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/products/{}/restore", prod.id),
            None,
        ),
        (
            Method::DELETE,
            format!("/api/v1/products/{}/photo", prod.id),
            None,
        ),
    ];

    for (method, uri, body) in forbidden_calls {
        let (st, _, raw) = send_json(
            &app.router,
            method.clone(),
            &uri,
            Some(&app.seller_token),
            body,
        )
        .await?;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "Vendeur devrait recevoir 403 sur {method} {uri}, reçu {st}: {raw}"
        );
    }

    // 4. Accès anonyme refusé -> 401
    let (s_anon, _, _) =
        send_json(&app.router, Method::GET, "/api/v1/products", None, None).await?;
    assert_eq!(s_anon, StatusCode::UNAUTHORIZED);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn search_typo_accents_explain_analyze_and_keyset_pagination_over_150_products(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Charger le seed complet du P4 (150 produits Quincaillerie Ziguinchor) + 5 produits bonus = 155 produits
    let seed_sql = include_str!("../../../scripts/seed.sql");
    sqlx::raw_sql(seed_sql).execute(&pool).await?;

    let app = setup_app(&pool, "search-pag").await?;

    let extra_cat: Uuid =
        sqlx::query_scalar("SELECT id FROM categories WHERE code = 'CAT-CIM' LIMIT 1")
            .fetch_one(&pool)
            .await?;
    for i in 1..=5_u32 {
        let ean = valid_ean13(604_999_000_000 + u64::from(i));
        let (st, _, raw) = send_json(
            &app.router,
            Method::POST,
            "/api/v1/products",
            Some(&app.manager_token),
            Some(json!({
                "sku": format!("SUNU-EX-{i:03}"),
                "barcode": ean,
                "name": format!("Article Supplémentaire Pagination #{i:03}"),
                "category_id": extra_cat,
                "unit": "unit",
                "sale_price_centimes": 100_000 + i64::from(i) * 5_000
            })),
        )
        .await?;
        assert_eq!(st, StatusCode::CREATED, "extra product failed: {raw}");
    }

    sqlx::query("VACUUM ANALYZE").execute(&pool).await?;

    // 2. Recherche avec faute volontaire `q=cimant` -> retrouve tous les ciments en < 100 ms
    let started = Instant::now();
    let (s_typo, _, b_typo) = send_json(
        &app.router,
        Method::GET,
        "/api/v1/products?q=cimant&limit=50",
        Some(&app.manager_token),
        None,
    )
    .await?;
    let elapsed = started.elapsed();
    assert_eq!(s_typo, StatusCode::OK);
    let typo_page: ProductListResponse = serde_json::from_str(&b_typo)?;
    assert!(
        typo_page.items.len() >= 10,
        "q=cimant doit retrouver les ciments du seed (trouvé {})",
        typo_page.items.len()
    );
    assert!(
        typo_page
            .items
            .iter()
            .all(|p| p.name.to_ascii_lowercase().contains("ciment")),
        "tous les résultats de q=cimant doivent être du ciment"
    );
    assert!(
        elapsed.as_millis() < 100,
        "GET /products?q=cimant doit répondre en < 100 ms (mesuré: {} ms)",
        elapsed.as_millis()
    );

    // 3. Tolérance aux accents (`q=edition` retrouve `Édition Tropicalisée`) + SKU exact
    let (s_acc, _, b_acc) = send_json(
        &app.router,
        Method::GET,
        "/api/v1/products?q=edition&limit=50",
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_acc, StatusCode::OK);
    let acc_page: ProductListResponse = serde_json::from_str(&b_acc)?;
    assert!(
        acc_page.items.iter().any(|p| p.name.contains("Édition")),
        "q=edition sans accent doit retrouver 'Édition'"
    );

    let (s_sku, _, b_sku) = send_json(
        &app.router,
        Method::GET,
        "/api/v1/products?q=SUNU-01-001",
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_sku, StatusCode::OK);
    let sku_page: ProductListResponse = serde_json::from_str(&b_sku)?;
    assert_eq!(sku_page.items.len(), 1);
    assert_eq!(sku_page.items[0].sku, "SUNU-01-001");

    // Recherche par code-barres exact dans `q`
    if let Some(ean) = sku_page.items[0].barcode.as_deref() {
        let (s_ean, _, b_ean) = send_json(
            &app.router,
            Method::GET,
            &format!("/api/v1/products?q={ean}"),
            Some(&app.manager_token),
            None,
        )
        .await?;
        assert_eq!(s_ean, StatusCode::OK);
        let ean_page: ProductListResponse = serde_json::from_str(&b_ean)?;
        assert_eq!(ean_page.items.len(), 1);
        assert_eq!(ean_page.items[0].sku, "SUNU-01-001");
    }

    // 4. Preuve EXPLAIN (ANALYZE, BUFFERS) — Amendement 2 (K2) : usage effectif de `idx_products_search_trgm`
    //    sur la requête de production complète (JOIN categories + LATERAL stock_levels + is_archived = FALSE)
    let mut tx = pool.begin().await?;
    sqlx::query("SET LOCAL pg_trgm.word_similarity_threshold = 0.30")
        .execute(&mut *tx)
        .await?;
    let plan_lines: Vec<String> = sqlx::query_scalar(
        "
        EXPLAIN (ANALYZE, BUFFERS)
        WITH matched AS (
            SELECT p.id, p.sku, p.name, c.name AS category_name, stk.stock_quantity_millis
            FROM products p
            INNER JOIN categories c ON c.id = p.category_id
            LEFT JOIN LATERAL (
                SELECT COALESCE(SUM(sl.quantity * 1000), 0)::BIGINT AS stock_quantity_millis
                FROM stock_levels sl
                LEFT JOIN product_batches pb ON pb.id = sl.batch_id
                WHERE sl.product_id = p.id
                  AND (pb.expiry_date IS NULL OR pb.expiry_date >= CURRENT_DATE)
            ) stk ON TRUE
            WHERE immutable_unaccent(lower('cimant')) <% immutable_unaccent(lower(p.name || ' ' || p.sku))
              AND p.is_archived = FALSE
        )
        SELECT id, sku, name, stock_quantity_millis
        FROM matched
        ORDER BY name ASC, id ASC
        LIMIT 21
        ",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let plan = plan_lines.join("\n");
    assert!(
        plan.contains("idx_products_search_trgm"),
        "EXPLAIN ANALYZE doit prouver l'utilisation de idx_products_search_trgm:\n{plan}"
    );

    // 5. Pagination keyset complète sur > 150 produits (155 produits) — ZERO doublon, ZERO trou
    let total_active: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM products WHERE is_archived = FALSE")
            .fetch_one(&pool)
            .await?;
    assert_eq!(total_active, 155);

    for (sort, order) in [("name", "asc"), ("price", "desc"), ("created_at", "asc")] {
        let mut collected: Vec<ProductDto> = Vec::new();
        let mut seen = HashSet::new();
        let mut cursor: Option<String> = None;

        loop {
            let mut uri = format!("/api/v1/products?sort={sort}&order={order}&limit=25");
            if let Some(c) = &cursor {
                uri.push_str("&cursor=");
                uri.push_str(c);
            }
            let (st, _, raw) = send_json(
                &app.router,
                Method::GET,
                &uri,
                Some(&app.manager_token),
                None,
            )
            .await?;
            assert_eq!(st, StatusCode::OK, "pagination failed on {uri}: {raw}");
            let page: ProductListResponse = serde_json::from_str(&raw)?;
            for item in page.items {
                assert!(
                    seen.insert(item.id),
                    "doublon détecté sur sort={sort} order={order} id={}",
                    item.id
                );
                collected.push(item);
            }
            if !page.has_more {
                assert!(page.next_cursor.is_none());
                break;
            }
            assert!(page.next_cursor.is_some());
            cursor = page.next_cursor;
        }

        assert_eq!(
            i64::try_from(collected.len()).unwrap_or(0),
            total_active,
            "trou ou écart de pagination sur sort={sort} order={order}"
        );

        // Vérification stricte de la monotonie
        for pair in collected.windows(2) {
            let ordered = match (sort, order) {
                ("name", "asc") => {
                    (pair[0].name.as_str(), pair[0].id) < (pair[1].name.as_str(), pair[1].id)
                }
                ("price", "desc") => {
                    (pair[0].sale_price_centimes, pair[0].id)
                        > (pair[1].sale_price_centimes, pair[1].id)
                }
                ("created_at", "asc") => {
                    (pair[0].created_at, pair[0].id) < (pair[1].created_at, pair[1].id)
                }
                _ => true,
            };
            assert!(
                ordered,
                "ordre non monotone entre {:?} et {:?}",
                pair[0].id, pair[1].id
            );
        }
    }

    // 6. Filtres combinés : Famille parente inclut ses sous-familles + périssable + dépôt + stock_status
    let fam_gros: Uuid =
        sqlx::query_scalar("SELECT id FROM categories WHERE code = 'FAM-GROS' LIMIT 1")
            .fetch_one(&pool)
            .await?;
    let wh_boucotte: Uuid =
        sqlx::query_scalar("SELECT id FROM warehouses WHERE code = 'MAG-BOUCOTTE' LIMIT 1")
            .fetch_one(&pool)
            .await?;

    let (s_fam, _, b_fam) = send_json(
        &app.router,
        Method::GET,
        &format!("/api/v1/products?category_id={fam_gros}&limit=100"),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_fam, StatusCode::OK);
    let fam_page: ProductListResponse = serde_json::from_str(&b_fam)?;
    assert!(
        fam_page.items.len() >= 30,
        "le filtre sur une Famille doit inclure toutes ses sous-familles (trouvé {})",
        fam_page.items.len()
    );

    let (s_perish, _, b_perish) = send_json(
        &app.router,
        Method::GET,
        &format!("/api/v1/products?is_perishable=true&warehouse_id={wh_boucotte}&limit=50"),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_perish, StatusCode::OK);
    let perish_page: ProductListResponse = serde_json::from_str(&b_perish)?;
    assert_ne!(perish_page.items.len(), 0);
    assert!(perish_page.items.iter().all(|p| p.is_perishable));

    let (s_low, _, b_low) = send_json(
        &app.router,
        Method::GET,
        &format!("/api/v1/products?warehouse_id={wh_boucotte}&stock_status=low&limit=100"),
        Some(&app.manager_token),
        None,
    )
    .await?;
    assert_eq!(s_low, StatusCode::OK);
    let low_page: ProductListResponse = serde_json::from_str(&b_low)?;
    assert_ne!(low_page.items.len(), 0);
    assert!(low_page.items.iter().all(|p| p.stock_status == "low"));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn photo_upload_security_limits_pixel_bomb_auth_cache_and_replace_cleanup(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let app = setup_app(&pool, "photo-sec").await?;
    let ean = valid_ean13(604_400_000_001);
    let (_, prod) = seed_category_and_product(&app, "SUNU-PHO-01", &ean, 100_000, 150_000).await?;
    let photo_uri = format!("/api/v1/products/{}/photo", prod.id);
    let boundary = "----SunuStockTestBoundary";
    let multipart_ct = format!("multipart/form-data; boundary={boundary}");

    // 1. Fichier trop gros (> 2 Mo) -> 413 Payload Too Large RFC 7807
    let huge_payload = vec![0xFFu8; MAX_PHOTO_UPLOAD_BYTES + 1024];
    let body_huge = build_multipart_body(boundary, "file", "big.jpg", "image/jpeg", &huge_payload);
    let (s_huge, h_huge, _) = send_raw(
        &app.router,
        Method::PUT,
        &photo_uri,
        Some(&app.manager_token),
        Some(&multipart_ct),
        body_huge,
    )
    .await?;
    assert_eq!(s_huge, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        h_huge
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/problem+json")
    );

    // 2. Faux JPEG (extension .jpg + Content-Type image/jpeg mais contenu exécutable ELF) -> 415
    let fake_elf = b"\x7fELF\x02\x01\x01\x00#!/bin/sh\nrm -rf /\n";
    let body_elf = build_multipart_body(boundary, "file", "innocent.jpg", "image/jpeg", fake_elf);
    let (s_elf, _, _) = send_raw(
        &app.router,
        Method::PUT,
        &photo_uri,
        Some(&app.manager_token),
        Some(&multipart_ct),
        body_elf,
    )
    .await?;
    assert_eq!(s_elf, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // 3. Amendement 6 : image volontairement énorme en pixels (10_000 x 10_000 = 100 MP, < 100 octets) -> 422
    let pixel_bomb = craft_pixel_bomb_png(10_000, 10_000);
    let body_bomb = build_multipart_body(boundary, "file", "bomb.png", "image/png", &pixel_bomb);
    let (s_bomb, _, _) = send_raw(
        &app.router,
        Method::PUT,
        &photo_uri,
        Some(&app.manager_token),
        Some(&multipart_ct),
        body_bomb,
    )
    .await?;
    assert_eq!(s_bomb, StatusCode::UNPROCESSABLE_ENTITY);

    // 4. Vendeur interdit d'uploader -> 403
    let valid_jpeg = generate_image(1600, 900, ImageFormat::Jpeg)?;
    let body_jpg = build_multipart_body(
        boundary,
        "file",
        "../../etc/evil-client-name.jpg",
        "image/jpeg",
        &valid_jpeg,
    );
    let (s_sel_put, _, _) = send_raw(
        &app.router,
        Method::PUT,
        &photo_uri,
        Some(&app.seller_token),
        Some(&multipart_ct),
        body_jpg.clone(),
    )
    .await?;
    assert_eq!(s_sel_put, StatusCode::FORBIDDEN);

    // 5. Upload JPEG valide par le Gestionnaire (redimensionné <= 1024x1024, clé serveur UUID)
    let (s_ok1, _, bytes_ok1) = send_raw(
        &app.router,
        Method::PUT,
        &photo_uri,
        Some(&app.manager_token),
        Some(&multipart_ct),
        body_jpg,
    )
    .await?;
    assert_eq!(s_ok1, StatusCode::OK);
    let photo_resp1: ProductPhotoResponse = serde_json::from_slice(&bytes_ok1)?;
    assert_eq!(photo_resp1.photo_url, photo_uri);
    assert_eq!(photo_resp1.content_type, "image/jpeg");
    assert!(photo_resp1.width <= MAX_STORED_DIMENSION);
    assert!(photo_resp1.height <= MAX_STORED_DIMENSION);

    // Vérifier qu'aucun nom client n'est présent sur disque et qu'exactement 1 fichier existe
    let products_dir = app.media_root.join("products");
    let files_after_first: Vec<String> = std::fs::read_dir(&products_dir)?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files_after_first.len(), 1);
    assert!(!files_after_first[0].contains("evil"));
    assert!(
        Path::new(&files_after_first[0])
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jpg"))
    );

    // 6. Amendement 5 (K7) : GET /photo sans authentification -> 401 Unauthorized
    let (s_anon_get, _, _) =
        send_raw(&app.router, Method::GET, &photo_uri, None, None, Vec::new()).await?;
    assert_eq!(s_anon_get, StatusCode::UNAUTHORIZED);

    // GET /photo authentifié (Vendeur) -> 200 + Content-Type + Cache-Control privé + ETag + nosniff
    let (s_get1, h_get1, img_bytes1) = send_raw(
        &app.router,
        Method::GET,
        &photo_uri,
        Some(&app.seller_token),
        None,
        Vec::new(),
    )
    .await?;
    assert_eq!(s_get1, StatusCode::OK);
    assert_eq!(
        h_get1
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("image/jpeg")
    );
    assert_eq!(
        h_get1
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("private, max-age=300, must-revalidate")
    );
    assert_eq!(
        h_get1
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    let etag1 = h_get1
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    assert!(etag1.is_some());
    assert!(img_bytes1.starts_with(&[0xFF, 0xD8, 0xFF]));

    // 7. Remplacement par PNG valide -> supprime l'ancien fichier `.jpg` sur disque et change l'ETag
    let valid_png = generate_image(128, 128, ImageFormat::Png)?;
    let body_png = build_multipart_body(boundary, "file", "new.png", "image/png", &valid_png);
    let (s_ok2, _, bytes_ok2) = send_raw(
        &app.router,
        Method::PUT,
        &photo_uri,
        Some(&app.manager_token),
        Some(&multipart_ct),
        body_png,
    )
    .await?;
    assert_eq!(s_ok2, StatusCode::OK);
    let photo_resp2: ProductPhotoResponse = serde_json::from_slice(&bytes_ok2)?;
    assert_eq!(photo_resp2.content_type, "image/png");

    let files_after_replace: Vec<String> = std::fs::read_dir(&products_dir)?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        files_after_replace.len(),
        1,
        "l'ancienne photo doit avoir été supprimée physiquement lors du remplacement"
    );
    assert!(
        Path::new(&files_after_replace[0])
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    );
    assert_ne!(files_after_replace[0], files_after_first[0]);

    let (s_get2, h_get2, img_bytes2) = send_raw(
        &app.router,
        Method::GET,
        &photo_uri,
        Some(&app.seller_token),
        None,
        Vec::new(),
    )
    .await?;
    assert_eq!(s_get2, StatusCode::OK);
    assert_eq!(
        h_get2
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("image/png")
    );
    let etag2 = h_get2
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    assert_ne!(etag1, etag2);
    assert!(img_bytes2.starts_with(&[0x89, 0x50, 0x4E, 0x47]));

    // 8. Suppression photo -> 204, disque vidé, GET renvoie 404
    let (s_del, _, _) = send_raw(
        &app.router,
        Method::DELETE,
        &photo_uri,
        Some(&app.manager_token),
        None,
        Vec::new(),
    )
    .await?;
    assert_eq!(s_del, StatusCode::NO_CONTENT);

    let files_after_delete: Vec<String> = std::fs::read_dir(&products_dir)?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files_after_delete.len(), 0);

    let (s_get_404, _, _) = send_raw(
        &app.router,
        Method::GET,
        &photo_uri,
        Some(&app.seller_token),
        None,
        Vec::new(),
    )
    .await?;
    assert_eq!(s_get_404, StatusCode::NOT_FOUND);
    Ok(())
}
