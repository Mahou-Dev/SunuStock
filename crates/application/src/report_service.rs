//! Service applicatif des **Exports PDF & Excel (`.xlsx`)** (`SunuStock` — P12).
//!
//! Garantit :
//! - le contrôle RBAC (`Permission::ReportsExport` -> `403` strict pour le rôle `Seller`),
//! - le cloisonnement dépôt **fail-closed** du `StockManager` sur ses dépôts `user_warehouses`,
//! - le rejet d'une `as_of_date` future (`422 Unprocessable Entity`),
//! - le contrôle des plafonds distincts PDF (`2 000`) et XLSX (`10 000`) (`422`),
//! - la limitation de concurrence par `Semaphore` avec timeout -> `503` + `Retry-After`,
//! - la réutilisation directe de [`AnalyticsService`] pour `analytics.xlsx`,
//! - l'exécution CPU-bound dans `tokio::task::spawn_blocking`,
//! - et la traçabilité systématique dans `audit_log` (succès comme échec de rendu).

use crate::analytics_service::{
    AnalyticsService, DormantProductsParams, MarginAnalyticsParams, ReorderForecastParams,
    SalesAnalyticsParams, SummaryAnalyticsParams, TopProductsParams, TrendsAnalyticsParams,
};
use crate::auth_service::{AuthenticatedPrincipal, RequestContext};
use crate::catalog_ports::WarehouseAccessRepository;
use crate::error::AppError;
use crate::ports::{AuditLogRepository, Clock};
use crate::report_ports::{
    AnalyticsExportModel, InventorySnapshotQuery, ProductsExportQuery, PurchaseOrderSnapshot,
    PurchaseOrdersExportQuery, RenderedReport, ReportQueryRepository, ReportRenderer,
    StockMovementsExportQuery,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Value, json};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use sunustock_domain::{
    AuditAction, AuditEvent, AuditOutcome, AuditResourceType, CategoryId, CompanyProfile,
    DEFAULT_MAX_CONCURRENT_REPORTS, DEFAULT_MAX_PDF_ROWS, DEFAULT_MAX_XLSX_ROWS,
    DEFAULT_REPORT_RETRY_AFTER_SECONDS, DakarDateRange, InventoryReportModel,
    MAX_REPORT_DATE_RANGE_DAYS, MovementType, Permission, ProductId, ProductsExportModel,
    PurchaseOrderDocLine, PurchaseOrderDocReceipt, PurchaseOrderDocumentModel, PurchaseOrderId,
    PurchaseOrderStatus, PurchaseOrderWatermark, PurchaseOrdersExportModel, ROUNDING_NOTE_RG01,
    ReportFormat, ReportMetadata, Role, StockMovementsExportModel, SupplierId, VALUATION_CUMP_NOTE,
    WarehouseId, build_safe_report_filename, dakar_date, format_date_fr,
};
use sunustock_shared::{
    AnalyticsReportQueryDto, InventoryReportQueryDto, ProductsReportQueryDto,
    PurchaseOrdersReportQueryDto, StockMovementsReportQueryDto,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

/// Paramètres de gouvernance et de robustesse du service d'exports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportServiceConfig {
    pub max_pdf_rows: usize,
    pub max_xlsx_rows: usize,
    pub max_concurrent_reports: usize,
    pub semaphore_timeout: Duration,
    pub retry_after_seconds: u32,
    pub company_profile: CompanyProfile,
}

impl Default for ReportServiceConfig {
    fn default() -> Self {
        Self {
            max_pdf_rows: DEFAULT_MAX_PDF_ROWS,
            max_xlsx_rows: DEFAULT_MAX_XLSX_ROWS,
            max_concurrent_reports: DEFAULT_MAX_CONCURRENT_REPORTS,
            semaphore_timeout: Duration::from_secs(2),
            retry_after_seconds: DEFAULT_REPORT_RETRY_AFTER_SECONDS,
            company_profile: CompanyProfile::placeholder_default(),
        }
    }
}

struct AuditRenderSpec {
    action: AuditAction,
    resource_type: AuditResourceType,
    resource_id: Option<Uuid>,
    format: ReportFormat,
    slug: String,
    row_count: usize,
    total_centimes: Option<i64>,
    audit_payload: Value,
}

/// Service applicatif orchestrant tous les exports PDF et `.xlsx`.
#[derive(Clone)]
pub struct ReportService {
    queries: Arc<dyn ReportQueryRepository>,
    renderer: Arc<dyn ReportRenderer>,
    audit_log: Arc<dyn AuditLogRepository>,
    warehouse_access: Arc<dyn WarehouseAccessRepository>,
    analytics: AnalyticsService,
    clock: Arc<dyn Clock>,
    semaphore: Arc<Semaphore>,
    config: ReportServiceConfig,
}

impl ReportService {
    /// Construit le service d'exports PDF & XLSX.
    #[must_use]
    pub fn new(
        queries: Arc<dyn ReportQueryRepository>,
        renderer: Arc<dyn ReportRenderer>,
        audit_log: Arc<dyn AuditLogRepository>,
        warehouse_access: Arc<dyn WarehouseAccessRepository>,
        analytics: AnalyticsService,
        clock: Arc<dyn Clock>,
        config: ReportServiceConfig,
    ) -> Self {
        let permits = config.max_concurrent_reports.max(1);
        Self {
            queries,
            renderer,
            audit_log,
            warehouse_access,
            analytics,
            clock,
            semaphore: Arc::new(Semaphore::new(permits)),
            config,
        }
    }

    /// Retourne le plafond maximal de lignes configuré pour PDF (`REPORT_MAX_PDF_ROWS`).
    #[must_use]
    pub const fn max_pdf_rows(&self) -> usize {
        self.config.max_pdf_rows
    }

    /// Retourne le plafond maximal de lignes configuré pour XLSX (`REPORT_MAX_XLSX_ROWS`).
    #[must_use]
    pub const fn max_xlsx_rows(&self) -> usize {
        self.config.max_xlsx_rows
    }

    /// Exporte l'état d'inventaire valorisé au CUMP au format **PDF** (`GET /api/v1/reports/inventory.pdf`).
    pub async fn export_inventory_pdf(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        query: &InventoryReportQueryDto,
    ) -> Result<RenderedReport, AppError> {
        self.export_inventory(actor, ctx, query, ReportFormat::Pdf)
            .await
    }

    /// Exporte l'état d'inventaire valorisé au CUMP au format **Excel (.xlsx)** (`GET /api/v1/reports/inventory.xlsx`).
    pub async fn export_inventory_xlsx(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        query: &InventoryReportQueryDto,
    ) -> Result<RenderedReport, AppError> {
        self.export_inventory(actor, ctx, query, ReportFormat::Xlsx)
            .await
    }

