//! Couche applicative (cas d'usage et ports hexagonaux) de `SunuStock`.

pub mod alert_ports;
pub mod alert_service;
pub mod analytics_ports;
pub mod analytics_service;
pub mod audit_ports;
pub mod audit_service;
pub mod auth_service;
pub mod catalog_ports;
pub mod catalog_service;
pub mod error;
pub mod payment_ports;
pub mod payment_service;
pub mod ports;
pub mod purchasing_ports;
pub mod purchasing_service;
pub mod report_ports;
pub mod report_service;
pub mod stock_ports;
pub mod stock_service;

pub use alert_service::{
    AlertProcessorConfig, AlertProcessorService, AlertService, ListAlertsParams,
    ListNotificationsParams, build_email_message, build_sms_message, to_alert_rule_dto,
};
pub use analytics_ports::{
    AnalyticsRepository, AnalyticsScope, DormantProductsQuery, MarginQuery, RawCategoryMarginRow,
    RawDailyProductMovement, RawDormantProductRow, RawMarginBucketRow, RawMarginProjection,
    RawReorderCandidate, RawReorderDataset, RawSalesBucketRow, RawStockValueProjection,
    RawSummaryMetrics, RawTopProductRow, ReorderForecastQuery, SalesSeriesQuery, StockValueQuery,
    SummaryMetricsQuery, TopProductsQuery,
};
pub use analytics_service::{
    AnalyticsService, DormantProductsParams, MarginAnalyticsParams, ReorderForecastParams,
    SalesAnalyticsParams, StockValueParams, SummaryAnalyticsParams, TopProductsParams,
    TrendsAnalyticsParams,
};
pub use audit_service::{
    AuditService, ExportAuditParams, ListAuditParams, VerifyAuditParams, format_audit_csv_header,
    format_audit_csv_record,
};
pub use auth_service::{AuthService, AuthenticatedPrincipal, RequestContext, to_user_dto};
pub use catalog_service::{
    CatalogService, ListProductsParams, ProductPhotoDownload, to_category_dto, to_product_dto,
};
pub use error::AppError;
pub use payment_service::{
    InitiatePaymentResult, SupplierPaymentService, to_payment_dto, to_payment_history_entry_dto,
};
pub use ports::{
    AccessTokenClaims, AlertCursor, AlertEvaluationEngine, AlertListQuery, AlertPage,
    AlertRepository, AlertRuleRepository, ApplyReconciliationCommand, ApplyReconciliationOutcome,
    ApplyWaveWebhookCommand, ApplyWaveWebhookOutcome, ArchivedFilter, AuditCursor,
    AuditExportFilter, AuditListQuery, AuditLogRepository, AuditPage, AuditQueryRepository,
    AuditRecordView, CSV_EXPORT_BATCH_SIZE, CancelInventoryCommand, CancelPurchaseOrderCommand,
    CancelTransferCommand, CategoryRepository, ClaimedNotification, Clock,
    CreatePurchaseOrderCommand, CreateSaleCommand, CreateTransferCommand, DEFAULT_ALERTS_LIMIT,
    DEFAULT_AUDIT_LIMIT, DEFAULT_GATEWAY_ATTEMPT_LEASE_SECS, DEFAULT_PROCESSING_LEASE_SECS,
    DEFAULT_PRODUCTS_LIMIT, DEFAULT_PURCHASING_LIMIT, DEFAULT_RECONCILE_BATCH_SIZE,
    DEFAULT_RECONCILE_MIN_AGE_SECS, DEFAULT_REFRESH_GRACE_SECONDS, DEFAULT_SMS_DAILY_LIMIT,
    DEFAULT_STOCK_MOVEMENTS_LIMIT, DEFAULT_VERIFY_BATCH_SIZE, DEFAULT_VERIFY_MAX_ROWS, DataCipher,
    DispatchSummary, DomainEventOutboxConsumer, DomainEventPublisher, EmailMessage, EmailSender,
    FailGatewayInitiationCommand, FileStorage, FinalizeGatewayInitiationCommand,
    GatewayInitiateRequest, GatewayInitiateResponse, GatewayPaymentStatus,
    GatewayPaymentStatusReport, IDEMPOTENCY_TTL_HOURS, InventoryCountLineCommand,
    InventoryRepository, IssuedAccessToken, IssuedRefreshToken, LoadedFile, MAX_ALERTS_LIMIT,
    MAX_AUDIT_LIMIT, MAX_PRODUCTS_LIMIT, MAX_PURCHASING_LIMIT, MAX_REFRESH_GRACE_SECONDS,
    MAX_STOCK_MOVEMENTS_LIMIT, MAX_VERIFY_BATCH_SIZE, MAX_VERIFY_ROWS, MIN_REFRESH_GRACE_SECONDS,
    MIN_VERIFY_BATCH_SIZE, NewOrderLineCommand, NewOutboxNotification, NewUserRecord,
    NotificationListQuery, NotificationOutboxRepository, NotificationPage, OpenInventoryCommand,
    OpenPaymentDisputeCommand, OutboxEventRecord, OutboxProcessSummary, PasswordHasher,
    PaymentGateway, PaymentGatewayError, PaymentReconcileSweepSummary, PaymentStatusProvider,
    PhotoProcessor, ProcessedPhoto, ProductCursor, ProductListQuery, ProductPage,
    ProductRepository, ProductSortField, ProductWithStock, PurchaseOrderCursor,
    PurchaseOrderListQuery, PurchaseOrderPage, PurchaseOrderPaymentsSnapshot,
    PurchaseOrderRepository, PurchasingUnitOfWork, ReceiveLineCommand, ReceivePurchaseOrderCommand,
    ReceiveTransferCommand, RecipientResolver, RecordAdjustmentCommand,
    RecordInventoryCountsCommand, RecordOutputCommand, RefreshRotationOutcome,
    RefreshTokenRepository, ReservePaymentCommand, ReservePaymentOutcome,
    ResolvePaymentDisputeCommand, ResolvedRecipient, RotateOrGraceCommand, SaleLineCommand,
    SettlePurchaseOrderCommand, SmsMessage, SmsSender, SortOrder, StockLevelFilter,
    StockMovementCursor, StockMovementPage, StockMovementQuery, StockRepository, StockScope,
    StockUnitOfWork, SupplierCursor, SupplierListQuery, SupplierPage, SupplierPaymentRecord,
    SupplierPaymentRepository, SupplierPaymentUnitOfWork, SupplierRepository, SweepSummary,
    TokenService, TransferLineCommand, TransferListFilter, TransferRepository,
    UnavailablePaymentStatusProvider, UpdatePurchaseOrderCommand, UserRepository,
    ValidateInventoryCommand, ValidatePurchaseOrderCommand, VerifiedWaveWebhookEvent,
    VersionedCiphertext, WarehouseAccessRepository, WarehouseSummary, WebhookVerificationError,
};
pub use purchasing_service::{
    ListPurchaseOrdersParams, ListSuppliersParams, PurchasingService, to_supplier_dto,
};
pub use report_ports::{
    AnalyticsExportModel, InventorySnapshotQuery, ProductsExportQuery, PurchaseOrderSnapshot,
    PurchaseOrdersExportQuery, RenderedReport, ReportQueryRepository, ReportRenderer,
    StockMovementsExportQuery,
};
pub use report_service::{ReportService, ReportServiceConfig};
pub use stock_service::{
    ListStockLevelsParams, ListStockMovementsParams, ListTransfersParams, StockService,
};

