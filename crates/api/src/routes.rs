//! Table unique de routage HTTP `Axum` et métadonnées `OpenAPI` / RBAC (`SunuStock`).
//!
//! Chaque route HTTP du serveur est déclarée une seule fois via [`ScopedRouter`], ce qui
//! garantit mécaniquement l'alignement exact entre le routeur `Axum`, la spécification `OpenAPI`
//! générée et les extensions `x-required-permission` / `x-allowed-roles`.

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::handler::Handler;
use axum::routing::{delete, get, patch, post, put};
use serde_json::{Value, json};
use sunustock_domain::{Permission, Role};
use tower_governor::GovernorLayer;
use tower_governor::governor::GovernorConfigBuilder;

use crate::{
    AppState, ClientIpKeyExtractor, alert_handlers, analytics_handlers, audit_handlers,
    catalog_handlers, handlers, health_handler, payment_handlers, purchasing_handlers,
    rate_limit_error_response, ready_handler, report_handlers, stock_handlers,
    with_problem_fallbacks,
};

/// Les 10 tags métier canoniques de la documentation `OpenAPI` `SunuStock`.
pub const CANONICAL_TAGS: [(&str, &str); 10] = [
    (
        "Auth",
        "Authentification JWT, rotation de refresh tokens, profil connecté et gestion de session.",
    ),
    (
        "Catalogue",
        "Hiérarchie de catégories (max 2 niveaux), référentiel produits, codes-barres EAN-13 et photos.",
    ),
    (
        "Approvisionnement",
        "Fournisseurs, bons de commande, workflow de validation/réception/règlement et recalcul CUMP.",
    ),
    (
        "Stock",
        "Ventes comptoir FEFO, sorties hors vente, ajustements, transferts inter-dépôts et inventaires.",
    ),
    (
        "Alertes",
        "Alertes de seuils et de péremption (`Africa/Dakar`), règles configurables et file persistée de notifications.",
    ),
    (
        "Paiements",
        "Simulations de règlements fournisseurs Mobile Money (`Wave`), litiges, réconciliation et webhook HMAC.",
    ),
    (
        "Analytique",
        "Indicateurs temps réel (valorisation CUMP, ventes, marge HT, tendances MA7/MA30, prévisions) et exports CSV.",
    ),
    (
        "Exports",
        "Exports documentaires PDF (inventaire CUMP, bon de commande) et classeurs Excel (`.xlsx`).",
    ),
    (
        "Audit",
        "Piste d'audit immuable chaînée SHA-256, contrôle d'intégrité cryptographique et export CSV (Administrateur).",
    ),
    (
        "Administration",
        "Sondes d'exploitation (`/health`, `/ready`) et administration des comptes et rôles RBAC.",
    ),
];

/// Politique d'accès associée à une route HTTP déclarée dans [`RouteDescriptor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteAccess {
    /// Route publique sans authentification (`security: [{}]`).
    Public,
    /// Accepte une requête authentifiée (Bearer) ou anonyme munie d'un cookie refresh (`POST /auth/logout`).
    PublicOrAuthenticated,
    /// Route webhook authentifiée exclusivement par signature HMAC `Wave-Signature`.
    WaveWebhookSignature,
    /// Tout utilisateur actif authentifié via JWT Bearer quel que soit son rôle (`me`, `change-password`).
    AuthenticatedAnyRole,
    /// Exige une permission granulée issue de `docs/permissions-matrix.md`.
    Permission(Permission),
    /// Exige au moins une permission parmi la tranche fournie.
    AnyPermission(&'static [Permission]),
}

impl RouteAccess {
    /// Valeur sérialisée dans l'extension `OpenAPI` `x-required-permission`.
    #[must_use]
    pub fn x_required_permission_value(self) -> Value {
        match self {
            Self::Public => Value::String("public".to_owned()),
            Self::PublicOrAuthenticated => Value::String("public_or_authenticated".to_owned()),
            Self::WaveWebhookSignature => Value::String("wave_webhook_signature".to_owned()),
            Self::AuthenticatedAnyRole => Value::String("authenticated".to_owned()),
            Self::Permission(perm) => Value::String(perm.as_str().to_owned()),
            Self::AnyPermission(perms) => {
                Value::Array(perms.iter().map(|p| json!(p.as_str())).collect())
            }
        }
    }