    async fn export_inventory(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        query: &InventoryReportQueryDto,
        format: ReportFormat,
    ) -> Result<RenderedReport, AppError> {
        ensure_reports_permission(actor)?;
        let now = self.clock.now();
        let today_dakar = dakar_date(now);
        let as_of = query.as_of_date.unwrap_or(today_dakar);
        if as_of > today_dakar {
            return Err(AppError::Validation {
                field: "as_of_date",
                message: format!(
                    "la date d'arrêté {as_of} ne peut pas être postérieure à aujourd'hui ({today_dakar} Africa/Dakar)"
                ),
            });
        }

        let allowed_warehouses = self
            .resolve_export_warehouse_scope(actor, query.warehouse_id)
            .await?;
        let max_rows = self.max_rows_for(format);
        let _permit = self.acquire_permit().await?;

        let rows = self
            .queries
            .fetch_inventory_snapshot(&InventorySnapshotQuery {
                as_of_dakar_date: as_of,
                today_dakar,
                allowed_warehouses,
                category_id: query.category_id.map(CategoryId::from_uuid),
                fetch_limit: max_rows.saturating_add(1),
            })
            .await?;
        ensure_within_row_limit(rows.len(), max_rows, format)?;

        let row_count = rows.len();
        let filters = format_inventory_filters(as_of, query.warehouse_id, query.category_id);
        let meta = Self::build_metadata(
            actor,
            now,
            "État d'inventaire valorisé au CUMP",
            Some(format!(
                "{VALUATION_CUMP_NOTE} — Arrêté au {}",
                format_date_fr(as_of)
            )),
            filters,
            row_count,
            Some(VALUATION_CUMP_NOTE.to_owned()),
            Some(ROUNDING_NOTE_RG01.to_owned()),
        );

        let model = InventoryReportModel::build_from_flat_lines(
            self.config.company_profile.clone(),
            meta,
            as_of,
            query.warehouse_id.map(WarehouseId::from_uuid),
            query.category_id.map(CategoryId::from_uuid),
            rows,
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;

        let total_centimes = model.total_physical_value_centimes;
        let action = match format {
            ReportFormat::Pdf => AuditAction::ReportInventoryPdfExported,
            ReportFormat::Xlsx => AuditAction::ReportInventoryXlsxExported,
        };
        let spec = AuditRenderSpec {
            action,
            resource_type: AuditResourceType::Report,
            resource_id: query.warehouse_id,
            format,
            slug: "inventaire".to_owned(),
            row_count,
            total_centimes: Some(total_centimes),
            audit_payload: json!({
                "report": "inventory",
                "format": format.as_str(),
                "as_of_date": as_of.to_string(),
                "warehouse_id": query.warehouse_id,
                "category_id": query.category_id,
                "row_count": row_count,
                "sellable_value_centimes": model.sellable_value_centimes,
                "expired_value_centimes": model.expired_value_centimes,
                "total_physical_value_centimes": total_centimes,
            }),
        };

        self.render_and_audit(actor, ctx, now, spec, move |renderer| match format {
            ReportFormat::Pdf => renderer.render_inventory_pdf(&model),
            ReportFormat::Xlsx => renderer.render_inventory_xlsx(&model),
        })
        .await
    }

    /// Exporte un bon de commande officiel en **PDF** (`GET /api/v1/purchase-orders/{id}/pdf`).
    pub async fn export_purchase_order_pdf(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        purchase_order_id: PurchaseOrderId,
    ) -> Result<RenderedReport, AppError> {
        ensure_reports_permission(actor)?;
        let assigned_warehouses = self.resolve_export_warehouse_scope(actor, None).await?;
        let now = self.clock.now();
        let _permit = self.acquire_permit().await?;

        let snapshot = self
            .queries
            .fetch_purchase_order_snapshot(purchase_order_id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "purchase_order",
            })?;

        if let Some(ref allowed) = assigned_warehouses
            && !allowed.contains(&snapshot.warehouse_id)
        {
            return Err(AppError::Forbidden);
        }

        ensure_within_row_limit(
            snapshot.detail.lines.len(),
            self.config.max_pdf_rows,
            ReportFormat::Pdf,
        )?;

        let doc = self.build_po_document_model(actor, now, &snapshot)?;
        let row_count = doc.lines.len();
        let slug = doc.order_number.to_ascii_lowercase();
        let spec = AuditRenderSpec {
            action: AuditAction::PurchaseOrderPdfExported,
            resource_type: AuditResourceType::PurchaseOrder,
            resource_id: Some(purchase_order_id.as_uuid()),
            format: ReportFormat::Pdf,
            slug,
            row_count,
            total_centimes: Some(doc.total_centimes),
            audit_payload: json!({
                "report": "purchase_order_pdf",
                "order_number": doc.order_number,
                "status": doc.status.as_str(),
                "warehouse_id": snapshot.warehouse_id.as_uuid(),
                "row_count": row_count,
                "total_centimes": doc.total_centimes,
            }),
        };

        self.render_and_audit(actor, ctx, now, spec, move |renderer| {
            renderer.render_purchase_order_pdf(&doc)
        })
        .await
    }

    /// Exporte le catalogue produits valorisé au format **Excel (.xlsx)** (`GET /api/v1/reports/products.xlsx`).
    pub async fn export_products_xlsx(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        query: &ProductsReportQueryDto,
    ) -> Result<RenderedReport, AppError> {
        ensure_reports_permission(actor)?;
        let allowed_warehouses = self
            .resolve_export_warehouse_scope(actor, query.warehouse_id)
            .await?;
        let now = self.clock.now();
        let max_rows = self.config.max_xlsx_rows;
        let _permit = self.acquire_permit().await?;

        let rows = self
            .queries
            .fetch_products_export(&ProductsExportQuery {
                include_archived: query.include_archived,
                category_id: query.category_id.map(CategoryId::from_uuid),
                allowed_warehouses,
                fetch_limit: max_rows.saturating_add(1),
            })
            .await?;
        ensure_within_row_limit(rows.len(), max_rows, ReportFormat::Xlsx)?;

        let row_count = rows.len();
        let total_centimes: i64 = rows.iter().map(|r| r.stock_value_centimes).sum();
        let meta = Self::build_metadata(
            actor,
            now,
            "Catalogue des produits & stock valorisé",
            Some(VALUATION_CUMP_NOTE.to_owned()),
            format!(
                "include_archived={}, category_id={}, warehouse_id={}",
                query.include_archived,
                opt_uuid_label(query.category_id),
                opt_uuid_label(query.warehouse_id),
            ),
            row_count,
            Some(VALUATION_CUMP_NOTE.to_owned()),
            Some(ROUNDING_NOTE_RG01.to_owned()),
        );
        let model = ProductsExportModel {
            company: self.config.company_profile.clone(),
            metadata: meta,
            rows,
        };
        let spec = AuditRenderSpec {
            action: AuditAction::ReportProductsXlsxExported,
            resource_type: AuditResourceType::Report,
            resource_id: query.warehouse_id,
            format: ReportFormat::Xlsx,
            slug: "produits".to_owned(),
            row_count,
            total_centimes: Some(total_centimes),
            audit_payload: json!({
                "report": "products",
                "format": "xlsx",
                "include_archived": query.include_archived,
                "category_id": query.category_id,
                "warehouse_id": query.warehouse_id,
                "row_count": row_count,
            }),
        };

        self.render_and_audit(actor, ctx, now, spec, move |renderer| {
            renderer.render_products_xlsx(&model)
        })
        .await
    }

