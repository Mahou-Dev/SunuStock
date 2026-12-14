//! Implémentations PostgreSQL (`SQLx` vérifié à la compilation) des dépôts du sous-domaine **Catalogue**.
//!
//! Respecte strictement :
//! - `K2` : `SET LOCAL pg_trgm.word_similarity_threshold = 0.30` dans la transaction de recherche,
//!   expression `immutable_unaccent(lower(p.name || ' ' || p.sku))` strictement identique à l'index
//!   `idx_products_search_trgm`.
//! - `RG-05` / `Quantity` : conversion exacte en arithmétique décimale/entière entre `NUMERIC(14, 3)`
//!   et les millièmes `i64` (zéro flottant).
//! - `RG-09` / `RG-23` : agrégation du stock excluant les lots expirés et bornée aux dépôts autorisés.

use crate::audit_repos::{AuditWriteFaultHook, AuditedTx};
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use std::str::FromStr;
use sunustock_application::{
    AppError, ArchivedFilter, CategoryRepository, ProductCursor, ProductListQuery, ProductPage,
    ProductRepository, ProductSortField, ProductWithStock, SortOrder, StockScope,
    WarehouseAccessRepository, WarehouseSummary,
};
use sunustock_domain::{
    AuditEvent, Barcode, BoxFuture, Category, CategoryCode, CategoryId, CategoryName,
    CategoryUsageCounts, Money, PackagingConversion, Product, ProductId, ProductName, Quantity,
    Sku, StockStatus, UnitOfMeasure, UserId, VatRate, WarehouseId,
};
use uuid::Uuid;

// =============================================================================
// Mapping lignes SQL -> Entités Domaine
// =============================================================================

struct CategoryDbRow {
    id: Uuid,
    code: String,
    name: String,
    parent_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
}

impl TryFrom<CategoryDbRow> for Category {
    type Error = AppError;

    fn try_from(row: CategoryDbRow) -> Result<Self, Self::Error> {
        let code = CategoryCode::parse(&row.code)
            .map_err(|err| AppError::Internal(format!("code catégorie DB invalide: {err}")))?;
        let name = CategoryName::parse(&row.name)
            .map_err(|err| AppError::Internal(format!("nom catégorie DB invalide: {err}")))?;
        Ok(Self {
            id: CategoryId::from_uuid(row.id),
            code,
            name,
            parent_id: row.parent_id.map(CategoryId::from_uuid),
            created_at: row.created_at,
            updated_at: row.updated_at,
            deleted_at: row.deleted_at,
        })
    }
}

struct ProductDbRow {
    id: Uuid,
    sku: String,
    barcode: Option<String>,
    name: String,
    description: Option<String>,
    category_id: Uuid,
    category_name: String,
    unit: String,
    allow_fractional: bool,
    purchase_pack_label: Option<String>,
    purchase_pack_factor_millis: Option<i64>,
    avg_purchase_price_centimes: i64,
    sale_price_centimes: i64,
    vat_rate_bps: i16,
    min_stock_threshold_millis: i64,
    is_perishable: bool,
    photo_url: Option<String>,
    is_archived: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
    stock_quantity_millis: i64,
}

impl TryFrom<ProductDbRow> for ProductWithStock {
    type Error = AppError;

    fn try_from(row: ProductDbRow) -> Result<Self, Self::Error> {
        let sku = Sku::parse(&row.sku)
            .map_err(|err| AppError::Internal(format!("SKU DB invalide: {err}")))?;
        let barcode = row
            .barcode
            .as_deref()
            .map(Barcode::parse)
            .transpose()
            .map_err(|err| AppError::Internal(format!("EAN-13 DB invalide: {err}")))?;
        let name = ProductName::parse(&row.name)
            .map_err(|err| AppError::Internal(format!("nom produit DB invalide: {err}")))?;
        let unit = UnitOfMeasure::from_str(&row.unit)
            .map_err(|err| AppError::Internal(format!("unité DB invalide: {err}")))?;
        let purchase_packaging = match (row.purchase_pack_label, row.purchase_pack_factor_millis) {
            (Some(label), Some(factor)) => {
                let qty = Quantity::from_positive_millis(factor).map_err(|err| {
                    AppError::Internal(format!("facteur conditionnement DB invalide: {err}"))
                })?;
                Some(PackagingConversion::new(&label, qty).map_err(|err| {
                    AppError::Internal(format!("conditionnement DB invalide: {err}"))
                })?)
            }
            _ => None,
        };
        let avg_purchase_price = Money::from_centimes(row.avg_purchase_price_centimes)
            .map_err(|err| AppError::Internal(format!("CUMP DB invalide: {err}")))?;
        let sale_price = Money::from_centimes(row.sale_price_centimes)
            .map_err(|err| AppError::Internal(format!("prix vente DB invalide: {err}")))?;
        let vat_rate = VatRate::from_bps(row.vat_rate_bps)
            .map_err(|err| AppError::Internal(format!("TVA DB invalide: {err}")))?;
        let min_stock_threshold = Quantity::from_millis(row.min_stock_threshold_millis)
            .map_err(|err| AppError::Internal(format!("seuil stock DB invalide: {err}")))?;
        let stock_quantity = Quantity::from_millis(row.stock_quantity_millis)
            .map_err(|err| AppError::Internal(format!("quantité stock DB invalide: {err}")))?;

        Ok(Self {
            product: Product {
                id: ProductId::from_uuid(row.id),
                sku,
                barcode,
                name,
                description: row.description,
                category_id: CategoryId::from_uuid(row.category_id),
                unit,
                allow_fractional: row.allow_fractional,
                purchase_packaging,
                avg_purchase_price,
                sale_price,
                vat_rate,
                min_stock_threshold,
                is_perishable: row.is_perishable,
                photo_key: row.photo_url,
                is_archived: row.is_archived,
                created_at: row.created_at,
                updated_at: row.updated_at,
                deleted_at: row.deleted_at,
            },
            category_name: row.category_name,
            stock_quantity,
        })
    }
}

fn map_catalog_sqlx_error(err: &sqlx::Error) -> AppError {
    if let sqlx::Error::Database(db_err) = err {
        let code_cow = db_err.code();
        let code = code_cow.as_deref().unwrap_or("");
        let constraint = db_err.constraint().unwrap_or("");
        match code {
            "23505" => {
                if constraint.contains("barcode") {
                    return AppError::Conflict(
                        "ce code-barres EAN-13 est déjà attribué à un produit actif".to_owned(),
                    );
                }
                if constraint.contains("sku") {
                    return AppError::Conflict(
                        "ce SKU est déjà utilisé par un autre produit".to_owned(),
                    );
                }
                if constraint.contains("categories_code") {
                    return AppError::Conflict("ce code catégorie est déjà utilisé".to_owned());
                }
                return AppError::Conflict(
                    "conflit d'unicité sur la ressource catalogue".to_owned(),
                );
            }
            "23514" => {
                return AppError::Validation {
                    field: "catalog",
                    message: db_err.message().to_owned(),
                };
            }
            "23503" => {
                return AppError::Conflict(
                    "opération refusée : la ressource est référencée par d'autres enregistrements"
                        .to_owned(),
                );
            }
            _ => {}
        }
    }
    AppError::Internal(err.to_string())
}

