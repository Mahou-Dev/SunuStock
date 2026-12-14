//! Tests d'intégration HTTP sur `/health`, `/ready`, `/api-docs/openapi.json` et `/swagger-ui`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{DateTime, Utc};
use http_body_util::BodyExt;
use std::sync::Arc;
use sunustock_api::{
    AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router, run_healthcheck,
};
use sunustock_application::{
    AlertListQuery, AlertPage, AlertRepository, AlertRuleRepository, AlertService,
    AnalyticsRepository, AnalyticsService, AppError, AuditCursor, AuditExportFilter,
    AuditListQuery, AuditLogRepository, AuditPage, AuditQueryRepository, AuditRecordView,
    AuditService, AuthService, CancelInventoryCommand, CancelPurchaseOrderCommand,
    CancelTransferCommand, CatalogService, CategoryRepository, ClaimedNotification,
    CreatePurchaseOrderCommand, CreateSaleCommand, CreateTransferCommand, DormantProductsQuery,
    FileStorage, HealthService, InventoryRepository, LoadedFile, MarginQuery,
    NewOutboxNotification, NewUserRecord, NotificationListQuery, NotificationOutboxRepository,
    NotificationPage, OpenInventoryCommand, PhotoProcessor, ProcessedPhoto, ProductListQuery,
    ProductPage, ProductRepository, ProductWithStock, PurchaseOrderListQuery, PurchaseOrderPage,
    PurchaseOrderRepository, PurchasingService, PurchasingUnitOfWork, RawDormantProductRow,
    RawMarginProjection, RawReorderDataset, RawSalesBucketRow, RawStockValueProjection,
    RawSummaryMetrics, RawTopProductRow, ReceivePurchaseOrderCommand, ReceiveTransferCommand,
    RecipientResolver, RecordAdjustmentCommand, RecordInventoryCountsCommand, RecordOutputCommand,
    RefreshRotationOutcome, RefreshTokenRepository, ReorderForecastQuery, ResolvedRecipient,
    RotateOrGraceCommand, SalesSeriesQuery, SettlePurchaseOrderCommand, StockLevelFilter,
    StockMovementPage, StockMovementQuery, StockRepository, StockScope, StockService,
    StockUnitOfWork, StockValueQuery, SummaryMetricsQuery, SupplierListQuery, SupplierPage,
    SupplierRepository, TopProductsQuery, TransferListFilter, TransferRepository,
    UnavailablePaymentStatusProvider, UpdatePurchaseOrderCommand, UserRepository,
    ValidateInventoryCommand, ValidatePurchaseOrderCommand, WarehouseAccessRepository,
};
use sunustock_domain::{
    AlertChannel, AlertId, AlertRule, AlertRuleId, AuditChainRow, AuditEvent, AuditEventId,
    Barcode, BoxFuture, Category, CategoryId, CategoryUsageCounts, DomainError, Email,
    InventorySessionId, NotificationId, Product, ProductId, PurchaseOrderId, ReadinessProbe,
    RefreshTokenRecord, Role, Supplier, SupplierId, TransferId, UserAccount, UserId, WarehouseId,
};
use sunustock_infrastructure::{Argon2PasswordHasher, JwtTokenService, SystemClock};
use sunustock_shared::{
    AlertDto, HealthResponse, InventorySessionDto, NotificationOutboxDto, PurchaseOrderDto,
    PurchaseOrderHistoryResponse, ReadinessResponse, SaleDto, StockLevelDto, StockMutationResponse,
    TransferDto,
};
use tokio::net::TcpListener;
use tower::ServiceExt;
use uuid::Uuid;

struct StubProbe {
    healthy: bool,
}

impl ReadinessProbe for StubProbe {
    fn name(&self) -> &'static str {
        "postgres"
    }

    fn check(&self) -> BoxFuture<'_, Result<(), DomainError>> {
        let healthy = self.healthy;
        Box::pin(async move {
            if healthy {
                Ok(())
            } else {
                Err(DomainError::DependencyUnavailable {
                    dependency: "postgres",
                    reason: "database unreachable".to_owned(),
                })
            }
        })
    }
}

