//! Adaptateur HTTP entrant (`Axum`), sécurité RBAC, rate-limiting et contrat `OpenAPI` (`utoipa`) de `SunuStock`.

pub mod alert_handlers;
pub mod analytics_handlers;
pub mod audit_handlers;
pub mod catalog_handlers;
pub mod error;
pub mod extractors;
pub mod handlers;
pub mod payment_handlers;
pub mod purchasing_handlers;
pub mod report_handlers;
pub mod stock_handlers;
pub mod tls_server;

pub use error::ApiError;
pub use extractors::{
    AdminOnly, ApiJson, ApiMultipart, ApiPath, ApiQuery, AuthUser, ClientContext, ManagerOrAdmin,
    OptionalApiJson, PermAlertBannerRead, PermAlertManage, PermAnalyticsDashboardRead,
    PermAuditLogRead, PermCatalogArchive, PermCatalogRead, PermCatalogWrite,
    PermNotificationsManage, PermOwnSalesSummaryRead, PermPurchaseOrderRead,
    PermPurchaseOrderReceive, PermPurchaseOrderWrite, PermReportsExport, PermSaleCreate,
    PermStockLossAndAdjustment, PermStockMovementsRead, PermStockRead, PermStockTransfer,
    PermSupplierPaymentManage, PermSupplierPaymentRead, PermSupplierRead, PermSupplierWrite,
    PermUsersManage, PermissionRequirement, RequirePermission, RequireRole, RoleRequirement,
};
pub use tls_server::serve_tls;

use axum::extract::{ConnectInfo, DefaultBodyLimit, State};
use axum::http::{HeaderName, HeaderValue, Method, Request, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;
use sunustock_application::{
    AlertService, AnalyticsService, AppError, AuditService, AuthService, CatalogService,
    HealthService, PurchasingService, ReportService, StockService, SupplierPaymentService,
};
use sunustock_infrastructure::{AppConfig, AppEnv};
use sunustock_shared::{
    AlertDto, AlertListResponse, AlertRuleDto, AlertRuleListResponse, AnalyticsReportQueryDto,
    AnalyticsSummaryResponse, AuditAnomalyDto, AuditEntryDetailDto, AuditEntrySummaryDto,
    AuditFieldDiffDto, AuditListResponse, AuditVerifyResponse, AuthTokensResponse,
    BatchAllocationDto, CancelInventoryRequest, CancelPurchaseOrderRequest, CancelTransferRequest,
    CategoryDeletionResponse, CategoryDto, CategoryMarginDto, CategoryTreeNodeDto,
    CategoryTreeResponse, ChangePasswordRequest, CreateAlertRuleRequest, CreateCategoryRequest,
    CreateInventorySessionRequest, CreateProductRequest, CreatePurchaseOrderRequest,
    CreateSaleRequest, CreateSupplierRequest, CreateTransferRequest, CreateUserRequest,
    DependencyCheck, DisputePaymentRequest, DormantProductItemDto, DormantProductsResponse,
    FieldValidationError, GoodsReceiptDto, HealthResponse, InitiatePaymentRequest,
    InventoryCountLineDto, InventoryCountLineInput, InventoryReportQueryDto, InventorySessionDto,
    LoginRequest, LogoutRequest, MarginAnalyticsResponse, MarginSeriesPointDto, MeResponse,
    NotificationListResponse, NotificationOutboxDto, PaymentHistoryResponse,
    PaymentReconcileResultDto, PaymentStatusHistoryEntryDto, PhotoUploadForm, ProblemDetails,
    ProductDto, ProductListResponse, ProductPhotoResponse, ProductsReportQueryDto,
    PurchaseOrderDto, PurchaseOrderHistoryItemDto, PurchaseOrderHistoryResponse,
    PurchaseOrderLineDto, PurchaseOrderLineInput, PurchaseOrderListResponse,
    PurchaseOrderPaymentsResponse, PurchaseOrderSummaryDto, PurchaseOrdersReportQueryDto,
    ReadinessResponse, ReceiveLineInput, ReceivePurchaseOrderRequest, ReceiveTransferRequest,
    RecordInventoryCountsRequest, RecordStockAdjustmentRequest, RecordStockOutputRequest,
    RefreshRequest, ReorderForecastItemDto, ReorderForecastResponse, ResetPasswordRequest,
    ResolveDisputeRequest, SaleDto, SaleLineDto, SaleLineInput, SalesAnalyticsResponse,
    SalesSeriesPointDto, SalesTrendsResponse, SettlePurchaseOrderRequest, StockBatchLevelDto,
    StockLevelDto, StockLevelListResponse, StockMovementDto, StockMovementListResponse,
    StockMovementsReportQueryDto, StockMutationResponse, StockValueCategoryDto, StockValueResponse,
    StockValueWarehouseDto, SupplierDeletionResponse, SupplierDto, SupplierListResponse,
    SupplierPaymentDto, TopProductItemDto, TopProductsResponse, TransferDto, TransferLineDto,
    TransferLineInput, TransferListResponse, TrendPointDto, UpdateAlertRuleRequest,
    UpdateCategoryRequest, UpdateProductRequest, UpdatePurchaseOrderRequest, UpdateSupplierRequest,
    UpdateUserRoleRequest, UpdateUserStatusRequest, UserDto, UserListResponse,
    ValidateInventoryRequest, ValidatePurchaseOrderRequest, WaveWebhookAckResponse,
    WaveWebhookPayloadDataDto, WaveWebhookPayloadDto,
};
use tower_governor::GovernorLayer;
use tower_governor::errors::GovernorError;
use tower_governor::governor::GovernorConfigBuilder;
use tower_governor::key_extractor::KeyExtractor;
use tower_http::cors::CorsLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_swagger_ui::SwaggerUi;

/// Nom du service exposé sur les endpoints de santé et dans `OpenAPI`.
pub const SERVICE_NAME: &str = "sunustock-api";

/// Version issue de `Cargo.toml`.
pub const SERVICE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Enregistre le schéma `BearerAuth` JWT dans la spécification `OpenAPI`.
struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearer_auth",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .bearer_format("JWT")
                        .description(Some("Jeton d'accès JWT obtenu via POST /api/v1/auth/login"))
                        .build(),
                ),
            );
            components.add_security_scheme(
                "wave_signature",
                SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                    "Wave-Signature",
                    "Signature HMAC-SHA256 Wave au format `t=<unix_ts>,v1=<hex_hmac>` calculée sur `timestamp_ascii || raw_body_bytes`",
                ))),
            );
        }
    }
}

