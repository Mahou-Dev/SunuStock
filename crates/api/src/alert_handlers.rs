//! Handlers HTTP Axum pour le module **Alertes automatiques & Notifications**
//! (`/api/v1/alerts*`, `/api/v1/alert-rules*`, `/api/v1/notifications*`).

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    ClientContext, PermAlertBannerRead, PermAlertManage, PermNotificationsManage, RequirePermission,
};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use sunustock_application::{ListAlertsParams, ListNotificationsParams};
use sunustock_domain::{AlertId, AlertRuleId, NotificationId};
use sunustock_shared::{
    AlertDto, AlertListResponse, AlertRuleDto, AlertRuleListResponse, CreateAlertRuleRequest,
    NotificationListResponse, NotificationOutboxDto, ProblemDetails, UpdateAlertRuleRequest,
};
use utoipa::IntoParams;
use uuid::Uuid;

/// Paramètres de requête de `GET /api/v1/alerts`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AlertListQueryParams {
    /// Filtre par statut (`open`, `acknowledged`, `resolved`).
    #[param(example = "open")]
    pub status: Option<String>,
    /// Filtre par type (`low_stock`, `out_of_stock`, `expiry_j30`, `expiry_j7`, `expired`).
    #[param(example = "low_stock")]
    pub alert_type: Option<String>,
    /// Filtre par identifiant UUID de produit.
    pub product_id: Option<Uuid>,
    /// Filtre par identifiant UUID de dépôt (cloisonné aux dépôts affectés pour un Vendeur).
    pub warehouse_id: Option<Uuid>,
    /// Taille de page (`1..=100`, défaut `25`).
    #[param(example = 25)]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    pub cursor: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/notifications`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct NotificationListQueryParams {
    /// Filtre par statut (`pending`, `processing`, `sent`, `failed`).
    #[param(example = "failed")]
    pub status: Option<String>,
    /// Filtre par canal (`email`, `sms`, `in_app`).
    #[param(example = "sms")]
    pub channel: Option<String>,
    /// Filtre par identifiant UUID d'alerte source.
    pub alert_id: Option<Uuid>,
    /// Taille de page (`1..=100`, défaut `25`).
    #[param(example = 25)]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    pub cursor: Option<String>,
}

/// Liste filtrée et paginée des alertes (`GET /api/v1/alerts`).
///
/// - **Administrateur / Gestionnaire de stock** : accès complet (avec filtres produit/dépôt/type/statut).
/// - **Vendeur** : lecture seule cloisonnée strictement (fail-closed) sur ses dépôts affectés
///   (`user_warehouses`), projetée sur un DTO minimal de bandeau caisse (sans coût ni métadonnée interne).
#[utoipa::path(
    get,
    path = "/api/v1/alerts",
    tag = "alerts",
    security(("bearer_auth" = [])),
    params(AlertListQueryParams),
    responses(
        (status = 200, description = "Page d'alertes (DTO minimal pour le rôle Vendeur)", body = AlertListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès interdit au dépôt demandé", body = ProblemDetails),
        (status = 422, description = "Paramètre de filtre ou curseur invalide", body = ProblemDetails)
    )
)]
pub async fn list_alerts_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertBannerRead>,
    Query(query): Query<AlertListQueryParams>,
) -> Result<Json<AlertListResponse>, ApiError> {
    let params = ListAlertsParams {
        status: query.status,
        alert_type: query.alert_type,
        product_id: query.product_id,
        warehouse_id: query.warehouse_id,
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = state.alerts().list_alerts(&actor, &params).await?;
    Ok(Json(page))
}

/// Détail d'une alerte (`GET /api/v1/alerts/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/alerts/{id}",
    tag = "alerts",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'alerte")),
    responses(
        (status = 200, description = "Détail de l'alerte (DTO minimal pour le rôle Vendeur)", body = AlertDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Dépôt hors périmètre du Vendeur", body = ProblemDetails),
        (status = 404, description = "Alerte introuvable", body = ProblemDetails)
    )
)]
pub async fn get_alert_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertBannerRead>,
    Path(id): Path<Uuid>,
) -> Result<Json<AlertDto>, ApiError> {
    let alert = state
        .alerts()
        .get_alert(&actor, AlertId::from_uuid(id))
        .await?;
    Ok(Json(alert))
}

/// Acquitte une alerte ouverte (`POST /api/v1/alerts/{id}/acknowledge`), audité dans la même transaction.
#[utoipa::path(
    post,
    path = "/api/v1/alerts/{id}/acknowledge",
    tag = "alerts",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'alerte à acquitter")),
    responses(
        (status = 200, description = "Alerte acquittée (`open` → `acknowledged`)", body = AlertDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur et au Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Alerte introuvable", body = ProblemDetails),
        (status = 409, description = "Transition d'état interdite (alerte déjà acquittée ou résolue)", body = ProblemDetails)
    )
)]
pub async fn acknowledge_alert_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertManage>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
) -> Result<Json<AlertDto>, ApiError> {
    let alert = state
        .alerts()
        .acknowledge_alert(&actor, AlertId::from_uuid(id), &ctx)
        .await?;
    Ok(Json(alert))
}

