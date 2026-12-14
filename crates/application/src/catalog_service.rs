//! Cas d'usage du sous-domaine **Catalogue** (`SunuStock`).
//!
//! Couvre le CRUD des catégories (arbre 2 niveaux Famille → Sous-famille), le CRUD / archivage /
//! restauration des produits, la recherche + pagination keyset, la gestion sécurisée des photos,
//! le masquage du CUMP (`K3`), le cloisonnement dépôts Vendeur (`K4`/`RG-23`) et l'audit (`RG-24`).

use crate::auth_service::{AuthenticatedPrincipal, RequestContext};
use crate::catalog_ports::{
    ArchivedFilter, CategoryRepository, DEFAULT_PRODUCTS_LIMIT, FileStorage, LoadedFile,
    MAX_PRODUCTS_LIMIT, PhotoProcessor, ProductCursor, ProductListQuery, ProductRepository,
    ProductSortField, ProductWithStock, SortOrder, StockScope, WarehouseAccessRepository,
};
use crate::error::AppError;
use crate::ports::Clock;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use sunustock_domain::{
    AuditAction, AuditResourceType, Barcode, Category, CategoryCode, CategoryDeletionMode,
    CategoryId, CategoryName, DomainError, Money, PackagingConversion, Permission, Product,
    ProductId, ProductName, Quantity, Role, Sku, StockStatus, UnitOfMeasure, VatRate, WarehouseId,
};
use sunustock_shared::{
    CategoryDeletionResponse, CategoryDto, CategoryTreeNodeDto, CategoryTreeResponse,
    CreateCategoryRequest, CreateProductRequest, ProductDto, ProductListResponse,
    ProductPhotoResponse, UpdateCategoryRequest, UpdateProductRequest, WarehouseDto,
    WarehouseListResponse,
};
use uuid::Uuid;

/// Paramètres bruts d'une recherche / liste paginée de produits (`GET /api/v1/products`).
#[derive(Debug, Clone, Default)]
pub struct ListProductsParams {
    pub query: Option<String>,
    pub category_id: Option<Uuid>,
    pub warehouse_id: Option<Uuid>,
    pub stock_status: Option<String>,
    pub is_perishable: Option<bool>,
    pub archived: Option<String>,
    pub sort: Option<String>,
    pub order: Option<String>,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

/// Photo chargée avec son `ETag` dérivé de la clé serveur (invalidation automatique au remplacement).
#[derive(Debug, Clone)]
pub struct ProductPhotoDownload {
    pub file: LoadedFile,
    pub etag: String,
}

/// Convertit une entité `Category` en DTO public.
#[must_use]
pub fn to_category_dto(category: &Category) -> CategoryDto {
    CategoryDto {
        id: category.id.as_uuid(),
        code: category.code.as_str().to_owned(),
        name: category.name.as_str().to_owned(),
        parent_id: category.parent_id.map(CategoryId::as_uuid),
        created_at: category.created_at,
        updated_at: category.updated_at,
    }
}

/// Convertit une projection `ProductWithStock` en `ProductDto`.
///
/// Point unique de projection garantissant le masquage systématique du CUMP (`K3`)
/// lorsque `include_cost == false` (rôle `Seller`) sur **tous** les endpoints.
#[must_use]
pub fn to_product_dto(
    item: &ProductWithStock,
    include_cost: bool,
    storage: &dyn FileStorage,
) -> ProductDto {
    let product = &item.product;
    let status = product.stock_status(item.stock_quantity);
    let photo_url = product.photo_key.as_ref().map(|_| storage.url(product.id));

    ProductDto {
        id: product.id.as_uuid(),
        sku: product.sku.as_str().to_owned(),
        barcode: product.barcode.as_ref().map(|b| b.as_str().to_owned()),
        name: product.name.as_str().to_owned(),
        description: product.description.clone(),
        category_id: product.category_id.as_uuid(),
        category_name: item.category_name.clone(),
        unit: product.unit.as_str().to_owned(),
        allow_fractional: product.allow_fractional,
        purchase_pack_label: product
            .purchase_packaging
            .as_ref()
            .map(|p| p.label().to_owned()),
        purchase_pack_factor_millis: product
            .purchase_packaging
            .as_ref()
            .map(|p| p.factor().millis()),
        avg_purchase_price_centimes: include_cost.then_some(product.avg_purchase_price.centimes()),
        sale_price_centimes: product.sale_price.centimes(),
        vat_rate_bps: product.vat_rate.bps(),
        min_stock_threshold_millis: product.min_stock_threshold.millis(),
        stock_quantity_millis: item.stock_quantity.millis(),
        stock_status: status.as_str().to_owned(),
        is_perishable: product.is_perishable,
        photo_url,
        is_archived: product.is_archived,
        created_at: product.created_at,
        updated_at: product.updated_at,
        deleted_at: product.deleted_at,
    }
}

/// Service applicatif du sous-domaine Catalogue.
#[derive(Clone)]
pub struct CatalogService {
    categories: Arc<dyn CategoryRepository>,
    products: Arc<dyn ProductRepository>,
    warehouse_access: Arc<dyn WarehouseAccessRepository>,
    file_storage: Arc<dyn FileStorage>,
    photo_processor: Arc<dyn PhotoProcessor>,
    clock: Arc<dyn Clock>,
}

impl CatalogService {
    /// Construit le service avec ses ports hexagonaux injectés.
    #[must_use]
    pub fn new(
        categories: Arc<dyn CategoryRepository>,
        products: Arc<dyn ProductRepository>,
        warehouse_access: Arc<dyn WarehouseAccessRepository>,
        file_storage: Arc<dyn FileStorage>,
        photo_processor: Arc<dyn PhotoProcessor>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            categories,
            products,
            warehouse_access,
            file_storage,
            photo_processor,
            clock,
        }
    }

    // =========================================================================
    // Catégories (arbre 2 niveaux Famille -> Sous-famille, CRUD + archivage)
    // =========================================================================

    /// Retourne l'arbre complet des catégories actives (Familles → Sous-familles).
    pub async fn list_categories_tree(
        &self,
        principal: &AuthenticatedPrincipal,
    ) -> Result<CategoryTreeResponse, AppError> {
        ensure_permission(principal, Permission::CatalogRead)?;
        let active = self.categories.list_active().await?;

        let mut families: Vec<Category> = Vec::new();
        let mut children_by_parent: HashMap<CategoryId, Vec<CategoryDto>> = HashMap::new();

        for cat in active {
            if let Some(parent_id) = cat.parent_id {
                children_by_parent
                    .entry(parent_id)
                    .or_default()
                    .push(to_category_dto(&cat));
            } else {
                families.push(cat);
            }
        }

        families.sort_by(|a, b| a.name.as_str().cmp(b.name.as_str()));

        let items = families
            .into_iter()
            .map(|fam| {
                let mut children = children_by_parent.remove(&fam.id).unwrap_or_default();
                children.sort_by(|a, b| a.name.cmp(&b.name));
                CategoryTreeNodeDto {
                    id: fam.id.as_uuid(),
                    code: fam.code.as_str().to_owned(),
                    name: fam.name.as_str().to_owned(),
                    parent_id: None,
                    children,
                    created_at: fam.created_at,
                    updated_at: fam.updated_at,
                }
            })
            .collect();

        Ok(CategoryTreeResponse { items })
    }

    /// Retourne les dépôts actifs accessibles à l'utilisateur connecté (`RG-23`, *fail-closed*).
    ///
    /// - `Admin` : tous les dépôts actifs non archivés ;
    /// - `StockManager` et `Seller` : uniquement leurs dépôts explicitement affectés dans `user_warehouses`.
    pub async fn list_accessible_warehouses(
        &self,
        principal: &AuthenticatedPrincipal,
    ) -> Result<WarehouseListResponse, AppError> {
        let summaries = match principal.role {
            Role::Admin => self.warehouse_access.list_active_warehouses().await?,
            Role::StockManager | Role::Seller => {
                self.warehouse_access
                    .list_assigned_warehouse_summaries(principal.user_id)
                    .await?
            }
        };
        let items: Vec<WarehouseDto> = summaries
            .into_iter()
            .map(|w| WarehouseDto {
                id: w.id.as_uuid(),
                code: w.code,
                name: w.name,
                warehouse_type: w.warehouse_type,
                address: w.address,
                is_active: w.is_active,
            })
            .collect();
        let total = items.len();
        Ok(WarehouseListResponse { items, total })
    }