struct NoopUsers;
impl UserRepository for NoopUsers {
    fn find_by_id(&self, _: UserId) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn find_by_email(&self, _: &Email) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn list_all(&self) -> BoxFuture<'_, Result<Vec<UserAccount>, AppError>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn count_active_admins(&self) -> BoxFuture<'_, Result<i64, AppError>> {
        Box::pin(async { Ok(0) })
    }
    fn create(
        &self,
        _: NewUserRecord,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<UserAccount, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn update_login_state(
        &self,
        _: UserId,
        _: i16,
        _: Option<DateTime<Utc>>,
        _: Option<DateTime<Utc>>,
        _: &[AuditEvent],
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn complete_login_success(
        &self,
        _: UserId,
        _: DateTime<Utc>,
        _: RefreshTokenRecord,
        _: &[AuditEvent],
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn update_password(
        &self,
        _: UserId,
        _: &str,
        _: bool,
        _: Option<DateTime<Utc>>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn update_role(
        &self,
        _: UserId,
        _: Role,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<UserAccount, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn update_active(
        &self,
        _: UserId,
        _: bool,
        _: Option<DateTime<Utc>>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<UserAccount, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
}

struct NoopTokens;
impl RefreshTokenRepository for NoopTokens {
    fn find_by_hash(&self, _: &str) -> BoxFuture<'_, Result<Option<RefreshTokenRecord>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn rotate(
        &self,
        _: Uuid,
        _: RefreshTokenRecord,
        _: DateTime<Utc>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn rotate_with_grace(
        &self,
        _: RotateOrGraceCommand,
    ) -> BoxFuture<'_, Result<RefreshRotationOutcome, AppError>> {
        Box::pin(async { Ok(RefreshRotationOutcome::Rotated) })
    }
    fn revoke_family(
        &self,
        _: Uuid,
        _: DateTime<Utc>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<u64, AppError>> {
        Box::pin(async { Ok(0) })
    }
    fn revoke_reuse_incident(
        &self,
        _: Uuid,
        _: UserId,
        _: DateTime<Utc>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<u64, AppError>> {
        Box::pin(async { Ok(0) })
    }
    fn revoke_all_for_user(
        &self,
        _: UserId,
        _: DateTime<Utc>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<u64, AppError>> {
        Box::pin(async { Ok(0) })
    }
}

struct NoopAudit;
impl AuditLogRepository for NoopAudit {
    fn append(&self, _: AuditEvent) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
}
impl AuditQueryRepository for NoopAudit {
    fn list(&self, _: &AuditListQuery) -> BoxFuture<'_, Result<AuditPage, AppError>> {
        Box::pin(async {
            Ok(AuditPage {
                items: vec![],
                next_cursor: None,
                has_more: false,
            })
        })
    }
    fn find_by_id(
        &self,
        _: AuditEventId,
    ) -> BoxFuture<'_, Result<Option<AuditRecordView>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn max_seq(&self) -> BoxFuture<'_, Result<Option<i64>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn fetch_hash_at_seq(&self, _: i64) -> BoxFuture<'_, Result<Option<String>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn fetch_chain_batch(
        &self,
        _: i64,
        _: Option<i64>,
        _: u32,
    ) -> BoxFuture<'_, Result<Vec<AuditChainRow>, AppError>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn recompute_v1_hash(&self, _: i64) -> BoxFuture<'_, Result<Option<String>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn fetch_export_batch(
        &self,
        _: &AuditExportFilter,
        _: Option<&AuditCursor>,
        _: u32,
    ) -> BoxFuture<'_, Result<Vec<AuditRecordView>, AppError>> {
        Box::pin(async { Ok(vec![]) })
    }
}

struct NoopCategories;
impl CategoryRepository for NoopCategories {
    fn find_by_id(&self, _: CategoryId) -> BoxFuture<'_, Result<Option<Category>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn list_active(&self) -> BoxFuture<'_, Result<Vec<Category>, AppError>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn create(&self, _: &Category, _: &AuditEvent) -> BoxFuture<'_, Result<Category, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn update(&self, _: &Category, _: &AuditEvent) -> BoxFuture<'_, Result<Category, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn usage_counts(&self, _: CategoryId) -> BoxFuture<'_, Result<CategoryUsageCounts, AppError>> {
        Box::pin(async { Ok(CategoryUsageCounts::default()) })
    }
    fn archive(
        &self,
        _: CategoryId,
        _: DateTime<Utc>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn delete_physically(
        &self,
        _: CategoryId,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
}

struct NoopProducts;
impl ProductRepository for NoopProducts {
    fn find_by_id(
        &self,
        _: ProductId,
        _: &StockScope,
    ) -> BoxFuture<'_, Result<Option<ProductWithStock>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn find_by_barcode(
        &self,
        _: &Barcode,
        _: &StockScope,
    ) -> BoxFuture<'_, Result<Option<ProductWithStock>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn list(&self, _: &ProductListQuery) -> BoxFuture<'_, Result<ProductPage, AppError>> {
        Box::pin(async {
            Ok(ProductPage {
                items: vec![],
                next_cursor: None,
                has_more: false,
            })
        })
    }
    fn create(
        &self,
        _: &Product,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn update(
        &self,
        _: &Product,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn set_archived(
        &self,
        _: ProductId,
        _: bool,
        _: Option<DateTime<Utc>>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn update_photo_key(
        &self,
        _: ProductId,
        _: Option<&str>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
}

struct NoopWarehouses;
impl WarehouseAccessRepository for NoopWarehouses {
    fn list_assigned_warehouses(
        &self,
        _: UserId,
    ) -> BoxFuture<'_, Result<Vec<WarehouseId>, AppError>> {
        Box::pin(async { Ok(vec![]) })
    }
}

struct NoopStorage;
impl FileStorage for NoopStorage {
    fn store(&self, _: &str, _: &[u8], _: &str) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn read(&self, _: &str) -> BoxFuture<'_, Result<Option<LoadedFile>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn delete(&self, _: &str) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn url(&self, product_id: ProductId) -> String {
        format!("/api/v1/products/{product_id}/photo")
    }
}

struct NoopPhotoProcessor;
impl PhotoProcessor for NoopPhotoProcessor {
    fn process(&self, _: &[u8]) -> Result<ProcessedPhoto, AppError> {
        Err(AppError::Internal("noop".to_owned()))
    }
}

struct NoopSuppliers;
impl SupplierRepository for NoopSuppliers {
    fn find_by_id(&self, _: SupplierId) -> BoxFuture<'_, Result<Option<Supplier>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn list(&self, _: &SupplierListQuery) -> BoxFuture<'_, Result<SupplierPage, AppError>> {
        Box::pin(async {
            Ok(SupplierPage {
                items: vec![],
                next_cursor: None,
                has_more: false,
            })
        })
    }
    fn create(&self, _: &Supplier, _: &AuditEvent) -> BoxFuture<'_, Result<Supplier, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn update(&self, _: &Supplier, _: &AuditEvent) -> BoxFuture<'_, Result<Supplier, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn has_history(&self, _: SupplierId) -> BoxFuture<'_, Result<bool, AppError>> {
        Box::pin(async { Ok(false) })
    }
    fn archive(
        &self,
        _: SupplierId,
        _: DateTime<Utc>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn delete_physically(
        &self,
        _: SupplierId,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
}

struct NoopPurchaseOrders;
impl PurchaseOrderRepository for NoopPurchaseOrders {
    fn find_detail_by_id(
        &self,
        _: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<Option<PurchaseOrderDto>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn list(
        &self,
        _: &PurchaseOrderListQuery,
    ) -> BoxFuture<'_, Result<PurchaseOrderPage, AppError>> {
        Box::pin(async {
            Ok(PurchaseOrderPage {
                items: vec![],
                next_cursor: None,
                has_more: false,
            })
        })
    }
    fn list_history(
        &self,
        _: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<Option<PurchaseOrderHistoryResponse>, AppError>> {
        Box::pin(async { Ok(None) })
    }
}

struct NoopPurchasingUow;
impl PurchasingUnitOfWork for NoopPurchasingUow {
    fn create_purchase_order(
        &self,
        _: CreatePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn update_purchase_order(
        &self,
        _: UpdatePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn validate_purchase_order(
        &self,
        _: ValidatePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn cancel_purchase_order(
        &self,
        _: CancelPurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn receive_purchase_order(
        &self,
        _: ReceivePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn settle_purchase_order(
        &self,
        _: SettlePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
}

struct NoopStockRepo;
impl StockRepository for NoopStockRepo {
    fn list_levels(
        &self,
        _: StockLevelFilter,
    ) -> BoxFuture<'_, Result<Vec<StockLevelDto>, AppError>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn list_movements(
        &self,
        _: StockMovementQuery,
    ) -> BoxFuture<'_, Result<StockMovementPage, AppError>> {
        Box::pin(async {
            Ok(StockMovementPage {
                items: vec![],
                next_cursor: None,
                has_more: false,
            })
        })
    }
}

struct NoopTransfers;
impl TransferRepository for NoopTransfers {
    fn list(&self, _: TransferListFilter) -> BoxFuture<'_, Result<Vec<TransferDto>, AppError>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn find_by_id(&self, _: TransferId) -> BoxFuture<'_, Result<Option<TransferDto>, AppError>> {
        Box::pin(async { Ok(None) })
    }
}

struct NoopInventories;
impl InventoryRepository for NoopInventories {
    fn find_by_id(
        &self,
        _: InventorySessionId,
    ) -> BoxFuture<'_, Result<Option<InventorySessionDto>, AppError>> {
        Box::pin(async { Ok(None) })
    }
}

struct NoopStockUow;
impl StockUnitOfWork for NoopStockUow {
    fn create_sale(&self, _: CreateSaleCommand) -> BoxFuture<'_, Result<SaleDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn record_output(
        &self,
        _: RecordOutputCommand,
    ) -> BoxFuture<'_, Result<StockMutationResponse, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn record_adjustment(
        &self,
        _: RecordAdjustmentCommand,
    ) -> BoxFuture<'_, Result<StockMutationResponse, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn create_transfer(
        &self,
        _: CreateTransferCommand,
    ) -> BoxFuture<'_, Result<TransferDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn receive_transfer(
        &self,
        _: ReceiveTransferCommand,
    ) -> BoxFuture<'_, Result<TransferDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn cancel_transfer(
        &self,
        _: CancelTransferCommand,
    ) -> BoxFuture<'_, Result<TransferDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn open_inventory(
        &self,
        _: OpenInventoryCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn record_inventory_counts(
        &self,
        _: RecordInventoryCountsCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn validate_inventory(
        &self,
        _: ValidateInventoryCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn cancel_inventory(
        &self,
        _: CancelInventoryCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
}

struct NoopAlertRules;
impl AlertRuleRepository for NoopAlertRules {
    fn list_all(&self) -> BoxFuture<'_, Result<Vec<AlertRule>, AppError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn find_by_id(&self, _: AlertRuleId) -> BoxFuture<'_, Result<Option<AlertRule>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn create(&self, _: &AlertRule, _: &AuditEvent) -> BoxFuture<'_, Result<AlertRule, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn update(&self, _: &AlertRule, _: &AuditEvent) -> BoxFuture<'_, Result<AlertRule, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn delete(&self, _: AlertRuleId, _: &AuditEvent) -> BoxFuture<'_, Result<bool, AppError>> {
        Box::pin(async { Ok(false) })
    }
}

struct NoopAlerts;
impl AlertRepository for NoopAlerts {
    fn list(&self, _: &AlertListQuery) -> BoxFuture<'_, Result<AlertPage, AppError>> {
        Box::pin(async {
            Ok(AlertPage {
                items: Vec::new(),
                next_cursor: None,
                has_more: false,
            })
        })
    }
    fn find_by_id(&self, _: AlertId) -> BoxFuture<'_, Result<Option<AlertDto>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn acknowledge(
        &self,
        _: AlertId,
        _: UserId,
        _: DateTime<Utc>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<AlertDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
}

struct NoopNotifications;
impl NotificationOutboxRepository for NoopNotifications {
    fn list(&self, _: &NotificationListQuery) -> BoxFuture<'_, Result<NotificationPage, AppError>> {
        Box::pin(async {
            Ok(NotificationPage {
                items: Vec::new(),
                next_cursor: None,
                has_more: false,
            })
        })
    }
    fn find_by_id(
        &self,
        _: NotificationId,
    ) -> BoxFuture<'_, Result<Option<NotificationOutboxDto>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn retry_failed(
        &self,
        _: NotificationId,
        _: DateTime<Utc>,
        _: &AuditEvent,
    ) -> BoxFuture<'_, Result<NotificationOutboxDto, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn recover_stale_processing(&self, _: DateTime<Utc>) -> BoxFuture<'_, Result<u64, AppError>> {
        Box::pin(async { Ok(0) })
    }
    fn claim_due_batch(
        &self,
        _: DateTime<Utc>,
        _: i64,
    ) -> BoxFuture<'_, Result<Vec<ClaimedNotification>, AppError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn count_sent_since(
        &self,
        _: AlertChannel,
        _: &str,
        _: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<u32, AppError>> {
        Box::pin(async { Ok(0) })
    }
    fn mark_sent(
        &self,
        _: NotificationId,
        _: DateTime<Utc>,
        _: Option<&[Uuid]>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn mark_merged_into_digest(
        &self,
        _: NotificationId,
        _: NotificationId,
        _: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn schedule_retry(
        &self,
        _: NotificationId,
        _: i16,
        _: DateTime<Utc>,
        _: &str,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn mark_failed(
        &self,
        _: NotificationId,
        _: i16,
        _: &str,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn mark_quota_exceeded_with_fallback(
        &self,
        _: NotificationId,
        _: &str,
        _: AlertChannel,
        _: Option<&NewOutboxNotification>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
}

struct NoopRecipients;
impl RecipientResolver for NoopRecipients {
    fn validate_recipient_users(
        &self,
        _: &[UserId],
    ) -> BoxFuture<'_, Result<Vec<ResolvedRecipient>, AppError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn resolve_for_warehouse(
        &self,
        _: WarehouseId,
        _: &[Role],
        _: &[UserId],
    ) -> BoxFuture<'_, Result<Vec<ResolvedRecipient>, AppError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

struct NoopAnalytics;
impl AnalyticsRepository for NoopAnalytics {
    fn fetch_stock_value(
        &self,
        _: &StockValueQuery,
    ) -> BoxFuture<'_, Result<RawStockValueProjection, AppError>> {
        Box::pin(async { Ok(RawStockValueProjection::default()) })
    }
    fn fetch_top_products(
        &self,
        _: &TopProductsQuery,
    ) -> BoxFuture<'_, Result<Vec<RawTopProductRow>, AppError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn fetch_sales_series(
        &self,
        _: &SalesSeriesQuery,
    ) -> BoxFuture<'_, Result<Vec<RawSalesBucketRow>, AppError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn fetch_margin_analysis(
        &self,
        _: &MarginQuery,
    ) -> BoxFuture<'_, Result<RawMarginProjection, AppError>> {
        Box::pin(async { Ok(RawMarginProjection::default()) })
    }
    fn fetch_dormant_products(
        &self,
        _: &DormantProductsQuery,
    ) -> BoxFuture<'_, Result<Vec<RawDormantProductRow>, AppError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn fetch_reorder_dataset(
        &self,
        _: &ReorderForecastQuery,
    ) -> BoxFuture<'_, Result<RawReorderDataset, AppError>> {
        Box::pin(async { Ok(RawReorderDataset::default()) })
    }
    fn fetch_summary_metrics(
        &self,
        _: &SummaryMetricsQuery,
    ) -> BoxFuture<'_, Result<RawSummaryMetrics, AppError>> {
        Box::pin(async { Ok(RawSummaryMetrics::default()) })
    }
}

fn test_router(db_healthy: bool) -> Result<axum::Router, AppError> {
    let probe = Arc::new(StubProbe {
        healthy: db_healthy,
    });
    let health = HealthService::new(SERVICE_NAME, SERVICE_VERSION, vec![probe]);
    let tokens = JwtTokenService::new("sunustock-test-jwt-secret-at-least-32-chars", 900, 604_800)?;
    let auth = AuthService::new(
        Arc::new(NoopUsers),
        Arc::new(NoopTokens),
        Arc::new(NoopAudit),
        Arc::new(Argon2PasswordHasher::owasp_default()),
        Arc::new(tokens),
        Arc::new(SystemClock),
    );
    let catalog = CatalogService::new(
        Arc::new(NoopCategories),
        Arc::new(NoopProducts),
        Arc::new(NoopWarehouses),
        Arc::new(NoopStorage),
        Arc::new(NoopPhotoProcessor),
        Arc::new(SystemClock),
    );
    let purchasing = PurchasingService::new(
        Arc::new(NoopSuppliers),
        Arc::new(NoopPurchaseOrders),
        Arc::new(NoopPurchasingUow),
        Arc::new(UnavailablePaymentStatusProvider),
        Arc::new(SystemClock),
    );
    let stock = StockService::new(
        Arc::new(NoopStockRepo),
        Arc::new(NoopTransfers),
        Arc::new(NoopInventories),
        Arc::new(NoopStockUow),
        Arc::new(NoopWarehouses),
        Arc::new(SystemClock),
    );
    let audit = AuditService::new(
        Arc::new(NoopAudit),
        Arc::new(NoopAudit),
        Arc::new(SystemClock),
    );
    let alerts = AlertService::new(
        Arc::new(NoopAlertRules),
        Arc::new(NoopAlerts),
        Arc::new(NoopNotifications),
        Arc::new(NoopRecipients),
        Arc::new(NoopWarehouses),
        Arc::new(SystemClock),
    );
    let analytics = AnalyticsService::new(
        Arc::new(NoopAnalytics),
        Arc::new(NoopWarehouses),
        Arc::new(SystemClock),
    );
    Ok(build_router(AppState::new(
        health,
        auth,
        catalog,
        purchasing,
        stock,
        audit,
        alerts,
        analytics,
        SecurityHttpConfig::default(),
    )))
}

#[tokio::test]
async fn health_endpoint_returns_200_json_with_security_headers()
-> Result<(), Box<dyn std::error::Error>> {
    let app = test_router(true)?;
    let response = app
        .oneshot(Request::builder().uri("/health").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        response
            .headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        response
            .headers()
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("strict-origin-when-cross-origin")
    );
    assert_eq!(
        response
            .headers()
            .get("permissions-policy")
            .and_then(|v| v.to_str().ok()),
        Some("camera=(self), microphone=(), geolocation=()")
    );
    let csp = response
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(csp.contains("'wasm-unsafe-eval'"));
    assert!(!csp.contains("'unsafe-inline'"));

    let body = response.into_body().collect().await?.to_bytes();
    let payload: HealthResponse = serde_json::from_slice(&body)?;
    assert_eq!(payload.status, "ok");
    assert_eq!(payload.service, SERVICE_NAME);
    assert_eq!(payload.version, SERVICE_VERSION);
    Ok(())
}

#[tokio::test]
async fn ready_endpoint_returns_200_when_dependencies_are_up()
-> Result<(), Box<dyn std::error::Error>> {
    let app = test_router(true)?;
    let response = app
        .oneshot(Request::builder().uri("/ready").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await?.to_bytes();
    let payload: ReadinessResponse = serde_json::from_slice(&body)?;
    assert!(payload.is_ready());
    assert_eq!(payload.checks.len(), 1);
    assert_eq!(payload.checks[0].name, "postgres");
    assert_eq!(payload.checks[0].status, "up");
    Ok(())
}

#[tokio::test]
async fn ready_endpoint_returns_503_when_dependency_is_down()
-> Result<(), Box<dyn std::error::Error>> {
    let app = test_router(false)?;
    let response = app
        .oneshot(Request::builder().uri("/ready").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response.into_body().collect().await?.to_bytes();
    let payload: ReadinessResponse = serde_json::from_slice(&body)?;
    assert!(!payload.is_ready());
    assert_eq!(payload.status, "degraded");
    assert_eq!(payload.checks[0].status, "down");
    Ok(())
}

#[tokio::test]
async fn openapi_and_swagger_ui_document_auth_and_bearer_scheme()
-> Result<(), Box<dyn std::error::Error>> {
    let app = test_router(true)?;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api-docs/openapi.json")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await?.to_bytes();
    let doc: serde_json::Value = serde_json::from_slice(&body)?;
    assert!(doc["paths"]["/health"].is_object());
    assert!(doc["paths"]["/ready"].is_object());
    assert!(doc["paths"]["/api/v1/auth/login"].is_object());
    assert!(doc["paths"]["/api/v1/users"].is_object());
    assert!(doc["paths"]["/api/v1/categories"].is_object());
    assert!(doc["paths"]["/api/v1/products"].is_object());
    assert!(doc["paths"]["/api/v1/products/by-barcode/{code}"].is_object());
    assert!(doc["paths"]["/api/v1/products/{id}/photo"].is_object());
    assert!(doc["paths"]["/api/v1/suppliers"].is_object());
    assert!(doc["paths"]["/api/v1/suppliers/{id}"].is_object());
    assert!(doc["paths"]["/api/v1/purchase-orders"].is_object());
    assert!(doc["paths"]["/api/v1/purchase-orders/{id}"].is_object());
    assert!(doc["paths"]["/api/v1/purchase-orders/{id}/validate"].is_object());
    assert!(doc["paths"]["/api/v1/purchase-orders/{id}/cancel"].is_object());
    assert!(doc["paths"]["/api/v1/purchase-orders/{id}/receive"].is_object());
    assert!(doc["paths"]["/api/v1/purchase-orders/{id}/settle"].is_object());
    assert!(doc["paths"]["/api/v1/purchase-orders/{id}/history"].is_object());
    assert!(doc["paths"]["/api/v1/audit"].is_object());
    assert!(doc["paths"]["/api/v1/audit/{id}"].is_object());
    assert!(doc["paths"]["/api/v1/audit/verify"].is_object());
    assert!(doc["paths"]["/api/v1/audit/export.csv"].is_object());
    assert!(doc["paths"]["/api/v1/alerts"].is_object());
    assert!(doc["paths"]["/api/v1/alerts/{id}"].is_object());
    assert!(doc["paths"]["/api/v1/alerts/{id}/acknowledge"].is_object());
    assert!(doc["paths"]["/api/v1/alert-rules"].is_object());
    assert!(doc["paths"]["/api/v1/alert-rules/{id}"].is_object());
    assert!(doc["paths"]["/api/v1/notifications"].is_object());
    assert!(doc["paths"]["/api/v1/notifications/{id}/retry"].is_object());
    assert!(doc["paths"]["/api/v1/analytics/stock-value"].is_object());
    assert!(doc["paths"]["/api/v1/analytics/top-products"].is_object());
    assert!(doc["paths"]["/api/v1/analytics/sales"].is_object());
    assert!(doc["paths"]["/api/v1/analytics/margin"].is_object());
    assert!(doc["paths"]["/api/v1/analytics/trends"].is_object());
    assert!(doc["paths"]["/api/v1/analytics/dormant-products"].is_object());
    assert!(doc["paths"]["/api/v1/analytics/reorder-forecast"].is_object());
    assert!(doc["paths"]["/api/v1/analytics/summary"].is_object());
    assert_eq!(
        doc["components"]["securitySchemes"]["bearer_auth"]["scheme"],
        "bearer"
    );

    let swagger_resp = test_router(true)?
        .oneshot(Request::builder().uri("/swagger-ui/").body(Body::empty())?)
        .await?;
    assert_eq!(swagger_resp.status(), StatusCode::OK);
    Ok(())
}

#[tokio::test]
async fn builtin_healthcheck_succeeds_against_live_listener()
-> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let app = test_router(true)?;

    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let result = tokio::task::spawn_blocking(move || run_healthcheck(port)).await?;
    server_task.abort();

    assert!(result.is_ok(), "healthcheck devrait réussir: {result:?}");
    Ok(())
}