    /// Rôles autorisés dérivés directement de `sunustock_domain::Role::has_permission`.
    #[must_use]
    pub fn allowed_roles(self) -> Vec<&'static str> {
        match self {
            Self::Public | Self::PublicOrAuthenticated | Self::WaveWebhookSignature => Vec::new(),
            Self::AuthenticatedAnyRole => Role::ALL.iter().map(|role| role.as_str()).collect(),
            Self::Permission(perm) => Role::ALL
                .iter()
                .filter(|role| role.has_permission(perm))
                .map(|role| role.as_str())
                .collect(),
            Self::AnyPermission(perms) => Role::ALL
                .iter()
                .filter(|role| perms.iter().any(|perm| role.has_permission(*perm)))
                .map(|role| role.as_str())
                .collect(),
        }
    }
}

/// Descripteur d'une route HTTP enregistrée dans le routeur principal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteDescriptor {
    /// Méthode HTTP en majuscules (`GET`, `POST`, `PUT`, `PATCH`, `DELETE`).
    pub method: &'static str,
    /// Chemin complet conforme `OpenAPI` (ex. `/api/v1/products/{id}`).
    pub path: String,
    /// Tag métier canonique parmi [`CANONICAL_TAGS`].
    pub tag: &'static str,
    /// Règle d'accès / permission RBAC appliquée par le handler.
    pub access: RouteAccess,
}

#[derive(Debug, Clone, Copy)]
struct RouteMeta {
    tag: &'static str,
    access: RouteAccess,
}

impl RouteMeta {
    const fn public(tag: &'static str) -> Self {
        Self {
            tag,
            access: RouteAccess::Public,
        }
    }

    const fn perm(tag: &'static str, permission: Permission) -> Self {
        Self {
            tag,
            access: RouteAccess::Permission(permission),
        }
    }
}

struct ScopedRouter<'a> {
    prefix: &'static str,
    router: Router<AppState>,
    entries: &'a mut Vec<RouteDescriptor>,
}

impl<'a> ScopedRouter<'a> {
    fn new(prefix: &'static str, entries: &'a mut Vec<RouteDescriptor>) -> Self {
        Self {
            prefix,
            router: Router::new(),
            entries,
        }
    }

    fn full_path(&self, suffix: &str) -> String {
        if self.prefix.is_empty() {
            suffix.to_owned()
        } else if suffix == "/" {
            self.prefix.to_owned()
        } else {
            format!("{}{suffix}", self.prefix)
        }
    }

    fn record(&mut self, method: &'static str, suffix: &str, meta: RouteMeta) {
        self.entries.push(RouteDescriptor {
            method,
            path: self.full_path(suffix),
            tag: meta.tag,
            access: meta.access,
        });
    }

    fn get<H, T>(&mut self, suffix: &str, handler: H, meta: RouteMeta)
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        self.record("GET", suffix, meta);
        self.router = std::mem::take(&mut self.router).route(suffix, get(handler));
    }

    fn post<H, T>(&mut self, suffix: &str, handler: H, meta: RouteMeta)
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        self.record("POST", suffix, meta);
        self.router = std::mem::take(&mut self.router).route(suffix, post(handler));
    }

    fn put<H, T>(&mut self, suffix: &str, handler: H, meta: RouteMeta)
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        self.record("PUT", suffix, meta);
        self.router = std::mem::take(&mut self.router).route(suffix, put(handler));
    }

    fn patch<H, T>(&mut self, suffix: &str, handler: H, meta: RouteMeta)
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        self.record("PATCH", suffix, meta);
        self.router = std::mem::take(&mut self.router).route(suffix, patch(handler));
    }

    fn delete<H, T>(&mut self, suffix: &str, handler: H, meta: RouteMeta)
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        self.record("DELETE", suffix, meta);
        self.router = std::mem::take(&mut self.router).route(suffix, delete(handler));
    }

    fn merge_raw(&mut self, sub_router: Router<AppState>) {
        self.router = std::mem::take(&mut self.router).merge(sub_router);
    }

    fn finish(self) -> Router<AppState> {
        self.router
    }
}

