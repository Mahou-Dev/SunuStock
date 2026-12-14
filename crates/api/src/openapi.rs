//! Spécification `OpenAPI` 3.1 (`utoipa`), schémas de sécurité et métadonnées RBAC (`SunuStock`).

use serde_json::{Map, Value, json};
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
    ValidateInventoryRequest, ValidatePurchaseOrderRequest, WarehouseDto, WarehouseListResponse,
    WaveWebhookAckResponse, WaveWebhookPayloadDataDto, WaveWebhookPayloadDto,
};
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::openapi::{RefOr, Schema, ServerBuilder, Tag};
use utoipa::{Modify, OpenApi};

use crate::routes::{CANONICAL_TAGS, registered_routes};
use crate::{
    alert_handlers, analytics_handlers, audit_handlers, catalog_handlers, handlers,
    payment_handlers, purchasing_handlers, report_handlers, stock_handlers,
};

/// Enregistre les schémas de sécurité `bearer_auth` (JWT) et `wave_signature` (`HMAC-SHA256`).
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
                        .description(Some(
                            "Jeton d'accès JWT obtenu via `POST /api/v1/auth/login`.",
                        ))
                        .build(),
                ),
            );
            components.add_security_scheme(
                "wave_signature",
                SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                    "Wave-Signature",
                    "Signature HMAC-SHA256 Wave au format `t=<unix_ts>,v1=<hex_hmac>` \
                     calculée sur `timestamp_ascii || raw_body_bytes` (format à valider sur \
                     la documentation officielle Wave).",
                ))),
            );
        }
    }
}

/// Injecte les 10 tags métier, les extensions `x-required-permission` / `x-allowed-roles`
/// et normalise toutes les réponses RFC 7807 (`application/problem+json`).
struct RouteMetadataAddon;

impl Modify for RouteMetadataAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        openapi.tags = Some(
            CANONICAL_TAGS
                .iter()
                .map(|(name, desc)| {
                    let mut tag = Tag::new(*name);
                    tag.description = Some((*desc).to_owned());
                    tag
                })
                .collect(),
        );

        let schemas_json = openapi
            .components
            .as_ref()
            .and_then(|c| serde_json::to_value(&c.schemas).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        let routes = registered_routes();
        for descriptor in &routes {
            let Some(path_item) = openapi.paths.paths.get_mut(&descriptor.path) else {
                continue;
            };
            let op = match descriptor.method {
                "GET" => path_item.get.as_mut(),
                "POST" => path_item.post.as_mut(),
                "PUT" => path_item.put.as_mut(),
                "PATCH" => path_item.patch.as_mut(),
                "DELETE" => path_item.delete.as_mut(),
                _ => None,
            };
            let Some(operation) = op else {
                continue;
            };

            operation.tags = Some(vec![descriptor.tag.to_owned()]);
            let ext = operation.extensions.get_or_insert_with(Default::default);
            ext.insert(
                "x-required-permission".to_owned(),
                descriptor.access.x_required_permission_value(),
            );
            ext.insert(
                "x-allowed-roles".to_owned(),
                json!(descriptor.access.allowed_roles()),
            );
            normalize_problem_responses(&descriptor.path, operation);
            populate_missing_media_examples(operation, &schemas_json);
        }
    }
}

fn problem_example_for_status(status: &str, path: &str) -> Option<Value> {
    let code = status.parse::<u16>().ok()?;
    let (slug, title, detail, with_errors) = match code {
        400 => (
            "bad-request",
            "Bad Request",
            "Paramètre de chemin, requête ou syntaxe JSON invalide.",
            false,
        ),
        401 => (
            "unauthorized",
            "Unauthorized",
            "Jeton d'authentification manquant ou expiré.",
            false,
        ),
        403 => (
            "forbidden",
            "Forbidden",
            "Permissions insuffisantes pour effectuer cette action.",
            false,
        ),
        404 => ("not-found", "Not Found", "Ressource introuvable.", false),
        409 => (
            "conflict",
            "Conflict",
            "Conflit d'état métier ou de version optimiste (`expected_version`).",
            false,
        ),
        413 => (
            "payload-too-large",
            "Payload Too Large",
            "La charge utile dépasse la limite HTTP autorisée.",
            false,
        ),
        415 => (
            "unsupported-media-type",
            "Unsupported Media Type",
            "L'en-tête Content-Type requis est absent ou invalide.",
            false,
        ),
        422 => (
            "validation-error",
            "Unprocessable Entity",
            "Les données fournies ne respectent pas les règles de validation.",
            true,
        ),
        423 => (
            "account-locked",
            "Locked",
            "Compte temporairement verrouillé suite à plusieurs tentatives échouées.",
            false,
        ),
        429 => (
            "rate-limit-exceeded",
            "Too Many Requests",
            "Trop de requêtes depuis cette adresse IP. Veuillez réessayer ultérieurement.",
            false,
        ),
        502 => (
            "bad-gateway",
            "Bad Gateway",
            "La passerelle partenaire est temporairement indisponible.",
            false,
        ),
        503 => (
            "service-overloaded",
            "Service Unavailable",
            "Service temporairement surchargé. Veuillez réessayer ultérieurement.",
            false,
        ),
        504 => (
            "gateway-timeout",
            "Gateway Timeout",
            "Délai d'attente dépassé lors de la communication avec la passerelle externe.",
            false,
        ),
        _ => return None,
    };

    let mut body = json!({
        "type": format!("https://sunustock.sn/problems/{slug}"),
        "title": title,
        "status": code,
        "detail": detail,
        "instance": path,
    });
    if with_errors {
        body["errors"] = json!([{
            "field": "body",
            "message": "Valeur métier hors contraintes."
        }]);
    }
    Some(body)
}

