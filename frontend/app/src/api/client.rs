//! Client HTTP typé (`gloo-net`), annulation par `AbortSignal`, `Idempotency-Key`,
//! protection anti-CSRF `X-Requested-With` et rejeu unique sur `401`.

use crate::api::error::ApiClientError;
#[cfg(target_arch = "wasm32")]
use crate::api::error::map_problem_details;
use crate::api::idempotency::generate_idempotency_key;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
#[cfg(target_arch = "wasm32")]
use sunustock_shared::ProblemDetails;
use sunustock_shared::{
    AlertDto, AlertListResponse, AlertRuleDto, AlertRuleListResponse, AnalyticsSummaryResponse,
    AuthTokensResponse, CancelTransferRequest, CategoryTreeResponse, CreateAlertRuleRequest,
    CreateProductRequest, CreateSaleRequest, CreateTransferRequest, HealthResponse, LoginRequest,
    MeResponse, NotificationListResponse, NotificationOutboxDto, ProductDto, ProductListResponse,
    ProductPhotoResponse, PurchaseOrderListResponse, ReceiveTransferRequest,
    RecordStockOutputRequest, SaleDto, SalesAnalyticsResponse, StockLevelListResponse,
    StockMovementListResponse, StockMutationResponse, TransferDto, TransferListResponse,
    UpdateAlertRuleRequest, UpdateProductRequest, WarehouseListResponse,
};

#[cfg(target_arch = "wasm32")]
use gloo_net::http::{Method, RequestBuilder};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;
#[cfg(target_arch = "wasm32")]
use web_sys::{AbortSignal, RequestCredentials};

/// Contenu binaire téléchargé depuis un endpoint authentifié (PDF, XLSX).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedFile {
    pub bytes: Vec<u8>,
    pub content_type: String,
    pub filename: String,
}

/// En-tête anti-CSRF exigé par `crates/api/src/handlers.rs` sur `/auth/refresh` et `/auth/logout`.
pub const CSRF_HEADER_NAME: &str = "X-Requested-With";
/// Valeur fixe de l'en-tête anti-CSRF émise par le client officiel `SunuStock`.
pub const CSRF_HEADER_VALUE: &str = "SunuStock";
/// Nom de l'en-tête d'idempotence propagé en cas de rejeu.
pub const IDEMPOTENCY_HEADER_NAME: &str = "Idempotency-Key";

/// Type de signal d'annulation côté navigateur (`web_sys::AbortSignal`) ou substitut sur hôte.
#[cfg(target_arch = "wasm32")]
pub type CancelSignal = AbortSignal;
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Default)]
pub struct CancelSignal;

/// Fichier local sélectionné pour upload multipart (`web_sys::File`) ou substitut sur hôte.
#[cfg(target_arch = "wasm32")]
pub type UploadFile = web_sys::File;
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Default)]
pub struct UploadFile;

/// Filtres de recherche et pagination keyset pour `GET /api/v1/products`.
#[derive(Debug, Clone, Default)]
pub struct ProductsListFilters<'a> {
    pub query: Option<&'a str>,
    pub category_id: Option<&'a str>,
    pub warehouse_id: Option<&'a str>,
    pub stock_status: Option<&'a str>,
    pub archived: Option<&'a str>,
    pub sort: Option<&'a str>,
    pub order: Option<&'a str>,
    pub limit: u32,
    pub cursor: Option<&'a str>,
}

/// Filtres de recherche pour `GET /api/v1/stock/levels`.
#[derive(Debug, Clone, Default)]
pub struct StockLevelsFilters<'a> {
    pub warehouse_id: Option<&'a str>,
    pub category_id: Option<&'a str>,
    pub status: Option<&'a str>,
}

/// Filtres et pagination curseur pour `GET /api/v1/stock/movements`.
#[derive(Debug, Clone, Default)]
pub struct StockMovementsFilters<'a> {
    pub movement_type: Option<&'a str>,
    pub warehouse_id: Option<&'a str>,
    pub product_id: Option<&'a str>,
    pub limit: u32,
    pub cursor: Option<&'a str>,
}

/// Filtres et pagination curseur pour `GET /api/v1/alerts`.
#[derive(Debug, Clone, Default)]
pub struct AlertsListFilters<'a> {
    pub status: Option<&'a str>,
    pub alert_type: Option<&'a str>,
    pub warehouse_id: Option<&'a str>,
    pub limit: u32,
    pub cursor: Option<&'a str>,
}

/// Filtres et pagination curseur pour `GET /api/v1/notifications`.
#[derive(Debug, Clone, Default)]
pub struct NotificationsListFilters<'a> {
    pub status: Option<&'a str>,
    pub channel: Option<&'a str>,
    pub limit: u32,
    pub cursor: Option<&'a str>,
}

/// Pont abstrait vers le gestionnaire de session en mémoire (implémenté en A4).
pub trait AuthBridge {
    /// Retourne le jeton d'accès courant en RAM (`None` si déconnecté).
    fn current_access_token(&self) -> Option<String>;

    /// Tente un renouvellement unique via le cookie `HttpOnly` (coordonné inter-onglets),
    /// en excluant un éventuel jeton déjà rejeté en `401`.
    fn refresh_access_token(
        &self,
        rejected_token: Option<String>,
    ) -> Pin<Box<dyn Future<Output = Result<String, ApiClientError>> + '_>>;

    /// Notifie la perte de session définitive après échec de renouvellement ou second `401`.
    fn notify_unauthenticated(&self, reason: Option<String>);
}

/// Options par requête HTTP.
#[derive(Clone, Default)]
pub struct RequestOptions {
    /// Signal d'annulation (`AbortController::signal()`).
    pub abort_signal: Option<CancelSignal>,
    /// Clé d'idempotence explicite (sinon générée automatiquement pour les mutations idempotentes).
    pub idempotency_key: Option<String>,
    /// Ajoute le jeton Bearer en RAM et autorise un rejeu unique après refresh sur `401`.
    pub with_auth: bool,
}

impl RequestOptions {
    /// Options standard pour une route protégée authentifiée.
    #[must_use]
    pub fn authenticated() -> Self {
        Self {
            abort_signal: None,
            idempotency_key: None,
            with_auth: true,
        }
    }

    /// Options pour une route publique (sans Bearer ni rejeu automatique).
    #[must_use]
    pub fn public() -> Self {
        Self::default()
    }

    /// Attache un `AbortSignal` pour annuler la requête en vol.
    #[must_use]
    pub fn with_signal(mut self, signal: CancelSignal) -> Self {
        self.abort_signal = Some(signal);
        self
    }

    /// Génère ou conserve une `Idempotency-Key` stable entre tentative initiale et rejeu `401`.
    #[must_use]
    pub fn ensure_idempotency_key(mut self) -> Self {
        if self.idempotency_key.is_none() {
            self.idempotency_key = Some(generate_idempotency_key());
        }
        self
    }
}