fn build_auth_scope(
    entries: &mut Vec<RouteDescriptor>,
    per_second: u64,
    burst_size: u32,
) -> Router<AppState> {
    let mut scope = ScopedRouter::new("/api/v1/auth", entries);
    scope.post("/login", handlers::login_handler, RouteMeta::public("Auth"));
    scope.post(
        "/refresh",
        handlers::refresh_handler,
        RouteMeta::public("Auth"),
    );
    scope.post(
        "/logout",
        handlers::logout_handler,
        RouteMeta {
            tag: "Auth",
            access: RouteAccess::PublicOrAuthenticated,
        },
    );
    scope.get(
        "/me",
        handlers::me_handler,
        RouteMeta {
            tag: "Auth",
            access: RouteAccess::AuthenticatedAnyRole,
        },
    );
    scope.post(
        "/change-password",
        handlers::change_password_handler,
        RouteMeta {
            tag: "Auth",
            access: RouteAccess::AuthenticatedAnyRole,
        },
    );

    let mut router = scope.finish();
    if let Some(governor_conf) = GovernorConfigBuilder::default()
        .key_extractor(ClientIpKeyExtractor)
        .per_second(per_second.max(1))
        .burst_size(burst_size.max(1))
        .finish()
    {
        let governor_layer = GovernorLayer::new(Arc::new(governor_conf))
            .error_handler(|err| rate_limit_error_response(&err));
        router = router.layer(governor_layer);
    }

    with_problem_fallbacks(router)
}

fn build_user_scope(entries: &mut Vec<RouteDescriptor>) -> Router<AppState> {
    let mut scope = ScopedRouter::new("/api/v1/users", entries);
    let admin = RouteMeta::perm("Administration", Permission::UsersManage);
    scope.get("/", handlers::list_users_handler, admin);
    scope.post("/", handlers::create_user_handler, admin);
    scope.get("/{id}", handlers::get_user_handler, admin);
    scope.patch("/{id}/role", handlers::update_user_role_handler, admin);
    scope.patch("/{id}/status", handlers::update_user_status_handler, admin);
    scope.post(
        "/{id}/reset-password",
        handlers::reset_user_password_handler,
        admin,
    );
    with_problem_fallbacks(scope.finish())
}

fn build_catalog_scopes(
    entries: &mut Vec<RouteDescriptor>,
) -> (Router<AppState>, Router<AppState>) {
    let cat_read = RouteMeta::perm("Catalogue", Permission::CatalogRead);
    let cat_write = RouteMeta::perm("Catalogue", Permission::CatalogWrite);
    let cat_archive = RouteMeta::perm("Catalogue", Permission::CatalogArchive);

    let mut categories = ScopedRouter::new("/api/v1/categories", entries);
    categories.get("/", catalog_handlers::list_categories_handler, cat_read);
    categories.post("/", catalog_handlers::create_category_handler, cat_write);
    categories.get("/{id}", catalog_handlers::get_category_handler, cat_read);
    categories.patch(
        "/{id}",
        catalog_handlers::update_category_handler,
        cat_write,
    );
    categories.delete(
        "/{id}",
        catalog_handlers::delete_category_handler,
        cat_archive,
    );
    let categories_router = with_problem_fallbacks(categories.finish());

    let mut products = ScopedRouter::new("/api/v1/products", entries);
    products.get("/", catalog_handlers::list_products_handler, cat_read);
    products.post("/", catalog_handlers::create_product_handler, cat_write);
    products.get(
        "/by-barcode/{code}",
        catalog_handlers::get_product_by_barcode_handler,
        cat_read,
    );
    products.get("/{id}", catalog_handlers::get_product_handler, cat_read);
    products.patch("/{id}", catalog_handlers::update_product_handler, cat_write);
    products.post(
        "/{id}/archive",
        catalog_handlers::archive_product_handler,
        cat_archive,
    );
    products.post(
        "/{id}/restore",
        catalog_handlers::restore_product_handler,
        cat_archive,
    );

    // Plafond HTTP 8 Mio sur l'upload photo afin que notre handler multipart streaming renvoie
    // un 413 RFC 7807 précis dès que le fichier dépasse 2 Mio tout en bloquant les corps abusifs.
    products.record("PUT", "/{id}/photo", cat_write);
    products.record("GET", "/{id}/photo", cat_read);
    products.record("DELETE", "/{id}/photo", cat_write);
    let product_photo_upload_route = Router::new()
        .route(
            "/{id}/photo",
            put(catalog_handlers::upload_product_photo_handler)
                .get(catalog_handlers::get_product_photo_handler)
                .delete(catalog_handlers::delete_product_photo_handler),
        )
        .layer(DefaultBodyLimit::max(8 * 1024 * 1024));
    products.merge_raw(product_photo_upload_route);

    (categories_router, with_problem_fallbacks(products.finish()))
}