    /// Retourne le détail d'une catégorie active.
    pub async fn get_category(
        &self,
        principal: &AuthenticatedPrincipal,
        id: CategoryId,
    ) -> Result<CategoryDto, AppError> {
        ensure_permission(principal, Permission::CatalogRead)?;
        let category = self
            .categories
            .find_by_id(id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "category",
            })?;
        Ok(to_category_dto(&category))
    }

    /// Crée une catégorie (Famille ou Sous-famille) en garantissant l'invariant `RG-04`.
    pub async fn create_category(
        &self,
        principal: &AuthenticatedPrincipal,
        req: &CreateCategoryRequest,
        ctx: &RequestContext,
    ) -> Result<CategoryDto, AppError> {
        ensure_permission(principal, Permission::CatalogWrite)?;

        let id = CategoryId::new();
        let code = CategoryCode::parse(&req.code).map_err(|e| validation_err("code", &e))?;
        let name = CategoryName::parse(&req.name).map_err(|e| validation_err("name", &e))?;
        let parent_id = req.parent_id.map(CategoryId::from_uuid);

        if let Some(pid) = parent_id {
            let parent = self
                .categories
                .find_by_id(pid)
                .await?
                .ok_or(AppError::Validation {
                    field: "parent_id",
                    message: "la catégorie parente n'existe pas ou est archivée".to_owned(),
                })?;
            Category::validate_parent_assignment(id, Some(&parent), false)
                .map_err(|e| validation_err("parent_id", &e))?;
        }

        let now = self.clock.now();
        let category = Category {
            id,
            code,
            name,
            parent_id,
            created_at: now,
            updated_at: now,
            deleted_at: None,
        };

        let audit = ctx.build_audit_event(
            Some(principal.user_id),
            AuditAction::CategoryCreated,
            AuditResourceType::Category,
            Some(category.id.as_uuid()),
            None,
            Some(category_audit_snapshot(&category)),
            now,
        );
        let created = self.categories.create(&category, &audit).await?;
        Ok(to_category_dto(&created))
    }

    /// Modifie une catégorie existante en empêchant tout cycle et dépassement de profondeur (`RG-04`).
    pub async fn update_category(
        &self,
        principal: &AuthenticatedPrincipal,
        id: CategoryId,
        req: &UpdateCategoryRequest,
        ctx: &RequestContext,
    ) -> Result<CategoryDto, AppError> {
        ensure_permission(principal, Permission::CatalogWrite)?;

        let existing = self
            .categories
            .find_by_id(id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "category",
            })?;
        let before = category_audit_snapshot(&existing);

        let mut updated = existing.clone();
        if let Some(raw_code) = &req.code {
            updated.code = CategoryCode::parse(raw_code).map_err(|e| validation_err("code", &e))?;
        }
        if let Some(raw_name) = &req.name {
            updated.name = CategoryName::parse(raw_name).map_err(|e| validation_err("name", &e))?;
        }

        if req.clear_parent && req.parent_id.is_some() {
            return Err(AppError::Validation {
                field: "parent_id",
                message: "impossible de spécifier parent_id et clear_parent simultanément"
                    .to_owned(),
            });
        }

        if req.clear_parent {
            updated.parent_id = None;
        } else if let Some(raw_pid) = req.parent_id {
            let pid = CategoryId::from_uuid(raw_pid);
            let parent = if pid == id {
                existing.clone()
            } else {
                self.categories
                    .find_by_id(pid)
                    .await?
                    .ok_or(AppError::Validation {
                        field: "parent_id",
                        message: "la catégorie parente n'existe pas ou est archivée".to_owned(),
                    })?
            };
            let usage = self.categories.usage_counts(id).await?;
            let has_any_children = usage.active_children > 0 || usage.archived_children > 0;
            Category::validate_parent_assignment(id, Some(&parent), has_any_children)
                .map_err(|e| validation_err("parent_id", &e))?;
            updated.parent_id = Some(pid);
        }

        let now = self.clock.now();
        updated.updated_at = now;
        let audit = ctx.build_audit_event(
            Some(principal.user_id),
            AuditAction::CategoryUpdated,
            AuditResourceType::Category,
            Some(updated.id.as_uuid()),
            Some(before),
            Some(category_audit_snapshot(&updated)),
            now,
        );
        let saved = self.categories.update(&updated, &audit).await?;
        Ok(to_category_dto(&saved))
    }

    /// Supprime ou archive une catégorie (`DELETE /api/v1/categories/{id}`).
    ///
    /// - Refusée (`409 Conflict`) si la catégorie contient des sous-catégories actives ou des produits actifs.
    /// - **Archivée** (`deleted_at = NOW()`, `mode = "archived"`) si des produits/sous-catégories historiques
    ///   y ont été rattachés (`RG-25`).
    /// - **Supprimée physiquement** (`mode = "deleted"`) uniquement si aucune référence n'existe.
    pub async fn delete_category(
        &self,
        principal: &AuthenticatedPrincipal,
        id: CategoryId,
        ctx: &RequestContext,
    ) -> Result<CategoryDeletionResponse, AppError> {
        ensure_permission(principal, Permission::CatalogArchive)?;

        let existing = self
            .categories
            .find_by_id(id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "category",
            })?;
        let before = category_audit_snapshot(&existing);

        let counts = self.categories.usage_counts(id).await?;
        let mode = Category::evaluate_deletion(counts).map_err(|err| match err {
            DomainError::CategoryHasChildren | DomainError::CategoryHasProducts => {
                AppError::Conflict(err.to_string())
            }
            other => AppError::Validation {
                field: "category_id",
                message: other.to_string(),
            },
        })?;

        let now = self.clock.now();
        match mode {
            CategoryDeletionMode::Archive => {
                let mut archived = existing;
                archived.deleted_at = Some(now);
                let audit = ctx.build_audit_event(
                    Some(principal.user_id),
                    AuditAction::CategoryArchived,
                    AuditResourceType::Category,
                    Some(id.as_uuid()),
                    Some(before),
                    Some(category_audit_snapshot(&archived)),
                    now,
                );
                self.categories.archive(id, now, &audit).await?;
                Ok(CategoryDeletionResponse {
                    id: id.as_uuid(),
                    mode: mode.as_str().to_owned(),
                    deleted_at: Some(now),
                })
            }
            CategoryDeletionMode::Delete => {
                let audit = ctx.build_audit_event(
                    Some(principal.user_id),
                    AuditAction::CategoryDeleted,
                    AuditResourceType::Category,
                    Some(id.as_uuid()),
                    Some(before),
                    None,
                    now,
                );
                self.categories.delete_physically(id, &audit).await?;
                Ok(CategoryDeletionResponse {
                    id: id.as_uuid(),
                    mode: mode.as_str().to_owned(),
                    deleted_at: None,
                })
            }
        }
    }

    // =========================================================================
    // Produits (recherche, pagination keyset, CRUD, archivage/restauration)
    // =========================================================================

    /// Recherche et liste paginée par curseur keyset (`GET /api/v1/products`).
    pub async fn list_products(
        &self,
        principal: &AuthenticatedPrincipal,
        params: &ListProductsParams,
    ) -> Result<ProductListResponse, AppError> {
        ensure_permission(principal, Permission::CatalogRead)?;

        let limit = params.limit.unwrap_or(DEFAULT_PRODUCTS_LIMIT);
        if limit == 0 || limit > MAX_PRODUCTS_LIMIT {
            return Err(AppError::Validation {
                field: "limit",
                message: format!("limit doit être compris entre 1 et {MAX_PRODUCTS_LIMIT}"),
            });
        }

        let sort = match &params.sort {
            Some(raw) => ProductSortField::from_str(raw)?,
            None => ProductSortField::Name,
        };
        let order = match &params.order {
            Some(raw) => SortOrder::from_str(raw)?,
            None => SortOrder::Asc,
        };
        let archived = match &params.archived {
            Some(raw) => ArchivedFilter::from_str(raw)?,
            None => ArchivedFilter::ActiveOnly,
        };
        let stock_status = match &params.stock_status {
            Some(raw) => {
                Some(StockStatus::from_str(raw).map_err(|e| validation_err("stock_status", &e))?)
            }
            None => None,
        };
        let cursor = match &params.cursor {
            Some(raw) if !raw.trim().is_empty() => Some(ProductCursor::decode(raw, sort, order)?),
            _ => None,
        };
        let cleaned_query = params
            .query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(ToOwned::to_owned);

        let stock_scope = self
            .resolve_stock_scope(principal, params.warehouse_id)
            .await?;

        let query = ProductListQuery {
            query: cleaned_query,
            category_id: params.category_id.map(CategoryId::from_uuid),
            stock_scope,
            stock_status,
            is_perishable: params.is_perishable,
            archived,
            sort,
            order,
            limit,
            cursor,
        };

        let page = self.products.list(&query).await?;
        let include_cost = principal.has_permission(Permission::CatalogViewCost);
        let items = page
            .items
            .iter()
            .map(|item| to_product_dto(item, include_cost, self.file_storage.as_ref()))
            .collect();

        Ok(ProductListResponse {
            items,
            next_cursor: page.next_cursor,
            has_more: page.has_more,
            limit,
        })
    }

    /// Retourne le détail d'un produit (`GET /api/v1/products/{id}`).
    pub async fn get_product(
        &self,
        principal: &AuthenticatedPrincipal,
        id: ProductId,
        warehouse_id: Option<Uuid>,
    ) -> Result<ProductDto, AppError> {
        ensure_permission(principal, Permission::CatalogRead)?;
        let stock_scope = self.resolve_stock_scope(principal, warehouse_id).await?;
        let found =
            self.products
                .find_by_id(id, &stock_scope)
                .await?
                .ok_or(AppError::NotFound {
                    resource: "product",
                })?;
        let include_cost = principal.has_permission(Permission::CatalogViewCost);
        Ok(to_product_dto(
            &found,
            include_cost,
            self.file_storage.as_ref(),
        ))
    }

    /// Recherche rapide par code-barres EAN-13 exact (`GET /api/v1/products/by-barcode/{code}`).
    pub async fn get_product_by_barcode(
        &self,
        principal: &AuthenticatedPrincipal,
        raw_code: &str,
        warehouse_id: Option<Uuid>,
    ) -> Result<ProductDto, AppError> {
        ensure_permission(principal, Permission::CatalogRead)?;
        let barcode = Barcode::parse(raw_code).map_err(|e| validation_err("barcode", &e))?;
        let stock_scope = self.resolve_stock_scope(principal, warehouse_id).await?;
        let found = self
            .products
            .find_by_barcode(&barcode, &stock_scope)
            .await?
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;
        let include_cost = principal.has_permission(Permission::CatalogViewCost);
        Ok(to_product_dto(
            &found,
            include_cost,
            self.file_storage.as_ref(),
        ))
    }

    /// Crée une nouvelle fiche produit (`POST /api/v1/products`).
    pub async fn create_product(
        &self,
        principal: &AuthenticatedPrincipal,
        req: &CreateProductRequest,
        ctx: &RequestContext,
    ) -> Result<ProductDto, AppError> {
        ensure_permission(principal, Permission::CatalogWrite)?;

        let sku = Sku::parse(&req.sku).map_err(|e| validation_err("sku", &e))?;
        let barcode = parse_optional_barcode(req.barcode.as_deref())?;
        let name = ProductName::parse(&req.name).map_err(|e| validation_err("name", &e))?;
        let unit = UnitOfMeasure::from_str(&req.unit).map_err(|e| validation_err("unit", &e))?;
        let purchase_packaging = parse_packaging(
            req.purchase_pack_label.as_deref(),
            req.purchase_pack_factor_millis,
        )?;
        let avg_purchase_price = Money::from_centimes(req.avg_purchase_price_centimes)
            .map_err(|e| validation_err("avg_purchase_price_centimes", &e))?;
        let sale_price = Money::from_centimes(req.sale_price_centimes)
            .map_err(|e| validation_err("sale_price_centimes", &e))?;
        let vat_rate =
            VatRate::from_bps(req.vat_rate_bps).map_err(|e| validation_err("vat_rate_bps", &e))?;
        let min_stock_threshold = Quantity::from_millis(req.min_stock_threshold_millis)
            .map_err(|e| validation_err("min_stock_threshold_millis", &e))?;

        let category_id = CategoryId::from_uuid(req.category_id);
        if self.categories.find_by_id(category_id).await?.is_none() {
            return Err(AppError::Validation {
                field: "category_id",
                message: "catégorie introuvable ou archivée".to_owned(),
            });
        }

        let now = self.clock.now();
        let product = Product {
            id: ProductId::new(),
            sku,
            barcode,
            name,
            description: clean_optional_text(req.description.as_deref()),
            category_id,
            unit,
            allow_fractional: req.allow_fractional,
            purchase_packaging,
            avg_purchase_price,
            sale_price,
            vat_rate,
            min_stock_threshold,
            is_perishable: req.is_perishable,
            photo_key: None,
            is_archived: false,
            created_at: now,
            updated_at: now,
            deleted_at: None,
        };

        let audit = ctx.build_audit_event(
            Some(principal.user_id),
            AuditAction::ProductCreated,
            AuditResourceType::Product,
            Some(product.id.as_uuid()),
            None,
            Some(product_audit_snapshot(&product)),
            now,
        );
        let created = self.products.create(&product, &audit).await?;

        let include_cost = principal.has_permission(Permission::CatalogViewCost);
        Ok(to_product_dto(
            &created,
            include_cost,
            self.file_storage.as_ref(),
        ))
    }

    /// Met à jour une fiche produit (`PATCH /api/v1/products/{id}`).
    pub async fn update_product(
        &self,
        principal: &AuthenticatedPrincipal,
        id: ProductId,
        req: &UpdateProductRequest,
        ctx: &RequestContext,
    ) -> Result<ProductDto, AppError> {
        ensure_permission(principal, Permission::CatalogWrite)?;

        let existing = self
            .products
            .find_by_id(id, &StockScope::AllWarehouses)
            .await?
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;
        let before = product_audit_snapshot(&existing.product);
        let mut updated = existing.product.clone();

        apply_product_updates(&mut updated, req)?;

        if let Some(new_cat_uuid) = req.category_id {
            let new_cat = CategoryId::from_uuid(new_cat_uuid);
            if self.categories.find_by_id(new_cat).await?.is_none() {
                return Err(AppError::Validation {
                    field: "category_id",
                    message: "catégorie introuvable ou archivée".to_owned(),
                });
            }
            updated.category_id = new_cat;
        }

        let now = self.clock.now();
        updated.updated_at = now;
        let audit = ctx.build_audit_event(
            Some(principal.user_id),
            AuditAction::ProductUpdated,
            AuditResourceType::Product,
            Some(updated.id.as_uuid()),
            Some(before),
            Some(product_audit_snapshot(&updated)),
            now,
        );
        let saved = self.products.update(&updated, &audit).await?;

        let include_cost = principal.has_permission(Permission::CatalogViewCost);
        Ok(to_product_dto(
            &saved,
            include_cost,
            self.file_storage.as_ref(),
        ))
    }

    /// Archive un produit (soft delete `is_archived = TRUE`, `deleted_at = NOW()` — `RG-25`).
    pub async fn archive_product(
        &self,
        principal: &AuthenticatedPrincipal,
        id: ProductId,
        ctx: &RequestContext,
    ) -> Result<ProductDto, AppError> {
        ensure_permission(principal, Permission::CatalogArchive)?;

        let existing = self
            .products
            .find_by_id(id, &StockScope::AllWarehouses)
            .await?
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;
        let before = product_audit_snapshot(&existing.product);
        let now = self.clock.now();
        let mut archived = existing.product.clone();
        archived.is_archived = true;
        archived.deleted_at = Some(now);
        let audit = ctx.build_audit_event(
            Some(principal.user_id),
            AuditAction::ProductArchived,
            AuditResourceType::Product,
            Some(id.as_uuid()),
            Some(before),
            Some(product_audit_snapshot(&archived)),
            now,
        );

        let saved = self
            .products
            .set_archived(id, true, Some(now), &audit)
            .await?;

        let include_cost = principal.has_permission(Permission::CatalogViewCost);
        Ok(to_product_dto(
            &saved,
            include_cost,
            self.file_storage.as_ref(),
        ))
    }

    /// Restaure un produit archivé (`is_archived = FALSE`, `deleted_at = NULL`).
    ///
    /// Retourne `409 Conflict` si sa catégorie a été archivée ou si son EAN-13 a été repris (`K5`).
    pub async fn restore_product(
        &self,
        principal: &AuthenticatedPrincipal,
        id: ProductId,
        ctx: &RequestContext,
    ) -> Result<ProductDto, AppError> {
        ensure_permission(principal, Permission::CatalogArchive)?;

        let existing = self
            .products
            .find_by_id(id, &StockScope::AllWarehouses)
            .await?
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;
        if self
            .categories
            .find_by_id(existing.product.category_id)
            .await?
            .is_none()
        {
            return Err(AppError::Conflict(
                "impossible de restaurer un produit rattaché à une catégorie archivée".to_owned(),
            ));
        }

        let before = product_audit_snapshot(&existing.product);
        let now = self.clock.now();
        let mut restored = existing.product.clone();
        restored.is_archived = false;
        restored.deleted_at = None;
        let audit = ctx.build_audit_event(
            Some(principal.user_id),
            AuditAction::ProductRestored,
            AuditResourceType::Product,
            Some(id.as_uuid()),
            Some(before),
            Some(product_audit_snapshot(&restored)),
            now,
        );
        let saved = self.products.set_archived(id, false, None, &audit).await?;

        let include_cost = principal.has_permission(Permission::CatalogViewCost);
        Ok(to_product_dto(
            &saved,
            include_cost,
            self.file_storage.as_ref(),
        ))
    }

    // =========================================================================
    // Photos produit (validation binaire, anti-bombe, remplacement atomique)
    // =========================================================================

    /// Attache ou remplace la photo d'un produit (`PUT /api/v1/products/{id}/photo`).
    ///
    /// - Valide la taille, les magic bytes réels, les limites dimensions/RAM et ré-encode l'image.
    /// - Génère une clé serveur `products/<uuid>.<ext>` (aucun nom client).
    /// - Supprime l'ancienne photo après persistance réussie en base.
    pub async fn upload_product_photo(
        &self,
        principal: &AuthenticatedPrincipal,
        id: ProductId,
        raw_bytes: &[u8],
        ctx: &RequestContext,
    ) -> Result<ProductPhotoResponse, AppError> {
        ensure_permission(principal, Permission::CatalogWrite)?;

        let existing = self
            .products
            .find_by_id(id, &StockScope::AllWarehouses)
            .await?
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;

        let processed = self.photo_processor.process(raw_bytes)?;
        let new_key = format!("products/{}.{}", Uuid::now_v7(), processed.extension);
        let old_key = existing.product.photo_key.clone();
        let before = product_audit_snapshot(&existing.product);

        self.file_storage
            .store(&new_key, &processed.bytes, processed.content_type)
            .await?;

        let mut after_product = existing.product.clone();
        after_product.photo_key = Some(new_key.clone());
        let audit = ctx.build_audit_event(
            Some(principal.user_id),
            AuditAction::ProductPhotoUpdated,
            AuditResourceType::Product,
            Some(id.as_uuid()),
            Some(before),
            Some(product_audit_snapshot(&after_product)),
            self.clock.now(),
        );

        let _saved = match self
            .products
            .update_photo_key(id, Some(&new_key), &audit)
            .await
        {
            Ok(product) => product,
            Err(err) => {
                // Nettoyage compensatoire du fichier nouvellement écrit pour éviter tout orphelin.
                let _ = self.file_storage.delete(&new_key).await;
                return Err(err);
            }
        };

        if let Some(prev) = old_key
            && prev != new_key
        {
            let _ = self.file_storage.delete(&prev).await;
        }

        let size_bytes = u64::try_from(processed.bytes.len()).unwrap_or(u64::MAX);
        Ok(ProductPhotoResponse {
            product_id: id.as_uuid(),
            photo_url: self.file_storage.url(id),
            content_type: processed.content_type.to_owned(),
            size_bytes,
            width: processed.width,
            height: processed.height,
        })
    }

    /// Télécharge la photo protégée d'un produit (`GET /api/v1/products/{id}/photo`, `K7`).
    pub async fn get_product_photo(
        &self,
        principal: &AuthenticatedPrincipal,
        id: ProductId,
    ) -> Result<ProductPhotoDownload, AppError> {
        ensure_permission(principal, Permission::CatalogRead)?;

        let existing = self
            .products
            .find_by_id(id, &StockScope::AllWarehouses)
            .await?
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;

        let key = existing
            .product
            .photo_key
            .as_deref()
            .ok_or(AppError::NotFound {
                resource: "product_photo",
            })?;

        let file = self
            .file_storage
            .read(key)
            .await?
            .ok_or(AppError::NotFound {
                resource: "product_photo",
            })?;

        Ok(ProductPhotoDownload {
            file,
            etag: format!("\"{key}\""),
        })
    }

    /// Supprime la photo d'un produit (`DELETE /api/v1/products/{id}/photo`).
    pub async fn delete_product_photo(
        &self,
        principal: &AuthenticatedPrincipal,
        id: ProductId,
        ctx: &RequestContext,
    ) -> Result<(), AppError> {
        ensure_permission(principal, Permission::CatalogWrite)?;

        let existing = self
            .products
            .find_by_id(id, &StockScope::AllWarehouses)
            .await?
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;

        let Some(old_key) = existing.product.photo_key.clone() else {
            return Ok(());
        };
        let before = product_audit_snapshot(&existing.product);
        let mut after_product = existing.product.clone();
        after_product.photo_key = None;
        let audit = ctx.build_audit_event(
            Some(principal.user_id),
            AuditAction::ProductPhotoDeleted,
            AuditResourceType::Product,
            Some(id.as_uuid()),
            Some(before),
            Some(product_audit_snapshot(&after_product)),
            self.clock.now(),
        );
        let _saved = self.products.update_photo_key(id, None, &audit).await?;

        let _ = self.file_storage.delete(&old_key).await;
        Ok(())
    }

    // =========================================================================
    // Helpers internes (périmètre dépôts RG-23)
    // =========================================================================

    async fn resolve_stock_scope(
        &self,
        principal: &AuthenticatedPrincipal,
        requested_warehouse_id: Option<Uuid>,
    ) -> Result<StockScope, AppError> {
        let requested = requested_warehouse_id.map(WarehouseId::from_uuid);
        if principal.role == Role::Seller {
            let assigned = self
                .warehouse_access
                .list_assigned_warehouses(principal.user_id)
                .await?;
            if let Some(wh) = requested {
                if !assigned.contains(&wh) {
                    return Err(AppError::Forbidden);
                }
                return Ok(StockScope::Warehouses(vec![wh]));
            }
            return Ok(StockScope::Warehouses(assigned));
        }

        match requested {
            Some(wh) => Ok(StockScope::Warehouses(vec![wh])),
            None => Ok(StockScope::AllWarehouses),
        }
    }
}