    /// Exporte le journal immuable des mouvements de stock en **Excel (.xlsx)** (`GET /api/v1/reports/stock-movements.xlsx`).
    pub async fn export_stock_movements_xlsx(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        query: &StockMovementsReportQueryDto,
    ) -> Result<RenderedReport, AppError> {
        ensure_reports_permission(actor)?;
        let from = query.from.ok_or_else(|| AppError::Validation {
            field: "from",
            message:
                "le paramètre 'from' (YYYY-MM-DD) est obligatoire pour l'export des mouvements"
                    .to_owned(),
        })?;
        let to = query.to.ok_or_else(|| AppError::Validation {
            field: "to",
            message: "le paramètre 'to' (YYYY-MM-DD) est obligatoire pour l'export des mouvements"
                .to_owned(),
        })?;
        let range = DakarDateRange::new(from, to, MAX_REPORT_DATE_RANGE_DAYS).map_err(|e| {
            AppError::Validation {
                field: "from",
                message: e.to_string(),
            }
        })?;
        let movement_type = parse_optional_movement_type(query.movement_type.as_deref())?;
        let allowed_warehouses = self
            .resolve_export_warehouse_scope(actor, query.warehouse_id)
            .await?;

        let now = self.clock.now();
        let max_rows = self.config.max_xlsx_rows;
        let _permit = self.acquire_permit().await?;

        let from_utc = range
            .start_utc()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let to_exclusive_utc = range
            .end_exclusive_utc()
            .map_err(|e| AppError::Internal(e.to_string()))?;

        let rows = self
            .queries
            .fetch_stock_movements_export(&StockMovementsExportQuery {
                from_utc,
                to_exclusive_utc,
                allowed_warehouses,
                product_id: query.product_id.map(ProductId::from_uuid),
                movement_type,
                fetch_limit: max_rows.saturating_add(1),
            })
            .await?;
        ensure_within_row_limit(rows.len(), max_rows, ReportFormat::Xlsx)?;

        let row_count = rows.len();
        let meta = Self::build_metadata(
            actor,
            now,
            "Grand livre des mouvements de stock",
            Some(format!(
                "Période du {} au {} (Africa/Dakar)",
                format_date_fr(from),
                format_date_fr(to)
            )),
            format!(
                "from={from}, to={to}, warehouse_id={}, product_id={}, movement_type={}",
                opt_uuid_label(query.warehouse_id),
                opt_uuid_label(query.product_id),
                movement_type.map_or("tous", MovementType::as_str),
            ),
            row_count,
            None,
            Some(ROUNDING_NOTE_RG01.to_owned()),
        );
        let model = StockMovementsExportModel {
            company: self.config.company_profile.clone(),
            metadata: meta,
            from,
            to,
            rows,
        };
        let spec = AuditRenderSpec {
            action: AuditAction::ReportStockMovementsXlsxExported,
            resource_type: AuditResourceType::Report,
            resource_id: query.warehouse_id,
            format: ReportFormat::Xlsx,
            slug: "mouvements-stock".to_owned(),
            row_count,
            total_centimes: None,
            audit_payload: json!({
                "report": "stock_movements",
                "format": "xlsx",
                "from": from.to_string(),
                "to": to.to_string(),
                "warehouse_id": query.warehouse_id,
                "product_id": query.product_id,
                "movement_type": movement_type.map(MovementType::as_str),
                "row_count": row_count,
            }),
        };

        self.render_and_audit(actor, ctx, now, spec, move |renderer| {
            renderer.render_stock_movements_xlsx(&model)
        })
        .await
    }

    /// Exporte le suivi des bons de commande en **Excel (.xlsx)** (`GET /api/v1/reports/purchase-orders.xlsx`).
    pub async fn export_purchase_orders_xlsx(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        query: &PurchaseOrdersReportQueryDto,
    ) -> Result<RenderedReport, AppError> {
        ensure_reports_permission(actor)?;
        let bounds = resolve_optional_range(query.from, query.to)?;
        let status = parse_optional_po_status(query.status.as_deref())?;
        let allowed_warehouses = self
            .resolve_export_warehouse_scope(actor, query.warehouse_id)
            .await?;

        let now = self.clock.now();
        let max_rows = self.config.max_xlsx_rows;
        let _permit = self.acquire_permit().await?;

        let rows = self
            .queries
            .fetch_purchase_orders_export(&PurchaseOrdersExportQuery {
                from_utc: bounds.from_utc,
                to_exclusive_utc: bounds.to_exclusive_utc,
                allowed_warehouses,
                supplier_id: query.supplier_id.map(SupplierId::from_uuid),
                status,
                fetch_limit: max_rows.saturating_add(1),
            })
            .await?;
        ensure_within_row_limit(rows.len(), max_rows, ReportFormat::Xlsx)?;

        let row_count = rows.len();
        let total_centimes: i64 = rows.iter().map(|r| r.total_centimes).sum();
        let meta = Self::build_metadata(
            actor,
            now,
            "Suivi des bons de commande fournisseurs",
            None,
            format!(
                "from={}, to={}, warehouse_id={}, supplier_id={}, status={}",
                opt_date_label(query.from),
                opt_date_label(query.to),
                opt_uuid_label(query.warehouse_id),
                opt_uuid_label(query.supplier_id),
                status.map_or("tous", PurchaseOrderStatus::as_str),
            ),
            row_count,
            None,
            Some(ROUNDING_NOTE_RG01.to_owned()),
        );
        let model = PurchaseOrdersExportModel {
            company: self.config.company_profile.clone(),
            metadata: meta,
            rows,
        };
        let spec = AuditRenderSpec {
            action: AuditAction::ReportPurchaseOrdersXlsxExported,
            resource_type: AuditResourceType::Report,
            resource_id: query.warehouse_id,
            format: ReportFormat::Xlsx,
            slug: "bons-commande".to_owned(),
            row_count,
            total_centimes: Some(total_centimes),
            audit_payload: json!({
                "report": "purchase_orders",
                "format": "xlsx",
                "warehouse_id": query.warehouse_id,
                "supplier_id": query.supplier_id,
                "status": status.map(PurchaseOrderStatus::as_str),
                "row_count": row_count,
                "total_centimes": total_centimes,
            }),
        };

        self.render_and_audit(actor, ctx, now, spec, move |renderer| {
            renderer.render_purchase_orders_xlsx(&model)
        })
        .await
    }