fn build_purchasing_scopes(
    entries: &mut Vec<RouteDescriptor>,
) -> (Router<AppState>, Router<AppState>) {
    let mut suppliers = ScopedRouter::new("/api/v1/suppliers", entries);
    let sup_read = RouteMeta::perm("Approvisionnement", Permission::SupplierRead);
    let sup_write = RouteMeta::perm("Approvisionnement", Permission::SupplierWrite);
    suppliers.get("/", purchasing_handlers::list_suppliers_handler, sup_read);
    suppliers.post("/", purchasing_handlers::create_supplier_handler, sup_write);
    suppliers.get("/{id}", purchasing_handlers::get_supplier_handler, sup_read);
    suppliers.patch(
        "/{id}",
        purchasing_handlers::update_supplier_handler,
        sup_write,
    );
    suppliers.delete(
        "/{id}",
        purchasing_handlers::delete_supplier_handler,
        sup_write,
    );
    let suppliers_router = with_problem_fallbacks(suppliers.finish());

    let mut pos = ScopedRouter::new("/api/v1/purchase-orders", entries);
    let po_read = RouteMeta::perm("Approvisionnement", Permission::PurchaseOrderRead);
    let po_write = RouteMeta::perm("Approvisionnement", Permission::PurchaseOrderWrite);
    let po_receive = RouteMeta::perm("Approvisionnement", Permission::PurchaseOrderReceive);
    pos.get(
        "/",
        purchasing_handlers::list_purchase_orders_handler,
        po_read,
    );
    pos.post(
        "/",
        purchasing_handlers::create_purchase_order_handler,
        po_write,
    );
    pos.get(
        "/{id}",
        purchasing_handlers::get_purchase_order_handler,
        po_read,
    );
    pos.patch(
        "/{id}",
        purchasing_handlers::update_purchase_order_handler,
        po_write,
    );
    pos.post(
        "/{id}/validate",
        purchasing_handlers::validate_purchase_order_handler,
        po_write,
    );
    pos.post(
        "/{id}/cancel",
        purchasing_handlers::cancel_purchase_order_handler,
        po_write,
    );
    pos.post(
        "/{id}/receive",
        purchasing_handlers::receive_purchase_order_handler,
        po_receive,
    );
    pos.post(
        "/{id}/settle",
        purchasing_handlers::settle_purchase_order_handler,
        RouteMeta::perm("Approvisionnement", Permission::SupplierPaymentManage),
    );
    pos.get(
        "/{id}/history",
        purchasing_handlers::get_purchase_order_history_handler,
        po_read,
    );
    pos.get(
        "/{id}/pdf",
        report_handlers::export_purchase_order_pdf_handler,
        RouteMeta::perm("Exports", Permission::ReportsExport),
    );
    pos.get(
        "/{id}/payments",
        payment_handlers::list_purchase_order_payments_handler,
        RouteMeta::perm("Paiements", Permission::SupplierPaymentRead),
    );
    pos.post(
        "/{id}/payments",
        payment_handlers::initiate_payment_handler,
        RouteMeta::perm("Paiements", Permission::SupplierPaymentManage),
    );

    (suppliers_router, with_problem_fallbacks(pos.finish()))
}