/// Spécification `OpenAPI` générée automatiquement via `utoipa` et servie sur `/swagger-ui`.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "SunuStock API",
        version = "0.1.0",
        description = "API de gestion intelligente des stocks SunuStock (quincailleries, pharmacies et épiceries de Ziguinchor)."
    ),
    modifiers(&SecurityAddon),
    paths(
        health_handler,
        ready_handler,
        handlers::login_handler,
        handlers::refresh_handler,
        handlers::logout_handler,
        handlers::me_handler,
        handlers::change_password_handler,
        handlers::list_users_handler,
        handlers::create_user_handler,
        handlers::get_user_handler,
        handlers::update_user_role_handler,
        handlers::update_user_status_handler,
        handlers::reset_user_password_handler,
        catalog_handlers::list_categories_handler,
        catalog_handlers::create_category_handler,
        catalog_handlers::get_category_handler,
        catalog_handlers::update_category_handler,
        catalog_handlers::delete_category_handler,
        catalog_handlers::list_products_handler,
        catalog_handlers::create_product_handler,
        catalog_handlers::get_product_handler,
        catalog_handlers::get_product_by_barcode_handler,
        catalog_handlers::update_product_handler,
        catalog_handlers::archive_product_handler,
        catalog_handlers::restore_product_handler,
        catalog_handlers::upload_product_photo_handler,
        catalog_handlers::get_product_photo_handler,
        catalog_handlers::delete_product_photo_handler,
        purchasing_handlers::list_suppliers_handler,
        purchasing_handlers::create_supplier_handler,
        purchasing_handlers::get_supplier_handler,
        purchasing_handlers::update_supplier_handler,
        purchasing_handlers::delete_supplier_handler,
        purchasing_handlers::list_purchase_orders_handler,
        purchasing_handlers::create_purchase_order_handler,
        purchasing_handlers::get_purchase_order_handler,
        purchasing_handlers::update_purchase_order_handler,
        purchasing_handlers::validate_purchase_order_handler,
        purchasing_handlers::cancel_purchase_order_handler,
        purchasing_handlers::receive_purchase_order_handler,
        purchasing_handlers::settle_purchase_order_handler,
        purchasing_handlers::get_purchase_order_history_handler,
        stock_handlers::create_sale_handler,
        stock_handlers::record_stock_output_handler,
        stock_handlers::record_stock_adjustment_handler,
        stock_handlers::list_stock_levels_handler,
        stock_handlers::list_stock_movements_handler,
        stock_handlers::list_transfers_handler,
        stock_handlers::create_transfer_handler,
        stock_handlers::receive_transfer_handler,
        stock_handlers::cancel_transfer_handler,
        stock_handlers::create_inventory_handler,
        stock_handlers::record_inventory_counts_handler,
        stock_handlers::validate_inventory_handler,
        stock_handlers::cancel_inventory_handler,
        stock_handlers::get_inventory_handler,
        audit_handlers::list_audit_events_handler,
        audit_handlers::get_audit_event_detail_handler,
        audit_handlers::verify_audit_chain_handler,
        audit_handlers::export_audit_csv_handler,
        alert_handlers::list_alerts_handler,
        alert_handlers::get_alert_handler,
        alert_handlers::acknowledge_alert_handler,
        alert_handlers::list_alert_rules_handler,
        alert_handlers::create_alert_rule_handler,
        alert_handlers::update_alert_rule_handler,
        alert_handlers::delete_alert_rule_handler,
        alert_handlers::list_notifications_handler,
        alert_handlers::retry_notification_handler,
        analytics_handlers::stock_value_handler,
        analytics_handlers::top_products_handler,
        analytics_handlers::sales_analytics_handler,
        analytics_handlers::margin_analytics_handler,
        analytics_handlers::trends_analytics_handler,
        analytics_handlers::dormant_products_handler,
        analytics_handlers::reorder_forecast_handler,
        analytics_handlers::analytics_summary_handler,
        report_handlers::export_inventory_pdf_handler,
        report_handlers::export_inventory_xlsx_handler,
        report_handlers::export_purchase_order_pdf_handler,
        report_handlers::export_products_xlsx_handler,
        report_handlers::export_stock_movements_xlsx_handler,
        report_handlers::export_purchase_orders_xlsx_handler,
        report_handlers::export_analytics_xlsx_handler,
        payment_handlers::initiate_payment_handler,
        payment_handlers::list_purchase_order_payments_handler,
        payment_handlers::get_payment_handler,
        payment_handlers::get_payment_history_handler,
        payment_handlers::open_dispute_handler,
        payment_handlers::resolve_dispute_handler,
        payment_handlers::reconcile_payment_handler,
        payment_handlers::wave_webhook_handler,
    ),
    components(schemas(
        HealthResponse,
        ReadinessResponse,
        DependencyCheck,
        ProblemDetails,
        FieldValidationError,
        LoginRequest,
        AuthTokensResponse,
        RefreshRequest,
        LogoutRequest,
        ChangePasswordRequest,
        MeResponse,
        UserDto,
        UserListResponse,
        CreateUserRequest,
        UpdateUserRoleRequest,
        UpdateUserStatusRequest,
        ResetPasswordRequest,
        CategoryDto,
        CategoryTreeNodeDto,
        CategoryTreeResponse,
        CreateCategoryRequest,
        UpdateCategoryRequest,
        CategoryDeletionResponse,
        ProductDto,
        CreateProductRequest,
        UpdateProductRequest,
        ProductListResponse,
        ProductPhotoResponse,
        PhotoUploadForm,
        SupplierDto,
        CreateSupplierRequest,
        UpdateSupplierRequest,
        SupplierDeletionResponse,
        SupplierListResponse,
        PurchaseOrderLineInput,
        CreatePurchaseOrderRequest,
        UpdatePurchaseOrderRequest,
        ValidatePurchaseOrderRequest,
        CancelPurchaseOrderRequest,
        ReceiveLineInput,
        ReceivePurchaseOrderRequest,
        SettlePurchaseOrderRequest,
        PurchaseOrderLineDto,
        GoodsReceiptDto,
        PurchaseOrderDto,
        PurchaseOrderSummaryDto,
        PurchaseOrderListResponse,
        PurchaseOrderHistoryItemDto,
        PurchaseOrderHistoryResponse,
        SaleLineInput,
        CreateSaleRequest,
        BatchAllocationDto,
        SaleLineDto,
        SaleDto,
        RecordStockOutputRequest,
        RecordStockAdjustmentRequest,
        StockMutationResponse,
        StockBatchLevelDto,
        StockLevelDto,
        StockLevelListResponse,
        StockMovementDto,
        StockMovementListResponse,
        TransferLineInput,
        CreateTransferRequest,
        ReceiveTransferRequest,
        CancelTransferRequest,
        TransferLineDto,
        TransferDto,
        TransferListResponse,
        CreateInventorySessionRequest,
        InventoryCountLineInput,
        RecordInventoryCountsRequest,
        ValidateInventoryRequest,
        CancelInventoryRequest,
        InventoryCountLineDto,
        InventorySessionDto,
        AuditEntrySummaryDto,
        AuditListResponse,
        AuditFieldDiffDto,
        AuditEntryDetailDto,
        AuditAnomalyDto,
        AuditVerifyResponse,
        AlertDto,
        AlertListResponse,
        AlertRuleDto,
        AlertRuleListResponse,
        CreateAlertRuleRequest,
        UpdateAlertRuleRequest,
        NotificationOutboxDto,
        NotificationListResponse,
        StockValueWarehouseDto,
        StockValueCategoryDto,
        StockValueResponse,
        TopProductItemDto,
        TopProductsResponse,
        SalesSeriesPointDto,
        SalesAnalyticsResponse,
        MarginSeriesPointDto,
        CategoryMarginDto,
        MarginAnalyticsResponse,
        TrendPointDto,
        SalesTrendsResponse,
        DormantProductItemDto,
        DormantProductsResponse,
        ReorderForecastItemDto,
        ReorderForecastResponse,
        AnalyticsSummaryResponse,
        InventoryReportQueryDto,
        ProductsReportQueryDto,
        StockMovementsReportQueryDto,
        PurchaseOrdersReportQueryDto,
        AnalyticsReportQueryDto,
        InitiatePaymentRequest,
        DisputePaymentRequest,
        ResolveDisputeRequest,
        SupplierPaymentDto,
        PurchaseOrderPaymentsResponse,
        PaymentStatusHistoryEntryDto,
        PaymentHistoryResponse,
        PaymentReconcileResultDto,
        WaveWebhookPayloadDataDto,
        WaveWebhookPayloadDto,
        WaveWebhookAckResponse,
    )),
    tags(
        (name = "health", description = "Sondes de vivacité et de disponibilité"),
        (name = "auth", description = "Authentification JWT, rotation de refresh tokens et gestion de session"),
        (name = "users", description = "Administration des comptes utilisateurs et rôles RBAC (Administrateur uniquement)"),
        (name = "categories", description = "Hiérarchie Familles / Sous-familles du catalogue (profondeur max 2 niveaux)"),
        (name = "products", description = "Catalogue produits, recherche plein texte pg_trgm/unaccent, pagination keyset et photos"),
        (name = "suppliers", description = "Référentiel des fournisseurs (CRUD, recherche pg_trgm, archivage conditionnel)"),
        (name = "purchase-orders", description = "Bons de commande fournisseurs, machine à états stricte, réceptions atomiques et recalcul CUMP"),
        (name = "stock", description = "Moteur de stock, ventes comptoir FEFO, casse/vol, ajustements, niveaux multi-dépôts et grand livre"),
        (name = "transfers", description = "Transferts inter-dépôts en transit, réception et annulation avec conservation de lots"),
        (name = "inventories", description = "Sessions d'inventaire physique, saisie des comptages, écarts valorisés au CUMP et validation atomique"),
        (name = "audit", description = "Piste d'audit immuable chaînée SHA-256, vérification d'intégrité et export CSV streaming (Administrateur uniquement)"),
        (name = "alerts", description = "Alertes automatiques de stock bas, rupture et péremption de lots (FEFO / Africa/Dakar)"),
        (name = "alert-rules", description = "Règles de seuils et de péremption, canaux et destinataires validés"),
        (name = "notifications", description = "File persistée d'expédition Email/SMS, suivi des quotas journaliers et relance manuelle (Administrateur uniquement)"),
        (name = "analytics", description = "Indicateurs temps réel, valorisation CUMP, marge brute HT, tendances MA7/MA30, prévisions de réapprovisionnement et exports CSV"),
        (name = "reports", description = "Exports comptables et documentaires PDF (printpdf + DroidSans) et Excel (.xlsx constant_memory)"),
        (name = "payments", description = "Règlements fournisseurs Wave (simulation / sandbox), paiements partiels, litiges, arbitrages et réconciliation (EP-06)"),
        (name = "webhooks", description = "Webhooks entrants signés HMAC-SHA256 (Wave-Signature, anti-rejeu temporel, plafond 64 Kio)")
    )
)]
pub struct ApiDoc;