    /// Exporte le classeur analytique multi-onglets en **Excel (.xlsx)** (`GET /api/v1/reports/analytics.xlsx`),
    /// en réutilisant directement les cas d'usage P11 (`AnalyticsService`) sans duplication SQL.
    pub async fn export_analytics_xlsx(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        query: &AnalyticsReportQueryDto,
    ) -> Result<RenderedReport, AppError> {
        ensure_reports_permission(actor)?;
        let allowed_warehouses = self
            .resolve_export_warehouse_scope(actor, query.warehouse_id)
            .await?;

        let now = self.clock.now();
        let today = dakar_date(now);
        let eff_to = query.to.unwrap_or(today);
        let eff_from = query
            .from
            .unwrap_or_else(|| eff_to - chrono::Duration::days(29));
        let _range =
            DakarDateRange::new(eff_from, eff_to, MAX_REPORT_DATE_RANGE_DAYS).map_err(|e| {
                AppError::Validation {
                    field: "from",
                    message: e.to_string(),
                }
            })?;

        let _permit = self.acquire_permit().await?;
        let model = self
            .build_analytics_export_model(actor, now, eff_from, eff_to, query, allowed_warehouses)
            .await?;

        let row_count = model.metadata.row_count;
        let total_revenue_centimes = model.sales.total_revenue_ttc_centimes;
        let spec = AuditRenderSpec {
            action: AuditAction::ReportAnalyticsXlsxExported,
            resource_type: AuditResourceType::Report,
            resource_id: query.warehouse_id,
            format: ReportFormat::Xlsx,
            slug: "analytique".to_owned(),
            row_count,
            total_centimes: Some(total_revenue_centimes),
            audit_payload: json!({
                "report": "analytics",
                "format": "xlsx",
                "from": eff_from.to_string(),
                "to": eff_to.to_string(),
                "warehouse_id": query.warehouse_id,
                "row_count": row_count,
                "total_revenue_ttc_centimes": total_revenue_centimes,
            }),
        };

        self.render_and_audit(actor, ctx, now, spec, move |renderer| {
            renderer.render_analytics_xlsx(&model)
        })
        .await
    }

    async fn build_analytics_export_model(
        &self,
        actor: &AuthenticatedPrincipal,
        now: DateTime<Utc>,
        eff_from: NaiveDate,
        eff_to: NaiveDate,
        query: &AnalyticsReportQueryDto,
        allowed_warehouses: Option<Vec<WarehouseId>>,
    ) -> Result<AnalyticsExportModel, AppError> {
        let stock_value = self
            .analytics
            .get_stock_value_scoped(actor, query.warehouse_id, allowed_warehouses.clone())
            .await?;
        let summary = self
            .analytics
            .get_summary_scoped(
                actor,
                &SummaryAnalyticsParams {
                    from: Some(eff_from),
                    to: Some(eff_to),
                    warehouse_id: query.warehouse_id,
                    dormant_days: query.dormant_days,
                },
                allowed_warehouses.clone(),
            )
            .await?;
        let (sales, margin, top_products, trends) = self
            .fetch_analytics_period_series(
                actor,
                eff_from,
                eff_to,
                query.warehouse_id,
                allowed_warehouses.clone(),
            )
            .await?;
        let dormant_products = self
            .analytics
            .get_dormant_products_scoped(
                actor,
                &DormantProductsParams {
                    days: query.dormant_days,
                    warehouse_id: query.warehouse_id,
                },
                allowed_warehouses.clone(),
            )
            .await?;
        let reorder_forecast = self
            .analytics
            .get_reorder_forecast_scoped(
                actor,
                &ReorderForecastParams {
                    window_days: query.forecast_window_days,
                    safety_days: query.safety_days,
                    warehouse_id: query.warehouse_id,
                    only_needed: Some(false),
                },
                allowed_warehouses,
            )
            .await?;

        let row_count = sales.series.len()
            + margin.series.len()
            + top_products.items.len()
            + dormant_products.items.len()
            + reorder_forecast.items.len();

        let metadata = Self::build_metadata(
            actor,
            now,
            "Tableau de bord analytique multi-onglets",
            Some(format!(
                "Période du {} au {} (Africa/Dakar) — {VALUATION_CUMP_NOTE}",
                format_date_fr(eff_from),
                format_date_fr(eff_to)
            )),
            format!(
                "from={eff_from}, to={eff_to}, warehouse_id={}",
                opt_uuid_label(query.warehouse_id)
            ),
            row_count,
            Some(VALUATION_CUMP_NOTE.to_owned()),
            Some(ROUNDING_NOTE_RG01.to_owned()),
        );

        Ok(AnalyticsExportModel {
            company: self.config.company_profile.clone(),
            metadata,
            from: eff_from,
            to: eff_to,
            warehouse_id: query.warehouse_id.map(WarehouseId::from_uuid),
            stock_value,
            summary,
            sales,
            margin,
            top_products,
            trends,
            dormant_products,
            reorder_forecast,
        })
    }

    async fn fetch_analytics_period_series(
        &self,
        actor: &AuthenticatedPrincipal,
        eff_from: NaiveDate,
        eff_to: NaiveDate,
        warehouse_id: Option<Uuid>,
        allowed_warehouses: Option<Vec<WarehouseId>>,
    ) -> Result<
        (
            sunustock_shared::SalesAnalyticsResponse,
            sunustock_shared::MarginAnalyticsResponse,
            sunustock_shared::TopProductsResponse,
            sunustock_shared::SalesTrendsResponse,
        ),
        AppError,
    > {
        let sales = self
            .analytics
            .get_sales_scoped(
                actor,
                &SalesAnalyticsParams {
                    from: Some(eff_from),
                    to: Some(eff_to),
                    granularity: Some("daily".to_owned()),
                    warehouse_id,
                },
                allowed_warehouses.clone(),
            )
            .await?;
        let margin = self
            .analytics
            .get_margin_scoped(
                actor,
                &MarginAnalyticsParams {
                    from: Some(eff_from),
                    to: Some(eff_to),
                    granularity: Some("daily".to_owned()),
                    warehouse_id,
                },
                allowed_warehouses.clone(),
            )
            .await?;
        let top_products = self
            .analytics
            .get_top_products_scoped(
                actor,
                &TopProductsParams {
                    from: Some(eff_from),
                    to: Some(eff_to),
                    warehouse_id,
                    sort_by: Some("revenue".to_owned()),
                    limit: Some(50),
                },
                allowed_warehouses.clone(),
            )
            .await?;
        let trends = self
            .analytics
            .get_trends_scoped(
                actor,
                &TrendsAnalyticsParams {
                    from: Some(eff_from),
                    to: Some(eff_to),
                    warehouse_id,
                },
                allowed_warehouses,
            )
            .await?;
        Ok((sales, margin, top_products, trends))
    }

