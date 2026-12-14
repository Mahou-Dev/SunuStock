//! Extracteurs Axum (`AuthUser`, `RequireRole`, `RequirePermission`) et extraction IP client.

use crate::AppState;
use crate::error::ApiError;
use axum::Json;
use axum::body::Bytes;
use axum::extract::multipart::{Multipart, MultipartRejection};
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{ConnectInfo, FromRequest, FromRequestParts, Path, Query, Request};
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use serde::de::DeserializeOwned;
use std::marker::PhantomData;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use sunustock_application::{AuthenticatedPrincipal, RequestContext};
use sunustock_domain::{Permission, Role};

/// Nom du cookie `HttpOnly` transportant le refresh token.
pub const REFRESH_COOKIE_NAME: &str = "sunustock_refresh_token";

/// Extrait l'adresse IP client depuis `X-Forwarded-For`, `X-Real-IP` ou `ConnectInfo<SocketAddr>`.
#[must_use]
pub fn extract_client_ip(parts: &Parts) -> Option<String> {
    if let Some(xff) = parts
        .headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        && let Some(first) = xff.split(',').next().map(str::trim)
        && first.parse::<IpAddr>().is_ok()
    {
        return Some(first.to_owned());
    }

    if let Some(real_ip) = parts
        .headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        && real_ip.parse::<IpAddr>().is_ok()
    {
        return Some(real_ip.to_owned());
    }

    if let Some(ConnectInfo(addr)) = parts.extensions.get::<ConnectInfo<SocketAddr>>() {
        return Some(addr.ip().to_string());
    }

    Some(IpAddr::V4(Ipv4Addr::LOCALHOST).to_string())
}

/// Extrait le jeton Bearer depuis l'en-tête `Authorization`.
#[must_use]
pub fn extract_bearer_token(parts: &Parts) -> Option<&str> {
    let raw = parts.headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = raw.split_once(' ')?;
    if scheme.eq_ignore_ascii_case("bearer") && !token.trim().is_empty() {
        Some(token.trim())
    } else {
        None
    }
}

/// Extrait la valeur du cookie `sunustock_refresh_token` s'il est présent dans `Cookie`.
#[must_use]
pub fn extract_refresh_cookie(parts: &Parts) -> Option<String> {
    let raw = parts.headers.get(header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        let Some((name, value)) = pair.trim().split_once('=') else {
            continue;
        };
        if name.trim() == REFRESH_COOKIE_NAME && !value.trim().is_empty() {
            return Some(value.trim().to_owned());
        }
    }
    None
}

/// Extrait l'en-tête HTTP optionnel `User-Agent`.
#[must_use]
pub fn extract_user_agent(parts: &Parts) -> Option<String> {
    parts
        .headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Extrait l'identifiant de corrélation de la requête (`X-Request-Id` généré par `SetRequestIdLayer`).
#[must_use]
pub fn extract_correlation_id(parts: &Parts) -> Option<String> {
    parts
        .headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Extracteur du contexte de requête (IP client, User-Agent et identifiant de corrélation pour l'audit).
pub struct ClientContext(pub RequestContext);

impl FromRequestParts<AppState> for ClientContext {
    type Rejection = ApiError;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &AppState,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        std::future::ready(Ok(Self(RequestContext {
            actor_ip: extract_client_ip(parts),
            user_agent: extract_user_agent(parts),
            correlation_id: extract_correlation_id(parts),
        })))
    }
}

/// Extracteur Axum validant le jeton `Authorization: Bearer <jwt>` et l'état actif du compte.
pub struct AuthUser(pub AuthenticatedPrincipal);

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = extract_bearer_token(parts)
            .ok_or_else(|| ApiError::unauthorized("En-tête Authorization Bearer manquant."))?;
        let principal = state.auth().authenticate_bearer(token).await?;
        Ok(Self(principal))
    }
}

/// Marqueur statique d'un ensemble de rôles requis pour `RequireRole<R>`.
pub trait RoleRequirement: Send + Sync + 'static {
    /// Retourne `true` si le rôle est autorisé.
    fn allows(role: Role) -> bool;
}

/// Exige strictement le rôle `Admin`.
pub struct AdminOnly;
impl RoleRequirement for AdminOnly {
    fn allows(role: Role) -> bool {
        role == Role::Admin
    }
}