/// Paramètres HTTP de sécurité injectés dans le routeur Axum.
#[derive(Debug, Clone)]
pub struct SecurityHttpConfig {
    /// Origines CORS explicitement autorisées.
    pub cors_allowed_origins: Vec<String>,
    /// Cadence de recharge du rate-limiter `/api/v1/auth/*` (secondes par jeton ou requêtes/sec).
    pub auth_rate_limit_per_second: u64,
    /// Rafale maximale autorisée par IP sur `/api/v1/auth/*`.
    pub auth_rate_limit_burst: u32,
    /// Durée du cookie refresh token en secondes.
    pub refresh_ttl_seconds: u64,
    /// Active l'attribut `Secure` sur le cookie `HttpOnly` (vrai en production).
    pub secure_cookies: bool,
}

impl SecurityHttpConfig {
    /// Dérive la configuration HTTP de sécurité depuis `AppConfig`.
    #[must_use]
    pub fn from_app_config(config: &AppConfig) -> Self {
        Self {
            cors_allowed_origins: config.cors_allowed_origins.clone(),
            auth_rate_limit_per_second: config.auth_rate_limit_per_second,
            auth_rate_limit_burst: config.auth_rate_limit_burst,
            refresh_ttl_seconds: config.jwt_refresh_ttl_seconds,
            secure_cookies: config.app_env == AppEnv::Production || config.tls_cert_path.is_some(),
        }
    }
}