    // =========================================================================
    // Helpers privés : cloisonnement, sémaphore 503, rendu spawn_blocking & audit
    // =========================================================================

    /// Résout le périmètre dépôt (`Admin` = global ou filtre demandé ; `StockManager` =
    /// cloisonnement fail-closed sur `user_warehouses` ; `Seller` = interdit en amont).
    async fn resolve_export_warehouse_scope(
        &self,
        actor: &AuthenticatedPrincipal,
        requested_warehouse_id: Option<Uuid>,
    ) -> Result<Option<Vec<WarehouseId>>, AppError> {
        let requested = requested_warehouse_id.map(WarehouseId::from_uuid);
        match actor.role {
            Role::Admin => Ok(requested.map(|w| vec![w])),
            Role::StockManager => {
                let assigned = self
                    .warehouse_access
                    .list_assigned_warehouses(actor.user_id)
                    .await?;
                if assigned.is_empty() {
                    return Err(AppError::Forbidden);
                }
                if let Some(req) = requested {
                    if !assigned.contains(&req) {
                        return Err(AppError::Forbidden);
                    }
                    return Ok(Some(vec![req]));
                }
                Ok(Some(assigned))
            }
            Role::Seller => Err(AppError::Forbidden),
        }
    }

    async fn acquire_permit(&self) -> Result<OwnedSemaphorePermit, AppError> {
        let fut = self.semaphore.clone().acquire_owned();
        match tokio::time::timeout(self.config.semaphore_timeout, fut).await {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(_)) | Err(_) => Err(AppError::ServiceOverloaded {
                retry_after_seconds: self.config.retry_after_seconds,
            }),
        }
    }

    const fn max_rows_for(&self, format: ReportFormat) -> usize {
        match format {
            ReportFormat::Pdf => self.config.max_pdf_rows,
            ReportFormat::Xlsx => self.config.max_xlsx_rows,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_metadata(
        actor: &AuthenticatedPrincipal,
        now: DateTime<Utc>,
        title: &str,
        subtitle: Option<String>,
        filters_summary: String,
        row_count: usize,
        valuation_note: Option<String>,
        rounding_note: Option<String>,
    ) -> ReportMetadata {
        ReportMetadata {
            title: title.to_owned(),
            subtitle,
            generated_by_name: actor.email.as_str().to_owned(),
            generated_by_email: actor.email.as_str().to_owned(),
            generated_by_role: actor.role,
            generated_at_utc: now,
            filters_summary,
            row_count,
            valuation_note,
            rounding_note,
        }
    }

    fn build_po_document_model(
        &self,
        actor: &AuthenticatedPrincipal,
        now: DateTime<Utc>,
        snapshot: &PurchaseOrderSnapshot,
    ) -> Result<PurchaseOrderDocumentModel, AppError> {
        let dto = &snapshot.detail;
        let status = PurchaseOrderStatus::from_str(&dto.status)
            .map_err(|e| AppError::Internal(format!("statut BC invalide en base: {e}")))?;
        let watermark = PurchaseOrderWatermark::from_status(status);
        let meta = Self::build_metadata(
            actor,
            now,
            &format!("Bon de commande {}", dto.order_number),
            watermark.label().map(|lbl| format!("Statut : {lbl}")),
            format!("order_number={}", dto.order_number),
            dto.lines.len(),
            None,
            Some(ROUNDING_NOTE_RG01.to_owned()),
        );

        let lines = dto
            .lines
            .iter()
            .map(|l| PurchaseOrderDocLine {
                sku: l.product_sku.clone(),
                product_name: l.product_name.clone(),
                unit: l.product_unit.clone(),
                is_perishable: l.is_perishable,
                ordered_quantity_millis: l.ordered_quantity_millis,
                received_quantity_millis: l.received_quantity_millis,
                remaining_quantity_millis: l.remaining_quantity_millis,
                unit_cost_centimes: l.unit_cost_centimes,
                vat_rate_bps: l.vat_rate_bps,
                line_subtotal_centimes: l.line_subtotal_centimes,
                line_vat_centimes: l.line_vat_centimes,
                line_total_centimes: l.line_total_centimes,
            })
            .collect();

        let receipts = dto
            .receipts
            .iter()
            .map(|r| PurchaseOrderDocReceipt {
                warehouse_name: r.warehouse_name.clone(),
                received_by_name: r.received_by_name.clone(),
                delivery_note_ref: r.delivery_note_ref.clone(),
                notes: r.notes.clone(),
                received_at: r.received_at,
            })
            .collect();

        Ok(PurchaseOrderDocumentModel {
            company: self.config.company_profile.clone(),
            metadata: meta,
            purchase_order_id: dto.id,
            order_number: dto.order_number.clone(),
            status,
            watermark,
            version: dto.version,
            supplier_code: dto.supplier_code.clone(),
            supplier_name: dto.supplier_name.clone(),
            supplier_phone: dto.supplier_phone.clone(),
            supplier_email: snapshot.supplier_email.clone(),
            supplier_address: dto.supplier_address.clone(),
            warehouse_code: dto.warehouse_code.clone(),
            warehouse_name: dto.warehouse_name.clone(),
            subtotal_centimes: dto.subtotal_centimes,
            vat_centimes: dto.vat_centimes,
            total_centimes: dto.total_centimes,
            created_by_name: dto.created_by_name.clone(),
            validated_by_name: dto.validated_by_name.clone(),
            created_at: dto.created_at,
            validated_at: dto.validated_at,
            received_at: dto.received_at,
            settled_at: dto.settled_at,
            cancelled_at: dto.cancelled_at,
            cancellation_reason: dto.cancellation_reason.clone(),
            lines,
            receipts,
        })
    }

    async fn render_and_audit<F>(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        now: DateTime<Utc>,
        spec: AuditRenderSpec,
        render_fn: F,
    ) -> Result<RenderedReport, AppError>
    where
        F: FnOnce(&dyn ReportRenderer) -> Result<Vec<u8>, AppError> + Send + 'static,
    {
        let renderer = Arc::clone(&self.renderer);
        let render_result = tokio::task::spawn_blocking(move || render_fn(renderer.as_ref()))
            .await
            .map_err(|join_err| AppError::Internal(format!("tâche rendu interrompue: {join_err}")))
            .and_then(|res| res);

        match render_result {
            Ok(bytes) => {
                let mut payload = spec.audit_payload;
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("bytes_len".to_owned(), json!(bytes.len()));
                }
                let event = AuditEvent::new(sunustock_domain::NewAuditEvent {
                    actor_id: Some(actor.user_id),
                    actor_ip: ctx.actor_ip.clone(),
                    user_agent: ctx.user_agent.clone(),
                    correlation_id: ctx.correlation_id.clone(),
                    action: spec.action,
                    resource_type: spec.resource_type,
                    resource_id: spec.resource_id,
                    outcome: Some(AuditOutcome::Success),
                    before_state: None,
                    after_state: Some(payload),
                    occurred_at: now,
                });
                self.audit_log.append(event).await?;

                Ok(RenderedReport {
                    bytes,
                    content_type: spec.format.content_type(),
                    filename: build_safe_report_filename(&spec.slug, now, spec.format),
                    row_count: spec.row_count,
                    total_centimes: spec.total_centimes,
                })
            }
            Err(err) => {
                tracing::error!(
                    actor_id = %actor.user_id,
                    action = spec.action.as_str(),
                    error = %err,
                    "Échec de rendu binaire du rapport après lecture du snapshot"
                );
                let mut payload = spec.audit_payload;
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("error".to_owned(), json!(err.to_string()));
                }
                let fail_event = AuditEvent::new(sunustock_domain::NewAuditEvent {
                    actor_id: Some(actor.user_id),
                    actor_ip: ctx.actor_ip.clone(),
                    user_agent: ctx.user_agent.clone(),
                    correlation_id: ctx.correlation_id.clone(),
                    action: spec.action,
                    resource_type: spec.resource_type,
                    resource_id: spec.resource_id,
                    outcome: Some(AuditOutcome::Failure),
                    before_state: None,
                    after_state: Some(payload),
                    occurred_at: now,
                });
                if let Err(audit_err) = self.audit_log.append(fail_event).await {
                    tracing::error!(
                        error = %audit_err,
                        "Impossible d'enregistrer l'échec d'audit du rapport"
                    );
                }
                Err(err)
            }
        }
    }
}

