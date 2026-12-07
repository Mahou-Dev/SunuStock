//! Adaptateurs d'infrastructure du module **Exports PDF & Excel (`.xlsx`)** (`P12`).

pub mod pdf;
pub mod repos;
pub mod xlsx;

pub use pdf::PrintpdfRenderer;
pub use repos::PgReportQueryRepository;
pub use xlsx::{TempDirGuard, XlsxRenderer};

use sunustock_application::{AnalyticsExportModel, AppError, ReportRenderer};
use sunustock_domain::{
    InventoryReportModel, ProductsExportModel, PurchaseOrderDocumentModel,
    PurchaseOrdersExportModel, StockMovementsExportModel,
};

/// Moteur unifié implémentant [`ReportRenderer`] en déléguant le rendu PDF à `printpdf`
/// ([`PrintpdfRenderer`]) et le rendu Excel à `rust_xlsxwriter` ([`XlsxRenderer`]).
#[derive(Debug, Clone, Default)]
pub struct CompositeReportRenderer {
    pdf: PrintpdfRenderer,
    xlsx: XlsxRenderer,
}

impl CompositeReportRenderer {
    /// Construit l'adaptateur de rendu PDF + XLSX.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pdf: PrintpdfRenderer::new(),
            xlsx: XlsxRenderer::new(),
        }
    }
}

impl ReportRenderer for CompositeReportRenderer {
    fn render_inventory_pdf(&self, model: &InventoryReportModel) -> Result<Vec<u8>, AppError> {
        self.pdf.render_inventory(model)
    }

    fn render_inventory_xlsx(&self, model: &InventoryReportModel) -> Result<Vec<u8>, AppError> {
        self.xlsx.render_inventory(model)
    }

    fn render_purchase_order_pdf(
        &self,
        model: &PurchaseOrderDocumentModel,
    ) -> Result<Vec<u8>, AppError> {
        self.pdf.render_purchase_order(model)
    }

    fn render_products_xlsx(&self, model: &ProductsExportModel) -> Result<Vec<u8>, AppError> {
        self.xlsx.render_products(model)
    }

    fn render_stock_movements_xlsx(
        &self,
        model: &StockMovementsExportModel,
    ) -> Result<Vec<u8>, AppError> {
        self.xlsx.render_stock_movements(model)
    }

    fn render_purchase_orders_xlsx(
        &self,
        model: &PurchaseOrdersExportModel,
    ) -> Result<Vec<u8>, AppError> {
        self.xlsx.render_purchase_orders(model)
    }

    fn render_analytics_xlsx(&self, model: &AnalyticsExportModel) -> Result<Vec<u8>, AppError> {
        self.xlsx.render_analytics(model)
    }
}