fn references_problem_details(schema: Option<&RefOr<Schema>>) -> bool {
    matches!(
        schema,
        Some(RefOr::Ref(r)) if r.ref_location.ends_with("/ProblemDetails")
    )
}

fn normalize_problem_responses(path: &str, op: &mut utoipa::openapi::path::Operation) {
    for (status, resp_ref) in &mut op.responses.responses {
        let RefOr::T(response) = resp_ref else {
            continue;
        };
        let is_error_status = status.parse::<u16>().is_ok_and(|c| c >= 400);
        if !is_error_status {
            continue;
        }
        let is_problem = response.content.iter().any(|(ct, media_ref)| {
            ct == "application/problem+json"
                || matches!(media_ref, RefOr::T(media) if references_problem_details(media.schema.as_ref()))
        });
        if !is_problem {
            continue;
        }
        if let Some(json_media) = response.content.shift_remove("application/json") {
            response
                .content
                .entry("application/problem+json".to_owned())
                .or_insert(json_media);
        }
        if let Some(RefOr::T(problem_media)) = response.content.get_mut("application/problem+json")
            && problem_media.example.is_none()
            && problem_media.examples.is_empty()
        {
            problem_media.example = problem_example_for_status(status, path);
        }
    }
}

fn populate_missing_media_examples(
    op: &mut utoipa::openapi::path::Operation,
    schemas: &Map<String, Value>,
) {
    if let Some(RefOr::T(req_body)) = op.request_body.as_mut()
        && let Some(RefOr::T(media)) = req_body.content.get_mut("application/json")
        && media.example.is_none()
        && media.examples.is_empty()
        && let Some(schema) = media.schema.as_ref()
        && let Ok(schema_json) = serde_json::to_value(schema)
    {
        media.example = synthesize_example(&schema_json, schemas, 0);
    }

    for (status, resp_ref) in &mut op.responses.responses {
        let Ok(code) = status.parse::<u16>() else {
            continue;
        };
        if !(200..300).contains(&code) {
            continue;
        }
        let RefOr::T(response) = resp_ref else {
            continue;
        };
        if let Some(RefOr::T(media)) = response.content.get_mut("application/json")
            && media.example.is_none()
            && media.examples.is_empty()
            && let Some(schema) = media.schema.as_ref()
            && let Ok(schema_json) = serde_json::to_value(schema)
        {
            media.example = synthesize_example(&schema_json, schemas, 0);
        }
    }
}

fn synthesize_example(schema: &Value, schemas: &Map<String, Value>, depth: u8) -> Option<Value> {
    if depth > 12 {
        return None;
    }
    if let Some(example) = schema.get("example") {
        return Some(example.clone());
    }
    if let Some(default) = schema.get("default") {
        return Some(default.clone());
    }
    if let Some(ref_str) = schema.get("$ref").and_then(Value::as_str)
        && let Some(name) = ref_str.strip_prefix("#/components/schemas/")
        && let Some(target) = schemas.get(name)
    {
        return synthesize_example(target, schemas, depth + 1);
    }
    if let Some(all_of) = schema.get("allOf").and_then(Value::as_array) {
        return synthesize_all_of(all_of, schemas, depth + 1);
    }
    if let Some(alts) = schema
        .get("oneOf")
        .or_else(|| schema.get("anyOf"))
        .and_then(Value::as_array)
    {
        for variant in alts {
            if variant.get("type").and_then(Value::as_str) == Some("null") {
                continue;
            }
            if let Some(val) = synthesize_example(variant, schemas, depth + 1) {
                return Some(val);
            }
        }
        return alts
            .first()
            .and_then(|v| synthesize_example(v, schemas, depth + 1));
    }
    if let Some(enum_vals) = schema.get("enum").and_then(Value::as_array)
        && let Some(first) = enum_vals.first()
    {
        return Some(first.clone());
    }

    synthesize_primitive_or_compound(schema, schemas, depth)
}

