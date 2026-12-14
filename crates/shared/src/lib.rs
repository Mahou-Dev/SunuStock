//! Contrats DTO partagés entre le backend `SunuStock` et le futur frontend WASM (Leptos).

pub mod alerts;
pub mod analytics;
pub mod audit;
pub mod auth;
pub mod catalog;
pub mod payments;
pub mod problem;
pub mod purchasing;
pub mod reports;
pub mod stock;

pub use alerts::{
    AlertDto, AlertListResponse, AlertRuleDto, AlertRuleListResponse, CreateAlertRuleRequest,
    NotificationListResponse, NotificationOutboxDto, UpdateAlertRuleRequest,
};
pub use analytics::{
    AnalyticsSummaryResponse, CategoryMarginDto, DormantProductItemDto, DormantProductsResponse,
    MarginAnalyticsResponse, MarginSeriesPointDto, ReorderForecastItemDto, ReorderForecastResponse,
    SalesAnalyticsResponse, SalesSeriesPointDto, SalesTrendsResponse, StockValueCategoryDto,
    StockValueResponse, StockValueWarehouseDto, TopProductItemDto, TopProductsResponse,
    TrendPointDto,
};

pub use audit::{
    AuditAnomalyDto, AuditEntryDetailDto, AuditEntrySummaryDto, AuditFieldDiffDto,
    AuditListResponse, AuditVerifyResponse,
};
pub use auth::{
    AuthTokensResponse, ChangePasswordRequest, CreateUserRequest, LoginRequest, LogoutRequest,
    MeResponse, RefreshRequest, ResetPasswordRequest, UpdateUserRoleRequest,
    UpdateUserStatusRequest, UserDto, UserListResponse,
};
pub use catalog::{
    CategoryDeletionResponse, CategoryDto, CategoryTreeNodeDto, CategoryTreeResponse,
    CreateCategoryRequest, CreateProductRequest, ProductDto, ProductListResponse,
    ProductPhotoResponse, UpdateCategoryRequest, UpdateProductRequest,
};
pub use payments::{
    DisputePaymentRequest, InitiatePaymentRequest, PaymentHistoryResponse,
    PaymentReconcileResultDto, PaymentStatusHistoryEntryDto, PurchaseOrderPaymentsResponse,
    ResolveDisputeRequest, SupplierPaymentDto, WaveWebhookAckResponse,
};
pub use problem::{FieldValidationError, ProblemDetails};
pub use purchasing::{
    CancelPurchaseOrderRequest, CreatePurchaseOrderRequest, CreateSupplierRequest, GoodsReceiptDto,
    PurchaseOrderDto, PurchaseOrderHistoryItemDto, PurchaseOrderHistoryResponse,
    PurchaseOrderLineDto, PurchaseOrderLineInput, PurchaseOrderListResponse,
    PurchaseOrderSummaryDto, ReceiveLineInput, ReceivePurchaseOrderRequest,
    SettlePurchaseOrderRequest, SupplierDeletionResponse, SupplierDto, SupplierListResponse,
    UpdatePurchaseOrderRequest, UpdateSupplierRequest, ValidatePurchaseOrderRequest,
};
pub use reports::{
    AnalyticsReportQueryDto, InventoryReportQueryDto, ProductsReportQueryDto,
    PurchaseOrdersReportQueryDto, StockMovementsReportQueryDto,
};
pub use stock::{
    BatchAllocationDto, CancelInventoryRequest, CancelTransferRequest,
    CreateInventorySessionRequest, CreateSaleRequest, CreateTransferRequest, InventoryCountLineDto,
    InventoryCountLineInput, InventorySessionDto, ReceiveTransferRequest,
    RecordInventoryCountsRequest, RecordStockAdjustmentRequest, RecordStockOutputRequest, SaleDto,
    SaleLineDto, SaleLineInput, StockBatchLevelDto, StockLevelDto, StockLevelListResponse,
    StockMovementDto, StockMovementListResponse, StockMutationResponse, TransferDto,
    TransferLineDto, TransferLineInput, TransferListResponse, ValidateInventoryRequest,
};

use serde::{Deserialize, Serialize};

/// Réponse de la sonde de vivacité (`GET /health`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct HealthResponse {
    /// État global (`ok`).
    pub status: String,
    /// Nom du service (`sunustock-api`).
    pub service: String,
    /// Version applicative issue du workspace Cargo.
    pub version: String,
}

/// Statut individuel d'une dépendance vérifiée par `/ready`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DependencyCheck {
    /// Nom de la dépendance (ex. `postgres`).
    pub name: String,
    /// État de la vérification (`up` ou `down`).
    pub status: String,
    /// Détail optionnel en cas d'indisponibilité.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Réponse de la sonde de disponibilité (`GET /ready`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReadinessResponse {
    /// État global (`ready` ou `degraded`).
    pub status: String,
    /// Nom du service.
    pub service: String,
    /// Version applicative.
    pub version: String,
    /// Liste des vérifications exécutées.
    pub checks: Vec<DependencyCheck>,
}

impl ReadinessResponse {
    /// Indique si toutes les dépendances critiques sont opérationnelles.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.status == "ready"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_response_serializes_and_deserializes() -> Result<(), serde_json::Error> {
        let dto = HealthResponse {
            status: "ok".to_owned(),
            service: "sunustock-api".to_owned(),
            version: "0.1.0".to_owned(),
        };
        let json = serde_json::to_string(&dto)?;
        let decoded: HealthResponse = serde_json::from_str(&json)?;
        assert_eq!(decoded, dto);
        Ok(())
    }

    #[test]
    fn readiness_response_reports_ready_state() {
        let ready = ReadinessResponse {
            status: "ready".to_owned(),
            service: "sunustock-api".to_owned(),
            version: "0.1.0".to_owned(),
            checks: vec![DependencyCheck {
                name: "postgres".to_owned(),
                status: "up".to_owned(),
                detail: None,
            }],
        };
        assert!(ready.is_ready());

        let degraded = ReadinessResponse {
            status: "degraded".to_owned(),
            ..ready
        };
        assert!(!degraded.is_ready());
    }
}