// =============================================================================
// PgCategoryRepository
// =============================================================================

/// Dépôt PostgreSQL des catégories (`categories`) avec atomicité d'audit (`AuditedTx`).
#[derive(Clone)]
pub struct PgCategoryRepository {
    pool: PgPool,
    audit_fault_hook: Option<AuditWriteFaultHook>,
}

impl PgCategoryRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            audit_fault_hook: None,
        }
    }

    /// Attache un hook d'injection d'erreur d'audit (tests d'atomicité uniquement).
    #[must_use]
    pub fn with_audit_fault_hook(mut self, hook: AuditWriteFaultHook) -> Self {
        self.audit_fault_hook = Some(hook);
        self
    }
}

impl CategoryRepository for PgCategoryRepository {
    fn find_by_id(&self, id: CategoryId) -> BoxFuture<'_, Result<Option<Category>, AppError>> {
        Box::pin(async move {
            let row = sqlx::query_as!(
                CategoryDbRow,
                r#"
                SELECT id, code, name, parent_id, created_at, updated_at, deleted_at
                FROM categories
                WHERE id = $1 AND deleted_at IS NULL
                "#,
                id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?;

            row.map(Category::try_from).transpose()
        })
    }

    fn list_active(&self) -> BoxFuture<'_, Result<Vec<Category>, AppError>> {
        Box::pin(async move {
            let rows = sqlx::query_as!(
                CategoryDbRow,
                r#"
                SELECT id, code, name, parent_id, created_at, updated_at, deleted_at
                FROM categories
                WHERE deleted_at IS NULL
                ORDER BY name ASC, id ASC
                "#
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?;

            rows.into_iter().map(Category::try_from).collect()
        })
    }

    fn create(
        &self,
        category: &Category,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<Category, AppError>> {
        let id = category.id.as_uuid();
        let code = category.code.as_str().to_owned();
        let name = category.name.as_str().to_owned();
        let parent_id = category.parent_id.map(CategoryId::as_uuid);
        let created_at = category.created_at;
        let updated_at = category.updated_at;
        let audit = audit.clone();

        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let row = sqlx::query_as!(
                CategoryDbRow,
                r#"
                INSERT INTO categories (id, code, name, parent_id, created_at, updated_at)
                VALUES ($1, $2, $3, $4, $5, $6)
                RETURNING id, code, name, parent_id, created_at, updated_at, deleted_at
                "#,
                id,
                code,
                name,
                parent_id,
                created_at,
                updated_at
            )
            .fetch_one(tx.conn())
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?;

            let created = Category::try_from(row)?;
            tx.commit_with_audit(&[audit]).await?;
            Ok(created)
        })
    }

    fn update(
        &self,
        category: &Category,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<Category, AppError>> {
        let id = category.id.as_uuid();
        let code = category.code.as_str().to_owned();
        let name = category.name.as_str().to_owned();
        let parent_id = category.parent_id.map(CategoryId::as_uuid);
        let audit = audit.clone();

        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let row = sqlx::query_as!(
                CategoryDbRow,
                r#"
                UPDATE categories
                SET code = $2, name = $3, parent_id = $4
                WHERE id = $1 AND deleted_at IS NULL
                RETURNING id, code, name, parent_id, created_at, updated_at, deleted_at
                "#,
                id,
                code,
                name,
                parent_id
            )
            .fetch_optional(tx.conn())
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?
            .ok_or(AppError::NotFound {
                resource: "category",
            })?;

            let saved = Category::try_from(row)?;
            tx.commit_with_audit(&[audit]).await?;
            Ok(saved)
        })
    }

    fn usage_counts(&self, id: CategoryId) -> BoxFuture<'_, Result<CategoryUsageCounts, AppError>> {
        Box::pin(async move {
            let row = sqlx::query!(
                r#"
                SELECT
                    (SELECT COUNT(*) FROM categories WHERE parent_id = $1 AND deleted_at IS NULL) AS "active_children!",
                    (SELECT COUNT(*) FROM categories WHERE parent_id = $1 AND deleted_at IS NOT NULL) AS "archived_children!",
                    (SELECT COUNT(*) FROM products WHERE category_id = $1 AND is_archived = FALSE) AS "active_products!",
                    (SELECT COUNT(*) FROM products WHERE category_id = $1 AND is_archived = TRUE) AS "archived_products!"
                "#,
                id.as_uuid()
            )
            .fetch_one(&self.pool)
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?;

            Ok(CategoryUsageCounts {
                active_children: row.active_children,
                archived_children: row.archived_children,
                active_products: row.active_products,
                archived_products: row.archived_products,
            })
        })
    }

    fn archive(
        &self,
        id: CategoryId,
        deleted_at: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let affected = sqlx::query!(
                r#"
                UPDATE categories
                SET deleted_at = $2
                WHERE id = $1 AND deleted_at IS NULL
                "#,
                id.as_uuid(),
                deleted_at
            )
            .execute(tx.conn())
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?
            .rows_affected();

            if affected == 0 {
                return Err(AppError::NotFound {
                    resource: "category",
                });
            }
            tx.commit_with_audit(&[audit]).await
        })
    }

    fn delete_physically(
        &self,
        id: CategoryId,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let affected = sqlx::query!(
                r#"
                DELETE FROM categories
                WHERE id = $1 AND deleted_at IS NULL
                "#,
                id.as_uuid()
            )
            .execute(tx.conn())
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?
            .rows_affected();

            if affected == 0 {
                return Err(AppError::NotFound {
                    resource: "category",
                });
            }
            tx.commit_with_audit(&[audit]).await
        })
    }
}

// =============================================================================
// PgWarehouseAccessRepository
// =============================================================================

/// Dépôt PostgreSQL des affectations dépôts par utilisateur (`user_warehouses`, `RG-23`).
#[derive(Clone)]
pub struct PgWarehouseAccessRepository {
    pool: PgPool,
}