impl Default for SecurityHttpConfig {
    fn default() -> Self {
        Self {
            cors_allowed_origins: vec!["http://localhost:8081".to_owned()],
            auth_rate_limit_per_second: 2,
            auth_rate_limit_burst: 10,
            refresh_ttl_seconds: 604_800,
            secure_cookies: false,
        }
    }
}

/// État applicatif partagé par tous les handlers Axum.
#[derive(Clone)]
pub struct AppState {
    health: HealthService,
    auth: AuthService,
    catalog: CatalogService,
    purchasing: PurchasingService,
    stock: StockService,
    audit: AuditService,
    alerts: AlertService,
    analytics: AnalyticsService,
    reports: Option<ReportService>,
    payments: Option<SupplierPaymentService>,
    webhook_rate_limit_per_second: u64,
    webhook_rate_limit_burst: u32,
    security: SecurityHttpConfig,
}

impl AppState {
    /// Construit l'état HTTP complet.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        health: HealthService,
        auth: AuthService,
        catalog: CatalogService,
        purchasing: PurchasingService,
        stock: StockService,
        audit: AuditService,
        alerts: AlertService,
        analytics: AnalyticsService,
        security: SecurityHttpConfig,
    ) -> Self {
        Self {
            health,
            auth,
            catalog,
            purchasing,
            stock,
            audit,
            alerts,
            analytics,
            reports: None,
            payments: None,
            webhook_rate_limit_per_second: 10,
            webhook_rate_limit_burst: 30,
            security,
        }
    }

    /// Attache le service de génération de rapports PDF et Excel (`.xlsx`).
    #[must_use]
    pub fn with_reports(mut self, reports: ReportService) -> Self {
        self.reports = Some(reports);
        self
    }

    /// Attache le service de règlements fournisseurs Wave (`EP-06`).
    #[must_use]
    pub fn with_payments(mut self, payments: SupplierPaymentService) -> Self {
        self.payments = Some(payments);
        self
    }

    /// Personnalise le rate-limiter dédié à `POST /api/v1/webhooks/wave`.
    #[must_use]
    pub const fn with_webhook_rate_limit(mut self, per_second: u64, burst: u32) -> Self {
        self.webhook_rate_limit_per_second = if per_second == 0 { 1 } else { per_second };
        self.webhook_rate_limit_burst = if burst == 0 { 1 } else { burst };
        self
    }

    /// Accès au service d'authentification et de gestion utilisateurs.
    #[must_use]
    pub const fn auth(&self) -> &AuthService {
        &self.auth
    }

    /// Accès au service métier Catalogue (catégories, produits, photos).
    #[must_use]
    pub const fn catalog(&self) -> &CatalogService {
        &self.catalog
    }

    /// Accès au service métier Approvisionnement (fournisseurs, bons de commande, réceptions).
    #[must_use]
    pub const fn purchasing(&self) -> &PurchasingService {
        &self.purchasing
    }

    /// Accès au service métier Stock, Ventes, Transferts et Inventaires.
    #[must_use]
    pub const fn stock(&self) -> &StockService {
        &self.stock
    }

    /// Accès au service d'audit, de vérification d'intégrité et d'export CSV.
    #[must_use]
    pub const fn audit(&self) -> &AuditService {
        &self.audit
    }

    /// Accès au service d'alertes, règles de seuils/péremption et file de notifications.
    #[must_use]
    pub const fn alerts(&self) -> &AlertService {
        &self.alerts
    }

    /// Accès au service analytique, tableaux de bord et prévisions de réapprovisionnement.
    #[must_use]
    pub const fn analytics(&self) -> &AnalyticsService {
        &self.analytics
    }

    /// Accès au service d'exports PDF et Excel (`.xlsx`).
    pub fn reports(&self) -> Result<&ReportService, ApiError> {
        self.reports.as_ref().ok_or_else(|| {
            ApiError::from(AppError::Internal(
                "service de génération de rapports non configuré".to_owned(),
            ))
        })
    }

    /// Accès au service de règlements fournisseurs Wave (`EP-06`).
    pub fn payments(&self) -> Result<&SupplierPaymentService, ApiError> {
        self.payments.as_ref().ok_or_else(|| {
            ApiError::from(AppError::Internal(
                "service de paiements fournisseurs non configuré".to_owned(),
            ))
        })
    }

    /// Durée de vie du refresh token en secondes.
    #[must_use]
    pub const fn refresh_ttl_seconds(&self) -> u64 {
        self.security.refresh_ttl_seconds
    }

    /// Indique si les cookies doivent porter l'attribut `Secure`.
    #[must_use]
    pub const fn secure_cookies(&self) -> bool {
        self.security.secure_cookies
    }
}

