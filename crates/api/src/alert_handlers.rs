//! Handlers HTTP Axum pour le module **Alertes automatiques & Notifications**
//! (`/api/v1/alerts*`, `/api/v1/alert-rules*`, `/api/v1/notifications*`).

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    ApiJson, ApiPath, ApiQuery, ClientContext, PermAlertBannerRead, PermAlertManage,
    PermNotificationsManage, RequirePermission,
};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use sunustock_application::{ListAlertsParams, ListNotificationsParams};
use sunustock_domain::{AlertId, AlertRuleId, NotificationId};
use sunustock_shared::{
    AlertDto, AlertListQueryParams, AlertListResponse, AlertRuleDto, AlertRuleListResponse,
    CreateAlertRuleRequest, NotificationListQueryParams, NotificationListResponse,
    NotificationOutboxDto, ProblemDetails, UpdateAlertRuleRequest,
};
use uuid::Uuid;

/// Liste filtrée et paginée des alertes (`GET /api/v1/alerts`).
///
/// - **Administrateur / Gestionnaire de stock** : accès complet (avec filtres produit/dépôt/type/statut).
/// - **Vendeur** : lecture seule cloisonnée strictement (fail-closed) sur ses dépôts affectés
///   (`user_warehouses`), projetée sur un DTO minimal de bandeau caisse (sans coût ni métadonnée interne).
#[utoipa::path(
    get,
    path = "/api/v1/alerts",
    tag = "Alertes",
    summary = "Liste paginée des alertes actives et historiques",
    description = "Filtre les alertes (`low_stock`, `out_of_stock`, `expiry_j30`, `expiry_j7`, `expired`) avec pagination curseur. \
                   Le rôle `Seller` reçoit un DTO minimal sans aucun coût, cloisonné à ses `user_warehouses`. Exige `alert.banner_read`.",
    security(("bearer_auth" = [])),
    params(AlertListQueryParams),
    responses(
        (status = 200, description = "Page d'alertes (DTO minimal pour le rôle Vendeur)", body = AlertListResponse),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Accès interdit au dépôt demandé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètre de filtre ou curseur invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_alerts_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertBannerRead>,
    ApiQuery(query): ApiQuery<AlertListQueryParams>,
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
    tag = "Alertes",
    summary = "Détail d'une alerte",
    description = "Consulte le détail d'une alerte (DTO minimal sans coûts pour `Seller`, cloisonné par dépôt). Exige `alert.banner_read`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'alerte")),
    responses(
        (status = 200, description = "Détail de l'alerte (DTO minimal pour le rôle Vendeur)", body = AlertDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Dépôt hors périmètre du Vendeur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Alerte introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_alert_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertBannerRead>,
    ApiPath(id): ApiPath<Uuid>,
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
    tag = "Alertes",
    summary = "Acquittement d'une alerte ouverte",
    description = "Fait passer une alerte `open` vers `acknowledged` et écrit l'action dans `audit_log` dans la même transaction. Exige `alert.manage`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'alerte à acquitter")),
    responses(
        (status = 200, description = "Alerte acquittée (`open` → `acknowledged`)", body = AlertDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur et au Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Alerte introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Transition d'état interdite (alerte déjà acquittée ou résolue)", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn acknowledge_alert_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertManage>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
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
    tag = "Alertes",
    summary = "Liste des règles de déclenchement d'alertes",
    description = "Retourne les règles de seuils et de péremption configurées. Exige `alert.manage` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Liste des règles d'alerte actives et inactives", body = AlertRuleListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur et au Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json")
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
    tag = "Alertes",
    summary = "Création d'une règle d'alerte",
    description = "Configure une règle de seuil ou de péremption, ses canaux (`in_app`, `email`, `sms`) et ses destinataires validés (actifs `Admin`/`StockManager`), avec trace `audit_log`. Exige `alert.manage`.",
    security(("bearer_auth" = [])),
    request_body = CreateAlertRuleRequest,
    responses(
        (status = 201, description = "Règle d'alerte créée", body = AlertRuleDto),
        (status = 400, description = "Syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur et au Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Une règle active de même périmètre existe déjà", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Règle, seuils ou destinataires invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn create_alert_rule_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertManage>,
    ClientContext(ctx): ClientContext,
    ApiJson(req): ApiJson<CreateAlertRuleRequest>,
) -> Result<(StatusCode, Json<AlertRuleDto>), ApiError> {
    let created = state.alerts().create_alert_rule(&actor, &req, &ctx).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Met à jour partiellement une règle d'alerte (`PATCH /api/v1/alert-rules/{id}`), auditée dans la même transaction.
#[utoipa::path(
    patch,
    path = "/api/v1/alert-rules/{id}",
    tag = "Alertes",
    summary = "Mise à jour d'une règle d'alerte",
    description = "Modifie les seuils, canaux ou destinataires validés d'une règle et journalise dans `audit_log`. Exige `alert.manage`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la règle d'alerte")),
    request_body = UpdateAlertRuleRequest,
    responses(
        (status = 200, description = "Règle d'alerte mise à jour", body = AlertRuleDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur et au Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Règle introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètres ou destinataires invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn update_alert_rule_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertManage>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UpdateAlertRuleRequest>,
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
    tag = "Alertes",
    summary = "Suppression d'une règle d'alerte",
    description = "Supprime une règle de déclenchement et écrit l'action dans `audit_log`. Exige `alert.manage`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la règle d'alerte")),
    responses(
        (status = 204, description = "Règle d'alerte supprimée"),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur et au Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Règle introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn delete_alert_rule_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAlertManage>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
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
    tag = "Alertes",
    summary = "État de la file d'envoi des notifications",
    description = "Supervise les envois persistés (`pending`, `processing`, `sent`, `failed`) et les dépassements de quota SMS journalier. Exige `notifications.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    params(NotificationListQueryParams),
    responses(
        (status = 200, description = "Page de notifications", body = NotificationListResponse),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètre de filtre ou curseur invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_notifications_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermNotificationsManage>,
    ApiQuery(query): ApiQuery<NotificationListQueryParams>,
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
    tag = "Alertes",
    summary = "Relance manuelle d'une notification en échec",
    description = "Remet en file (`failed` → `pending`) une notification ayant épuisé ses tentatives et trace l'action dans `audit_log`. Exige `notifications.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la notification en échec")),
    responses(
        (status = 200, description = "Notification remise en file (`failed` → `pending`) et auditée", body = NotificationOutboxDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Notification introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "La notification n'est pas en statut `failed`", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn retry_notification_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermNotificationsManage>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<NotificationOutboxDto>, ApiError> {
    let retried = state
        .alerts()
        .retry_notification(&actor, NotificationId::from_uuid(id), &ctx)
        .await?;
    Ok(Json(retried))
}