/// Exige `Admin` ou `StockManager`.
pub struct ManagerOrAdmin;
impl RoleRequirement for ManagerOrAdmin {
    fn allows(role: Role) -> bool {
        matches!(role, Role::Admin | Role::StockManager)
    }
}

/// Garde déclaratif Axum vérifiant l'authentification puis le rôle requis (`403` si insuffisant).
pub struct RequireRole<R: RoleRequirement>(pub AuthenticatedPrincipal, pub PhantomData<R>);

impl<R: RoleRequirement> FromRequestParts<AppState> for RequireRole<R> {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let AuthUser(principal) = AuthUser::from_request_parts(parts, state).await?;
        if !R::allows(principal.role) {
            return Err(ApiError::forbidden());
        }
        Ok(Self(principal, PhantomData))
    }
}

/// Marqueur statique d'une permission RBAC requise pour `RequirePermission<P>`.
pub trait PermissionRequirement: Send + Sync + 'static {
    /// Permission requise.
    const REQUIRED: Permission;
}

/// Exige la permission `Permission::UsersManage`.
pub struct PermUsersManage;
impl PermissionRequirement for PermUsersManage {
    const REQUIRED: Permission = Permission::UsersManage;
}

/// Exige la permission `Permission::CatalogRead`.
pub struct PermCatalogRead;
impl PermissionRequirement for PermCatalogRead {
    const REQUIRED: Permission = Permission::CatalogRead;
}

/// Exige la permission `Permission::CatalogWrite`.
pub struct PermCatalogWrite;
impl PermissionRequirement for PermCatalogWrite {
    const REQUIRED: Permission = Permission::CatalogWrite;
}

/// Exige la permission `Permission::CatalogArchive`.
pub struct PermCatalogArchive;
impl PermissionRequirement for PermCatalogArchive {
    const REQUIRED: Permission = Permission::CatalogArchive;
}

/// Exige la permission `Permission::SupplierRead`.
pub struct PermSupplierRead;
impl PermissionRequirement for PermSupplierRead {
    const REQUIRED: Permission = Permission::SupplierRead;
}

/// Exige la permission `Permission::SupplierWrite`.
pub struct PermSupplierWrite;
impl PermissionRequirement for PermSupplierWrite {
    const REQUIRED: Permission = Permission::SupplierWrite;
}

/// Exige la permission `Permission::PurchaseOrderRead`.
pub struct PermPurchaseOrderRead;
impl PermissionRequirement for PermPurchaseOrderRead {
    const REQUIRED: Permission = Permission::PurchaseOrderRead;
}

/// Exige la permission `Permission::PurchaseOrderWrite`.
pub struct PermPurchaseOrderWrite;
impl PermissionRequirement for PermPurchaseOrderWrite {
    const REQUIRED: Permission = Permission::PurchaseOrderWrite;
}

/// Exige la permission `Permission::PurchaseOrderReceive`.
pub struct PermPurchaseOrderReceive;
impl PermissionRequirement for PermPurchaseOrderReceive {
    const REQUIRED: Permission = Permission::PurchaseOrderReceive;
}

/// Exige la permission `Permission::SupplierPaymentRead` (`Admin`, ou `StockManager` cloisonné fail-closed).
pub struct PermSupplierPaymentRead;
impl PermissionRequirement for PermSupplierPaymentRead {
    const REQUIRED: Permission = Permission::SupplierPaymentRead;
}

/// Exige la permission `Permission::SupplierPaymentManage` (Administrateur uniquement — `SoD`).
pub struct PermSupplierPaymentManage;
impl PermissionRequirement for PermSupplierPaymentManage {
    const REQUIRED: Permission = Permission::SupplierPaymentManage;
}

/// Exige la permission `Permission::StockRead`.
pub struct PermStockRead;
impl PermissionRequirement for PermStockRead {
    const REQUIRED: Permission = Permission::StockRead;
}

/// Exige la permission `Permission::StockMovementsRead`.
pub struct PermStockMovementsRead;
impl PermissionRequirement for PermStockMovementsRead {
    const REQUIRED: Permission = Permission::StockMovementsRead;
}