/// Extracteur d'IP client pour `tower_governor` (compatible TCP réel, reverse-proxy et `oneshot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClientIpKeyExtractor;

impl KeyExtractor for ClientIpKeyExtractor {
    type Key = IpAddr;

    fn extract<T>(&self, req: &Request<T>) -> Result<Self::Key, GovernorError> {
        if let Some(xff) = req
            .headers()
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            && let Some(first) = xff.split(',').next().map(str::trim)
            && let Ok(ip) = first.parse::<IpAddr>()
        {
            return Ok(ip);
        }

        if let Some(real_ip) = req
            .headers()
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            && let Ok(ip) = real_ip.parse::<IpAddr>()
        {
            return Ok(ip);
        }

        if let Some(ConnectInfo(addr)) = req.extensions().get::<ConnectInfo<SocketAddr>>() {
            return Ok(addr.ip());
        }

        Ok(IpAddr::V4(Ipv4Addr::LOCALHOST))
    }
}

fn build_cors_layer(allowed_origins: &[String]) -> CorsLayer {
    let origins: Vec<HeaderValue> = allowed_origins
        .iter()
        .filter_map(|origin| HeaderValue::from_str(origin).ok())
        .collect();

    CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::ACCEPT,
            HeaderName::from_static("idempotency-key"),
        ])
        .expose_headers([
            header::RETRY_AFTER,
            header::ETAG,
            header::CONTENT_DISPOSITION,
            HeaderName::from_static("x-request-id"),
        ])
        .allow_credentials(true)
}

#[allow(clippy::unused_async)]
async fn not_found_fallback() -> ApiError {
    ApiError::not_found("Route introuvable.")
}

#[allow(clippy::unused_async)]
async fn method_not_allowed_fallback() -> ApiError {
    ApiError::method_not_allowed()
}

fn with_problem_fallbacks(router: Router<AppState>) -> Router<AppState> {
    router
        .fallback(not_found_fallback)
        .method_not_allowed_fallback(method_not_allowed_fallback)
}

fn rate_limit_error_response(err: &GovernorError) -> axum::response::Response {
    let wait = match err {
        GovernorError::TooManyRequests { wait_time, .. } => {
            u32::try_from((*wait_time).max(1)).unwrap_or(60)
        }
        GovernorError::UnableToExtractKey | GovernorError::Other { .. } => 1,
    };
    ApiError::too_many_requests_with_retry_after(wait).into_response()
}