/// Indique si le chemin cible un endpoint d'authentification (`/api/v1/auth/*` ou `/auth/*`).
#[must_use]
pub fn is_auth_path(path: &str) -> bool {
    let clean = path.split('?').next().unwrap_or(path);
    clean == "/api/v1/auth"
        || clean.starts_with("/api/v1/auth/")
        || clean == "/auth"
        || clean.starts_with("/auth/")
}

/// Règle pure du rejeu sur `401` (`Amendement 5`) :
/// jamais sur `/auth/*`, au maximum un seul rejeu, et uniquement si `with_auth == true`.
#[must_use]
pub fn should_attempt_refresh_on_401(path: &str, already_retried: bool, with_auth: bool) -> bool {
    with_auth && !already_retried && !is_auth_path(path)
}

/// Exécute une opération HTTP générique avec la politique stricte de rejeu `401`.
pub async fn execute_with_401_policy<T, Exec, Refresh>(
    path: &str,
    with_auth: bool,
    initial_token: Option<String>,
    mut exec: Exec,
    mut refresh: Refresh,
) -> Result<T, ApiClientError>
where
    Exec: FnMut(Option<String>) -> Pin<Box<dyn Future<Output = Result<T, ApiClientError>>>>,
    Refresh: FnMut() -> Pin<Box<dyn Future<Output = Result<String, ApiClientError>>>>,
{
    match exec(initial_token).await {
        Err(ApiClientError::Unauthorized(reason))
            if should_attempt_refresh_on_401(path, false, with_auth) =>
        {
            let Ok(fresh_token) = refresh().await else {
                return Err(ApiClientError::Unauthorized(reason));
            };
            exec(Some(fresh_token)).await
        }
        other => other,
    }
}

/// Client HTTP typé consommé par l'application WASM `SunuStock`.
#[derive(Clone, Default)]
pub struct ApiClient {
    base_prefix: &'static str,
    auth: Option<Rc<dyn AuthBridge>>,
}

impl ApiClient {
    /// Crée un client HTTP sur la même origine (proxy Trunk `/api/v1/` ou Axum `FRONTEND_DIST_DIR`).
    #[must_use]
    pub fn new(auth: Option<Rc<dyn AuthBridge>>) -> Self {
        Self {
            base_prefix: "/api/v1",
            auth,
        }
    }

    /// Crée un client sur préfixe personnalisé.
    #[must_use]
    pub fn with_base_prefix(base_prefix: &'static str, auth: Option<Rc<dyn AuthBridge>>) -> Self {
        Self { base_prefix, auth }
    }

    fn url(&self, route: &str) -> String {
        if route.starts_with('/') {
            if route == "/health" || route == "/ready" || route.starts_with("/api/") {
                return route.to_owned();
            }
            return format!("{}{}", self.base_prefix, route);
        }
        format!("{}/{}", self.base_prefix, route)
    }

    /// Vérifie la vivacité de l'API (`GET /health`).
    pub async fn health(
        &self,
        signal: Option<CancelSignal>,
    ) -> Result<HealthResponse, ApiClientError> {
        let mut opts = RequestOptions::public();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        let text = self.get_text_with_opts("/health", opts).await?;
        parse_json_response(&text)
    }

    /// Authentification email/mot de passe (`POST /api/v1/auth/login`).
    pub async fn login(&self, req: &LoginRequest) -> Result<AuthTokensResponse, ApiClientError> {
        let body = serialize_json_body(req)?;
        let text = self
            .post_serialized_text("/auth/login", body, RequestOptions::public())
            .await?;
        parse_json_response(&text)
    }

    /// Rotation du refresh token via cookie `HttpOnly` (`POST /api/v1/auth/refresh`).
    ///
    /// Note : envoie obligatoirement `X-Requested-With` et un corps `{}` JSON valide (`OptionalApiJson`).
    pub async fn refresh_session(&self) -> Result<AuthTokensResponse, ApiClientError> {
        let empty = sunustock_shared::RefreshRequest::default();
        let body = serialize_json_body(&empty)?;
        let text = self
            .post_serialized_text("/auth/refresh", body, RequestOptions::public())
            .await?;
        parse_json_response(&text)
    }

    /// Déconnexion et révocation du cookie `HttpOnly` (`POST /api/v1/auth/logout`).
    pub async fn logout_session(&self, bearer: Option<&str>) -> Result<(), ApiClientError> {
        let empty = sunustock_shared::LogoutRequest::default();
        self.post_empty_with_bearer("/auth/logout", &empty, bearer)
            .await
    }

    /// Changement de son propre mot de passe (`POST /api/v1/auth/change-password`).
    ///
    /// Note : aucune tentative de rejeu `401` sur cette route d'authentification.
    pub async fn change_password(
        &self,
        req: &sunustock_shared::ChangePasswordRequest,
    ) -> Result<(), ApiClientError> {
        let bearer = self.auth.as_ref().and_then(|a| a.current_access_token());
        self.post_empty_with_bearer("/auth/change-password", req, bearer.as_deref())
            .await
    }

    /// Profil et permissions effectives de l'utilisateur connecté (`GET /api/v1/auth/me`).
    pub async fn me(&self, signal: Option<CancelSignal>) -> Result<MeResponse, ApiClientError> {
        let text = self.get_auth_text("/auth/me", signal).await?;
        parse_json_response(&text)
    }

    /// Liste des dépôts accessibles à l'utilisateur courant (`GET /api/v1/warehouses`).
    ///
    /// Permet notamment de valider le rejeu unique sur `401` hors `/auth/*` (`Amendement 5`).
    pub async fn warehouses(
        &self,
        signal: Option<CancelSignal>,
    ) -> Result<WarehouseListResponse, ApiClientError> {
        let text = self.get_auth_text("/warehouses", signal).await?;
        parse_json_response(&text)
    }