use std::sync::Arc;
use sunustock_domain::ReadinessProbe;
use sunustock_shared::{DependencyCheck, HealthResponse, ReadinessResponse};

/// Service applicatif gérant les sondes `/health` et `/ready`.
#[derive(Clone)]
pub struct HealthService {
    service_name: String,
    version: String,
    probes: Vec<Arc<dyn ReadinessProbe>>,
}

impl HealthService {
    /// Crée un nouveau service de santé pour un binaire `SunuStock`.
    #[must_use]
    pub fn new(
        service_name: impl Into<String>,
        version: impl Into<String>,
        probes: Vec<Arc<dyn ReadinessProbe>>,
    ) -> Self {
        Self {
            service_name: service_name.into(),
            version: version.into(),
            probes,
        }
    }

    /// Retourne l'état de vivacité du processus (ne dépend pas de la base).
    #[must_use]
    pub fn liveness(&self) -> HealthResponse {
        HealthResponse {
            status: "ok".to_owned(),
            service: self.service_name.clone(),
            version: self.version.clone(),
        }
    }

    /// Exécute toutes les sondes enregistrées et retourne l'état de disponibilité global.
    pub async fn readiness(&self) -> ReadinessResponse {
        let mut checks = Vec::with_capacity(self.probes.len());
        let mut all_up = true;

        for probe in &self.probes {
            match probe.check().await {
                Ok(()) => checks.push(DependencyCheck {
                    name: probe.name().to_owned(),
                    status: "up".to_owned(),
                    detail: None,
                }),
                Err(err) => {
                    all_up = false;
                    checks.push(DependencyCheck {
                        name: probe.name().to_owned(),
                        status: "down".to_owned(),
                        detail: Some(err.to_string()),
                    });
                }
            }
        }

        ReadinessResponse {
            status: if all_up { "ready" } else { "degraded" }.to_owned(),
            service: self.service_name.clone(),
            version: self.version.clone(),
            checks,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunustock_domain::{BoxFuture, DomainError};

    struct FakeProbe {
        ok: bool,
    }

    impl ReadinessProbe for FakeProbe {
        fn name(&self) -> &'static str {
            "postgres"
        }

        fn check(&self) -> BoxFuture<'_, Result<(), DomainError>> {
            let ok = self.ok;
            Box::pin(async move {
                if ok {
                    Ok(())
                } else {
                    Err(DomainError::DependencyUnavailable {
                        dependency: "postgres",
                        reason: "connection refused".to_owned(),
                    })
                }
            })
        }
    }

    #[tokio::test]
    async fn liveness_and_readiness_when_healthy() {
        let svc = HealthService::new(
            "sunustock-api",
            "0.1.0",
            vec![Arc::new(FakeProbe { ok: true })],
        );
        let live = svc.liveness();
        assert_eq!(live.status, "ok");
        assert_eq!(live.service, "sunustock-api");

        let ready = svc.readiness().await;
        assert!(ready.is_ready());
        assert_eq!(ready.checks.len(), 1);
        assert_eq!(ready.checks[0].status, "up");
    }

    #[tokio::test]
    async fn readiness_reports_degraded_when_probe_fails() {
        let svc = HealthService::new(
            "sunustock-api",
            "0.1.0",
            vec![Arc::new(FakeProbe { ok: false })],
        );
        let ready = svc.readiness().await;
        assert!(!ready.is_ready());
        assert_eq!(ready.status, "degraded");
        assert_eq!(ready.checks[0].status, "down");
        assert!(ready.checks[0].detail.is_some());
    }
}