fn ensure_permission(
    principal: &AuthenticatedPrincipal,
    permission: Permission,
) -> Result<(), AppError> {
    if principal.has_permission(permission) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

fn validation_err(field: &'static str, err: &DomainError) -> AppError {
    AppError::Validation {
        field,
        message: err.to_string(),
    }
}

fn clean_optional_text(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn parse_optional_barcode(raw: Option<&str>) -> Result<Option<Barcode>, AppError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(code) => Barcode::parse(code)
            .map(Some)
            .map_err(|e| validation_err("barcode", &e)),
        None => Ok(None),
    }
}

fn parse_packaging(
    label: Option<&str>,
    factor_millis: Option<i64>,
) -> Result<Option<PackagingConversion>, AppError> {
    let clean_label = label.map(str::trim).filter(|s| !s.is_empty());
    match (clean_label, factor_millis) {
        (None, None) => Ok(None),
        (Some(lbl), Some(factor)) => {
            let qty = Quantity::from_positive_millis(factor)
                .map_err(|e| validation_err("purchase_pack_factor_millis", &e))?;
            let pack = PackagingConversion::new(lbl, qty)
                .map_err(|e| validation_err("purchase_pack_label", &e))?;
            Ok(Some(pack))
        }
        (Some(_), None) => Err(AppError::Validation {
            field: "purchase_pack_factor_millis",
            message: "le facteur de conditionnement est requis lorsque le libellé est renseigné"
                .to_owned(),
        }),
        (None, Some(_)) => Err(AppError::Validation {
            field: "purchase_pack_label",
            message: "le libellé de conditionnement est requis lorsque le facteur est renseigné"
                .to_owned(),
        }),
    }
}