    /// Synthèse temps réel du tableau de bord (`GET /api/v1/analytics/summary`).
    pub async fn analytics_summary(
        &self,
        warehouse_id: Option<&str>,
        signal: Option<CancelSignal>,
    ) -> Result<AnalyticsSummaryResponse, ApiClientError> {
        let route = append_warehouse_query("/analytics/summary", warehouse_id);
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Série temporelle du chiffre d'affaires (`GET /api/v1/analytics/sales`).
    pub async fn analytics_sales(
        &self,
        from: &str,
        to: &str,
        granularity: &str,
        warehouse_id: Option<&str>,
        signal: Option<CancelSignal>,
    ) -> Result<SalesAnalyticsResponse, ApiClientError> {
        let mut route = format!("/analytics/sales?from={from}&to={to}&granularity={granularity}");
        if let Some(wh) = warehouse_id {
            route.push_str("&warehouse_id=");
            route.push_str(wh);
        }
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Liste des alertes (`GET /api/v1/alerts`).
    pub async fn list_alerts(
        &self,
        status: Option<&str>,
        alert_type: Option<&str>,
        warehouse_id: Option<&str>,
        limit: u32,
        signal: Option<CancelSignal>,
    ) -> Result<AlertListResponse, ApiClientError> {
        let mut route = format!("/alerts?limit={limit}");
        if let Some(st) = status {
            route.push_str("&status=");
            route.push_str(st);
        }
        if let Some(at) = alert_type {
            route.push_str("&alert_type=");
            route.push_str(at);
        }
        if let Some(wh) = warehouse_id {
            route.push_str("&warehouse_id=");
            route.push_str(wh);
        }
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Arbre des catégories du catalogue (`GET /api/v1/categories`).
    pub async fn list_categories(
        &self,
        signal: Option<CancelSignal>,
    ) -> Result<CategoryTreeResponse, ApiClientError> {
        let text = self.get_auth_text("/categories", signal).await?;
        parse_json_response(&text)
    }

    /// Recherche paginée des produits (`GET /api/v1/products`).
    pub async fn list_products(
        &self,
        filters: &ProductsListFilters<'_>,
        signal: Option<CancelSignal>,
    ) -> Result<ProductListResponse, ApiClientError> {
        let limit = filters.limit.clamp(1, 100);
        let archived = filters.archived.unwrap_or("false");
        let mut route = format!("/products?limit={limit}&archived={archived}");
        if let Some(q) = filters.query.map(str::trim).filter(|s| !s.is_empty()) {
            route.push_str("&q=");
            route.push_str(&percent_encode_component(q));
        }
        if let Some(cat) = filters.category_id.map(str::trim).filter(|s| !s.is_empty()) {
            route.push_str("&category_id=");
            route.push_str(cat);
        }
        if let Some(st) = filters
            .stock_status
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            route.push_str("&stock_status=");
            route.push_str(st);
        }
        if let Some(sort) = filters.sort.map(str::trim).filter(|s| !s.is_empty()) {
            route.push_str("&sort=");
            route.push_str(sort);
        }
        if let Some(order) = filters.order.map(str::trim).filter(|s| !s.is_empty()) {
            route.push_str("&order=");
            route.push_str(order);
        }
        if let Some(cur) = filters.cursor.map(str::trim).filter(|s| !s.is_empty()) {
            route.push_str("&cursor=");
            route.push_str(&percent_encode_component(cur));
        }
        let route = append_warehouse_query(&route, filters.warehouse_id);
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Détail d'un produit (`GET /api/v1/products/{id}`).
    pub async fn get_product(
        &self,
        id: &str,
        warehouse_id: Option<&str>,
        signal: Option<CancelSignal>,
    ) -> Result<ProductDto, ApiClientError> {
        let route = append_warehouse_query(&format!("/products/{id}"), warehouse_id);
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Crée un produit dans le catalogue (`POST /api/v1/products`).
    pub async fn create_product(
        &self,
        req: &CreateProductRequest,
        signal: Option<CancelSignal>,
    ) -> Result<ProductDto, ApiClientError> {
        let mut opts = RequestOptions::authenticated();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        let body = serialize_json_body(req)?;
        let text = self.post_serialized_text("/products", body, opts).await?;
        parse_json_response(&text)
    }

    /// Met à jour un produit (`PATCH /api/v1/products/{id}`).
    pub async fn update_product(
        &self,
        id: &str,
        req: &UpdateProductRequest,
        signal: Option<CancelSignal>,
    ) -> Result<ProductDto, ApiClientError> {
        let full_path = self.url(&format!("/products/{id}"));
        let serialized = serde_json::to_string(req)
            .map_err(|err| ApiClientError::Deserialization(err.to_string()))?;
        let mut opts = RequestOptions::authenticated();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        let text = self
            .send_text_with_401_retry(HttpAction::PatchJson(serialized), &full_path, opts)
            .await?;
        parse_json_response(&text)
    }

    /// Archive logiquement un produit (`POST /api/v1/products/{id}/archive`).
    pub async fn archive_product(
        &self,
        id: &str,
        signal: Option<CancelSignal>,
    ) -> Result<ProductDto, ApiClientError> {
        let text = self
            .post_auth_no_body_text(&format!("/products/{id}/archive"), signal)
            .await?;
        parse_json_response(&text)
    }

    /// Restaure un produit archivé (`POST /api/v1/products/{id}/restore`).
    pub async fn restore_product(
        &self,
        id: &str,
        signal: Option<CancelSignal>,
    ) -> Result<ProductDto, ApiClientError> {
        let text = self
            .post_auth_no_body_text(&format!("/products/{id}/restore"), signal)
            .await?;
        parse_json_response(&text)
    }

    /// Télécharge la photo binaire protégée d'un produit (`GET /api/v1/products/{id}/photo`).
    pub async fn download_product_photo(
        &self,
        id: &str,
        signal: Option<CancelSignal>,
    ) -> Result<DownloadedFile, ApiClientError> {
        let mut opts = RequestOptions::authenticated();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        let full_path = self.url(&format!("/products/{id}/photo"));
        self.send_binary_with_401_retry(&full_path, "jpg", opts)
            .await
    }

    /// Supprime la photo d'un produit (`DELETE /api/v1/products/{id}/photo`).
    pub async fn delete_product_photo(
        &self,
        id: &str,
        signal: Option<CancelSignal>,
    ) -> Result<(), ApiClientError> {
        let full_path = self.url(&format!("/products/{id}/photo"));
        let mut opts = RequestOptions::authenticated();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        self.send_text_with_401_retry(HttpAction::DeleteNoBody, &full_path, opts)
            .await?;
        Ok(())
    }

    /// Téléverse ou remplace la photo d'un produit en multipart (`PUT /api/v1/products/{id}/photo`).
    pub async fn upload_product_photo(
        &self,
        id: &str,
        file: &UploadFile,
    ) -> Result<ProductPhotoResponse, ApiClientError> {
        #[cfg(target_arch = "wasm32")]
        {
            let full_path = self.url(&format!("/products/{id}/photo"));
            let initial = self.auth.as_ref().and_then(|a| a.current_access_token());
            let first = self
                .send_photo_once(&full_path, file, initial.as_deref())
                .await;
            match first {
                Err(ApiClientError::Unauthorized(reason)) => {
                    let Some(ref bridge) = self.auth else {
                        return Err(ApiClientError::Unauthorized(reason));
                    };
                    match bridge.refresh_access_token(initial).await {
                        Ok(fresh) => {
                            let replay = self
                                .send_photo_once(&full_path, file, Some(fresh.as_str()))
                                .await;
                            if matches!(replay, Err(ApiClientError::Unauthorized(_))) {
                                bridge.notify_unauthenticated(Some(
                                    "Session expirée. Veuillez vous reconnecter.".to_owned(),
                                ));
                            }
                            replay
                        }
                        Err(err) => {
                            if matches!(
                                err,
                                ApiClientError::Unauthorized(_) | ApiClientError::CsrfRejected(_)
                            ) {
                                bridge.notify_unauthenticated(Some(err.user_message()));
                            }
                            Err(err)
                        }
                    }
                }
                other => other,
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (id, file);
            Err(ApiClientError::Network(
                "Upload multipart indisponible hors navigateur.".to_owned(),
            ))
        }
    }

    #[cfg(target_arch = "wasm32")]
    async fn send_photo_once(
        &self,
        full_path: &str,
        file: &UploadFile,
        bearer: Option<&str>,
    ) -> Result<ProductPhotoResponse, ApiClientError> {
        let form = web_sys::FormData::new()
            .map_err(|_| ApiClientError::Network("FormData indisponible".to_owned()))?;
        form.append_with_blob("file", file)
            .map_err(|_| ApiClientError::Network("Ajout du fichier multipart échoué".to_owned()))?;

        let mut builder = RequestBuilder::new(full_path)
            .method(Method::PUT)
            .credentials(RequestCredentials::SameOrigin)
            .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
            .header("Accept", "application/json");
        if let Some(tok) = bearer {
            builder = builder.header("Authorization", &format!("Bearer {tok}"));
        }
        let req = builder
            .body(wasm_bindgen::JsValue::from(form))
            .map_err(map_gloo_error)?;
        let resp = req.send().await.map_err(map_gloo_error)?;
        if resp.ok() {
            let text = resp.text().await.map_err(map_gloo_error)?;
            return parse_json_response(&text);
        }
        Err(extract_error_response(resp).await)
    }

    /// Recherche instantanée par code-barres EAN-13 (`GET /api/v1/products/by-barcode/{code}`).
    pub async fn get_product_by_barcode(
        &self,
        code: &str,
        warehouse_id: Option<&str>,
        signal: Option<CancelSignal>,
    ) -> Result<ProductDto, ApiClientError> {
        let encoded = percent_encode_component(code.trim());
        let route =
            append_warehouse_query(&format!("/products/by-barcode/{encoded}"), warehouse_id);
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Enregistre une vente comptoir FEFO avec `Idempotency-Key` explicite (`POST /api/v1/stock/sales`).
    pub async fn create_sale(
        &self,
        payload: &CreateSaleRequest,
        idempotency_key: &str,
        signal: Option<CancelSignal>,
    ) -> Result<SaleDto, ApiClientError> {
        let mut opts = RequestOptions::authenticated();
        opts.idempotency_key = Some(idempotency_key.to_owned());
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        let body = serialize_json_body(payload)?;
        let text = self
            .post_serialized_text("/stock/sales", body, opts)
            .await?;
        parse_json_response(&text)
    }

    /// Acquitte une alerte ouverte (`POST /api/v1/alerts/{id}/acknowledge`).
    pub async fn acknowledge_alert(
        &self,
        alert_id: &str,
        signal: Option<CancelSignal>,
    ) -> Result<AlertDto, ApiClientError> {
        let text = self
            .post_auth_no_body_text(&format!("/alerts/{alert_id}/acknowledge"), signal)
            .await?;
        parse_json_response(&text)
    }

    /// Liste des bons de commande (`GET /api/v1/purchase-orders`).
    pub async fn list_purchase_orders(
        &self,
        status: Option<&str>,
        limit: u32,
        signal: Option<CancelSignal>,
    ) -> Result<PurchaseOrderListResponse, ApiClientError> {
        let mut route = format!("/purchase-orders?limit={limit}");
        if let Some(st) = status {
            route.push_str("&status=");
            route.push_str(st);
        }
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Derniers mouvements de stock (`GET /api/v1/stock/movements`).
    pub async fn list_stock_movements(
        &self,
        movement_type: Option<&str>,
        warehouse_id: Option<&str>,
        limit: u32,
        signal: Option<CancelSignal>,
    ) -> Result<StockMovementListResponse, ApiClientError> {
        let mut route = format!("/stock/movements?limit={limit}");
        if let Some(mt) = movement_type {
            route.push_str("&movement_type=");
            route.push_str(mt);
        }
        if let Some(wh) = warehouse_id {
            route.push_str("&warehouse_id=");
            route.push_str(wh);
        }
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Télécharge l'état d'inventaire valorisé au format `pdf` ou `xlsx` (`GET /api/v1/reports/inventory.{ext}`).
    pub async fn download_inventory_report(
        &self,
        format: &str,
        warehouse_id: Option<&str>,
        signal: Option<CancelSignal>,
    ) -> Result<DownloadedFile, ApiClientError> {
        let ext = if format == "xlsx" { "xlsx" } else { "pdf" };
        let route = append_warehouse_query(&format!("/reports/inventory.{ext}"), warehouse_id);
        let mut opts = RequestOptions::authenticated();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        let full_path = self.url(&route);
        self.send_binary_with_401_retry(&full_path, ext, opts).await
    }

    /// Consulte les niveaux de stock par produit, dépôt et lot (`GET /api/v1/stock/levels`).
    pub async fn list_stock_levels(
        &self,
        filters: &StockLevelsFilters<'_>,
        signal: Option<CancelSignal>,
    ) -> Result<StockLevelListResponse, ApiClientError> {
        let mut params = Vec::new();
        if let Some(wh) = filters.warehouse_id {
            params.push(format!("warehouse_id={}", percent_encode_component(wh)));
        }
        if let Some(cat) = filters.category_id {
            params.push(format!("category_id={}", percent_encode_component(cat)));
        }
        if let Some(st) = filters.status {
            params.push(format!("status={}", percent_encode_component(st)));
        }
        let route = if params.is_empty() {
            String::from("/stock/levels")
        } else {
            format!("/stock/levels?{}", params.join("&"))
        };
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Consulte le grand livre des mouvements paginé par curseur (`GET /api/v1/stock/movements`).
    pub async fn list_stock_movements_page(
        &self,
        filters: &StockMovementsFilters<'_>,
        signal: Option<CancelSignal>,
    ) -> Result<StockMovementListResponse, ApiClientError> {
        let limit = filters.limit.clamp(1, 100);
        let mut route = format!("/stock/movements?limit={limit}");
        if let Some(mt) = filters.movement_type {
            route.push_str("&movement_type=");
            route.push_str(&percent_encode_component(mt));
        }
        if let Some(wh) = filters.warehouse_id {
            route.push_str("&warehouse_id=");
            route.push_str(&percent_encode_component(wh));
        }
        if let Some(pid) = filters.product_id {
            route.push_str("&product_id=");
            route.push_str(&percent_encode_component(pid));
        }
        if let Some(cur) = filters.cursor {
            route.push_str("&cursor=");
            route.push_str(&percent_encode_component(cur));
        }
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Enregistre une sortie casse ou vol (`POST /api/v1/stock/outputs`) avec `Idempotency-Key`.
    pub async fn record_stock_output(
        &self,
        payload: &RecordStockOutputRequest,
        idempotency_key: &str,
    ) -> Result<StockMutationResponse, ApiClientError> {
        let mut opts = RequestOptions::authenticated();
        opts.idempotency_key = Some(idempotency_key.to_owned());
        let body = serialize_json_body(payload)?;
        let text = self
            .post_serialized_text("/stock/outputs", body, opts)
            .await?;
        parse_json_response(&text)
    }

    /// Enregistre un ajustement manuel (`POST /api/v1/stock/adjustments`).
    pub async fn record_stock_adjustment<P: Serialize>(
        &self,
        payload: &P,
    ) -> Result<StockMutationResponse, ApiClientError> {
        let body = serialize_json_body(payload)?;
        let text = self
            .post_serialized_text("/stock/adjustments", body, RequestOptions::authenticated())
            .await?;
        parse_json_response(&text)
    }

    /// Liste les transferts inter-dépôts (`GET /api/v1/transfers`).
    pub async fn list_transfers(
        &self,
        status: Option<&str>,
        warehouse_id: Option<&str>,
        signal: Option<CancelSignal>,
    ) -> Result<TransferListResponse, ApiClientError> {
        let mut params = Vec::new();
        if let Some(st) = status {
            params.push(format!("status={}", percent_encode_component(st)));
        }
        if let Some(wh) = warehouse_id {
            params.push(format!("warehouse_id={}", percent_encode_component(wh)));
        }
        let route = if params.is_empty() {
            String::from("/transfers")
        } else {
            format!("/transfers?{}", params.join("&"))
        };
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Crée un transfert inter-dépôts en transit (`POST /api/v1/transfers`).
    pub async fn create_transfer(
        &self,
        payload: &CreateTransferRequest,
    ) -> Result<TransferDto, ApiClientError> {
        let body = serialize_json_body(payload)?;
        let text = self
            .post_serialized_text("/transfers", body, RequestOptions::authenticated())
            .await?;
        parse_json_response(&text)
    }

    /// Réceptionne un transfert en transit (`POST /api/v1/transfers/{id}/receive`).
    pub async fn receive_transfer(
        &self,
        id: &str,
        payload: &ReceiveTransferRequest,
    ) -> Result<TransferDto, ApiClientError> {
        let body = serialize_json_body(payload)?;
        let text = self
            .post_serialized_text(
                &format!("/transfers/{id}/receive"),
                body,
                RequestOptions::authenticated(),
            )
            .await?;
        parse_json_response(&text)
    }

    /// Annule un transfert en transit (`POST /api/v1/transfers/{id}/cancel`).
    pub async fn cancel_transfer(
        &self,
        id: &str,
        payload: &CancelTransferRequest,
    ) -> Result<TransferDto, ApiClientError> {
        let body = serialize_json_body(payload)?;
        let text = self
            .post_serialized_text(
                &format!("/transfers/{id}/cancel"),
                body,
                RequestOptions::authenticated(),
            )
            .await?;
        parse_json_response(&text)
    }

    /// Télécharge l'export Excel des mouvements (`GET /api/v1/reports/stock-movements.xlsx`).
    pub async fn download_stock_movements_xlsx(
        &self,
        from_ymd: &str,
        to_ymd: &str,
        warehouse_id: Option<&str>,
        movement_type: Option<&str>,
    ) -> Result<DownloadedFile, ApiClientError> {
        let mut params = vec![
            format!("from={}", percent_encode_component(from_ymd)),
            format!("to={}", percent_encode_component(to_ymd)),
        ];
        if let Some(wh) = warehouse_id {
            params.push(format!("warehouse_id={}", percent_encode_component(wh)));
        }
        if let Some(mt) = movement_type {
            params.push(format!("movement_type={}", percent_encode_component(mt)));
        }
        let route = format!("/reports/stock-movements.xlsx?{}", params.join("&"));
        self.send_binary_with_401_retry(&self.url(&route), "xlsx", RequestOptions::authenticated())
            .await
    }

    /// Liste paginée par curseur des alertes (`GET /api/v1/alerts`).
    pub async fn list_alerts_page(
        &self,
        filters: &AlertsListFilters<'_>,
        signal: Option<CancelSignal>,
    ) -> Result<AlertListResponse, ApiClientError> {
        let limit = filters.limit.clamp(1, 100);
        let mut route = format!("/alerts?limit={limit}");
        if let Some(st) = filters.status {
            route.push_str("&status=");
            route.push_str(&percent_encode_component(st));
        }
        if let Some(at) = filters.alert_type {
            route.push_str("&alert_type=");
            route.push_str(&percent_encode_component(at));
        }
        if let Some(wh) = filters.warehouse_id {
            route.push_str("&warehouse_id=");
            route.push_str(&percent_encode_component(wh));
        }
        if let Some(cursor) = filters.cursor {
            route.push_str("&cursor=");
            route.push_str(&percent_encode_component(cursor));
        }
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Liste les règles d'alerte configurées (`GET /api/v1/alert-rules`).
    pub async fn list_alert_rules(
        &self,
        signal: Option<CancelSignal>,
    ) -> Result<AlertRuleListResponse, ApiClientError> {
        let text = self.get_auth_text("/alert-rules", signal).await?;
        parse_json_response(&text)
    }

    /// Crée une règle d'alerte (`POST /api/v1/alert-rules`).
    pub async fn create_alert_rule(
        &self,
        payload: &CreateAlertRuleRequest,
    ) -> Result<AlertRuleDto, ApiClientError> {
        let body = serialize_json_body(payload)?;
        let text = self
            .post_serialized_text("/alert-rules", body, RequestOptions::authenticated())
            .await?;
        parse_json_response(&text)
    }

    /// Met à jour partiellement une règle d'alerte (`PATCH /api/v1/alert-rules/{id}`).
    pub async fn update_alert_rule(
        &self,
        rule_id: &str,
        payload: &UpdateAlertRuleRequest,
    ) -> Result<AlertRuleDto, ApiClientError> {
        let serialized = serde_json::to_string(payload)
            .map_err(|err| ApiClientError::Deserialization(err.to_string()))?;
        let full_path = self.url(&format!("/alert-rules/{rule_id}"));
        let text = self
            .send_text_with_401_retry(
                HttpAction::PatchJson(serialized),
                &full_path,
                RequestOptions::authenticated(),
            )
            .await?;
        parse_json_response(&text)
    }

    /// Supprime une règle d'alerte (`DELETE /api/v1/alert-rules/{id}`).
    pub async fn delete_alert_rule(&self, rule_id: &str) -> Result<(), ApiClientError> {
        let full_path = self.url(&format!("/alert-rules/{rule_id}"));
        self.send_text_with_401_retry(
            HttpAction::DeleteNoBody,
            &full_path,
            RequestOptions::authenticated(),
        )
        .await?;
        Ok(())
    }

    /// Liste paginée de la file d'envoi de notifications (`GET /api/v1/notifications`, Admin).
    pub async fn list_notifications(
        &self,
        filters: &NotificationsListFilters<'_>,
        signal: Option<CancelSignal>,
    ) -> Result<NotificationListResponse, ApiClientError> {
        let limit = filters.limit.clamp(1, 100);
        let mut route = format!("/notifications?limit={limit}");
        if let Some(st) = filters.status {
            route.push_str("&status=");
            route.push_str(&percent_encode_component(st));
        }
        if let Some(ch) = filters.channel {
            route.push_str("&channel=");
            route.push_str(&percent_encode_component(ch));
        }
        if let Some(cursor) = filters.cursor {
            route.push_str("&cursor=");
            route.push_str(&percent_encode_component(cursor));
        }
        let text = self.get_auth_text(&route, signal).await?;
        parse_json_response(&text)
    }

    /// Relance une notification en échec définitif (`POST /api/v1/notifications/{id}/retry`).
    pub async fn retry_notification(
        &self,
        notif_id: &str,
    ) -> Result<NotificationOutboxDto, ApiClientError> {
        let text = self
            .post_auth_no_body_text(&format!("/notifications/{notif_id}/retry"), None)
            .await?;
        parse_json_response(&text)
    }

    async fn get_auth_text(
        &self,
        route: &str,
        signal: Option<CancelSignal>,
    ) -> Result<String, ApiClientError> {
        let mut opts = RequestOptions::authenticated();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        self.get_text_with_opts(route, opts).await
    }

    async fn get_text_with_opts(
        &self,
        route: &str,
        opts: RequestOptions,
    ) -> Result<String, ApiClientError> {
        let full_path = self.url(route);
        self.send_text_with_401_retry(HttpAction::Get, &full_path, opts)
            .await
    }

    async fn post_auth_no_body_text(
        &self,
        route: &str,
        signal: Option<CancelSignal>,
    ) -> Result<String, ApiClientError> {
        let mut opts = RequestOptions::authenticated();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        let full_path = self.url(route);
        self.send_text_with_401_retry(HttpAction::PostNoBody, &full_path, opts)
            .await
    }

    async fn post_serialized_text(
        &self,
        route: &str,
        serialized: String,
        opts: RequestOptions,
    ) -> Result<String, ApiClientError> {
        let full_path = self.url(route);
        self.send_text_with_401_retry(HttpAction::PostJson(serialized), &full_path, opts)
            .await
    }

    /// Requête `GET` typée avec prise en charge `AbortSignal`, Bearer RAM et rejeu `401` unique.
    pub async fn get_json<R: DeserializeOwned>(
        &self,
        route: &str,
        opts: RequestOptions,
    ) -> Result<R, ApiClientError> {
        let text = self.get_text_with_opts(route, opts).await?;
        parse_json_response(&text)
    }

    /// Requête `POST` typée avec corps JSON sérialisé.
    pub async fn post_json<B: Serialize, R: DeserializeOwned>(
        &self,
        route: &str,
        body: &B,
        opts: RequestOptions,
    ) -> Result<R, ApiClientError> {
        let serialized = serialize_json_body(body)?;
        let text = self.post_serialized_text(route, serialized, opts).await?;
        parse_json_response(&text)
    }

    /// Requête `POST` idempotente (génère automatiquement `Idempotency-Key` et réutilise la même clé au rejeu).
    pub async fn post_json_idempotent<B: Serialize, R: DeserializeOwned>(
        &self,
        route: &str,
        body: &B,
        opts: RequestOptions,
    ) -> Result<R, ApiClientError> {
        self.post_json(route, body, opts.ensure_idempotency_key())
            .await
    }

    async fn send_text_with_401_retry(
        &self,
        action: HttpAction,
        full_path: &str,
        opts: RequestOptions,
    ) -> Result<String, ApiClientError> {
        let initial_token = if opts.with_auth {
            self.auth.as_ref().and_then(|a| a.current_access_token())
        } else {
            None
        };

        let first = self
            .send_text_once(&action, full_path, initial_token.as_deref(), &opts)
            .await;

        match first {
            Err(ApiClientError::Unauthorized(reason))
                if should_attempt_refresh_on_401(full_path, false, opts.with_auth) =>
            {
                let Some(ref bridge) = self.auth else {
                    return Err(ApiClientError::Unauthorized(reason));
                };
                match bridge.refresh_access_token(initial_token.clone()).await {
                    Ok(fresh_token) => {
                        let replay = self
                            .send_text_once(&action, full_path, Some(fresh_token.as_str()), &opts)
                            .await;
                        if matches!(replay, Err(ApiClientError::Unauthorized(_))) {
                            bridge.notify_unauthenticated(Some(
                                "Session expirée. Veuillez vous reconnecter.".to_owned(),
                            ));
                        }
                        replay
                    }
                    Err(refresh_err) => {
                        if matches!(
                            refresh_err,
                            ApiClientError::Unauthorized(_) | ApiClientError::CsrfRejected(_)
                        ) {
                            bridge.notify_unauthenticated(Some(refresh_err.user_message()));
                        }
                        Err(refresh_err)
                    }
                }
            }
            other => other,
        }
    }

    async fn send_binary_with_401_retry(
        &self,
        full_path: &str,
        default_ext: &str,
        opts: RequestOptions,
    ) -> Result<DownloadedFile, ApiClientError> {
        let initial_token = self.auth.as_ref().and_then(|a| a.current_access_token());
        let first = self
            .send_binary_once(full_path, default_ext, initial_token.as_deref(), &opts)
            .await;

        match first {
            Err(ApiClientError::Unauthorized(reason))
                if should_attempt_refresh_on_401(full_path, false, opts.with_auth) =>
            {
                let Some(ref bridge) = self.auth else {
                    return Err(ApiClientError::Unauthorized(reason));
                };
                match bridge.refresh_access_token(initial_token.clone()).await {
                    Ok(fresh_token) => {
                        let replay = self
                            .send_binary_once(
                                full_path,
                                default_ext,
                                Some(fresh_token.as_str()),
                                &opts,
                            )
                            .await;
                        if matches!(replay, Err(ApiClientError::Unauthorized(_))) {
                            bridge.notify_unauthenticated(Some(
                                "Session expirée. Veuillez vous reconnecter.".to_owned(),
                            ));
                        }
                        replay
                    }
                    Err(refresh_err) => {
                        if matches!(
                            refresh_err,
                            ApiClientError::Unauthorized(_) | ApiClientError::CsrfRejected(_)
                        ) {
                            bridge.notify_unauthenticated(Some(refresh_err.user_message()));
                        }
                        Err(refresh_err)
                    }
                }
            }
            other => other,
        }
    }

    async fn send_binary_once(
        &self,
        full_path: &str,
        default_ext: &str,
        bearer: Option<&str>,
        opts: &RequestOptions,
    ) -> Result<DownloadedFile, ApiClientError> {
        #[cfg(target_arch = "wasm32")]
        {
            let mut builder = RequestBuilder::new(full_path)
                .method(Method::GET)
                .credentials(RequestCredentials::SameOrigin)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .abort_signal(opts.abort_signal.as_ref());
            if let Some(tok) = bearer {
                builder = builder.header("Authorization", &format!("Bearer {tok}"));
            }
            let req = builder.build().map_err(map_gloo_error)?;
            let resp = req.send().await.map_err(map_gloo_error)?;
            if resp.ok() {
                let content_type = resp
                    .headers()
                    .get("content-type")
                    .unwrap_or_else(|| String::from("application/octet-stream"));
                let disposition = resp.headers().get("content-disposition");
                let filename = disposition
                    .as_deref()
                    .and_then(parse_content_disposition_filename)
                    .unwrap_or_else(|| format!("inventaire-sunustock.{default_ext}"));
                let bytes = resp.binary().await.map_err(map_gloo_error)?;
                return Ok(DownloadedFile {
                    bytes,
                    content_type,
                    filename,
                });
            }
            Err(extract_error_response(resp).await)
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (full_path, default_ext, bearer, opts);
            Err(ApiClientError::Network(
                "Client HTTP WASM indisponible hors navigateur.".to_owned(),
            ))
        }
    }

    async fn post_empty_with_bearer<B: Serialize>(
        &self,
        route: &str,
        body: &B,
        bearer: Option<&str>,
    ) -> Result<(), ApiClientError> {
        #[cfg(target_arch = "wasm32")]
        {
            let full_path = self.url(route);
            let serialized = serde_json::to_string(body)
                .map_err(|err| ApiClientError::Deserialization(err.to_string()))?;

            let mut builder = RequestBuilder::new(&full_path)
                .method(Method::POST)
                .credentials(RequestCredentials::SameOrigin)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .header("Accept", "application/json")
                .header("Content-Type", "application/json");
            if let Some(tok) = bearer {
                builder = builder.header("Authorization", &format!("Bearer {tok}"));
            }
            let req = builder.body(serialized).map_err(map_gloo_error)?;
            let resp = req.send().await.map_err(map_gloo_error)?;
            if resp.ok() {
                return Ok(());
            }
            Err(extract_error_response(resp).await)
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (route, body, bearer);
            Err(ApiClientError::Network(
                "Client HTTP WASM indisponible hors navigateur.".to_owned(),
            ))
        }
    }

    async fn send_text_once(
        &self,
        action: &HttpAction,
        full_path: &str,
        bearer: Option<&str>,
        opts: &RequestOptions,
    ) -> Result<String, ApiClientError> {
        #[cfg(target_arch = "wasm32")]
        {
            let method = match action {
                HttpAction::Get => Method::GET,
                HttpAction::PostNoBody | HttpAction::PostJson(_) => Method::POST,
                HttpAction::PatchJson(_) => Method::PATCH,
                HttpAction::DeleteNoBody => Method::DELETE,
            };
            let mut builder = RequestBuilder::new(full_path)
                .method(method)
                .credentials(RequestCredentials::SameOrigin)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .header("Accept", "application/json")
                .abort_signal(opts.abort_signal.as_ref());

            if let Some(tok) = bearer {
                builder = builder.header("Authorization", &format!("Bearer {tok}"));
            }
            if let Some(ref idem) = opts.idempotency_key {
                builder = builder.header(IDEMPOTENCY_HEADER_NAME, idem);
            }
            let req = match action {
                HttpAction::PostJson(payload) | HttpAction::PatchJson(payload) => builder
                    .header("Content-Type", "application/json")
                    .body(payload.clone())
                    .map_err(map_gloo_error)?,
                HttpAction::Get | HttpAction::PostNoBody | HttpAction::DeleteNoBody => {
                    builder.build().map_err(map_gloo_error)?
                }
            };

            let resp = req.send().await.map_err(map_gloo_error)?;
            if resp.ok() {
                return resp.text().await.map_err(map_gloo_error);
            }
            Err(extract_error_response(resp).await)
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (action, full_path, bearer, opts);
            Err(ApiClientError::Network(
                "Client HTTP WASM indisponible hors navigateur.".to_owned(),
            ))
        }
    }
}

fn serialize_json_body<B: Serialize>(body: &B) -> Result<String, ApiClientError> {
    serde_json::to_string(body).map_err(|err| ApiClientError::Deserialization(err.to_string()))
}

fn parse_json_response<R: DeserializeOwned>(text: &str) -> Result<R, ApiClientError> {
    serde_json::from_str::<R>(text).map_err(|err| ApiClientError::Deserialization(err.to_string()))
}

/// Encode un segment d'URL ou paramètre de requête selon RFC 3986 (sans dépendance externe).
#[must_use]
pub fn percent_encode_component(raw: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

enum HttpAction {
    Get,
    PostNoBody,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    PostJson(String),
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    PatchJson(String),
    DeleteNoBody,
}

fn append_warehouse_query(base_route: &str, warehouse_id: Option<&str>) -> String {
    match warehouse_id {
        Some(wh) if !wh.trim().is_empty() && wh != "all" => {
            if base_route.contains('?') {
                format!("{base_route}&warehouse_id={wh}")
            } else {
                format!("{base_route}?warehouse_id={wh}")
            }
        }
        _ => base_route.to_owned(),
    }
}

/// Extrait un nom de fichier sûr depuis `Content-Disposition` (sans caractère de traversée de chemin).
#[must_use]
pub fn parse_content_disposition_filename(header: &str) -> Option<String> {
    let raw = header
        .split(';')
        .map(str::trim)
        .find_map(|part| part.strip_prefix("filename="))?;
    let clean = raw
        .trim_matches('"')
        .rsplit(['/', '\\'])
        .next()
        .map_or("", str::trim);
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_owned())
    }
}

/// Crée une `blob:` URL temporaire pour afficher un média protégé par `Bearer` dans `<img src=...>`.
#[must_use]
pub fn create_blob_object_url(file: &DownloadedFile) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        let arr = js_sys::Uint8Array::from(file.bytes.as_slice());
        let parts = js_sys::Array::of1(&arr.into());
        let bag = web_sys::BlobPropertyBag::new();
        bag.set_type(&file.content_type);
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &bag).ok()?;
        web_sys::Url::create_object_url_with_blob(&blob).ok()
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = file;
        None
    }
}

/// Libère une `blob:` URL précédemment allouée via `create_blob_object_url`.
pub fn revoke_blob_object_url(url: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = web_sys::Url::revoke_object_url(url);
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = url;
    }
}

/// Déclenche le téléchargement navigateur d'un fichier binaire déjà récupéré via `Bearer`.
pub fn trigger_browser_download(file: &DownloadedFile) -> Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    {
        let win = web_sys::window().ok_or_else(|| String::from("window indisponible"))?;
        let doc = win
            .document()
            .ok_or_else(|| String::from("document indisponible"))?;
        let body = doc
            .body()
            .ok_or_else(|| String::from("body indisponible"))?;

        let arr = js_sys::Uint8Array::from(file.bytes.as_slice());
        let parts = js_sys::Array::of1(&arr.into());
        let bag = web_sys::BlobPropertyBag::new();
        bag.set_type(&file.content_type);
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &bag)
            .map_err(|_| String::from("Création Blob impossible"))?;
        let url = web_sys::Url::create_object_url_with_blob(&blob)
            .map_err(|_| String::from("Création ObjectURL impossible"))?;

        let anchor = doc
            .create_element("a")
            .map_err(|_| String::from("Création lien téléchargement impossible"))?
            .dyn_into::<web_sys::HtmlAnchorElement>()
            .map_err(|_| String::from("Conversion lien impossible"))?;
        anchor.set_class_name("ui-sr-only");
        anchor.set_href(&url);
        anchor.set_download(&file.filename);
        let _ = body.append_child(&anchor);
        anchor.click();
        anchor.remove();
        let _ = web_sys::Url::revoke_object_url(&url);
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = file;
        Err(String::from("Téléchargement indisponible hors navigateur."))
    }
}

#[cfg(target_arch = "wasm32")]
fn map_gloo_error(err: gloo_net::Error) -> ApiClientError {
    match err {
        gloo_net::Error::JsError(ref js_err) if js_err.name == "AbortError" => {
            ApiClientError::Aborted
        }
        other => ApiClientError::Network(other.to_string()),
    }
}

#[cfg(target_arch = "wasm32")]
async fn extract_error_response(resp: gloo_net::http::Response) -> ApiClientError {
    let status = resp.status();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.trim().parse::<u64>().ok());
    let body_text = resp.text().await.unwrap_or_default();
    let problem = serde_json::from_str::<ProblemDetails>(&body_text).ok();
    map_problem_details(status, problem, &body_text, retry_after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::task::{Context, Poll, Waker};

    fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, &'static str> {
        let mut cx = Context::from_waker(Waker::noop());
        let mut pinned = std::pin::pin!(fut);
        match pinned.as_mut().poll(&mut cx) {
            Poll::Ready(val) => Ok(val),
            Poll::Pending => Err("future bloquée inattendue"),
        }
    }

    #[test]
    fn retry_401_rule_excludes_auth_paths_and_allows_single_replay() {
        assert!(is_auth_path("/api/v1/auth/login"));
        assert!(is_auth_path("/api/v1/auth/refresh"));
        assert!(is_auth_path("/api/v1/auth/logout"));
        assert!(is_auth_path("/api/v1/auth/me"));
        assert!(!is_auth_path("/api/v1/warehouses"));
        assert!(!is_auth_path("/api/v1/stock/sales"));

        assert!(!should_attempt_refresh_on_401(
            "/api/v1/auth/refresh",
            false,
            true
        ));
        assert!(!should_attempt_refresh_on_401(
            "/api/v1/auth/login",
            false,
            true
        ));
        assert!(!should_attempt_refresh_on_401(
            "/api/v1/auth/me",
            false,
            true
        ));
        assert!(!should_attempt_refresh_on_401(
            "/api/v1/warehouses",
            true,
            true
        ));
        assert!(!should_attempt_refresh_on_401(
            "/api/v1/warehouses",
            false,
            false
        ));
        assert!(should_attempt_refresh_on_401(
            "/api/v1/warehouses",
            false,
            true
        ));
    }

    #[test]
    fn execute_with_401_policy_replays_once_only_after_successful_refresh() {
        let exec_calls = Cell::new(0u32);
        let refresh_calls = Cell::new(0u32);

        let res = block_on_ready(execute_with_401_policy(
            "/api/v1/warehouses",
            true,
            Some("stale-token".to_owned()),
            |tok| {
                let n = exec_calls.get() + 1;
                exec_calls.set(n);
                Box::pin(async move {
                    if n == 1 {
                        assert_eq!(tok.as_deref(), Some("stale-token"));
                        Err(ApiClientError::Unauthorized("expiré".to_owned()))
                    } else {
                        assert_eq!(tok.as_deref(), Some("fresh-token"));
                        Ok("ok-replayed")
                    }
                })
            },
            || {
                refresh_calls.set(refresh_calls.get() + 1);
                Box::pin(async { Ok("fresh-token".to_owned()) })
            },
        ));
        assert_eq!(res, Ok(Ok("ok-replayed")));
        assert_eq!(exec_calls.get(), 2);
        assert_eq!(refresh_calls.get(), 1);
    }

    #[test]
    fn execute_with_401_policy_never_replays_when_refresh_fails_or_on_auth_routes() {
        let exec_calls = Cell::new(0u32);
        let refresh_calls = Cell::new(0u32);

        // 1. Refresh échoue => aucun rejeu
        let res_fail = block_on_ready(execute_with_401_policy(
            "/api/v1/warehouses",
            true,
            Some("stale".to_owned()),
            |_| {
                exec_calls.set(exec_calls.get() + 1);
                Box::pin(async { Err::<(), _>(ApiClientError::Unauthorized("expiré".to_owned())) })
            },
            || {
                refresh_calls.set(refresh_calls.get() + 1);
                Box::pin(async { Err(ApiClientError::Unauthorized("révoqué".to_owned())) })
            },
        ));
        assert!(matches!(res_fail, Ok(Err(ApiClientError::Unauthorized(_)))));
        assert_eq!(exec_calls.get(), 1);
        assert_eq!(refresh_calls.get(), 1);

        // 2. Route /auth/* => aucun refresh même si 401
        exec_calls.set(0);
        refresh_calls.set(0);
        let res_auth = block_on_ready(execute_with_401_policy(
            "/api/v1/auth/me",
            true,
            Some("stale".to_owned()),
            |_| {
                exec_calls.set(exec_calls.get() + 1);
                Box::pin(async { Err::<(), _>(ApiClientError::Unauthorized("401".to_owned())) })
            },
            || {
                refresh_calls.set(refresh_calls.get() + 1);
                Box::pin(async { Ok("fresh".to_owned()) })
            },
        ));
        assert!(matches!(res_auth, Ok(Err(ApiClientError::Unauthorized(_)))));
        assert_eq!(exec_calls.get(), 1);
        assert_eq!(refresh_calls.get(), 0);
    }

    #[test]
    fn percent_encodes_spaces_accents_and_reserved_chars() {
        assert_eq!(
            percent_encode_component("ciment 32,5+fer&co"),
            "ciment%2032%2C5%2Bfer%26co"
        );
        assert_eq!(
            percent_encode_component("béton/4006381333931"),
            "b%C3%A9ton%2F4006381333931"
        );
        assert_eq!(percent_encode_component("ABC-123_z.~"), "ABC-123_z.~");
    }
}