const fn ensure_reports_permission(actor: &AuthenticatedPrincipal) -> Result<(), AppError> {
    if actor.has_permission(Permission::ReportsExport) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

fn ensure_within_row_limit(
    observed_count: usize,
    max_rows: usize,
    format: ReportFormat,
) -> Result<(), AppError> {
    if observed_count > max_rows {
        return Err(AppError::Validation {
            field: "limit",
            message: format!(
                "l'export {} dépasse la limite maximale autorisée de {max_rows} lignes ; veuillez affiner vos filtres (dépôt, catégorie ou période)",
                format.as_str().to_ascii_uppercase()
            ),
        });
    }
    Ok(())
}

fn format_inventory_filters(
    as_of: NaiveDate,
    warehouse_id: Option<Uuid>,
    category_id: Option<Uuid>,
) -> String {
    format!(
        "as_of_date={as_of}, warehouse_id={}, category_id={}",
        opt_uuid_label(warehouse_id),
        opt_uuid_label(category_id)
    )
}

fn opt_uuid_label(id: Option<Uuid>) -> String {
    id.map_or_else(|| "tous".to_owned(), |u| u.to_string())
}

fn opt_date_label(d: Option<NaiveDate>) -> String {
    d.map_or_else(|| "-".to_owned(), |date| date.to_string())
}

fn parse_optional_movement_type(raw: Option<&str>) -> Result<Option<MovementType>, AppError> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            MovementType::from_str(s).map_err(|e| AppError::Validation {
                field: "movement_type",
                message: e.to_string(),
            })
        })
        .transpose()
}

fn parse_optional_po_status(raw: Option<&str>) -> Result<Option<PurchaseOrderStatus>, AppError> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            PurchaseOrderStatus::from_str(s).map_err(|e| AppError::Validation {
                field: "status",
                message: e.to_string(),
            })
        })
        .transpose()
}

struct OptionalUtcBounds {
    from_utc: Option<DateTime<Utc>>,
    to_exclusive_utc: Option<DateTime<Utc>>,
}

fn resolve_optional_range(
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) -> Result<OptionalUtcBounds, AppError> {
    match (from, to) {
        (None, None) => Ok(OptionalUtcBounds {
            from_utc: None,
            to_exclusive_utc: None,
        }),
        (Some(f), Some(t)) => {
            let range = DakarDateRange::new(f, t, MAX_REPORT_DATE_RANGE_DAYS).map_err(|e| {
                AppError::Validation {
                    field: "from",
                    message: e.to_string(),
                }
            })?;
            let f_utc = range
                .start_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let t_utc = range
                .end_exclusive_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            Ok(OptionalUtcBounds {
                from_utc: Some(f_utc),
                to_exclusive_utc: Some(t_utc),
            })
        }
        (Some(f), None) => {
            let f_utc = sunustock_domain::dakar_naive_date_start_utc(f)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            Ok(OptionalUtcBounds {
                from_utc: Some(f_utc),
                to_exclusive_utc: None,
            })
        }
        (None, Some(t)) => {
            let next = t.succ_opt().ok_or_else(|| AppError::Validation {
                field: "to",
                message: "date de fin hors bornes".to_owned(),
            })?;
            let t_utc = sunustock_domain::dakar_naive_date_start_utc(next)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            Ok(OptionalUtcBounds {
                from_utc: None,
                to_exclusive_utc: Some(t_utc),
            })
        }
    }
}