impl PgWarehouseAccessRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl WarehouseAccessRepository for PgWarehouseAccessRepository {
    fn list_assigned_warehouses(
        &self,
        user_id: UserId,
    ) -> BoxFuture<'_, Result<Vec<WarehouseId>, AppError>> {
        Box::pin(async move {
            let ids = sqlx::query_scalar!(
                r#"
                SELECT uw.warehouse_id
                FROM user_warehouses uw
                INNER JOIN warehouses w ON w.id = uw.warehouse_id
                WHERE uw.user_id = $1
                  AND w.is_active = TRUE
                  AND w.deleted_at IS NULL
                ORDER BY w.code ASC
                "#,
                user_id.as_uuid()
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?;

            Ok(ids.into_iter().map(WarehouseId::from_uuid).collect())
        })
    }

    fn list_active_warehouses(&self) -> BoxFuture<'_, Result<Vec<WarehouseSummary>, AppError>> {
        Box::pin(async move {
            let rows = sqlx::query!(
                r#"
                SELECT id, code, name, warehouse_type::TEXT AS "warehouse_type!", address, is_active
                FROM warehouses
                WHERE is_active = TRUE
                  AND deleted_at IS NULL
                ORDER BY code ASC
                "#
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?;

            Ok(rows
                .into_iter()
                .map(|r| WarehouseSummary {
                    id: WarehouseId::from_uuid(r.id),
                    code: r.code,
                    name: r.name,
                    warehouse_type: r.warehouse_type,
                    address: r.address,
                    is_active: r.is_active,
                })
                .collect())
        })
    }

    fn list_assigned_warehouse_summaries(
        &self,
        user_id: UserId,
    ) -> BoxFuture<'_, Result<Vec<WarehouseSummary>, AppError>> {
        Box::pin(async move {
            let rows = sqlx::query!(
                r#"
                SELECT w.id, w.code, w.name, w.warehouse_type::TEXT AS "warehouse_type!", w.address, w.is_active
                FROM user_warehouses uw
                INNER JOIN warehouses w ON w.id = uw.warehouse_id
                WHERE uw.user_id = $1
                  AND w.is_active = TRUE
                  AND w.deleted_at IS NULL
                ORDER BY w.code ASC
                "#,
                user_id.as_uuid()
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?;

            Ok(rows
                .into_iter()
                .map(|r| WarehouseSummary {
                    id: WarehouseId::from_uuid(r.id),
                    code: r.code,
                    name: r.name,
                    warehouse_type: r.warehouse_type,
                    address: r.address,
                    is_active: r.is_active,
                })
                .collect())
        })
    }
}

// =============================================================================
// PgProductRepository
// =============================================================================

/// Dépôt PostgreSQL des produits avec recherche `pg_trgm`/`unaccent`, pagination keyset et audit atomique.
#[derive(Clone)]
pub struct PgProductRepository {
    pool: PgPool,
    audit_fault_hook: Option<AuditWriteFaultHook>,
}

impl PgProductRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            audit_fault_hook: None,
        }
    }

    /// Attache un hook d'injection d'erreur d'audit (tests d'atomicité uniquement).
    #[must_use]
    pub fn with_audit_fault_hook(mut self, hook: AuditWriteFaultHook) -> Self {
        self.audit_fault_hook = Some(hook);
        self
    }
}

fn scope_warehouse_ids(scope: &StockScope) -> Option<Vec<Uuid>> {
    match scope {
        StockScope::AllWarehouses => None,
        StockScope::Warehouses(ids) => Some(ids.iter().map(|id| id.as_uuid()).collect()),
    }
}

fn sort_mode_key(sort: ProductSortField, order: SortOrder) -> &'static str {
    match (sort, order) {
        (ProductSortField::Name, SortOrder::Asc) => "name_asc",
        (ProductSortField::Name, SortOrder::Desc) => "name_desc",
        (ProductSortField::Price, SortOrder::Asc) => "price_asc",
        (ProductSortField::Price, SortOrder::Desc) => "price_desc",
        (ProductSortField::CreatedAt, SortOrder::Asc) => "created_at_asc",
        (ProductSortField::CreatedAt, SortOrder::Desc) => "created_at_desc",
    }
}

fn archived_filter_key(filter: ArchivedFilter) -> &'static str {
    match filter {
        ArchivedFilter::ActiveOnly => "active",
        ArchivedFilter::ArchivedOnly => "archived",
        ArchivedFilter::All => "all",
    }
}

fn is_exact_ean13_candidate(raw: &str) -> bool {
    raw.len() == 13 && raw.bytes().all(|b| b.is_ascii_digit())
}