fn build_catalog_routes() -> (Router<AppState>, Router<AppState>) {
    let category_routes = Router::new()
        .route(
            "/",
            get(catalog_handlers::list_categories_handler)
                .post(catalog_handlers::create_category_handler),
        )
        .route(
            "/{id}",
            get(catalog_handlers::get_category_handler)
                .patch(catalog_handlers::update_category_handler)
                .delete(catalog_handlers::delete_category_handler),
        );

    // Plafond HTTP 8 Mio sur l'upload photo afin que notre handler multipart streaming renvoie
    // un 413 RFC 7807 précis dès que le fichier dépasse 2 Mio tout en bloquant les corps abusifs.
    let product_photo_upload_route = Router::new()
        .route(
            "/{id}/photo",
            put(catalog_handlers::upload_product_photo_handler)
                .get(catalog_handlers::get_product_photo_handler)
                .delete(catalog_handlers::delete_product_photo_handler),
        )
        .layer(DefaultBodyLimit::max(8 * 1024 * 1024));

    let product_routes = Router::new()
        .route(
            "/",
            get(catalog_handlers::list_products_handler)
                .post(catalog_handlers::create_product_handler),
        )
        .route(
            "/by-barcode/{code}",
            get(catalog_handlers::get_product_by_barcode_handler),
        )
        .route(
            "/{id}",
            get(catalog_handlers::get_product_handler)
                .patch(catalog_handlers::update_product_handler),
        )
        .route(
            "/{id}/archive",
            post(catalog_handlers::archive_product_handler),
        )
        .route(
            "/{id}/restore",
            post(catalog_handlers::restore_product_handler),
        )
        .merge(product_photo_upload_route);

    (category_routes, product_routes)
}

fn build_purchasing_routes() -> (Router<AppState>, Router<AppState>) {
    let supplier_routes = Router::new()
        .route(
            "/",
            get(purchasing_handlers::list_suppliers_handler)
                .post(purchasing_handlers::create_supplier_handler),
        )
        .route(
            "/{id}",
            get(purchasing_handlers::get_supplier_handler)
                .patch(purchasing_handlers::update_supplier_handler)
                .delete(purchasing_handlers::delete_supplier_handler),
        );

    let purchase_order_routes = Router::new()
        .route(
            "/",
            get(purchasing_handlers::list_purchase_orders_handler)
                .post(purchasing_handlers::create_purchase_order_handler),
        )
        .route(
            "/{id}",
            get(purchasing_handlers::get_purchase_order_handler)
                .patch(purchasing_handlers::update_purchase_order_handler),
        )
        .route(
            "/{id}/validate",
            post(purchasing_handlers::validate_purchase_order_handler),
        )
        .route(
            "/{id}/cancel",
            post(purchasing_handlers::cancel_purchase_order_handler),
        )
        .route(
            "/{id}/receive",
            post(purchasing_handlers::receive_purchase_order_handler),
        )
        .route(
            "/{id}/settle",
            post(purchasing_handlers::settle_purchase_order_handler),
        )
        .route(
            "/{id}/history",
            get(purchasing_handlers::get_purchase_order_history_handler),
        )
        .route(
            "/{id}/pdf",
            get(report_handlers::export_purchase_order_pdf_handler),
        )
        .route(
            "/{id}/payments",
            get(payment_handlers::list_purchase_order_payments_handler)
                .post(payment_handlers::initiate_payment_handler),
        );

    (supplier_routes, purchase_order_routes)
}

fn build_payment_and_webhook_routes(
    webhook_per_second: u64,
    webhook_burst: u32,
) -> (Router<AppState>, Router<AppState>) {
    let payment_routes = Router::new()
        .route("/{id}", get(payment_handlers::get_payment_handler))
        .route(
            "/{id}/history",
            get(payment_handlers::get_payment_history_handler),
        )
        .route(
            "/{id}/dispute",
            post(payment_handlers::open_dispute_handler),
        )
        .route(
            "/{id}/resolve-dispute",
            post(payment_handlers::resolve_dispute_handler),
        )
        .route(
            "/{id}/reconcile",
            post(payment_handlers::reconcile_payment_handler),
        );

    let mut webhook_routes = Router::new()
        .route("/wave", post(payment_handlers::wave_webhook_handler))
        .layer(DefaultBodyLimit::max(
            payment_handlers::MAX_WAVE_WEBHOOK_BODY_BYTES,
        ));

    if let Some(governor_conf) = GovernorConfigBuilder::default()
        .key_extractor(ClientIpKeyExtractor)
        .per_second(webhook_per_second.max(1))
        .burst_size(webhook_burst.max(1))
        .finish()
    {
        let governor_layer = GovernorLayer::new(Arc::new(governor_conf))
            .error_handler(|err| rate_limit_error_response(&err));
        webhook_routes = webhook_routes.layer(governor_layer);
    }

    (
        with_problem_fallbacks(payment_routes),
        with_problem_fallbacks(webhook_routes),
    )
}

fn build_stock_routes() -> (Router<AppState>, Router<AppState>, Router<AppState>) {
    let stock_routes = Router::new()
        .route("/sales", post(stock_handlers::create_sale_handler))
        .route(
            "/outputs",
            post(stock_handlers::record_stock_output_handler),
        )
        .route(
            "/adjustments",
            post(stock_handlers::record_stock_adjustment_handler),
        )
        .route("/levels", get(stock_handlers::list_stock_levels_handler))
        .route(
            "/movements",
            get(stock_handlers::list_stock_movements_handler),
        );

    let transfer_routes = Router::new()
        .route(
            "/",
            get(stock_handlers::list_transfers_handler)
                .post(stock_handlers::create_transfer_handler),
        )
        .route(
            "/{id}/receive",
            post(stock_handlers::receive_transfer_handler),
        )
        .route(
            "/{id}/cancel",
            post(stock_handlers::cancel_transfer_handler),
        );

    let inventory_routes = Router::new()
        .route("/", post(stock_handlers::create_inventory_handler))
        .route("/{id}", get(stock_handlers::get_inventory_handler))
        .route(
            "/{id}/counts",
            put(stock_handlers::record_inventory_counts_handler),
        )
        .route(
            "/{id}/validate",
            post(stock_handlers::validate_inventory_handler),
        )
        .route(
            "/{id}/cancel",
            post(stock_handlers::cancel_inventory_handler),
        );

    (stock_routes, transfer_routes, inventory_routes)
}

