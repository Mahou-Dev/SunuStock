//! Ports hexagonaux et modèles d'entrée/sortie du sous-domaine **Exports PDF & Excel (`.xlsx`)**.

use crate::error::AppError;
use chrono::{DateTime, NaiveDate, Utc};
use sunustock_domain::{
    BoxFuture, CategoryId, CompanyProfile, InventoryReportLine, InventoryReportModel, MovementType,
    ProductExportRow, ProductId, ProductsExportModel, PurchaseOrderDocumentModel,
    PurchaseOrderExportRow, PurchaseOrderId, PurchaseOrderStatus, PurchaseOrdersExportModel,
    ReportMetadata, StockMovementExportRow, StockMovementsExportModel, SupplierId, WarehouseId,
};
use sunustock_shared::{
    AnalyticsSummaryResponse, DormantProductsResponse, MarginAnalyticsResponse, PurchaseOrderDto,
    ReorderForecastResponse, SalesAnalyticsResponse, SalesTrendsResponse, StockValueResponse,
    TopProductsResponse,
};

/// Résultat binaire prêt à être streamé en réponse HTTP (`200 OK`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedReport {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    pub filename: String,
    pub row_count: usize,
    pub total_centimes: Option<i64>,
}

/// Requête snapshot d'inventaire (dépôts autorisés, catégorie, arrêté à date).
#[derive(Debug, Clone)]
pub struct InventorySnapshotQuery {
    pub as_of_dakar_date: NaiveDate,
    pub today_dakar: NaiveDate,
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
    pub category_id: Option<CategoryId>,
    /// Plafond de lecture `max_rows + 1` permettant de détecter tout dépassement en `O(max_rows)`.
    pub fetch_limit: usize,
}

/// Requête snapshot d'export du catalogue produits (`products.xlsx`).
#[derive(Debug, Clone)]
pub struct ProductsExportQuery {
    pub include_archived: bool,
    pub category_id: Option<CategoryId>,
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
    pub fetch_limit: usize,
}

/// Requête snapshot d'export du journal des mouvements (`stock-movements.xlsx`).
#[derive(Debug, Clone)]
pub struct StockMovementsExportQuery {
    pub from_utc: DateTime<Utc>,
    pub to_exclusive_utc: DateTime<Utc>,
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
    pub product_id: Option<ProductId>,
    pub movement_type: Option<MovementType>,
    pub fetch_limit: usize,
}

/// Requête snapshot d'export des bons de commande (`purchase-orders.xlsx`).
#[derive(Debug, Clone)]
pub struct PurchaseOrdersExportQuery {
    pub from_utc: Option<DateTime<Utc>>,
    pub to_exclusive_utc: Option<DateTime<Utc>>,
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
    pub supplier_id: Option<SupplierId>,
    pub status: Option<PurchaseOrderStatus>,
    pub fetch_limit: usize,
}

/// Snapshot complet d'un bon de commande avec métadonnées nécessaires au PDF.
#[derive(Debug, Clone)]
pub struct PurchaseOrderSnapshot {
    pub detail: PurchaseOrderDto,
    pub supplier_email: Option<String>,
    pub warehouse_id: WarehouseId,
}

/// Modèle applicatif multi-onglets du classeur analytique (`analytics.xlsx`),
/// assemblé sans duplication en réutilisant directement les cas d'usage P11 (`AnalyticsService`).
#[derive(Debug, Clone)]
pub struct AnalyticsExportModel {
    pub company: CompanyProfile,
    pub metadata: ReportMetadata,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub warehouse_id: Option<WarehouseId>,
    pub stock_value: StockValueResponse,
    pub summary: AnalyticsSummaryResponse,
    pub sales: SalesAnalyticsResponse,
    pub margin: MarginAnalyticsResponse,
    pub top_products: TopProductsResponse,
    pub trends: SalesTrendsResponse,
    pub dormant_products: DormantProductsResponse,
    pub reorder_forecast: ReorderForecastResponse,
}

/// Port de lecture des snapshots métier pour la génération de rapports.
///
/// Toutes les implémentations PostgreSQL doivent exécuter les lectures multi-requêtes dans une
/// transaction **`BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY`** afin de garantir un cliché
/// temporel cohérent des données avant écriture dans `audit_log` et rendu binaire.
pub trait ReportQueryRepository: Send + Sync {
    fn fetch_inventory_snapshot(
        &self,
        query: &InventorySnapshotQuery,
    ) -> BoxFuture<'_, Result<Vec<InventoryReportLine>, AppError>>;

    fn fetch_purchase_order_snapshot(
        &self,
        id: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<Option<PurchaseOrderSnapshot>, AppError>>;

    fn fetch_products_export(
        &self,
        query: &ProductsExportQuery,
    ) -> BoxFuture<'_, Result<Vec<ProductExportRow>, AppError>>;

    fn fetch_stock_movements_export(
        &self,
        query: &StockMovementsExportQuery,
    ) -> BoxFuture<'_, Result<Vec<StockMovementExportRow>, AppError>>;

    fn fetch_purchase_orders_export(
        &self,
        query: &PurchaseOrdersExportQuery,
    ) -> BoxFuture<'_, Result<Vec<PurchaseOrderExportRow>, AppError>>;
}

/// Port synchrone de génération binaire PDF / XLSX (toujours appelé dans `tokio::task::spawn_blocking`).
pub trait ReportRenderer: Send + Sync {
    fn render_inventory_pdf(&self, model: &InventoryReportModel) -> Result<Vec<u8>, AppError>;

    fn render_inventory_xlsx(&self, model: &InventoryReportModel) -> Result<Vec<u8>, AppError>;

    fn render_purchase_order_pdf(
        &self,
        model: &PurchaseOrderDocumentModel,
    ) -> Result<Vec<u8>, AppError>;

    fn render_products_xlsx(&self, model: &ProductsExportModel) -> Result<Vec<u8>, AppError>;

    fn render_stock_movements_xlsx(
        &self,
        model: &StockMovementsExportModel,
    ) -> Result<Vec<u8>, AppError>;

    fn render_purchase_orders_xlsx(
        &self,
        model: &PurchaseOrdersExportModel,
    ) -> Result<Vec<u8>, AppError>;

    fn render_analytics_xlsx(&self, model: &AnalyticsExportModel) -> Result<Vec<u8>, AppError>;
}