fn is_exact_sku_candidate(raw: &str) -> bool {
    (2..=64).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn build_product_page(
    rows: Vec<ProductDbRow>,
    query: &ProductListQuery,
) -> Result<ProductPage, AppError> {
    let limit_usize = usize::try_from(query.limit).unwrap_or(20);
    let mut mapped: Vec<ProductWithStock> = rows
        .into_iter()
        .map(ProductWithStock::try_from)
        .collect::<Result<Vec<_>, _>>()?;

    let has_more = mapped.len() > limit_usize;
    if has_more {
        mapped.truncate(limit_usize);
    }

    let next_cursor = if has_more {
        mapped
            .last()
            .map(|last| {
                ProductCursor::from_product(query.sort, query.order, &last.product).encode()
            })
            .transpose()?
    } else {
        None
    };

    Ok(ProductPage {
        items: mapped,
        next_cursor,
        has_more,
    })
}

impl ProductRepository for PgProductRepository {
    fn find_by_id(
        &self,
        id: ProductId,
        stock_scope: &StockScope,
    ) -> BoxFuture<'_, Result<Option<ProductWithStock>, AppError>> {
        let wh_ids = scope_warehouse_ids(stock_scope);
        Box::pin(async move {
            let row = sqlx::query_as!(
                ProductDbRow,
                r#"
                SELECT
                    p.id,
                    p.sku,
                    p.barcode,
                    p.name,
                    p.description,
                    p.category_id,
                    c.name AS "category_name!",
                    p.unit::TEXT AS "unit!",
                    p.allow_fractional,
                    p.purchase_pack_label,
                    (p.purchase_pack_factor * 1000)::BIGINT AS purchase_pack_factor_millis,
                    p.avg_purchase_price_centimes,
                    p.sale_price_centimes,
                    p.vat_rate_bps,
                    (p.min_stock_threshold * 1000)::BIGINT AS "min_stock_threshold_millis!",
                    p.is_perishable,
                    p.photo_url,
                    p.is_archived,
                    p.created_at,
                    p.updated_at,
                    p.deleted_at,
                    stk.stock_quantity_millis AS "stock_quantity_millis!"
                FROM products p
                INNER JOIN categories c ON c.id = p.category_id
                LEFT JOIN LATERAL (
                    SELECT COALESCE(SUM(sl.quantity * 1000), 0)::BIGINT AS stock_quantity_millis
                    FROM stock_levels sl
                    LEFT JOIN product_batches pb ON pb.id = sl.batch_id
                    WHERE sl.product_id = p.id
                      AND ($2::UUID[] IS NULL OR sl.warehouse_id = ANY($2))
                      AND (pb.expiry_date IS NULL OR pb.expiry_date >= CURRENT_DATE)
                ) stk ON TRUE
                WHERE p.id = $1
                "#,
                id.as_uuid(),
                wh_ids.as_deref()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?;

            row.map(ProductWithStock::try_from).transpose()
        })
    }

    fn find_by_barcode(
        &self,
        barcode: &Barcode,
        stock_scope: &StockScope,
    ) -> BoxFuture<'_, Result<Option<ProductWithStock>, AppError>> {
        let code = barcode.as_str().to_owned();
        let wh_ids = scope_warehouse_ids(stock_scope);
        Box::pin(async move {
            let row = sqlx::query_as!(
                ProductDbRow,
                r#"
                SELECT
                    p.id,
                    p.sku,
                    p.barcode,
                    p.name,
                    p.description,
                    p.category_id,
                    c.name AS "category_name!",
                    p.unit::TEXT AS "unit!",
                    p.allow_fractional,
                    p.purchase_pack_label,
                    (p.purchase_pack_factor * 1000)::BIGINT AS purchase_pack_factor_millis,
                    p.avg_purchase_price_centimes,
                    p.sale_price_centimes,
                    p.vat_rate_bps,
                    (p.min_stock_threshold * 1000)::BIGINT AS "min_stock_threshold_millis!",
                    p.is_perishable,
                    p.photo_url,
                    p.is_archived,
                    p.created_at,
                    p.updated_at,
                    p.deleted_at,
                    stk.stock_quantity_millis AS "stock_quantity_millis!"
                FROM products p
                INNER JOIN categories c ON c.id = p.category_id
                LEFT JOIN LATERAL (
                    SELECT COALESCE(SUM(sl.quantity * 1000), 0)::BIGINT AS stock_quantity_millis
                    FROM stock_levels sl
                    LEFT JOIN product_batches pb ON pb.id = sl.batch_id
                    WHERE sl.product_id = p.id
                      AND ($2::UUID[] IS NULL OR sl.warehouse_id = ANY($2))
                      AND (pb.expiry_date IS NULL OR pb.expiry_date >= CURRENT_DATE)
                ) stk ON TRUE
                WHERE p.barcode = $1 AND p.is_archived = FALSE
                "#,
                code,
                wh_ids.as_deref()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?;

            row.map(ProductWithStock::try_from).transpose()
        })
    }

    #[allow(clippy::too_many_lines)]
    fn list(&self, query: &ProductListQuery) -> BoxFuture<'_, Result<ProductPage, AppError>> {
        let q = query.clone();
        Box::pin(async move {
            let wh_ids = scope_warehouse_ids(&q.stock_scope);
            let category_id = q.category_id.map(CategoryId::as_uuid);
            let stock_status = q.stock_status.map(StockStatus::as_str);
            let archived_key = archived_filter_key(q.archived);
            let sort_mode = sort_mode_key(q.sort, q.order);
            let cursor_id = q.cursor.as_ref().map(|c| c.id);
            let cursor_name = q.cursor.as_ref().and_then(|c| c.name.clone());
            let cursor_price = q.cursor.as_ref().and_then(|c| c.price);
            let cursor_ts = q.cursor.as_ref().and_then(|c| c.created_at);
            let limit_plus_one = i64::from(q.limit) + 1;

            let rows = if let Some(search_text) = q.query.as_deref() {
                // Amendement K2 : transaction dédiée + SET LOCAL pg_trgm.word_similarity_threshold
                let mut tx = self
                    .pool
                    .begin()
                    .await
                    .map_err(|err| map_catalog_sqlx_error(&err))?;

                sqlx::query!("SET LOCAL pg_trgm.word_similarity_threshold = 0.30")
                    .execute(&mut *tx)
                    .await
                    .map_err(|err| map_catalog_sqlx_error(&err))?;

                let exact_barcode_exists = if is_exact_ean13_candidate(search_text) {
                    sqlx::query_scalar!(
                        r#"SELECT EXISTS(SELECT 1 FROM products WHERE barcode = $1) AS "exists!""#,
                        search_text
                    )
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|err| map_catalog_sqlx_error(&err))?
                } else {
                    false
                };

                let exact_sku_exists =
                    if !exact_barcode_exists && is_exact_sku_candidate(search_text) {
                        let upper_sku = search_text.to_ascii_uppercase();
                        sqlx::query_scalar!(
                            r#"SELECT EXISTS(SELECT 1 FROM products WHERE sku = $1) AS "exists!""#,
                            upper_sku
                        )
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(|err| map_catalog_sqlx_error(&err))?
                    } else {
                        false
                    };

                let fetched = if exact_barcode_exists {
                    sqlx::query_as!(
                        ProductDbRow,
                        r#"
                        WITH matched AS (
                            SELECT
                                p.id,
                                p.sku,
                                p.barcode,
                                p.name,
                                p.description,
                                p.category_id,
                                c.name AS category_name,
                                p.unit::TEXT AS unit,
                                p.allow_fractional,
                                p.purchase_pack_label,
                                (p.purchase_pack_factor * 1000)::BIGINT AS purchase_pack_factor_millis,
                                p.avg_purchase_price_centimes,
                                p.sale_price_centimes,
                                p.vat_rate_bps,
                                (p.min_stock_threshold * 1000)::BIGINT AS min_stock_threshold_millis,
                                p.is_perishable,
                                p.photo_url,
                                p.is_archived,
                                p.created_at,
                                p.updated_at,
                                p.deleted_at,
                                stk.stock_quantity_millis
                            FROM products p
                            INNER JOIN categories c ON c.id = p.category_id
                            LEFT JOIN LATERAL (
                                SELECT COALESCE(SUM(sl.quantity * 1000), 0)::BIGINT AS stock_quantity_millis
                                FROM stock_levels sl
                                LEFT JOIN product_batches pb ON pb.id = sl.batch_id
                                WHERE sl.product_id = p.id
                                  AND ($3::UUID[] IS NULL OR sl.warehouse_id = ANY($3))
                                  AND (pb.expiry_date IS NULL OR pb.expiry_date >= CURRENT_DATE)
                            ) stk ON TRUE
                            WHERE p.barcode = $1
                              AND ($2::UUID IS NULL OR p.category_id = $2 OR c.parent_id = $2)
                              AND ($4::BOOL IS NULL OR p.is_perishable = $4)
                              AND (
                                  $5::TEXT = 'all'
                                  OR ($5::TEXT = 'active' AND p.is_archived = FALSE)
                                  OR ($5::TEXT = 'archived' AND p.is_archived = TRUE)
                              )
                        )
                        SELECT
                            id AS "id!",
                            sku AS "sku!",
                            barcode,
                            name AS "name!",
                            description,
                            category_id AS "category_id!",
                            category_name AS "category_name!",
                            unit AS "unit!",
                            allow_fractional AS "allow_fractional!",
                            purchase_pack_label,
                            purchase_pack_factor_millis,
                            avg_purchase_price_centimes AS "avg_purchase_price_centimes!",
                            sale_price_centimes AS "sale_price_centimes!",
                            vat_rate_bps AS "vat_rate_bps!",
                            min_stock_threshold_millis AS "min_stock_threshold_millis!",
                            is_perishable AS "is_perishable!",
                            photo_url,
                            is_archived AS "is_archived!",
                            created_at AS "created_at!",
                            updated_at AS "updated_at!",
                            deleted_at,
                            stock_quantity_millis AS "stock_quantity_millis!"
                        FROM matched
                        WHERE (
                            $6::TEXT IS NULL
                            OR ($6::TEXT = 'out_of_stock' AND stock_quantity_millis <= 0)
                            OR ($6::TEXT = 'low' AND stock_quantity_millis > 0 AND min_stock_threshold_millis > 0 AND stock_quantity_millis <= min_stock_threshold_millis)
                            OR ($6::TEXT = 'ok' AND stock_quantity_millis > 0 AND (min_stock_threshold_millis = 0 OR stock_quantity_millis > min_stock_threshold_millis))
                        )
                          AND (
                            $8::UUID IS NULL
                            OR ($7::TEXT = 'name_asc' AND (name, id) > ($9::TEXT, $8::UUID))
                            OR ($7::TEXT = 'name_desc' AND (name, id) < ($9::TEXT, $8::UUID))
                            OR ($7::TEXT = 'price_asc' AND (sale_price_centimes, id) > ($10::BIGINT, $8::UUID))
                            OR ($7::TEXT = 'price_desc' AND (sale_price_centimes, id) < ($10::BIGINT, $8::UUID))
                            OR ($7::TEXT = 'created_at_asc' AND (created_at, id) > ($11::TIMESTAMPTZ, $8::UUID))
                            OR ($7::TEXT = 'created_at_desc' AND (created_at, id) < ($11::TIMESTAMPTZ, $8::UUID))
                        )
                        ORDER BY
                            CASE WHEN $7::TEXT = 'name_asc' THEN name END ASC,
                            CASE WHEN $7::TEXT = 'name_desc' THEN name END DESC,
                            CASE WHEN $7::TEXT = 'price_asc' THEN sale_price_centimes END ASC,
                            CASE WHEN $7::TEXT = 'price_desc' THEN sale_price_centimes END DESC,
                            CASE WHEN $7::TEXT = 'created_at_asc' THEN created_at END ASC,
                            CASE WHEN $7::TEXT = 'created_at_desc' THEN created_at END DESC,
                            CASE WHEN $7::TEXT IN ('name_asc', 'price_asc', 'created_at_asc') THEN id END ASC,
                            CASE WHEN $7::TEXT IN ('name_desc', 'price_desc', 'created_at_desc') THEN id END DESC
                        LIMIT $12
                        "#,
                        search_text,
                        category_id,
                        wh_ids.as_deref(),
                        q.is_perishable,
                        archived_key,
                        stock_status,
                        sort_mode,
                        cursor_id,
                        cursor_name,
                        cursor_price,
                        cursor_ts,
                        limit_plus_one
                    )
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(|err| map_catalog_sqlx_error(&err))?
                } else if exact_sku_exists {
                    let upper_sku = search_text.to_ascii_uppercase();
                    sqlx::query_as!(
                        ProductDbRow,
                        r#"
                        WITH matched AS (
                            SELECT
                                p.id,
                                p.sku,
                                p.barcode,
                                p.name,
                                p.description,
                                p.category_id,
                                c.name AS category_name,
                                p.unit::TEXT AS unit,
                                p.allow_fractional,
                                p.purchase_pack_label,
                                (p.purchase_pack_factor * 1000)::BIGINT AS purchase_pack_factor_millis,
                                p.avg_purchase_price_centimes,
                                p.sale_price_centimes,
                                p.vat_rate_bps,
                                (p.min_stock_threshold * 1000)::BIGINT AS min_stock_threshold_millis,
                                p.is_perishable,
                                p.photo_url,
                                p.is_archived,
                                p.created_at,
                                p.updated_at,
                                p.deleted_at,
                                stk.stock_quantity_millis
                            FROM products p
                            INNER JOIN categories c ON c.id = p.category_id
                            LEFT JOIN LATERAL (
                                SELECT COALESCE(SUM(sl.quantity * 1000), 0)::BIGINT AS stock_quantity_millis
                                FROM stock_levels sl
                                LEFT JOIN product_batches pb ON pb.id = sl.batch_id
                                WHERE sl.product_id = p.id
                                  AND ($3::UUID[] IS NULL OR sl.warehouse_id = ANY($3))
                                  AND (pb.expiry_date IS NULL OR pb.expiry_date >= CURRENT_DATE)
                            ) stk ON TRUE
                            WHERE p.sku = $1
                              AND ($2::UUID IS NULL OR p.category_id = $2 OR c.parent_id = $2)
                              AND ($4::BOOL IS NULL OR p.is_perishable = $4)
                              AND (
                                  $5::TEXT = 'all'
                                  OR ($5::TEXT = 'active' AND p.is_archived = FALSE)
                                  OR ($5::TEXT = 'archived' AND p.is_archived = TRUE)
                              )
                        )
                        SELECT
                            id AS "id!",
                            sku AS "sku!",
                            barcode,
                            name AS "name!",
                            description,
                            category_id AS "category_id!",
                            category_name AS "category_name!",
                            unit AS "unit!",
                            allow_fractional AS "allow_fractional!",
                            purchase_pack_label,
                            purchase_pack_factor_millis,
                            avg_purchase_price_centimes AS "avg_purchase_price_centimes!",
                            sale_price_centimes AS "sale_price_centimes!",
                            vat_rate_bps AS "vat_rate_bps!",
                            min_stock_threshold_millis AS "min_stock_threshold_millis!",
                            is_perishable AS "is_perishable!",
                            photo_url,
                            is_archived AS "is_archived!",
                            created_at AS "created_at!",
                            updated_at AS "updated_at!",
                            deleted_at,
                            stock_quantity_millis AS "stock_quantity_millis!"
                        FROM matched
                        WHERE (
                            $6::TEXT IS NULL
                            OR ($6::TEXT = 'out_of_stock' AND stock_quantity_millis <= 0)
                            OR ($6::TEXT = 'low' AND stock_quantity_millis > 0 AND min_stock_threshold_millis > 0 AND stock_quantity_millis <= min_stock_threshold_millis)
                            OR ($6::TEXT = 'ok' AND stock_quantity_millis > 0 AND (min_stock_threshold_millis = 0 OR stock_quantity_millis > min_stock_threshold_millis))
                        )
                          AND (
                            $8::UUID IS NULL
                            OR ($7::TEXT = 'name_asc' AND (name, id) > ($9::TEXT, $8::UUID))
                            OR ($7::TEXT = 'name_desc' AND (name, id) < ($9::TEXT, $8::UUID))
                            OR ($7::TEXT = 'price_asc' AND (sale_price_centimes, id) > ($10::BIGINT, $8::UUID))
                            OR ($7::TEXT = 'price_desc' AND (sale_price_centimes, id) < ($10::BIGINT, $8::UUID))
                            OR ($7::TEXT = 'created_at_asc' AND (created_at, id) > ($11::TIMESTAMPTZ, $8::UUID))
                            OR ($7::TEXT = 'created_at_desc' AND (created_at, id) < ($11::TIMESTAMPTZ, $8::UUID))
                        )
                        ORDER BY
                            CASE WHEN $7::TEXT = 'name_asc' THEN name END ASC,
                            CASE WHEN $7::TEXT = 'name_desc' THEN name END DESC,
                            CASE WHEN $7::TEXT = 'price_asc' THEN sale_price_centimes END ASC,
                            CASE WHEN $7::TEXT = 'price_desc' THEN sale_price_centimes END DESC,
                            CASE WHEN $7::TEXT = 'created_at_asc' THEN created_at END ASC,
                            CASE WHEN $7::TEXT = 'created_at_desc' THEN created_at END DESC,
                            CASE WHEN $7::TEXT IN ('name_asc', 'price_asc', 'created_at_asc') THEN id END ASC,
                            CASE WHEN $7::TEXT IN ('name_desc', 'price_desc', 'created_at_desc') THEN id END DESC
                        LIMIT $12
                        "#,
                        upper_sku,
                        category_id,
                        wh_ids.as_deref(),
                        q.is_perishable,
                        archived_key,
                        stock_status,
                        sort_mode,
                        cursor_id,
                        cursor_name,
                        cursor_price,
                        cursor_ts,
                        limit_plus_one
                    )
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(|err| map_catalog_sqlx_error(&err))?
                } else {
                    // Expression strictement identique à l'index GIN `idx_products_search_trgm`
                    sqlx::query_as!(
                        ProductDbRow,
                        r#"
                        WITH matched AS (
                            SELECT
                                p.id,
                                p.sku,
                                p.barcode,
                                p.name,
                                p.description,
                                p.category_id,
                                c.name AS category_name,
                                p.unit::TEXT AS unit,
                                p.allow_fractional,
                                p.purchase_pack_label,
                                (p.purchase_pack_factor * 1000)::BIGINT AS purchase_pack_factor_millis,
                                p.avg_purchase_price_centimes,
                                p.sale_price_centimes,
                                p.vat_rate_bps,
                                (p.min_stock_threshold * 1000)::BIGINT AS min_stock_threshold_millis,
                                p.is_perishable,
                                p.photo_url,
                                p.is_archived,
                                p.created_at,
                                p.updated_at,
                                p.deleted_at,
                                stk.stock_quantity_millis
                            FROM products p
                            INNER JOIN categories c ON c.id = p.category_id
                            LEFT JOIN LATERAL (
                                SELECT COALESCE(SUM(sl.quantity * 1000), 0)::BIGINT AS stock_quantity_millis
                                FROM stock_levels sl
                                LEFT JOIN product_batches pb ON pb.id = sl.batch_id
                                WHERE sl.product_id = p.id
                                  AND ($3::UUID[] IS NULL OR sl.warehouse_id = ANY($3))
                                  AND (pb.expiry_date IS NULL OR pb.expiry_date >= CURRENT_DATE)
                            ) stk ON TRUE
                            WHERE immutable_unaccent(lower($1)) <% immutable_unaccent(lower(p.name || ' ' || p.sku))
                              AND ($2::UUID IS NULL OR p.category_id = $2 OR c.parent_id = $2)
                              AND ($4::BOOL IS NULL OR p.is_perishable = $4)
                              AND (
                                  $5::TEXT = 'all'
                                  OR ($5::TEXT = 'active' AND p.is_archived = FALSE)
                                  OR ($5::TEXT = 'archived' AND p.is_archived = TRUE)
                              )
                        )
                        SELECT
                            id AS "id!",
                            sku AS "sku!",
                            barcode,
                            name AS "name!",
                            description,
                            category_id AS "category_id!",
                            category_name AS "category_name!",
                            unit AS "unit!",
                            allow_fractional AS "allow_fractional!",
                            purchase_pack_label,
                            purchase_pack_factor_millis,
                            avg_purchase_price_centimes AS "avg_purchase_price_centimes!",
                            sale_price_centimes AS "sale_price_centimes!",
                            vat_rate_bps AS "vat_rate_bps!",
                            min_stock_threshold_millis AS "min_stock_threshold_millis!",
                            is_perishable AS "is_perishable!",
                            photo_url,
                            is_archived AS "is_archived!",
                            created_at AS "created_at!",
                            updated_at AS "updated_at!",
                            deleted_at,
                            stock_quantity_millis AS "stock_quantity_millis!"
                        FROM matched
                        WHERE (
                            $6::TEXT IS NULL
                            OR ($6::TEXT = 'out_of_stock' AND stock_quantity_millis <= 0)
                            OR ($6::TEXT = 'low' AND stock_quantity_millis > 0 AND min_stock_threshold_millis > 0 AND stock_quantity_millis <= min_stock_threshold_millis)
                            OR ($6::TEXT = 'ok' AND stock_quantity_millis > 0 AND (min_stock_threshold_millis = 0 OR stock_quantity_millis > min_stock_threshold_millis))
                        )
                          AND (
                            $8::UUID IS NULL
                            OR ($7::TEXT = 'name_asc' AND (name, id) > ($9::TEXT, $8::UUID))
                            OR ($7::TEXT = 'name_desc' AND (name, id) < ($9::TEXT, $8::UUID))
                            OR ($7::TEXT = 'price_asc' AND (sale_price_centimes, id) > ($10::BIGINT, $8::UUID))
                            OR ($7::TEXT = 'price_desc' AND (sale_price_centimes, id) < ($10::BIGINT, $8::UUID))
                            OR ($7::TEXT = 'created_at_asc' AND (created_at, id) > ($11::TIMESTAMPTZ, $8::UUID))
                            OR ($7::TEXT = 'created_at_desc' AND (created_at, id) < ($11::TIMESTAMPTZ, $8::UUID))
                        )
                        ORDER BY
                            CASE WHEN $7::TEXT = 'name_asc' THEN name END ASC,
                            CASE WHEN $7::TEXT = 'name_desc' THEN name END DESC,
                            CASE WHEN $7::TEXT = 'price_asc' THEN sale_price_centimes END ASC,
                            CASE WHEN $7::TEXT = 'price_desc' THEN sale_price_centimes END DESC,
                            CASE WHEN $7::TEXT = 'created_at_asc' THEN created_at END ASC,
                            CASE WHEN $7::TEXT = 'created_at_desc' THEN created_at END DESC,
                            CASE WHEN $7::TEXT IN ('name_asc', 'price_asc', 'created_at_asc') THEN id END ASC,
                            CASE WHEN $7::TEXT IN ('name_desc', 'price_desc', 'created_at_desc') THEN id END DESC
                        LIMIT $12
                        "#,
                        search_text,
                        category_id,
                        wh_ids.as_deref(),
                        q.is_perishable,
                        archived_key,
                        stock_status,
                        sort_mode,
                        cursor_id,
                        cursor_name,
                        cursor_price,
                        cursor_ts,
                        limit_plus_one
                    )
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(|err| map_catalog_sqlx_error(&err))?
                };

                tx.commit()
                    .await
                    .map_err(|err| map_catalog_sqlx_error(&err))?;
                fetched
            } else {
                sqlx::query_as!(
                    ProductDbRow,
                    r#"
                    WITH matched AS (
                        SELECT
                            p.id,
                            p.sku,
                            p.barcode,
                            p.name,
                            p.description,
                            p.category_id,
                            c.name AS category_name,
                            p.unit::TEXT AS unit,
                            p.allow_fractional,
                            p.purchase_pack_label,
                            (p.purchase_pack_factor * 1000)::BIGINT AS purchase_pack_factor_millis,
                            p.avg_purchase_price_centimes,
                            p.sale_price_centimes,
                            p.vat_rate_bps,
                            (p.min_stock_threshold * 1000)::BIGINT AS min_stock_threshold_millis,
                            p.is_perishable,
                            p.photo_url,
                            p.is_archived,
                            p.created_at,
                            p.updated_at,
                            p.deleted_at,
                            stk.stock_quantity_millis
                        FROM products p
                        INNER JOIN categories c ON c.id = p.category_id
                        LEFT JOIN LATERAL (
                            SELECT COALESCE(SUM(sl.quantity * 1000), 0)::BIGINT AS stock_quantity_millis
                            FROM stock_levels sl
                            LEFT JOIN product_batches pb ON pb.id = sl.batch_id
                            WHERE sl.product_id = p.id
                              AND ($2::UUID[] IS NULL OR sl.warehouse_id = ANY($2))
                              AND (pb.expiry_date IS NULL OR pb.expiry_date >= CURRENT_DATE)
                        ) stk ON TRUE
                        WHERE ($1::UUID IS NULL OR p.category_id = $1 OR c.parent_id = $1)
                          AND ($3::BOOL IS NULL OR p.is_perishable = $3)
                          AND (
                              $4::TEXT = 'all'
                              OR ($4::TEXT = 'active' AND p.is_archived = FALSE)
                              OR ($4::TEXT = 'archived' AND p.is_archived = TRUE)
                          )
                    )
                    SELECT
                        id AS "id!",
                        sku AS "sku!",
                        barcode,
                        name AS "name!",
                        description,
                        category_id AS "category_id!",
                        category_name AS "category_name!",
                        unit AS "unit!",
                        allow_fractional AS "allow_fractional!",
                        purchase_pack_label,
                        purchase_pack_factor_millis,
                        avg_purchase_price_centimes AS "avg_purchase_price_centimes!",
                        sale_price_centimes AS "sale_price_centimes!",
                        vat_rate_bps AS "vat_rate_bps!",
                        min_stock_threshold_millis AS "min_stock_threshold_millis!",
                        is_perishable AS "is_perishable!",
                        photo_url,
                        is_archived AS "is_archived!",
                        created_at AS "created_at!",
                        updated_at AS "updated_at!",
                        deleted_at,
                        stock_quantity_millis AS "stock_quantity_millis!"
                    FROM matched
                    WHERE (
                        $5::TEXT IS NULL
                        OR ($5::TEXT = 'out_of_stock' AND stock_quantity_millis <= 0)
                        OR ($5::TEXT = 'low' AND stock_quantity_millis > 0 AND min_stock_threshold_millis > 0 AND stock_quantity_millis <= min_stock_threshold_millis)
                        OR ($5::TEXT = 'ok' AND stock_quantity_millis > 0 AND (min_stock_threshold_millis = 0 OR stock_quantity_millis > min_stock_threshold_millis))
                    )
                      AND (
                        $7::UUID IS NULL
                        OR ($6::TEXT = 'name_asc' AND (name, id) > ($8::TEXT, $7::UUID))
                        OR ($6::TEXT = 'name_desc' AND (name, id) < ($8::TEXT, $7::UUID))
                        OR ($6::TEXT = 'price_asc' AND (sale_price_centimes, id) > ($9::BIGINT, $7::UUID))
                        OR ($6::TEXT = 'price_desc' AND (sale_price_centimes, id) < ($9::BIGINT, $7::UUID))
                        OR ($6::TEXT = 'created_at_asc' AND (created_at, id) > ($10::TIMESTAMPTZ, $7::UUID))
                        OR ($6::TEXT = 'created_at_desc' AND (created_at, id) < ($10::TIMESTAMPTZ, $7::UUID))
                    )
                    ORDER BY
                        CASE WHEN $6::TEXT = 'name_asc' THEN name END ASC,
                        CASE WHEN $6::TEXT = 'name_desc' THEN name END DESC,
                        CASE WHEN $6::TEXT = 'price_asc' THEN sale_price_centimes END ASC,
                        CASE WHEN $6::TEXT = 'price_desc' THEN sale_price_centimes END DESC,
                        CASE WHEN $6::TEXT = 'created_at_asc' THEN created_at END ASC,
                        CASE WHEN $6::TEXT = 'created_at_desc' THEN created_at END DESC,
                        CASE WHEN $6::TEXT IN ('name_asc', 'price_asc', 'created_at_asc') THEN id END ASC,
                        CASE WHEN $6::TEXT IN ('name_desc', 'price_desc', 'created_at_desc') THEN id END DESC
                    LIMIT $11
                    "#,
                    category_id,
                    wh_ids.as_deref(),
                    q.is_perishable,
                    archived_key,
                    stock_status,
                    sort_mode,
                    cursor_id,
                    cursor_name,
                    cursor_price,
                    cursor_ts,
                    limit_plus_one
                )
                .fetch_all(&self.pool)
                .await
                .map_err(|err| map_catalog_sqlx_error(&err))?
            };

            build_product_page(rows, &q)
        })
    }

    fn create(
        &self,
        product: &Product,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
        let id = product.id.as_uuid();
        let sku = product.sku.as_str().to_owned();
        let barcode = product.barcode.as_ref().map(|b| b.as_str().to_owned());
        let name = product.name.as_str().to_owned();
        let description = product.description.clone();
        let category_id = product.category_id.as_uuid();
        let unit = product.unit.as_str().to_owned();
        let allow_fractional = product.allow_fractional;
        let pack_label = product
            .purchase_packaging
            .as_ref()
            .map(|p| p.label().to_owned());
        let pack_factor_millis = product
            .purchase_packaging
            .as_ref()
            .map(|p| p.factor().millis());
        let avg_cost = product.avg_purchase_price.centimes();
        let sale_price = product.sale_price.centimes();
        let vat_rate_bps = product.vat_rate.bps();
        let min_threshold_millis = product.min_stock_threshold.millis();
        let is_perishable = product.is_perishable;
        let created_at = product.created_at;
        let updated_at = product.updated_at;
        let audit = audit.clone();

        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            sqlx::query!(
                r#"
                INSERT INTO products (
                    id, sku, barcode, name, description, category_id,
                    unit, allow_fractional, purchase_pack_label, purchase_pack_factor,
                    avg_purchase_price_centimes, sale_price_centimes, vat_rate_bps,
                    min_stock_threshold, is_perishable, created_at, updated_at
                )
                VALUES (
                    $1, $2, $3, $4, $5, $6,
                    $7::TEXT::unit_of_measure, $8, $9,
                    ($10::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                    $11, $12, $13,
                    ($14::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                    $15, $16, $17
                )
                "#,
                id,
                sku,
                barcode,
                name,
                description,
                category_id,
                unit,
                allow_fractional,
                pack_label,
                pack_factor_millis,
                avg_cost,
                sale_price,
                vat_rate_bps,
                min_threshold_millis,
                is_perishable,
                created_at,
                updated_at
            )
            .execute(tx.conn())
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?;

            tx.commit_with_audit(&[audit]).await?;

            self.find_by_id(ProductId::from_uuid(id), &StockScope::AllWarehouses)
                .await?
                .ok_or(AppError::Internal(
                    "produit introuvable immédiatement après création".to_owned(),
                ))
        })
    }

    fn update(
        &self,
        product: &Product,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
        let id = product.id.as_uuid();
        let sku = product.sku.as_str().to_owned();
        let barcode = product.barcode.as_ref().map(|b| b.as_str().to_owned());
        let name = product.name.as_str().to_owned();
        let description = product.description.clone();
        let category_id = product.category_id.as_uuid();
        let unit = product.unit.as_str().to_owned();
        let allow_fractional = product.allow_fractional;
        let pack_label = product
            .purchase_packaging
            .as_ref()
            .map(|p| p.label().to_owned());
        let pack_factor_millis = product
            .purchase_packaging
            .as_ref()
            .map(|p| p.factor().millis());
        let avg_cost = product.avg_purchase_price.centimes();
        let sale_price = product.sale_price.centimes();
        let vat_rate_bps = product.vat_rate.bps();
        let min_threshold_millis = product.min_stock_threshold.millis();
        let is_perishable = product.is_perishable;
        let audit = audit.clone();

        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let affected = sqlx::query!(
                r#"
                UPDATE products
                SET
                    sku = $2,
                    barcode = $3,
                    name = $4,
                    description = $5,
                    category_id = $6,
                    unit = $7::TEXT::unit_of_measure,
                    allow_fractional = $8,
                    purchase_pack_label = $9,
                    purchase_pack_factor = ($10::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                    avg_purchase_price_centimes = $11,
                    sale_price_centimes = $12,
                    vat_rate_bps = $13,
                    min_stock_threshold = ($14::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                    is_perishable = $15
                WHERE id = $1
                "#,
                id,
                sku,
                barcode,
                name,
                description,
                category_id,
                unit,
                allow_fractional,
                pack_label,
                pack_factor_millis,
                avg_cost,
                sale_price,
                vat_rate_bps,
                min_threshold_millis,
                is_perishable
            )
            .execute(tx.conn())
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?
            .rows_affected();

            if affected == 0 {
                return Err(AppError::NotFound {
                    resource: "product",
                });
            }

            tx.commit_with_audit(&[audit]).await?;

            self.find_by_id(ProductId::from_uuid(id), &StockScope::AllWarehouses)
                .await?
                .ok_or(AppError::NotFound {
                    resource: "product",
                })
        })
    }

    fn set_archived(
        &self,
        id: ProductId,
        is_archived: bool,
        deleted_at: Option<DateTime<Utc>>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let affected = sqlx::query!(
                r#"
                UPDATE products
                SET is_archived = $2, deleted_at = $3
                WHERE id = $1
                "#,
                id.as_uuid(),
                is_archived,
                deleted_at
            )
            .execute(tx.conn())
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?
            .rows_affected();

            if affected == 0 {
                return Err(AppError::NotFound {
                    resource: "product",
                });
            }

            tx.commit_with_audit(&[audit]).await?;

            self.find_by_id(id, &StockScope::AllWarehouses)
                .await?
                .ok_or(AppError::NotFound {
                    resource: "product",
                })
        })
    }

    fn update_photo_key(
        &self,
        id: ProductId,
        photo_key: Option<&str>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
        let key = photo_key.map(ToOwned::to_owned);
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let affected = sqlx::query!(
                r#"
                UPDATE products
                SET photo_url = $2
                WHERE id = $1
                "#,
                id.as_uuid(),
                key
            )
            .execute(tx.conn())
            .await
            .map_err(|err| map_catalog_sqlx_error(&err))?
            .rows_affected();

            if affected == 0 {
                return Err(AppError::NotFound {
                    resource: "product",
                });
            }

            tx.commit_with_audit(&[audit]).await?;

            self.find_by_id(id, &StockScope::AllWarehouses)
                .await?
                .ok_or(AppError::NotFound {
                    resource: "product",
                })
        })
    }
}