fn build_alert_routes() -> (Router<AppState>, Router<AppState>, Router<AppState>) {
    let alert_routes = Router::new()
        .route("/", get(alert_handlers::list_alerts_handler))
        .route("/{id}", get(alert_handlers::get_alert_handler))
        .route(
            "/{id}/acknowledge",
            post(alert_handlers::acknowledge_alert_handler),
        );

    let alert_rule_routes = Router::new()
        .route(
            "/",
            get(alert_handlers::list_alert_rules_handler)
                .post(alert_handlers::create_alert_rule_handler),
        )
        .route(
            "/{id}",
            patch(alert_handlers::update_alert_rule_handler)
                .delete(alert_handlers::delete_alert_rule_handler),
        );

    let notification_routes = Router::new()
        .route("/", get(alert_handlers::list_notifications_handler))
        .route(
            "/{id}/retry",
            post(alert_handlers::retry_notification_handler),
        );

    (alert_routes, alert_rule_routes, notification_routes)
}

fn build_analytics_routes() -> Router<AppState> {
    Router::new()
        .route("/stock-value", get(analytics_handlers::stock_value_handler))
        .route(
            "/top-products",
            get(analytics_handlers::top_products_handler),
        )
        .route("/sales", get(analytics_handlers::sales_analytics_handler))
        .route("/margin", get(analytics_handlers::margin_analytics_handler))
        .route("/trends", get(analytics_handlers::trends_analytics_handler))
        .route(
            "/dormant-products",
            get(analytics_handlers::dormant_products_handler),
        )
        .route(
            "/reorder-forecast",
            get(analytics_handlers::reorder_forecast_handler),
        )
        .route(
            "/summary",
            get(analytics_handlers::analytics_summary_handler),
        )
}

fn build_report_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/inventory.pdf",
            get(report_handlers::export_inventory_pdf_handler),
        )
        .route(
            "/inventory.xlsx",
            get(report_handlers::export_inventory_xlsx_handler),
        )
        .route(
            "/products.xlsx",
            get(report_handlers::export_products_xlsx_handler),
        )
        .route(
            "/stock-movements.xlsx",
            get(report_handlers::export_stock_movements_xlsx_handler),
        )
        .route(
            "/purchase-orders.xlsx",
            get(report_handlers::export_purchase_orders_xlsx_handler),
        )
        .route(
            "/analytics.xlsx",
            get(report_handlers::export_analytics_xlsx_handler),
        )
}

fn build_auth_and_user_routes(
    auth_rate_limit_per_second: u64,
    auth_rate_limit_burst: u32,
) -> (Router<AppState>, Router<AppState>) {
    let per_second = auth_rate_limit_per_second.max(1);
    let burst_size = auth_rate_limit_burst.max(1);
    let mut auth_routes = Router::new()
        .route("/login", post(handlers::login_handler))
        .route("/refresh", post(handlers::refresh_handler))
        .route("/logout", post(handlers::logout_handler))
        .route("/me", get(handlers::me_handler))
        .route("/change-password", post(handlers::change_password_handler));

    if let Some(governor_conf) = GovernorConfigBuilder::default()
        .key_extractor(ClientIpKeyExtractor)
        .per_second(per_second)
        .burst_size(burst_size)
        .finish()
    {
        let governor_layer = GovernorLayer::new(Arc::new(governor_conf))
            .error_handler(|err| rate_limit_error_response(&err));
        auth_routes = auth_routes.layer(governor_layer);
    }

    let user_routes = with_problem_fallbacks(
        Router::new()
            .route(
                "/",
                get(handlers::list_users_handler).post(handlers::create_user_handler),
            )
            .route("/{id}", get(handlers::get_user_handler))
            .route("/{id}/role", patch(handlers::update_user_role_handler))
            .route("/{id}/status", patch(handlers::update_user_status_handler))
            .route(
                "/{id}/reset-password",
                post(handlers::reset_user_password_handler),
            ),
    );

    (with_problem_fallbacks(auth_routes), user_routes)
}