fn apply_product_updates(
    product: &mut Product,
    req: &UpdateProductRequest,
) -> Result<(), AppError> {
    if req.clear_barcode && req.barcode.is_some() {
        return Err(AppError::Validation {
            field: "barcode",
            message: "impossible de fournir barcode et clear_barcode simultanément".to_owned(),
        });
    }
    if req.clear_description && req.description.is_some() {
        return Err(AppError::Validation {
            field: "description",
            message: "impossible de fournir description et clear_description simultanément"
                .to_owned(),
        });
    }
    if req.clear_purchase_packaging
        && (req.purchase_pack_label.is_some() || req.purchase_pack_factor_millis.is_some())
    {
        return Err(AppError::Validation {
            field: "purchase_pack_label",
            message:
                "impossible de fournir un conditionnement et clear_purchase_packaging simultanément"
                    .to_owned(),
        });
    }

    if let Some(raw_sku) = &req.sku {
        product.sku = Sku::parse(raw_sku).map_err(|e| validation_err("sku", &e))?;
    }
    if req.clear_barcode {
        product.barcode = None;
    } else if let Some(raw_barcode) = &req.barcode {
        product.barcode = parse_optional_barcode(Some(raw_barcode))?;
    }
    if let Some(raw_name) = &req.name {
        product.name = ProductName::parse(raw_name).map_err(|e| validation_err("name", &e))?;
    }
    if req.clear_description {
        product.description = None;
    } else if let Some(raw_desc) = &req.description {
        product.description = clean_optional_text(Some(raw_desc));
    }
    if let Some(raw_unit) = &req.unit {
        product.unit = UnitOfMeasure::from_str(raw_unit).map_err(|e| validation_err("unit", &e))?;
    }
    if let Some(allow_fractional) = req.allow_fractional {
        product.allow_fractional = allow_fractional;
    }
    if req.clear_purchase_packaging {
        product.purchase_packaging = None;
    } else if req.purchase_pack_label.is_some() || req.purchase_pack_factor_millis.is_some() {
        let merged_label = req.purchase_pack_label.as_deref().or_else(|| {
            product
                .purchase_packaging
                .as_ref()
                .map(PackagingConversion::label)
        });
        let merged_factor = req.purchase_pack_factor_millis.or_else(|| {
            product
                .purchase_packaging
                .as_ref()
                .map(|p| p.factor().millis())
        });
        product.purchase_packaging = parse_packaging(merged_label, merged_factor)?;
    }
    if let Some(cump) = req.avg_purchase_price_centimes {
        product.avg_purchase_price = Money::from_centimes(cump)
            .map_err(|e| validation_err("avg_purchase_price_centimes", &e))?;
    }
    if let Some(price) = req.sale_price_centimes {
        product.sale_price =
            Money::from_centimes(price).map_err(|e| validation_err("sale_price_centimes", &e))?;
    }
    if let Some(vat) = req.vat_rate_bps {
        product.vat_rate =
            VatRate::from_bps(vat).map_err(|e| validation_err("vat_rate_bps", &e))?;
    }
    if let Some(threshold) = req.min_stock_threshold_millis {
        product.min_stock_threshold = Quantity::from_millis(threshold)
            .map_err(|e| validation_err("min_stock_threshold_millis", &e))?;
    }
    if let Some(is_perishable) = req.is_perishable {
        product.is_perishable = is_perishable;
    }
    Ok(())
}