fn synthesize_all_of(all_of: &[Value], schemas: &Map<String, Value>, depth: u8) -> Option<Value> {
    if all_of.len() == 1 {
        return synthesize_example(&all_of[0], schemas, depth);
    }
    let mut merged = Map::new();
    for item in all_of {
        if let Some(Value::Object(map)) = synthesize_example(item, schemas, depth) {
            for (k, v) in map {
                merged.insert(k, v);
            }
        }
    }
    (!merged.is_empty()).then_some(Value::Object(merged))
}

fn primary_schema_type(schema: &Value) -> Option<&str> {
    match schema.get("type") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .or(Some("null")),
        _ => None,
    }
}

fn synthesize_primitive_or_compound(
    schema: &Value,
    schemas: &Map<String, Value>,
    depth: u8,
) -> Option<Value> {
    match primary_schema_type(schema) {
        Some("object") => Some(synthesize_object(schema, schemas, depth)),
        Some("array") => {
            let Some(item_schema) = schema.get("items") else {
                return Some(Value::Array(Vec::new()));
            };
            let min_items_raw = schema.get("minItems").and_then(Value::as_u64).unwrap_or(0);
            let Some(item) = synthesize_example(item_schema, schemas, depth + 1) else {
                return (min_items_raw == 0).then(|| Value::Array(Vec::new()));
            };
            let count = min_items_raw.clamp(1, 2);
            let mut arr = Vec::with_capacity(usize::try_from(count).unwrap_or(1));
            for _ in 0..count {
                arr.push(item.clone());
            }
            Some(Value::Array(arr))
        }
        Some("string") => Some(Value::String(
            match schema.get("format").and_then(Value::as_str) {
                Some("uuid") => "01930000-0000-7000-8000-000000000001".to_owned(),
                Some("date-time") => "2026-12-14T10:30:00Z".to_owned(),
                Some("date") => "2026-12-14".to_owned(),
                Some("email") => "utilisateur@exemple.sn".to_owned(),
                Some("uri") => "https://sunustock.sn/exemple".to_owned(),
                _ => "exemple".to_owned(),
            },
        )),
        Some("integer") => {
            let min = schema.get("minimum").and_then(Value::as_i64).unwrap_or(0);
            let excl = schema
                .get("exclusiveMinimum")
                .and_then(Value::as_i64)
                .map_or(min, |v| v + 1);
            Some(json!(excl.max(1)))
        }
        Some("number") => Some(json!(1.0)),
        Some("boolean") => Some(json!(true)),
        Some("null") => Some(Value::Null),
        _ => {
            if schema.get("properties").is_some() {
                Some(synthesize_object(schema, schemas, depth))
            } else if schema.as_bool() == Some(true)
                || (schema.is_object()
                    && schema.get("type").is_none()
                    && schema.get("$ref").is_none()
                    && schema.get("enum").is_none()
                    && schema.get("allOf").is_none()
                    && schema.get("oneOf").is_none()
                    && schema.get("anyOf").is_none())
            {
                Some(json!({}))
            } else {
                None
            }
        }
    }
}

fn synthesize_object(schema: &Value, schemas: &Map<String, Value>, depth: u8) -> Value {
    let mut obj = Map::new();
    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        for (key, prop_schema) in props {
            if let Some(val) = synthesize_example(prop_schema, schemas, depth + 1) {
                obj.insert(key.clone(), val);
            }
        }
    } else if let Some(add_schema) = schema.get("additionalProperties")
        && add_schema.is_object()
        && let Some(val) = synthesize_example(add_schema, schemas, depth + 1)
    {
        obj.insert("exemple".to_owned(), val);
    }
    Value::Object(obj)
}

/// Spécification `OpenAPI` générée automatiquement via `utoipa` et servie sur `/swagger-ui`.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "SunuStock API",
        version = "0.1.0",
        description = "API REST de gestion des stocks, ventes comptoir FEFO, approvisionnements, \
                       règlements fournisseurs (simulation Wave), alertes, analytique et exports \
                       (`SunuStock` — quincailleries, pharmacies et épiceries de Ziguinchor)."
    ),
    modifiers(&SecurityAddon, &RouteMetadataAddon),
    paths(
        crate::health_handler,
        crate::ready_handler,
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
        catalog_handlers::list_warehouses_handler,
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
        WarehouseDto,
        WarehouseListResponse,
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
    ))
)]
pub struct ApiDoc;

/// Construit la spécification `OpenAPI` 3.1 complète avec la liste des serveurs configurée.
#[must_use]
pub fn build_openapi_spec(server_url: Option<&str>) -> utoipa::openapi::OpenApi {
    let mut spec = ApiDoc::openapi();
    let local_server = ServerBuilder::new()
        .url("http://localhost:8080")
        .description(Some("Serveur local de développement"))
        .build();

    let mut servers = Vec::new();
    if let Some(configured) = server_url.map(str::trim).filter(|url| !url.is_empty()) {
        servers.push(
            ServerBuilder::new()
                .url(configured)
                .description(Some("Environnement configuré (`OPENAPI_SERVER_URL`)"))
                .build(),
        );
    }
    servers.push(local_server);
    spec.servers = Some(servers);
    spec
}