/// Construit le routeur Axum complet avec auth/RBAC, rate-limiting `/auth/*`, CORS strict,
/// en-têtes de sécurité et `/swagger-ui`.
pub fn build_router(state: AppState) -> Router {
    let request_id_header = HeaderName::from_static("x-request-id");
    let cors_layer = build_cors_layer(&state.security.cors_allowed_origins);

    // Rate limiting par IP appliqué spécifiquement sur `/api/v1/auth/*`
    let (auth_routes, user_routes) = build_auth_and_user_routes(
        state.security.auth_rate_limit_per_second,
        state.security.auth_rate_limit_burst,
    );

    let (category_routes, product_routes) = build_catalog_routes();
    let (supplier_routes, purchase_order_routes) = build_purchasing_routes();
    let (stock_routes, transfer_routes, inventory_routes) = build_stock_routes();
    let audit_routes = with_problem_fallbacks(
        Router::new()
            .route("/", get(audit_handlers::list_audit_events_handler))
            .route("/verify", get(audit_handlers::verify_audit_chain_handler))
            .route("/export.csv", get(audit_handlers::export_audit_csv_handler))
            .route("/{id}", get(audit_handlers::get_audit_event_detail_handler)),
    );
    let (alert_routes, alert_rule_routes, notification_routes) = build_alert_routes();
    let analytics_routes = with_problem_fallbacks(build_analytics_routes());
    let report_routes = with_problem_fallbacks(build_report_routes());
    let (payment_routes, webhook_routes) = build_payment_and_webhook_routes(
        state.webhook_rate_limit_per_second,
        state.webhook_rate_limit_burst,
    );

    with_problem_fallbacks(
        Router::new()
            .route("/health", get(health_handler))
            .route("/ready", get(ready_handler))
            .nest("/api/v1/auth", with_problem_fallbacks(auth_routes))
            .nest("/api/v1/users", user_routes)
            .nest(
                "/api/v1/categories",
                with_problem_fallbacks(category_routes),
            )
            .nest("/api/v1/products", with_problem_fallbacks(product_routes))
            .nest("/api/v1/suppliers", with_problem_fallbacks(supplier_routes))
            .nest(
                "/api/v1/purchase-orders",
                with_problem_fallbacks(purchase_order_routes),
            )
            .nest("/api/v1/payments", payment_routes)
            .nest("/api/v1/webhooks", webhook_routes)
            .nest("/api/v1/stock", with_problem_fallbacks(stock_routes))
            .nest("/api/v1/transfers", with_problem_fallbacks(transfer_routes))
            .nest(
                "/api/v1/inventories",
                with_problem_fallbacks(inventory_routes),
            )
            .nest("/api/v1/audit", audit_routes)
            .nest("/api/v1/alerts", with_problem_fallbacks(alert_routes))
            .nest(
                "/api/v1/alert-rules",
                with_problem_fallbacks(alert_rule_routes),
            )
            .nest(
                "/api/v1/notifications",
                with_problem_fallbacks(notification_routes),
            )
            .nest("/api/v1/analytics", analytics_routes)
            .nest("/api/v1/reports", report_routes)
            .merge(SwaggerUi::new("/swagger-ui").url("/api-docs/openapi.json", ApiDoc::openapi())),
    )
    .with_state(state)
    .layer(SetResponseHeaderLayer::overriding(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    ))
    .layer(SetResponseHeaderLayer::overriding(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("DENY"),
    ))
    .layer(SetResponseHeaderLayer::overriding(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    ))
    .layer(SetResponseHeaderLayer::overriding(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    ))
    .layer(PropagateRequestIdLayer::new(request_id_header.clone()))
    .layer(SetRequestIdLayer::new(request_id_header, MakeRequestUuid))
    .layer(TraceLayer::new_for_http())
    .layer(cors_layer)
}

/// Sonde de vivacité (`GET /health`).
#[utoipa::path(
    get,
    path = "/health",
    tag = "health",
    responses(
        (status = 200, description = "Service opérationnel", body = HealthResponse)
    )
)]
#[allow(clippy::unused_async)]
async fn health_handler(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(state.health.liveness())
}

/// Sonde de disponibilité (`GET /ready`) vérifiant les dépendances critiques (PostgreSQL).
#[utoipa::path(
    get,
    path = "/ready",
    tag = "health",
    responses(
        (status = 200, description = "Service prêt à recevoir du trafic", body = ReadinessResponse),
        (status = 503, description = "Dépendance critique indisponible", body = ReadinessResponse)
    )
)]
async fn ready_handler(State(state): State<AppState>) -> (StatusCode, Json<ReadinessResponse>) {
    let report = state.health.readiness().await;
    let status = if report.is_ready() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(report))
}

/// Exécute une sonde HTTP légère sur `127.0.0.1:<port>/health` pour le `HEALTHCHECK` Docker
/// sans nécessiter `curl` ni shell dans l'image distroless.
pub fn run_healthcheck(port: u16) -> Result<(), String> {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let timeout = Duration::from_secs(2);

    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|err| format!("connexion échouée vers {addr}: {err}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let request =
        format!("GET /health HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|err| format!("envoi requête échoué: {err}"))?;

    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|err| format!("lecture réponse échouée: {err}"))?;

    if is_http_200(&response) {
        Ok(())
    } else {
        let first_line = response.lines().next().unwrap_or("<vide>");
        Err(format!("statut HTTP inattendu: {first_line}"))
    }
}

/// Vérifie qu'une réponse HTTP brute commence par un statut `200`.
#[must_use]
pub fn is_http_200(raw_response: &str) -> bool {
    raw_response
        .lines()
        .next()
        .is_some_and(|line| line.starts_with("HTTP/1.1 200") || line.starts_with("HTTP/1.0 200"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_http_200_status_lines() {
        assert!(is_http_200(
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}"
        ));
        assert!(is_http_200("HTTP/1.0 200 OK\r\n"));
        assert!(!is_http_200("HTTP/1.1 503 Service Unavailable\r\n"));
        assert!(!is_http_200(""));
    }
}