/// Liste l'ensemble des règles d'alertes configurées (`GET /api/v1/alert-rules`).
#[utoipa::path(
    get,
    path = "/api/v1/alert-rules",
    tag = "alert-rules",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Liste des règles d'alerte actives et inactives", body = AlertRuleListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur et au Gestionnaire de stock", body = ProblemDetails)
    )
)]
pub async fn list_alert_rules_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertManage>,
) -> Result<Json<AlertRuleListResponse>, ApiError> {
    let list = state.alerts().list_alert_rules(&actor).await?;
    Ok(Json(list))
}

/// Crée une règle d'alerte (`POST /api/v1/alert-rules`), auditée dans la même transaction.
#[utoipa::path(
    post,
    path = "/api/v1/alert-rules",
    tag = "alert-rules",
    security(("bearer_auth" = [])),
    request_body = CreateAlertRuleRequest,
    responses(
        (status = 201, description = "Règle d'alerte créée", body = AlertRuleDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur et au Gestionnaire de stock", body = ProblemDetails),
        (status = 409, description = "Une règle active de même périmètre existe déjà", body = ProblemDetails),
        (status = 422, description = "Règle, seuils ou destinataires invalides", body = ProblemDetails)
    )
)]
pub async fn create_alert_rule_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertManage>,
    ClientContext(ctx): ClientContext,
    Json(req): Json<CreateAlertRuleRequest>,
) -> Result<(StatusCode, Json<AlertRuleDto>), ApiError> {
    let created = state.alerts().create_alert_rule(&actor, &req, &ctx).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Met à jour partiellement une règle d'alerte (`PATCH /api/v1/alert-rules/{id}`), auditée dans la même transaction.
#[utoipa::path(
    patch,
    path = "/api/v1/alert-rules/{id}",
    tag = "alert-rules",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la règle d'alerte")),
    request_body = UpdateAlertRuleRequest,
    responses(
        (status = 200, description = "Règle d'alerte mise à jour", body = AlertRuleDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur et au Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Règle introuvable", body = ProblemDetails),
        (status = 422, description = "Paramètres ou destinataires invalides", body = ProblemDetails)
    )
)]
pub async fn update_alert_rule_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertManage>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateAlertRuleRequest>,
) -> Result<Json<AlertRuleDto>, ApiError> {
    let updated = state
        .alerts()
        .update_alert_rule(&actor, AlertRuleId::from_uuid(id), &req, &ctx)
        .await?;
    Ok(Json(updated))
}

/// Supprime une règle d'alerte (`DELETE /api/v1/alert-rules/{id}`), auditée dans la même transaction.
#[utoipa::path(
    delete,
    path = "/api/v1/alert-rules/{id}",
    tag = "alert-rules",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la règle d'alerte")),
    responses(
        (status = 204, description = "Règle d'alerte supprimée"),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur et au Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Règle introuvable", body = ProblemDetails)
    )
)]
pub async fn delete_alert_rule_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertManage>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    state
        .alerts()
        .delete_alert_rule(&actor, AlertRuleId::from_uuid(id), &ctx)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Liste paginée de la file d'envoi de notifications (`GET /api/v1/notifications`, Administrateur uniquement).
#[utoipa::path(
    get,
    path = "/api/v1/notifications",
    tag = "notifications",
    security(("bearer_auth" = [])),
    params(NotificationListQueryParams),
    responses(
        (status = 200, description = "Page de notifications (`pending`, `processing`, `sent`, `failed`, dépassements de quota SMS)", body = NotificationListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails),
        (status = 422, description = "Paramètre de filtre ou curseur invalide", body = ProblemDetails)
    )
)]
pub async fn list_notifications_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermNotificationsManage>,
    Query(query): Query<NotificationListQueryParams>,
) -> Result<Json<NotificationListResponse>, ApiError> {
    let params = ListNotificationsParams {
        status: query.status,
        channel: query.channel,
        alert_id: query.alert_id,
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = state.alerts().list_notifications(&actor, &params).await?;
    Ok(Json(page))
}

/// Relance manuellement une notification en échec définitif (`POST /api/v1/notifications/{id}/retry`, Administrateur uniquement).
#[utoipa::path(
    post,
    path = "/api/v1/notifications/{id}/retry",
    tag = "notifications",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la notification en échec")),
    responses(
        (status = 200, description = "Notification remise en file (`failed` → `pending`) et auditée", body = NotificationOutboxDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails),
        (status = 404, description = "Notification introuvable", body = ProblemDetails),
        (status = 409, description = "La notification n'est pas en statut `failed`", body = ProblemDetails)
    )
)]
pub async fn retry_notification_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermNotificationsManage>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
) -> Result<Json<NotificationOutboxDto>, ApiError> {
    let retried = state
        .alerts()
        .retry_notification(&actor, NotificationId::from_uuid(id), &ctx)
        .await?;
    Ok(Json(retried))
}
