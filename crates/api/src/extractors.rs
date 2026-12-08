//! Extracteurs Axum (`AuthUser`, `RequireRole`, `RequirePermission`) et extraction IP client.

use crate::AppState;
use crate::error::ApiError;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::header;
use axum::http::request::Parts;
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