fn build_payment_and_webhook_scopes(
    entries: &mut Vec<RouteDescriptor>,
    webhook_per_second: u64,
    webhook_burst: u32,
) -> (Router<AppState>, Router<AppState>) {
    let mut payments = ScopedRouter::new("/api/v1/payments", entries);
    let pay_read = RouteMeta::perm("Paiements", Permission::SupplierPaymentRead);
    let pay_manage = RouteMeta::perm("Paiements", Permission::SupplierPaymentManage);
    payments.get("/{id}", payment_handlers::get_payment_handler, pay_read);
    payments.get(
        "/{id}/history",
        payment_handlers::get_payment_history_handler,
        pay_read,
    );
    payments.post(
        "/{id}/dispute",
        payment_handlers::open_dispute_handler,
        pay_manage,
    );
    payments.post(
        "/{id}/resolve-dispute",
        payment_handlers::resolve_dispute_handler,
        pay_manage,
    );
    payments.post(
        "/{id}/reconcile",
        payment_handlers::reconcile_payment_handler,
        pay_manage,
    );
    let payments_router = with_problem_fallbacks(payments.finish());

    let mut webhooks = ScopedRouter::new("/api/v1/webhooks", entries);
    webhooks.post(
        "/wave",
        payment_handlers::wave_webhook_handler,
        RouteMeta {
            tag: "Paiements",
            access: RouteAccess::WaveWebhookSignature,
        },
    );
    let mut webhooks_router = webhooks.finish().layer(DefaultBodyLimit::max(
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
        webhooks_router = webhooks_router.layer(governor_layer);
    }

    (payments_router, with_problem_fallbacks(webhooks_router))
}

fn build_stock_scopes(
    entries: &mut Vec<RouteDescriptor>,
) -> (Router<AppState>, Router<AppState>, Router<AppState>) {
    let mut stock = ScopedRouter::new("/api/v1/stock", entries);
    let stock_adj = RouteMeta::perm("Stock", Permission::StockLossAndAdjustment);
    stock.post(
        "/sales",
        stock_handlers::create_sale_handler,
        RouteMeta::perm("Stock", Permission::SaleCreate),
    );
    stock.post(
        "/outputs",
        stock_handlers::record_stock_output_handler,
        stock_adj,
    );
    stock.post(
        "/adjustments",
        stock_handlers::record_stock_adjustment_handler,
        stock_adj,
    );
    stock.get(
        "/levels",
        stock_handlers::list_stock_levels_handler,
        RouteMeta::perm("Stock", Permission::StockRead),
    );
    stock.get(
        "/movements",
        stock_handlers::list_stock_movements_handler,
        RouteMeta::perm("Stock", Permission::StockMovementsRead),
    );
    let stock_router = with_problem_fallbacks(stock.finish());

    let mut transfers = ScopedRouter::new("/api/v1/transfers", entries);
    let transfer_perm = RouteMeta::perm("Stock", Permission::StockTransfer);
    transfers.get("/", stock_handlers::list_transfers_handler, transfer_perm);
    transfers.post("/", stock_handlers::create_transfer_handler, transfer_perm);
    transfers.post(
        "/{id}/receive",
        stock_handlers::receive_transfer_handler,
        transfer_perm,
    );
    transfers.post(
        "/{id}/cancel",
        stock_handlers::cancel_transfer_handler,
        transfer_perm,
    );
    let transfers_router = with_problem_fallbacks(transfers.finish());

    let mut inventories = ScopedRouter::new("/api/v1/inventories", entries);
    inventories.post("/", stock_handlers::create_inventory_handler, stock_adj);
    inventories.get("/{id}", stock_handlers::get_inventory_handler, stock_adj);
    inventories.put(
        "/{id}/counts",
        stock_handlers::record_inventory_counts_handler,
        stock_adj,
    );
    inventories.post(
        "/{id}/validate",
        stock_handlers::validate_inventory_handler,
        stock_adj,
    );
    inventories.post(
        "/{id}/cancel",
        stock_handlers::cancel_inventory_handler,
        stock_adj,
    );
    let inventories_router = with_problem_fallbacks(inventories.finish());

    (stock_router, transfers_router, inventories_router)
}

fn build_audit_scope(entries: &mut Vec<RouteDescriptor>) -> Router<AppState> {
    let mut audit = ScopedRouter::new("/api/v1/audit", entries);
    let audit_read = RouteMeta::perm("Audit", Permission::AuditLogRead);
    audit.get("/", audit_handlers::list_audit_events_handler, audit_read);
    audit.get(
        "/verify",
        audit_handlers::verify_audit_chain_handler,
        audit_read,
    );
    audit.get(
        "/export.csv",
        audit_handlers::export_audit_csv_handler,
        audit_read,
    );
    audit.get(
        "/{id}",
        audit_handlers::get_audit_event_detail_handler,
        audit_read,
    );
    with_problem_fallbacks(audit.finish())
}

fn build_alert_scopes(
    entries: &mut Vec<RouteDescriptor>,
) -> (Router<AppState>, Router<AppState>, Router<AppState>) {
    let mut alerts = ScopedRouter::new("/api/v1/alerts", entries);
    let banner_read = RouteMeta::perm("Alertes", Permission::AlertBannerRead);
    let alert_manage = RouteMeta::perm("Alertes", Permission::AlertManage);
    alerts.get("/", alert_handlers::list_alerts_handler, banner_read);
    alerts.get("/{id}", alert_handlers::get_alert_handler, banner_read);
    alerts.post(
        "/{id}/acknowledge",
        alert_handlers::acknowledge_alert_handler,
        alert_manage,
    );
    let alerts_router = with_problem_fallbacks(alerts.finish());

    let mut rules = ScopedRouter::new("/api/v1/alert-rules", entries);
    rules.get("/", alert_handlers::list_alert_rules_handler, alert_manage);
    rules.post("/", alert_handlers::create_alert_rule_handler, alert_manage);
    rules.patch(
        "/{id}",
        alert_handlers::update_alert_rule_handler,
        alert_manage,
    );
    rules.delete(
        "/{id}",
        alert_handlers::delete_alert_rule_handler,
        alert_manage,
    );
    let rules_router = with_problem_fallbacks(rules.finish());

    let mut notifications = ScopedRouter::new("/api/v1/notifications", entries);
    let notif_manage = RouteMeta::perm("Alertes", Permission::NotificationsManage);
    notifications.get(
        "/",
        alert_handlers::list_notifications_handler,
        notif_manage,
    );
    notifications.post(
        "/{id}/retry",
        alert_handlers::retry_notification_handler,
        notif_manage,
    );
    let notifications_router = with_problem_fallbacks(notifications.finish());

    (alerts_router, rules_router, notifications_router)
}

fn build_analytics_scope(entries: &mut Vec<RouteDescriptor>) -> Router<AppState> {
    let mut analytics = ScopedRouter::new("/api/v1/analytics", entries);
    let dash_read = RouteMeta::perm("Analytique", Permission::AnalyticsDashboardRead);
    let own_sales = RouteMeta::perm("Analytique", Permission::OwnSalesSummaryRead);
    analytics.get(
        "/stock-value",
        analytics_handlers::stock_value_handler,
        dash_read,
    );
    analytics.get(
        "/top-products",
        analytics_handlers::top_products_handler,
        dash_read,
    );
    analytics.get(
        "/sales",
        analytics_handlers::sales_analytics_handler,
        own_sales,
    );
    analytics.get(
        "/margin",
        analytics_handlers::margin_analytics_handler,
        dash_read,
    );
    analytics.get(
        "/trends",
        analytics_handlers::trends_analytics_handler,
        dash_read,
    );
    analytics.get(
        "/dormant-products",
        analytics_handlers::dormant_products_handler,
        dash_read,
    );
    analytics.get(
        "/reorder-forecast",
        analytics_handlers::reorder_forecast_handler,
        dash_read,
    );
    analytics.get(
        "/summary",
        analytics_handlers::analytics_summary_handler,
        own_sales,
    );
    with_problem_fallbacks(analytics.finish())
}

fn build_report_scope(entries: &mut Vec<RouteDescriptor>) -> Router<AppState> {
    let mut reports = ScopedRouter::new("/api/v1/reports", entries);
    let export_perm = RouteMeta::perm("Exports", Permission::ReportsExport);
    reports.get(
        "/inventory.pdf",
        report_handlers::export_inventory_pdf_handler,
        export_perm,
    );
    reports.get(
        "/inventory.xlsx",
        report_handlers::export_inventory_xlsx_handler,
        export_perm,
    );
    reports.get(
        "/products.xlsx",
        report_handlers::export_products_xlsx_handler,
        export_perm,
    );
    reports.get(
        "/stock-movements.xlsx",
        report_handlers::export_stock_movements_xlsx_handler,
        export_perm,
    );
    reports.get(
        "/purchase-orders.xlsx",
        report_handlers::export_purchase_orders_xlsx_handler,
        export_perm,
    );
    reports.get(
        "/analytics.xlsx",
        report_handlers::export_analytics_xlsx_handler,
        export_perm,
    );
    with_problem_fallbacks(reports.finish())
}

/// Construit le routeur `Axum` métier complet (hors `/swagger-ui` et middlewares globaux)
/// et retourne la table exacte de toutes les routes enregistrées.
pub fn build_api_routes(
    auth_rate_limit_per_second: u64,
    auth_rate_limit_burst: u32,
    webhook_rate_limit_per_second: u64,
    webhook_rate_limit_burst: u32,
) -> (Router<AppState>, Vec<RouteDescriptor>) {
    let mut entries = Vec::with_capacity(96);

    let mut root = ScopedRouter::new("", &mut entries);
    let ops = RouteMeta::public("Administration");
    root.get("/health", health_handler, ops);
    root.get("/ready", ready_handler, ops);
    let root_router = root.finish();

    let auth_router = build_auth_scope(
        &mut entries,
        auth_rate_limit_per_second,
        auth_rate_limit_burst,
    );
    let user_router = build_user_scope(&mut entries);
    let (category_router, product_router) = build_catalog_scopes(&mut entries);
    let (supplier_router, purchase_order_router) = build_purchasing_scopes(&mut entries);
    let (payment_router, webhook_router) = build_payment_and_webhook_scopes(
        &mut entries,
        webhook_rate_limit_per_second,
        webhook_rate_limit_burst,
    );
    let (stock_router, transfer_router, inventory_router) = build_stock_scopes(&mut entries);
    let audit_router = build_audit_scope(&mut entries);
    let (alert_router, alert_rule_router, notification_router) = build_alert_scopes(&mut entries);
    let analytics_router = build_analytics_scope(&mut entries);
    let report_router = build_report_scope(&mut entries);

    let mut warehouses = ScopedRouter::new("/api/v1/warehouses", &mut entries);
    warehouses.get(
        "/",
        catalog_handlers::list_warehouses_handler,
        RouteMeta {
            tag: "Administration",
            access: RouteAccess::AuthenticatedAnyRole,
        },
    );
    let warehouses_router = with_problem_fallbacks(warehouses.finish());

    let combined = with_problem_fallbacks(
        root_router
            .nest("/api/v1/auth", auth_router)
            .nest("/api/v1/users", user_router)
            .nest("/api/v1/warehouses", warehouses_router)
            .nest("/api/v1/categories", category_router)
            .nest("/api/v1/products", product_router)
            .nest("/api/v1/suppliers", supplier_router)
            .nest("/api/v1/purchase-orders", purchase_order_router)
            .nest("/api/v1/payments", payment_router)
            .nest("/api/v1/webhooks", webhook_router)
            .nest("/api/v1/stock", stock_router)
            .nest("/api/v1/transfers", transfer_router)
            .nest("/api/v1/inventories", inventory_router)
            .nest("/api/v1/audit", audit_router)
            .nest("/api/v1/alerts", alert_router)
            .nest("/api/v1/alert-rules", alert_rule_router)
            .nest("/api/v1/notifications", notification_router)
            .nest("/api/v1/analytics", analytics_router)
            .nest("/api/v1/reports", report_router),
    );

    (combined, entries)
}

/// Retourne la liste exhaustive des routes HTTP enregistrées par le serveur `Axum`
/// sans nécessiter d'état applicatif ni de connexion base de données.
#[must_use]
pub fn registered_routes() -> Vec<RouteDescriptor> {
    build_api_routes(1, 1, 1, 1).1
}