fn category_audit_snapshot(cat: &Category) -> Value {
    json!({
        "id": cat.id.as_uuid(),
        "code": cat.code.as_str(),
        "name": cat.name.as_str(),
        "parent_id": cat.parent_id.map(CategoryId::as_uuid),
        "deleted_at": cat.deleted_at,
    })
}

fn product_audit_snapshot(prod: &Product) -> Value {
    json!({
        "id": prod.id.as_uuid(),
        "sku": prod.sku.as_str(),
        "barcode": prod.barcode.as_ref().map(Barcode::as_str),
        "name": prod.name.as_str(),
        "category_id": prod.category_id.as_uuid(),
        "unit": prod.unit.as_str(),
        "avg_purchase_price_centimes": prod.avg_purchase_price.centimes(),
        "sale_price_centimes": prod.sale_price.centimes(),
        "vat_rate_bps": prod.vat_rate.bps(),
        "min_stock_threshold_millis": prod.min_stock_threshold.millis(),
        "is_perishable": prod.is_perishable,
        "photo_key": prod.photo_key,
        "is_archived": prod.is_archived,
        "deleted_at": prod.deleted_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog_ports::{ProcessedPhoto, ProductPage};
    use chrono::{DateTime, TimeZone, Utc};
    use std::sync::Mutex;
    use sunustock_domain::{BoxFuture, CategoryUsageCounts, Email, UserId};

    struct FixedClock(DateTime<Utc>);
    impl Clock for FixedClock {
        fn now(&self) -> DateTime<Utc> {
            self.0
        }
    }

    #[derive(Default)]
    struct InMemCategories {
        items: Mutex<HashMap<CategoryId, Category>>,
        counts: Mutex<HashMap<CategoryId, CategoryUsageCounts>>,
        audit: Arc<InMemAudit>,
    }

    impl InMemCategories {
        fn new(audit: Arc<InMemAudit>) -> Self {
            Self {
                items: Mutex::new(HashMap::new()),
                counts: Mutex::new(HashMap::new()),
                audit,
            }
        }
    }

    impl CategoryRepository for InMemCategories {
        fn find_by_id(&self, id: CategoryId) -> BoxFuture<'_, Result<Option<Category>, AppError>> {
            Box::pin(async move {
                let guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard.get(&id).filter(|c| !c.is_archived()).cloned())
            })
        }

        fn list_active(&self) -> BoxFuture<'_, Result<Vec<Category>, AppError>> {
            Box::pin(async move {
                let guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard
                    .values()
                    .filter(|c| !c.is_archived())
                    .cloned()
                    .collect())
            })
        }

        fn create(
            &self,
            category: &Category,
            audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<Category, AppError>> {
            let cat = category.clone();
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                if guard.values().any(|c| c.code == cat.code) {
                    return Err(AppError::Conflict("code catégorie déjà utilisé".to_owned()));
                }
                guard.insert(cat.id, cat.clone());
                self.audit.push(audit)?;
                Ok(cat)
            })
        }

        fn update(
            &self,
            category: &Category,
            audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<Category, AppError>> {
            let cat = category.clone();
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                guard.insert(cat.id, cat.clone());
                self.audit.push(audit)?;
                Ok(cat)
            })
        }

        fn usage_counts(
            &self,
            id: CategoryId,
        ) -> BoxFuture<'_, Result<CategoryUsageCounts, AppError>> {
            Box::pin(async move {
                let guard = self
                    .counts
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard.get(&id).copied().unwrap_or_default())
            })
        }

        fn archive(
            &self,
            id: CategoryId,
            deleted_at: DateTime<Utc>,
            audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                if let Some(cat) = guard.get_mut(&id) {
                    cat.deleted_at = Some(deleted_at);
                }
                self.audit.push(audit)
            })
        }

        fn delete_physically(
            &self,
            id: CategoryId,
            audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                guard.remove(&id);
                self.audit.push(audit)
            })
        }
    }

    #[derive(Default)]
    struct InMemProducts {
        items: Mutex<HashMap<ProductId, Product>>,
        stock: Mutex<HashMap<(ProductId, WarehouseId), Quantity>>,
        audit: Arc<InMemAudit>,
    }

    impl InMemProducts {
        fn new(audit: Arc<InMemAudit>) -> Self {
            Self {
                items: Mutex::new(HashMap::new()),
                stock: Mutex::new(HashMap::new()),
                audit,
            }
        }
        fn compute_stock(&self, product_id: ProductId, scope: &StockScope) -> Quantity {
            let Ok(guard) = self.stock.lock() else {
                return Quantity::ZERO;
            };
            let total: i64 = guard
                .iter()
                .filter(|((pid, wid), _)| {
                    *pid == product_id
                        && match scope {
                            StockScope::AllWarehouses => true,
                            StockScope::Warehouses(list) => list.contains(wid),
                        }
                })
                .map(|(_, qty)| qty.millis())
                .sum();
            Quantity::from_millis(total).unwrap_or(Quantity::ZERO)
        }
    }

    impl ProductRepository for InMemProducts {
        fn find_by_id(
            &self,
            id: ProductId,
            stock_scope: &StockScope,
        ) -> BoxFuture<'_, Result<Option<ProductWithStock>, AppError>> {
            let scope = stock_scope.clone();
            Box::pin(async move {
                let guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard.get(&id).cloned().map(|product| ProductWithStock {
                    stock_quantity: self.compute_stock(product.id, &scope),
                    product,
                    category_name: "Ciments".to_owned(),
                }))
            })
        }

        fn find_by_barcode(
            &self,
            barcode: &Barcode,
            stock_scope: &StockScope,
        ) -> BoxFuture<'_, Result<Option<ProductWithStock>, AppError>> {
            let code = barcode.clone();
            let scope = stock_scope.clone();
            Box::pin(async move {
                let guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard
                    .values()
                    .find(|p| !p.is_archived && p.barcode.as_ref() == Some(&code))
                    .cloned()
                    .map(|product| ProductWithStock {
                        stock_quantity: self.compute_stock(product.id, &scope),
                        product,
                        category_name: "Ciments".to_owned(),
                    }))
            })
        }

        fn list(&self, query: &ProductListQuery) -> BoxFuture<'_, Result<ProductPage, AppError>> {
            let scope = query.stock_scope.clone();
            Box::pin(async move {
                let guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                let items = guard
                    .values()
                    .cloned()
                    .map(|product| ProductWithStock {
                        stock_quantity: self.compute_stock(product.id, &scope),
                        product,
                        category_name: "Ciments".to_owned(),
                    })
                    .collect();
                Ok(ProductPage {
                    items,
                    next_cursor: None,
                    has_more: false,
                })
            })
        }

        fn create(
            &self,
            product: &Product,
            audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
            let prod = product.clone();
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                guard.insert(prod.id, prod.clone());
                self.audit.push(audit)?;
                Ok(ProductWithStock {
                    product: prod,
                    category_name: "Ciments".to_owned(),
                    stock_quantity: Quantity::ZERO,
                })
            })
        }

        fn update(
            &self,
            product: &Product,
            audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
            let prod = product.clone();
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                guard.insert(prod.id, prod.clone());
                self.audit.push(audit)?;
                Ok(ProductWithStock {
                    product: prod,
                    category_name: "Ciments".to_owned(),
                    stock_quantity: Quantity::ZERO,
                })
            })
        }

        fn set_archived(
            &self,
            id: ProductId,
            is_archived: bool,
            deleted_at: Option<DateTime<Utc>>,
            audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                let prod = guard.get_mut(&id).ok_or(AppError::NotFound {
                    resource: "product",
                })?;
                prod.is_archived = is_archived;
                prod.deleted_at = deleted_at;
                let cloned = prod.clone();
                self.audit.push(audit)?;
                Ok(ProductWithStock {
                    product: cloned,
                    category_name: "Ciments".to_owned(),
                    stock_quantity: Quantity::ZERO,
                })
            })
        }

        fn update_photo_key(
            &self,
            id: ProductId,
            photo_key: Option<&str>,
            audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
            let key = photo_key.map(ToOwned::to_owned);
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .items
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                let prod = guard.get_mut(&id).ok_or(AppError::NotFound {
                    resource: "product",
                })?;
                prod.photo_key = key;
                let cloned = prod.clone();
                self.audit.push(audit)?;
                Ok(ProductWithStock {
                    product: cloned,
                    category_name: "Ciments".to_owned(),
                    stock_quantity: Quantity::ZERO,
                })
            })
        }
    }

    #[derive(Default)]
    struct InMemWarehouseAccess {
        all_active: Mutex<Vec<crate::catalog_ports::WarehouseSummary>>,
        by_user: Mutex<HashMap<UserId, Vec<WarehouseId>>>,
    }

    impl WarehouseAccessRepository for InMemWarehouseAccess {
        fn list_assigned_warehouses(
            &self,
            user_id: UserId,
        ) -> BoxFuture<'_, Result<Vec<WarehouseId>, AppError>> {
            Box::pin(async move {
                let guard = self
                    .by_user
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard.get(&user_id).cloned().unwrap_or_default())
            })
        }

        fn list_active_warehouses(
            &self,
        ) -> BoxFuture<'_, Result<Vec<crate::catalog_ports::WarehouseSummary>, AppError>> {
            Box::pin(async move {
                let guard = self
                    .all_active
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard.clone())
            })
        }

        fn list_assigned_warehouse_summaries(
            &self,
            user_id: UserId,
        ) -> BoxFuture<'_, Result<Vec<crate::catalog_ports::WarehouseSummary>, AppError>> {
            Box::pin(async move {
                let ids = {
                    let guard = self
                        .by_user
                        .lock()
                        .map_err(|_| AppError::Internal("lock".to_owned()))?;
                    guard.get(&user_id).cloned().unwrap_or_default()
                };
                let all = self
                    .all_active
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(all
                    .iter()
                    .filter(|w| ids.contains(&w.id))
                    .cloned()
                    .collect())
            })
        }
    }

    #[derive(Default)]
    struct InMemStorage {
        files: Mutex<HashMap<String, LoadedFile>>,
    }

    impl FileStorage for InMemStorage {
        fn store(
            &self,
            key: &str,
            bytes: &[u8],
            content_type: &str,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            let key = key.to_owned();
            let file = LoadedFile {
                bytes: bytes.to_vec(),
                content_type: content_type.to_owned(),
            };
            Box::pin(async move {
                let mut guard = self
                    .files
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                guard.insert(key, file);
                Ok(())
            })
        }

        fn read(&self, key: &str) -> BoxFuture<'_, Result<Option<LoadedFile>, AppError>> {
            let key = key.to_owned();
            Box::pin(async move {
                let guard = self
                    .files
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard.get(&key).cloned())
            })
        }

        fn delete(&self, key: &str) -> BoxFuture<'_, Result<(), AppError>> {
            let key = key.to_owned();
            Box::pin(async move {
                let mut guard = self
                    .files
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                guard.remove(&key);
                Ok(())
            })
        }

        fn url(&self, product_id: ProductId) -> String {
            format!("/api/v1/products/{product_id}/photo")
        }
    }

    struct StubPhotoProcessor;
    impl PhotoProcessor for StubPhotoProcessor {
        fn process(&self, raw_bytes: &[u8]) -> Result<ProcessedPhoto, AppError> {
            if raw_bytes.len() > 2 * 1024 * 1024 {
                return Err(AppError::PayloadTooLarge("trop volumineux".to_owned()));
            }
            if !raw_bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
                return Err(AppError::UnsupportedMediaType("non jpeg".to_owned()));
            }
            Ok(ProcessedPhoto {
                bytes: raw_bytes.to_vec(),
                content_type: "image/jpeg",
                extension: "jpg",
                width: 640,
                height: 480,
            })
        }
    }

    #[derive(Default)]
    struct InMemAudit {
        entries: Mutex<Vec<sunustock_domain::AuditEvent>>,
    }

    impl InMemAudit {
        fn push(&self, event: sunustock_domain::AuditEvent) -> Result<(), AppError> {
            let mut guard = self
                .entries
                .lock()
                .map_err(|_| AppError::Internal("lock".to_owned()))?;
            guard.push(event);
            Ok(())
        }
    }

    fn principal(role: Role) -> Result<AuthenticatedPrincipal, DomainError> {
        Ok(AuthenticatedPrincipal {
            user_id: UserId::new(),
            email: Email::parse(&format!("{}@sunustock.sn", role.as_str()))?,
            role,
        })
    }

    struct TestFixture {
        service: CatalogService,
        cats: Arc<InMemCategories>,
        prods: Arc<InMemProducts>,
        wh: Arc<InMemWarehouseAccess>,
        storage: Arc<InMemStorage>,
        audit: Arc<InMemAudit>,
    }

    fn make_fixture() -> TestFixture {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 3, 12, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let audit = Arc::new(InMemAudit::default());
        let cats = Arc::new(InMemCategories::new(audit.clone()));
        let prods = Arc::new(InMemProducts::new(audit.clone()));
        let wh = Arc::new(InMemWarehouseAccess::default());
        let storage = Arc::new(InMemStorage::default());
        let service = CatalogService::new(
            cats.clone(),
            prods.clone(),
            wh.clone(),
            storage.clone(),
            Arc::new(StubPhotoProcessor),
            Arc::new(FixedClock(now)),
        );
        TestFixture {
            service,
            cats,
            prods,
            wh,
            storage,
            audit,
        }
    }

    #[tokio::test]
    async fn category_crud_tree_and_delete_vs_archive_rules()
    -> Result<(), Box<dyn std::error::Error>> {
        let fx = make_fixture();
        let manager = principal(Role::StockManager)?;
        let seller = principal(Role::Seller)?;
        let ctx = RequestContext::default();

        // Vendeur interdit en écriture
        let denied = fx
            .service
            .create_category(
                &seller,
                &CreateCategoryRequest {
                    code: "FAM-1".to_owned(),
                    name: "Gros Oeuvre".to_owned(),
                    parent_id: None,
                },
                &ctx,
            )
            .await;
        assert_eq!(denied, Err(AppError::Forbidden));

        // Création Famille + Sous-famille
        let fam = fx
            .service
            .create_category(
                &manager,
                &CreateCategoryRequest {
                    code: "fam-gros".to_owned(),
                    name: "Gros Oeuvre".to_owned(),
                    parent_id: None,
                },
                &ctx,
            )
            .await?;
        let sub = fx
            .service
            .create_category(
                &manager,
                &CreateCategoryRequest {
                    code: "cat-cim".to_owned(),
                    name: "Ciments".to_owned(),
                    parent_id: Some(fam.id),
                },
                &ctx,
            )
            .await?;

        // Niveau 3 refusé
        let depth3 = fx
            .service
            .create_category(
                &manager,
                &CreateCategoryRequest {
                    code: "cat-3".to_owned(),
                    name: "Sous-sous-famille".to_owned(),
                    parent_id: Some(sub.id),
                },
                &ctx,
            )
            .await;
        assert!(matches!(
            depth3,
            Err(AppError::Validation {
                field: "parent_id",
                ..
            })
        ));

        // Arbre visible par le Vendeur
        let tree = fx.service.list_categories_tree(&seller).await?;
        assert_eq!(tree.items.len(), 1);
        assert_eq!(tree.items[0].children.len(), 1);
        assert_eq!(tree.items[0].children[0].code, "CAT-CIM");

        // Suppression refusée (409) si produits actifs
        let sub_id = CategoryId::from_uuid(sub.id);
        fx.cats.counts.lock().ok().map(|mut g| {
            g.insert(
                sub_id,
                CategoryUsageCounts {
                    active_products: 1,
                    ..Default::default()
                },
            )
        });
        assert!(matches!(
            fx.service.delete_category(&manager, sub_id, &ctx).await,
            Err(AppError::Conflict(_))
        ));

        // Archivage si uniquement des produits archivés (historique)
        fx.cats.counts.lock().ok().map(|mut g| {
            g.insert(
                sub_id,
                CategoryUsageCounts {
                    archived_products: 2,
                    ..Default::default()
                },
            )
        });
        let archived = fx.service.delete_category(&manager, sub_id, &ctx).await?;
        assert_eq!(archived.mode, "archived");
        assert!(archived.deleted_at.is_some());

        // Suppression physique si aucune référence
        let fam_id = CategoryId::from_uuid(fam.id);
        let deleted = fx.service.delete_category(&manager, fam_id, &ctx).await?;
        assert_eq!(deleted.mode, "deleted");
        assert!(deleted.deleted_at.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn seller_cump_is_hidden_and_warehouses_are_scoped_across_all_read_endpoints()
    -> Result<(), Box<dyn std::error::Error>> {
        let fx = make_fixture();
        let manager = principal(Role::StockManager)?;
        let seller = principal(Role::Seller)?;
        let ctx = RequestContext::default();

        let wh_boucotte = WarehouseId::from_uuid(Uuid::now_v7());
        let wh_tilene = WarehouseId::from_uuid(Uuid::now_v7());
        if let Ok(mut g) = fx.wh.by_user.lock() {
            g.insert(seller.user_id, vec![wh_boucotte]);
        }

        let cat = fx
            .service
            .create_category(
                &manager,
                &CreateCategoryRequest {
                    code: "CAT-CIM".to_owned(),
                    name: "Ciments".to_owned(),
                    parent_id: None,
                },
                &ctx,
            )
            .await?;

        let created = fx
            .service
            .create_product(
                &manager,
                &CreateProductRequest {
                    sku: "SUNU-01-001".to_owned(),
                    barcode: Some("4006381333931".to_owned()),
                    name: "Ciment Portland 50kg".to_owned(),
                    description: None,
                    category_id: cat.id,
                    unit: "bag".to_owned(),
                    allow_fractional: false,
                    purchase_pack_label: None,
                    purchase_pack_factor_millis: None,
                    avg_purchase_price_centimes: 410_000,
                    sale_price_centimes: 465_000,
                    vat_rate_bps: 1800,
                    min_stock_threshold_millis: 10_000,
                    is_perishable: false,
                },
                &ctx,
            )
            .await?;
        assert_eq!(created.avg_purchase_price_centimes, Some(410_000));

        let pid = ProductId::from_uuid(created.id);
        if let Ok(mut g) = fx.prods.stock.lock() {
            g.insert(
                (pid, wh_boucotte),
                Quantity::from_units(5).unwrap_or(Quantity::ZERO),
            );
            g.insert(
                (pid, wh_tilene),
                Quantity::from_units(20).unwrap_or(Quantity::ZERO),
            );
        }

        // 1. Liste : Vendeur voit CUMP = None et stock borné à Boucotte (5000 -> low)
        let list_seller = fx
            .service
            .list_products(&seller, &ListProductsParams::default())
            .await?;
        assert_eq!(list_seller.items[0].avg_purchase_price_centimes, None);
        assert_eq!(list_seller.items[0].stock_quantity_millis, 5_000);
        assert_eq!(list_seller.items[0].stock_status, "low");

        // 2. Détail : Vendeur voit CUMP = None
        let detail_seller = fx.service.get_product(&seller, pid, None).await?;
        assert_eq!(detail_seller.avg_purchase_price_centimes, None);
        assert_eq!(detail_seller.stock_quantity_millis, 5_000);

        // 3. By-barcode : Vendeur voit CUMP = None ; Gestionnaire voit CUMP = Some(410_000) et stock total 25_000 (ok)
        let bc_seller = fx
            .service
            .get_product_by_barcode(&seller, "4006381333931", None)
            .await?;
        assert_eq!(bc_seller.avg_purchase_price_centimes, None);

        let bc_mgr = fx
            .service
            .get_product_by_barcode(&manager, "4006381333931", None)
            .await?;
        assert_eq!(bc_mgr.avg_purchase_price_centimes, Some(410_000));
        assert_eq!(bc_mgr.stock_quantity_millis, 25_000);
        assert_eq!(bc_mgr.stock_status, "ok");

        // 4. Vendeur demandant un dépôt non affecté -> 403 Forbidden
        let forbidden = fx
            .service
            .get_product(&seller, pid, Some(wh_tilene.as_uuid()))
            .await;
        assert_eq!(forbidden, Err(AppError::Forbidden));

        // 5. Validation cursor / limit
        let bad_limit = fx
            .service
            .list_products(
                &manager,
                &ListProductsParams {
                    limit: Some(101),
                    ..Default::default()
                },
            )
            .await;
        assert!(matches!(
            bad_limit,
            Err(AppError::Validation { field: "limit", .. })
        ));
        Ok(())
    }

    #[tokio::test]
    async fn photo_upload_replace_deletes_old_file_and_audits()
    -> Result<(), Box<dyn std::error::Error>> {
        let fx = make_fixture();
        let manager = principal(Role::StockManager)?;
        let seller = principal(Role::Seller)?;
        let ctx = RequestContext::default();

        let cat = fx
            .service
            .create_category(
                &manager,
                &CreateCategoryRequest {
                    code: "CAT-OUT".to_owned(),
                    name: "Outillage".to_owned(),
                    parent_id: None,
                },
                &ctx,
            )
            .await?;
        let prod = fx
            .service
            .create_product(
                &manager,
                &CreateProductRequest {
                    sku: "SUNU-OUT-01".to_owned(),
                    barcode: None,
                    name: "Marteau Charpentier".to_owned(),
                    description: None,
                    category_id: cat.id,
                    unit: "unit".to_owned(),
                    allow_fractional: false,
                    purchase_pack_label: None,
                    purchase_pack_factor_millis: None,
                    avg_purchase_price_centimes: 250_000,
                    sale_price_centimes: 350_000,
                    vat_rate_bps: 1800,
                    min_stock_threshold_millis: 5_000,
                    is_perishable: false,
                },
                &ctx,
            )
            .await?;
        let pid = ProductId::from_uuid(prod.id);

        // Upload #1
        let fake_jpeg_1 = [0xFF, 0xD8, 0xFF, 0xE0, 0x01];
        let resp1 = fx
            .service
            .upload_product_photo(&manager, pid, &fake_jpeg_1, &ctx)
            .await?;
        assert_eq!(resp1.photo_url, format!("/api/v1/products/{pid}/photo"));
        assert_eq!(fx.storage.files.lock().map_or(0, |g| g.len()), 1);

        // Lecture autorisée pour le Vendeur authentifié (K7)
        let downloaded = fx.service.get_product_photo(&seller, pid).await?;
        assert_eq!(downloaded.file.bytes, fake_jpeg_1);

        // Remplacement #2 -> supprime l'ancien fichier (toujours 1 seul fichier stocké)
        let fake_jpeg_2 = [0xFF, 0xD8, 0xFF, 0xE0, 0x02];
        let _ = fx
            .service
            .upload_product_photo(&manager, pid, &fake_jpeg_2, &ctx)
            .await?;
        assert_eq!(fx.storage.files.lock().map_or(0, |g| g.len()), 1);
        let downloaded2 = fx.service.get_product_photo(&seller, pid).await?;
        assert_eq!(downloaded2.file.bytes, fake_jpeg_2);

        // Suppression -> 0 fichier
        fx.service.delete_product_photo(&manager, pid, &ctx).await?;
        assert_eq!(fx.storage.files.lock().map_or(0, |g| g.len()), 0);

        // Audit complet écrit
        let audit_count = fx.audit.entries.lock().map_or(0, |g| g.len());
        assert!(audit_count >= 5);
        Ok(())
    }

    #[tokio::test]
    async fn list_accessible_warehouses_enforces_admin_and_fail_closed_scopes()
    -> Result<(), Box<dyn std::error::Error>> {
        let fx = make_fixture();
        let admin = principal(Role::Admin)?;
        let manager = principal(Role::StockManager)?;
        let seller = principal(Role::Seller)?;

        let wh_a = crate::catalog_ports::WarehouseSummary {
            id: WarehouseId::from_uuid(Uuid::now_v7()),
            code: "DEP-CTR-01".to_owned(),
            name: "Boutique Centre".to_owned(),
            warehouse_type: "main_store".to_owned(),
            address: Some("Ziguinchor Centre".to_owned()),
            is_active: true,
        };
        let wh_b = crate::catalog_ports::WarehouseSummary {
            id: WarehouseId::from_uuid(Uuid::now_v7()),
            code: "DEP-BOU-02".to_owned(),
            name: "Entrepôt Boucotte".to_owned(),
            warehouse_type: "warehouse".to_owned(),
            address: None,
            is_active: true,
        };

        {
            let mut all = fx
                .wh
                .all_active
                .lock()
                .map_err(|_| AppError::Internal("lock".to_owned()))?;
            all.push(wh_a.clone());
            all.push(wh_b.clone());
        }

        // Sans affectation, Gestionnaire et Vendeur reçoivent [] (fail-closed)
        assert_eq!(
            fx.service.list_accessible_warehouses(&manager).await?.total,
            0
        );
        assert_eq!(
            fx.service.list_accessible_warehouses(&seller).await?.total,
            0
        );

        // L'Admin voit tous les dépôts actifs
        let admin_list = fx.service.list_accessible_warehouses(&admin).await?;
        assert_eq!(admin_list.total, 2);

        // Après affectation, chacun ne voit que ses dépôts
        {
            let mut map = fx
                .wh
                .by_user
                .lock()
                .map_err(|_| AppError::Internal("lock".to_owned()))?;
            map.insert(manager.user_id, vec![wh_b.id]);
            map.insert(seller.user_id, vec![wh_a.id]);
        }
        let mgr_list = fx.service.list_accessible_warehouses(&manager).await?;
        assert_eq!(mgr_list.total, 1);
        assert_eq!(mgr_list.items[0].code, "DEP-BOU-02");

        let seller_list = fx.service.list_accessible_warehouses(&seller).await?;
        assert_eq!(seller_list.total, 1);
        assert_eq!(seller_list.items[0].code, "DEP-CTR-01");
        Ok(())
    }
}