// =============================================================================
// Tests unitaires applicatifs (RBAC, cloisonnement Gestionnaire, plafonds, 503, audit)
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics_ports::{
        AnalyticsRepository, DormantProductsQuery, MarginQuery, RawMarginProjection,
        RawStockValueProjection, RawSummaryMetrics, RawTopProductRow, ReorderForecastQuery,
        SalesSeriesQuery, StockValueQuery, SummaryMetricsQuery, TopProductsQuery,
    };
    use chrono::TimeZone;
    use std::sync::Mutex;
    use sunustock_domain::{BoxFuture, Email, InventoryReportLine, ProductId, UserId};

    struct FixedClock(DateTime<Utc>);
    impl Clock for FixedClock {
        fn now(&self) -> DateTime<Utc> {
            self.0
        }
    }

    struct StubWarehouseAccess(Vec<WarehouseId>);
    impl WarehouseAccessRepository for StubWarehouseAccess {
        fn list_assigned_warehouses(
            &self,
            _user_id: UserId,
        ) -> BoxFuture<'_, Result<Vec<WarehouseId>, AppError>> {
            let out = self.0.clone();
            Box::pin(async move { Ok(out) })
        }
    }

    #[derive(Default)]
    struct RecordingAuditRepo {
        events: Mutex<Vec<AuditEvent>>,
    }
    impl AuditLogRepository for RecordingAuditRepo {
        fn append(&self, event: AuditEvent) -> BoxFuture<'_, Result<(), AppError>> {
            if let Ok(mut guard) = self.events.lock() {
                guard.push(event);
            }
            Box::pin(async { Ok(()) })
        }
    }

    struct StubAnalyticsRepo;
    impl AnalyticsRepository for StubAnalyticsRepo {
        fn fetch_stock_value(
            &self,
            _query: &StockValueQuery,
        ) -> BoxFuture<'_, Result<RawStockValueProjection, AppError>> {
            Box::pin(async { Ok(RawStockValueProjection::default()) })
        }
        fn fetch_top_products(
            &self,
            _query: &TopProductsQuery,
        ) -> BoxFuture<'_, Result<Vec<RawTopProductRow>, AppError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn fetch_sales_series(
            &self,
            _query: &SalesSeriesQuery,
        ) -> BoxFuture<'_, Result<Vec<crate::analytics_ports::RawSalesBucketRow>, AppError>>
        {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn fetch_margin_analysis(
            &self,
            _query: &MarginQuery,
        ) -> BoxFuture<'_, Result<RawMarginProjection, AppError>> {
            Box::pin(async { Ok(RawMarginProjection::default()) })
        }
        fn fetch_dormant_products(
            &self,
            _query: &DormantProductsQuery,
        ) -> BoxFuture<'_, Result<Vec<crate::analytics_ports::RawDormantProductRow>, AppError>>
        {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn fetch_reorder_dataset(
            &self,
            _query: &ReorderForecastQuery,
        ) -> BoxFuture<'_, Result<crate::analytics_ports::RawReorderDataset, AppError>> {
            Box::pin(async { Ok(crate::analytics_ports::RawReorderDataset::default()) })
        }
        fn fetch_summary_metrics(
            &self,
            _query: &SummaryMetricsQuery,
        ) -> BoxFuture<'_, Result<RawSummaryMetrics, AppError>> {
            Box::pin(async { Ok(RawSummaryMetrics::default()) })
        }
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    enum RecordedScope {
        #[default]
        Unset,
        Recorded(Option<Vec<WarehouseId>>),
    }

    #[derive(Default)]
    struct StubReportQueryRepo {
        inventory_rows_count: usize,
        last_inventory_allowed_wh: Mutex<RecordedScope>,
    }

    impl ReportQueryRepository for StubReportQueryRepo {
        fn fetch_inventory_snapshot(
            &self,
            query: &InventorySnapshotQuery,
        ) -> BoxFuture<'_, Result<Vec<InventoryReportLine>, AppError>> {
            if let Ok(mut guard) = self.last_inventory_allowed_wh.lock() {
                *guard = RecordedScope::Recorded(query.allowed_warehouses.clone());
            }
            let n = self.inventory_rows_count.min(query.fetch_limit);
            let wh_id = WarehouseId::from_uuid(Uuid::now_v7());
            let cat_id = CategoryId::from_uuid(Uuid::now_v7());
            let rows = (0..n)
                .map(|i| InventoryReportLine {
                    warehouse_id: wh_id,
                    warehouse_code: "MAG-01".to_owned(),
                    warehouse_name: "Magasin".to_owned(),
                    category_id: cat_id,
                    category_name: "Catégorie".to_owned(),
                    product_id: ProductId::from_uuid(Uuid::now_v7()),
                    sku: format!("SKU-{i:04}"),
                    product_name: format!("Produit {i}"),
                    unit: "unit".to_owned(),
                    batch_number: None,
                    expiry_date: None,
                    is_expired: false,
                    quantity_millis: 1_000,
                    avg_purchase_price_centimes: 10_000,
                    stock_value_centimes: 10_000,
                })
                .collect();
            Box::pin(async move { Ok(rows) })
        }

        fn fetch_purchase_order_snapshot(
            &self,
            _id: PurchaseOrderId,
        ) -> BoxFuture<'_, Result<Option<PurchaseOrderSnapshot>, AppError>> {
            Box::pin(async { Ok(None) })
        }
        fn fetch_products_export(
            &self,
            _query: &ProductsExportQuery,
        ) -> BoxFuture<'_, Result<Vec<sunustock_domain::ProductExportRow>, AppError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn fetch_stock_movements_export(
            &self,
            _query: &StockMovementsExportQuery,
        ) -> BoxFuture<'_, Result<Vec<sunustock_domain::StockMovementExportRow>, AppError>>
        {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn fetch_purchase_orders_export(
            &self,
            _query: &PurchaseOrdersExportQuery,
        ) -> BoxFuture<'_, Result<Vec<sunustock_domain::PurchaseOrderExportRow>, AppError>>
        {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    struct StubRenderer {
        delay: Duration,
        fail: bool,
    }

    impl ReportRenderer for StubRenderer {
        fn render_inventory_pdf(&self, _model: &InventoryReportModel) -> Result<Vec<u8>, AppError> {
            if !self.delay.is_zero() {
                std::thread::sleep(self.delay);
            }
            if self.fail {
                return Err(AppError::Internal("render crash".to_owned()));
            }
            Ok(b"%PDF-1.4 stub%%EOF".to_vec())
        }
        fn render_inventory_xlsx(
            &self,
            _model: &InventoryReportModel,
        ) -> Result<Vec<u8>, AppError> {
            Ok(b"PK-xlsx".to_vec())
        }
        fn render_purchase_order_pdf(
            &self,
            _model: &PurchaseOrderDocumentModel,
        ) -> Result<Vec<u8>, AppError> {
            Ok(b"%PDF-1.4 po%%EOF".to_vec())
        }
        fn render_products_xlsx(&self, _model: &ProductsExportModel) -> Result<Vec<u8>, AppError> {
            Ok(b"PK-products".to_vec())
        }
        fn render_stock_movements_xlsx(
            &self,
            _model: &StockMovementsExportModel,
        ) -> Result<Vec<u8>, AppError> {
            Ok(b"PK-movements".to_vec())
        }
        fn render_purchase_orders_xlsx(
            &self,
            _model: &PurchaseOrdersExportModel,
        ) -> Result<Vec<u8>, AppError> {
            Ok(b"PK-pos".to_vec())
        }
        fn render_analytics_xlsx(
            &self,
            _model: &AnalyticsExportModel,
        ) -> Result<Vec<u8>, AppError> {
            Ok(b"PK-analytics".to_vec())
        }
    }

    fn principal(role: Role) -> AuthenticatedPrincipal {
        AuthenticatedPrincipal {
            user_id: UserId::new(),
            email: Email::parse("user@sunustock.sn")
                .unwrap_or_else(|_| unreachable!("valid static email")),
            role,
        }
    }

    fn build_service(
        repo: Arc<StubReportQueryRepo>,
        wh_access: Arc<dyn WarehouseAccessRepository>,
        audit: Arc<RecordingAuditRepo>,
        renderer: Arc<dyn ReportRenderer>,
        config: ReportServiceConfig,
    ) -> ReportService {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 7, 15, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let clock = Arc::new(FixedClock(now));
        let analytics = AnalyticsService::new(
            Arc::new(StubAnalyticsRepo),
            wh_access.clone(),
            clock.clone(),
        );
        ReportService::new(repo, renderer, audit, wh_access, analytics, clock, config)
    }

    #[tokio::test]
    async fn seller_is_forbidden_and_stock_manager_is_fail_closed_scoped() -> Result<(), AppError> {
        let w1 = WarehouseId::from_uuid(Uuid::now_v7());
        let w2 = WarehouseId::from_uuid(Uuid::now_v7());
        let ctx = RequestContext::default();

        // 1. Seller -> 403
        let repo = Arc::new(StubReportQueryRepo::default());
        let audit = Arc::new(RecordingAuditRepo::default());
        let svc_empty = build_service(
            repo.clone(),
            Arc::new(StubWarehouseAccess(vec![])),
            audit.clone(),
            Arc::new(StubRenderer {
                delay: Duration::ZERO,
                fail: false,
            }),
            ReportServiceConfig::default(),
        );
        let seller = principal(Role::Seller);
        assert!(matches!(
            svc_empty
                .export_inventory_pdf(&seller, &ctx, &InventoryReportQueryDto::default())
                .await,
            Err(AppError::Forbidden)
        ));

        // 2. StockManager sans affectation user_warehouses -> 403 fail-closed
        let manager = principal(Role::StockManager);
        assert!(matches!(
            svc_empty
                .export_inventory_pdf(&manager, &ctx, &InventoryReportQueryDto::default())
                .await,
            Err(AppError::Forbidden)
        ));

        // 3. StockManager affecté uniquement à W1 -> refus sur W2, succès filtré W1 si omis
        let svc_w1 = build_service(
            repo.clone(),
            Arc::new(StubWarehouseAccess(vec![w1])),
            audit.clone(),
            Arc::new(StubRenderer {
                delay: Duration::ZERO,
                fail: false,
            }),
            ReportServiceConfig::default(),
        );
        assert!(matches!(
            svc_w1
                .export_inventory_pdf(
                    &manager,
                    &ctx,
                    &InventoryReportQueryDto {
                        warehouse_id: Some(w2.as_uuid()),
                        ..Default::default()
                    }
                )
                .await,
            Err(AppError::Forbidden)
        ));
        let ok = svc_w1
            .export_inventory_pdf(&manager, &ctx, &InventoryReportQueryDto::default())
            .await?;
        assert!(ok.bytes.starts_with(b"%PDF-"));
        let recorded = repo
            .last_inventory_allowed_wh
            .lock()
            .ok()
            .map(|g| g.clone());
        assert_eq!(recorded, Some(RecordedScope::Recorded(Some(vec![w1]))));
        Ok(())
    }

    #[tokio::test]
    async fn future_as_of_date_and_row_limits_pdf_xlsx_return_422() {
        let admin = principal(Role::Admin);
        let ctx = RequestContext::default();
        let cfg = ReportServiceConfig {
            max_pdf_rows: 5,
            max_xlsx_rows: 8,
            ..Default::default()
        };

        // Date future -> 422
        let svc_future = build_service(
            Arc::new(StubReportQueryRepo::default()),
            Arc::new(StubWarehouseAccess(vec![])),
            Arc::new(RecordingAuditRepo::default()),
            Arc::new(StubRenderer {
                delay: Duration::ZERO,
                fail: false,
            }),
            cfg.clone(),
        );
        let tomorrow = NaiveDate::from_ymd_opt(2026, 12, 8);
        assert!(matches!(
            svc_future
                .export_inventory_pdf(
                    &admin,
                    &ctx,
                    &InventoryReportQueryDto {
                        as_of_date: tomorrow,
                        ..Default::default()
                    }
                )
                .await,
            Err(AppError::Validation {
                field: "as_of_date",
                ..
            })
        ));

        // Limite PDF exacte (5) OK, limite + 1 (6) -> 422 ; alors que XLSX autorise encore 6 (<= 8)
        let repo_6 = Arc::new(StubReportQueryRepo {
            inventory_rows_count: 6,
            ..Default::default()
        });
        let svc_6 = build_service(
            repo_6,
            Arc::new(StubWarehouseAccess(vec![])),
            Arc::new(RecordingAuditRepo::default()),
            Arc::new(StubRenderer {
                delay: Duration::ZERO,
                fail: false,
            }),
            cfg,
        );
        assert!(matches!(
            svc_6
                .export_inventory_pdf(&admin, &ctx, &InventoryReportQueryDto::default())
                .await,
            Err(AppError::Validation { field: "limit", .. })
        ));
        assert!(
            svc_6
                .export_inventory_xlsx(&admin, &ctx, &InventoryReportQueryDto::default())
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn semaphore_timeout_returns_503_and_render_failure_writes_audit_failure() {
        let admin = principal(Role::Admin);
        let ctx = RequestContext::default();
        let audit = Arc::new(RecordingAuditRepo::default());

        // 1. Sémaphore (1 permit, timeout 30ms) saturé -> 503
        let svc_busy = Arc::new(build_service(
            Arc::new(StubReportQueryRepo::default()),
            Arc::new(StubWarehouseAccess(vec![])),
            audit.clone(),
            Arc::new(StubRenderer {
                delay: Duration::from_millis(120),
                fail: false,
            }),
            ReportServiceConfig {
                max_concurrent_reports: 1,
                semaphore_timeout: Duration::from_millis(30),
                retry_after_seconds: 7,
                ..Default::default()
            },
        ));
        let s1 = svc_busy.clone();
        let a1 = admin.clone();
        let c1 = ctx.clone();
        let h1 = tokio::spawn(async move {
            s1.export_inventory_pdf(&a1, &c1, &InventoryReportQueryDto::default())
                .await
        });
        tokio::time::sleep(Duration::from_millis(15)).await;
        let second = svc_busy
            .export_inventory_pdf(&admin, &ctx, &InventoryReportQueryDto::default())
            .await;
        assert!(matches!(
            second,
            Err(AppError::ServiceOverloaded {
                retry_after_seconds: 7
            })
        ));
        let _ = h1.await;

        // 2. Échec de rendu -> journalise AuditOutcome::Failure dans audit_log
        let audit_fail = Arc::new(RecordingAuditRepo::default());
        let svc_fail = build_service(
            Arc::new(StubReportQueryRepo::default()),
            Arc::new(StubWarehouseAccess(vec![])),
            audit_fail.clone(),
            Arc::new(StubRenderer {
                delay: Duration::ZERO,
                fail: true,
            }),
            ReportServiceConfig::default(),
        );
        let res = svc_fail
            .export_inventory_pdf(&admin, &ctx, &InventoryReportQueryDto::default())
            .await;
        assert!(res.is_err());
        if let Ok(events) = audit_fail.events.lock() {
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].outcome(), AuditOutcome::Failure);
            assert_eq!(events[0].action(), AuditAction::ReportInventoryPdfExported);
        }
    }
}
