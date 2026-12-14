//! Handlers HTTP Axum pour le module **Audit, Traçabilité & Non-répudiation** (`/api/v1/audit*`).
//!
//! Strictement réservé au rôle **Administrateur** (`Permission::AuditLogRead`), en lecture seule
//! (aucune route de modification ou suppression) et auto-audité sur chaque consultation/export.

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{ApiPath, ApiQuery, ClientContext, PermAuditLogRead, RequirePermission};
use axum::Json;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use chrono::Utc;
use sunustock_application::{
    AuditCursor, CSV_EXPORT_BATCH_SIZE, ExportAuditParams, ListAuditParams, VerifyAuditParams,
    format_audit_csv_header, format_audit_csv_record,
};
use sunustock_domain::AuditEventId;
use sunustock_shared::{
    AuditEntryDetailDto, AuditExportQueryParams, AuditListQueryParams, AuditListResponse,
    AuditVerifyQueryParams, AuditVerifyResponse, ProblemDetails,
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

/// Liste filtrée et paginée par curseur keyset de la piste d'audit (`GET /api/v1/audit`).
#[utoipa::path(
    get,
    path = "/api/v1/audit",
    tag = "Audit",
    summary = "Journal d'audit immuable (paginé)",
    description = "Liste les événements du journal d'audit chaîné SHA-256 par curseur keyset. \
                   La consultation est elle-même enregistrée dans `audit_log`. Exige `audit.read` (`Admin`).",
    security(("bearer_auth" = [])),
    params(AuditListQueryParams),
    responses(
        (status = 200, description = "Page d'entrées d'audit", body = AuditListResponse),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètre de filtre ou curseur invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_audit_events_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAuditLogRead>,
    ClientContext(ctx): ClientContext,
    ApiQuery(query): ApiQuery<AuditListQueryParams>,
) -> Result<Json<AuditListResponse>, ApiError> {
    let params = ListAuditParams {
        actor_id: query.actor_id,
        action: query.action,
        resource_type: query.resource_type,
        resource_id: query.resource_id,
        from: query.from,
        to: query.to,
        outcome: query.outcome,
        order: query.order,
        limit: query.limit,
        cursor: query.cursor,
    };
    let res = state.audit().list_events(&actor, &params, &ctx).await?;
    Ok(Json(res))
}

/// Détail complet d'une entrée d'audit avec diff avant/après lisible (`GET /api/v1/audit/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/audit/{id}",
    tag = "Audit",
    summary = "Détail d'une entrée d'audit",
    description = "Retourne l'événement complet avec les champs différentiels uniquement (champs sensibles expurgés). Exige `audit.read` (`Admin`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'entrée d'audit")),
    responses(
        (status = 200, description = "Entrée d'audit détaillée avec champs modifiés uniquement", body = AuditEntryDetailDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Entrée d'audit introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_audit_event_detail_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAuditLogRead>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<AuditEntryDetailDto>, ApiError> {
    let dto = state
        .audit()
        .get_event_detail(&actor, AuditEventId::from_uuid(id), &ctx)
        .await?;
    Ok(Json(dto))
}

/// Vérifie cryptographiquement l'intégrité de la chaîne SHA-256 par lots bornés (`GET /api/v1/audit/verify`).
#[utoipa::path(
    get,
    path = "/api/v1/audit/verify",
    tag = "Audit",
    summary = "Vérification cryptographique de la chaîne d'audit",
    description = "Recalcule en Rust les empreintes SHA-256 chaînées par lots avec reprise par curseur et détecte toute altération. Exige `audit.read` (`Admin`).",
    security(("bearer_auth" = [])),
    params(AuditVerifyQueryParams),
    responses(
        (status = 200, description = "Rapport d'intégrité (`status = ok | corrupted`)", body = AuditVerifyResponse),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètres de plage ou bornes invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn verify_audit_chain_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAuditLogRead>,
    ClientContext(ctx): ClientContext,
    ApiQuery(query): ApiQuery<AuditVerifyQueryParams>,
) -> Result<Json<AuditVerifyResponse>, ApiError> {
    let params = VerifyAuditParams {
        from_seq: query.from_seq,
        to_seq: query.to_seq,
        max_rows: query.max_rows,
        batch_size: query.batch_size,
    };
    let report = state
        .audit()
        .verify_integrity(&actor, &params, &ctx)
        .await?;
    Ok(Json(report))
}

/// Exporte en streaming CSV filtré la piste d'audit avec protection anti-injection de formules (`GET /api/v1/audit/export.csv`).
#[utoipa::path(
    get,
    path = "/api/v1/audit/export.csv",
    tag = "Audit",
    summary = "Export CSV streaming du journal d'audit",
    description = "Diffuse les événements d'audit filtrés au format CSV UTF-8 protégé contre l'injection de formules. L'export est lui-même audité. Exige `audit.read` (`Admin`).",
    security(("bearer_auth" = [])),
    params(AuditExportQueryParams),
    responses(
        (
            status = 200,
            description = "Flux CSV (UTF-8, RFC 4180, cellules protégées contre l'injection de formules)",
            content_type = "text/csv; charset=utf-8",
            body = String,
            headers(
                ("Content-Disposition" = String, description = "Nom de fichier serveur (`attachment; filename=\"sunustock-audit-...csv\"`)"),
                ("Cache-Control" = String, description = "Directive `no-store`")
            )
        ),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètre de filtre invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn export_audit_csv_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAuditLogRead>,
    ClientContext(ctx): ClientContext,
    ApiQuery(query): ApiQuery<AuditExportQueryParams>,
) -> Result<Response, ApiError> {
    let params = ExportAuditParams {
        actor_id: query.actor_id,
        action: query.action,
        resource_type: query.resource_type,
        resource_id: query.resource_id,
        from: query.from,
        to: query.to,
        outcome: query.outcome,
        order: query.order,
    };
    let filter = state
        .audit()
        .prepare_csv_export(&actor, &params, &ctx)
        .await?;

    let audit_service = state.audit().clone();
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);

    tokio::spawn(async move {
        if tx
            .send(Ok(Bytes::from(format_audit_csv_header())))
            .await
            .is_err()
        {
            return;
        }

        let mut cursor: Option<AuditCursor> = None;
        loop {
            let batch = match audit_service
                .fetch_export_batch(&filter, cursor.as_ref(), CSV_EXPORT_BATCH_SIZE)
                .await
            {
                Ok(rows) => rows,
                Err(err) => {
                    let _ = tx.send(Err(std::io::Error::other(err.to_string()))).await;
                    return;
                }
            };

            if batch.is_empty() {
                break;
            }

            let mut chunk = String::with_capacity(batch.len() * 256);
            for rec in &batch {
                chunk.push_str(&format_audit_csv_record(rec));
            }
            if let Some(last) = batch.last() {
                cursor = Some(AuditCursor::from_parts(
                    last.occurred_at,
                    last.seq,
                    filter.order,
                ));
            }

            if tx.send(Ok(Bytes::from(chunk))).await.is_err() {
                return;
            }

            if batch.len() < CSV_EXPORT_BATCH_SIZE as usize {
                break;
            }
        }
    });

    let filename = format!(
        "attachment; filename=\"sunustock-audit-{}.csv\"",
        Utc::now().format("%Y%m%dT%H%M%SZ")
    );
    let mut response = (StatusCode::OK, Body::from_stream(ReceiverStream::new(rx))).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(disposition) = HeaderValue::from_str(&filename) {
        headers.insert(header::CONTENT_DISPOSITION, disposition);
    }

    Ok(response)
}