/// Exige la permission `Permission::SaleCreate`.
pub struct PermSaleCreate;
impl PermissionRequirement for PermSaleCreate {
    const REQUIRED: Permission = Permission::SaleCreate;
}

/// Exige la permission `Permission::StockLossAndAdjustment`.
pub struct PermStockLossAndAdjustment;
impl PermissionRequirement for PermStockLossAndAdjustment {
    const REQUIRED: Permission = Permission::StockLossAndAdjustment;
}

/// Exige la permission `Permission::StockTransfer`.
pub struct PermStockTransfer;
impl PermissionRequirement for PermStockTransfer {
    const REQUIRED: Permission = Permission::StockTransfer;
}

/// Exige la permission `Permission::AuditLogRead` (Administrateur uniquement — `RG-24`).
pub struct PermAuditLogRead;
impl PermissionRequirement for PermAuditLogRead {
    const REQUIRED: Permission = Permission::AuditLogRead;
}

/// Exige la permission `Permission::AlertBannerRead` (`Admin`, `StockManager`, et `Seller` en lecture seule cloisonnée).
pub struct PermAlertBannerRead;
impl PermissionRequirement for PermAlertBannerRead {
    const REQUIRED: Permission = Permission::AlertBannerRead;
}

/// Exige la permission `Permission::AlertManage` (`Admin` & `StockManager` — acquittement et règles).
pub struct PermAlertManage;
impl PermissionRequirement for PermAlertManage {
    const REQUIRED: Permission = Permission::AlertManage;
}

/// Exige la permission `Permission::NotificationsManage` (Administrateur uniquement — file d'envoi et retry).
pub struct PermNotificationsManage;
impl PermissionRequirement for PermNotificationsManage {
    const REQUIRED: Permission = Permission::NotificationsManage;
}

/// Exige la permission `Permission::AnalyticsDashboardRead` (`Admin` & `StockManager`).
pub struct PermAnalyticsDashboardRead;
impl PermissionRequirement for PermAnalyticsDashboardRead {
    const REQUIRED: Permission = Permission::AnalyticsDashboardRead;
}

/// Exige la permission `Permission::OwnSalesSummaryRead` (`Admin`, `StockManager`, et `Seller` cloisonné).
pub struct PermOwnSalesSummaryRead;
impl PermissionRequirement for PermOwnSalesSummaryRead {
    const REQUIRED: Permission = Permission::OwnSalesSummaryRead;
}

/// Exige la permission `Permission::ReportsExport` (`Admin` & `StockManager` — exports CSV).
pub struct PermReportsExport;
impl PermissionRequirement for PermReportsExport {
    const REQUIRED: Permission = Permission::ReportsExport;
}

/// Extrait l'en-tête HTTP optionnel `Idempotency-Key`.
#[must_use]
pub fn extract_idempotency_key(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Garde déclaratif Axum vérifiant l'authentification puis une permission de `docs/permissions-matrix.md`.
pub struct RequirePermission<P: PermissionRequirement>(
    pub AuthenticatedPrincipal,
    pub PhantomData<P>,
);

impl<P: PermissionRequirement> FromRequestParts<AppState> for RequirePermission<P> {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let AuthUser(principal) = AuthUser::from_request_parts(parts, state).await?;
        if !principal.has_permission(P::REQUIRED) {
            return Err(ApiError::forbidden());
        }
        Ok(Self(principal, PhantomData))
    }
}

// =============================================================================
// Extracteurs HTTP convertissant tout rejet Axum en RFC 7807 (application/problem+json)
// =============================================================================

/// Extracteur `Json<T>` convertissant toute `JsonRejection` en [`ApiError`] (`application/problem+json`).
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(JsonRejection::JsonDataError(err)) => Err(ApiError::validation(
                "body",
                format!("Données JSON invalides : {err}"),
            )),
            Err(JsonRejection::JsonSyntaxError(err)) => Err(ApiError::bad_request(format!(
                "Corps JSON mal formé : {err}"
            ))),
            Err(JsonRejection::MissingJsonContentType(_)) => Err(ApiError::unsupported_media_type(
                "L'en-tête Content-Type: application/json est requis.",
            )),
            Err(JsonRejection::BytesRejection(err)) => {
                if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    Err(ApiError::payload_too_large(
                        "La charge utile dépasse la limite autorisée.",
                    ))
                } else {
                    Err(ApiError::bad_request(format!(
                        "Lecture du corps HTTP impossible : {err}"
                    )))
                }
            }
            Err(other) => Err(ApiError::bad_request(format!(
                "Corps JSON invalide : {other}"
            ))),
        }
    }
}

fn is_json_content_type(content_type: Option<&str>) -> bool {
    let Some(raw) = content_type else {
        return false;
    };
    let essence = raw
        .split(';')
        .next()
        .map_or_default(str::trim)
        .to_ascii_lowercase();
    essence == "application/json"
        || (essence.starts_with("application/") && essence.ends_with("+json"))
}

/// Extracteur `Option<Json<T>>` convertissant tout rejet en [`ApiError`] RFC 7807.
///
/// Un corps vide retourne `Ok(OptionalApiJson(None))` sans exiger `Content-Type` ; un corps
/// non vide exige `application/json` (`415`) puis valide syntaxe (`400`) et données (`422`).
pub struct OptionalApiJson<T>(pub Option<T>);

impl<S, T> FromRequest<S> for OptionalApiJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let content_type = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);

        let bytes = match Bytes::from_request(req, state).await {
            Ok(b) => b,
            Err(err) => {
                if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    return Err(ApiError::payload_too_large(
                        "La charge utile dépasse la limite autorisée.",
                    ));
                }
                return Err(ApiError::bad_request(format!(
                    "Lecture du corps HTTP impossible : {err}"
                )));
            }
        };

        if bytes.is_empty() {
            return Ok(Self(None));
        }

        if !is_json_content_type(content_type.as_deref()) {
            return Err(ApiError::unsupported_media_type(
                "L'en-tête Content-Type: application/json est requis.",
            ));
        }

        match serde_json::from_slice::<T>(&bytes) {
            Ok(value) => Ok(Self(Some(value))),
            Err(err) if err.is_data() => Err(ApiError::validation(
                "body",
                format!("Données JSON invalides : {err}"),
            )),
            Err(err) => Err(ApiError::bad_request(format!(
                "Corps JSON mal formé : {err}"
            ))),
        }
    }
}

/// Extracteur `Path<T>` convertissant toute `PathRejection` en `400 Bad Request` RFC 7807.
pub struct ApiPath<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiPath<T>
where
    Path<T>: FromRequestParts<S, Rejection = PathRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Path::<T>::from_request_parts(parts, state).await {
            Ok(Path(value)) => Ok(Self(value)),
            Err(err) => Err(ApiError::bad_request(format!(
                "Paramètre de chemin invalide : {err}"
            ))),
        }
    }
}

/// Extracteur `Query<T>` convertissant toute `QueryRejection` en `400 Bad Request` RFC 7807.
pub struct ApiQuery<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiQuery<T>
where
    Query<T>: FromRequestParts<S, Rejection = QueryRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(value)) => Ok(Self(value)),
            Err(err) => Err(ApiError::bad_request(format!(
                "Paramètres de requête invalides : {err}"
            ))),
        }
    }
}

/// Extracteur `Multipart` convertissant toute `MultipartRejection` en RFC 7807 (`415` / `400`).
pub struct ApiMultipart(pub Multipart);

impl<S> FromRequest<S> for ApiMultipart
where
    Multipart: FromRequest<S, Rejection = MultipartRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let is_multipart = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|raw| raw.split(';').next())
            .is_some_and(|essence| essence.trim().eq_ignore_ascii_case("multipart/form-data"));
        if !is_multipart {
            return Err(ApiError::unsupported_media_type(
                "L'en-tête Content-Type: multipart/form-data est requis.",
            ));
        }

        match Multipart::from_request(req, state).await {
            Ok(multipart) => Ok(Self(multipart)),
            Err(err) => match err.status() {
                StatusCode::UNSUPPORTED_MEDIA_TYPE => Err(ApiError::unsupported_media_type(
                    "L'en-tête Content-Type: multipart/form-data est requis.",
                )),
                StatusCode::PAYLOAD_TOO_LARGE => Err(ApiError::payload_too_large(
                    "Le flux multipart dépasse la limite autorisée.",
                )),
                _ => Err(ApiError::bad_request(format!(
                    "Formulaire multipart invalide : {err}"
                ))),
            },
        }
    }
}
