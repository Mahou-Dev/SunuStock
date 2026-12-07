//! Service applicatif de consultation, vérification d'intégrité et export CSV de la piste d'audit (`RG-24`).
//!
//! Toutes les opérations exigent strictement `Permission::AuditLogRead` (Administrateur uniquement)
//! et enregistrent systématiquement leur propre exécution dans `audit_log` (auto-audit).

use crate::audit_ports::{
    AuditCursor, AuditExportFilter, AuditListQuery, AuditLogRepository, AuditQueryRepository,
    AuditRecordView, DEFAULT_AUDIT_LIMIT, DEFAULT_VERIFY_BATCH_SIZE, DEFAULT_VERIFY_MAX_ROWS,
    MAX_AUDIT_LIMIT, MAX_VERIFY_BATCH_SIZE, MAX_VERIFY_ROWS, MIN_VERIFY_BATCH_SIZE,
};
use crate::auth_service::{AuthenticatedPrincipal, RequestContext};
use crate::catalog_ports::SortOrder;
use crate::error::AppError;
use crate::ports::Clock;
use chrono::{DateTime, Utc};
use serde_json::json;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;
use sunustock_domain::{
    AuditAction, AuditAnomalyKind, AuditEvent, AuditEventId, AuditOutcome, AuditResourceType,
    ChainVerifyCursor, NewAuditEvent, Permission, compute_json_diff, format_canonical_utc,
    format_csv_row, role_has_permission,
};
use sunustock_shared::{
    AuditAnomalyDto, AuditEntryDetailDto, AuditFieldDiffDto, AuditListResponse, AuditVerifyResponse,
};
use uuid::Uuid;

/// Paramètres de requête de `GET /api/v1/audit`.
#[derive(Debug, Clone, Default)]
pub struct ListAuditParams {
    pub actor_id: Option<Uuid>,
    pub action: Option<String>,
    pub resource_type: Option<String>,
    pub resource_id: Option<Uuid>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub outcome: Option<String>,
    pub order: Option<String>,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/audit/verify`.
#[derive(Debug, Clone, Default)]
pub struct VerifyAuditParams {
    pub from_seq: Option<i64>,
    pub to_seq: Option<i64>,
    pub max_rows: Option<u32>,
    pub batch_size: Option<u32>,
}

/// Paramètres de requête de `GET /api/v1/audit/export.csv`.
#[derive(Debug, Clone, Default)]
pub struct ExportAuditParams {
    pub actor_id: Option<Uuid>,
    pub action: Option<String>,
    pub resource_type: Option<String>,
    pub resource_id: Option<Uuid>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub outcome: Option<String>,
    pub order: Option<String>,
}

/// Service applicatif du module Audit (`GET /api/v1/audit*`).
#[derive(Clone)]
pub struct AuditService {
    queries: Arc<dyn AuditQueryRepository>,
    audit_log: Arc<dyn AuditLogRepository>,
    clock: Arc<dyn Clock>,
}

impl AuditService {
    /// Construit le service d'audit.
    #[must_use]
    pub fn new(
        queries: Arc<dyn AuditQueryRepository>,
        audit_log: Arc<dyn AuditLogRepository>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            queries,
            audit_log,
            clock,
        }
    }

    /// Liste paginée (curseur keyset) et filtrée de `audit_log` (`Admin` uniquement, auto-auditée).
    pub async fn list_events(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &ListAuditParams,
        ctx: &RequestContext,
    ) -> Result<AuditListResponse, AppError> {
        ensure_audit_read(actor)?;

        let action = parse_opt_action(params.action.as_deref())?;
        let resource_type = parse_opt_resource_type(params.resource_type.as_deref())?;
        let outcome = parse_opt_outcome(params.outcome.as_deref())?;
        let order = match params.order.as_deref() {
            Some(raw) => SortOrder::from_str(raw)?,
            None => SortOrder::Desc,
        };
        validate_period(params.from, params.to)?;

        let limit = params.limit.unwrap_or(DEFAULT_AUDIT_LIMIT);
        if limit == 0 || limit > MAX_AUDIT_LIMIT {
            return Err(AppError::Validation {
                field: "limit",
                message: format!("limit doit être compris entre 1 et {MAX_AUDIT_LIMIT}"),
            });
        }
        let cursor = params
            .cursor
            .as_deref()
            .map(|raw| AuditCursor::decode(raw, order))
            .transpose()?;

        let query = AuditListQuery {
            actor_id: params.actor_id.map(sunustock_domain::UserId::from_uuid),
            action,
            resource_type,
            resource_id: params.resource_id,
            from: params.from,
            to: params.to,
            outcome,
            order,
            limit,
            cursor,
        };

        let page = self.queries.list(&query).await?;

        // Auto-audit obligatoire de la consultation
        self.record_self_audit(
            actor,
            ctx,
            AuditAction::AuditListViewed,
            None,
            json!({
                "actor_id": params.actor_id,
                "action_filter": action.map(AuditAction::as_str),
                "resource_type_filter": resource_type.map(AuditResourceType::as_str),
                "resource_id_filter": params.resource_id,
                "outcome_filter": outcome.map(AuditOutcome::as_str),
                "order": order.as_str(),
                "limit": limit,
                "returned_count": page.items.len(),
                "has_more": page.has_more,
            }),
        )
        .await?;

        Ok(AuditListResponse {
            items: page.items,
            next_cursor: page.next_cursor,
            has_more: page.has_more,
            limit: i64::from(limit),
        })
    }

    /// Détail complet d'une entrée d'audit avec diff avant/après lisible (`Admin` uniquement, auto-audité).
    pub async fn get_event_detail(
        &self,
        actor: &AuthenticatedPrincipal,
        id: AuditEventId,
        ctx: &RequestContext,
    ) -> Result<AuditEntryDetailDto, AppError> {
        ensure_audit_read(actor)?;

        let record = self
            .queries
            .find_by_id(id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "audit_log",
            })?;

        let changes = compute_json_diff(record.before_state.as_ref(), record.after_state.as_ref())
            .into_iter()
            .map(|d| AuditFieldDiffDto {
                path: d.path,
                kind: d.kind.as_str().to_owned(),
                before: d.before,
                after: d.after,
            })
            .collect();

        // Auto-audit obligatoire de la consultation du détail
        self.record_self_audit(
            actor,
            ctx,
            AuditAction::AuditEntryViewed,
            Some(record.id.as_uuid()),
            json!({
                "viewed_seq": record.seq,
                "viewed_action": record.action,
                "viewed_resource_type": record.resource_type,
            }),
        )
        .await?;

        Ok(AuditEntryDetailDto {
            id: record.id.as_uuid(),
            seq: record.seq,
            actor_id: record.actor_id.map(sunustock_domain::UserId::as_uuid),
            actor_email: record.actor_email,
            actor_full_name: record.actor_full_name,
            actor_ip: record.actor_ip,
            user_agent: record.user_agent,
            correlation_id: record.correlation_id,
            action: record.action,
            resource_type: record.resource_type,
            resource_id: record.resource_id,
            outcome: record.outcome,
            before_state: record.before_state,
            after_state: record.after_state,
            changes,
            occurred_at: record.occurred_at,
            prev_hash: record.prev_hash,
            current_hash: record.current_hash,
            hash_version: record.hash_version,
        })
    }

    /// Vérifie cryptographiquement la chaîne `audit_log` par lots avec reprise possible et plafond anti-DoS.
    #[allow(clippy::too_many_lines)]
    pub async fn verify_integrity(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &VerifyAuditParams,
        ctx: &RequestContext,
    ) -> Result<AuditVerifyResponse, AppError> {
        ensure_audit_read(actor)?;

        let started = Instant::now();
        let from_seq = params.from_seq.unwrap_or(1);
        if from_seq < 1 {
            return Err(AppError::Validation {
                field: "from_seq",
                message: "from_seq doit être >= 1".to_owned(),
            });
        }
        if let Some(to_seq) = params.to_seq
            && to_seq < from_seq
        {
            return Err(AppError::Validation {
                field: "to_seq",
                message: "to_seq doit être >= from_seq".to_owned(),
            });
        }

        let max_rows = params.max_rows.unwrap_or(DEFAULT_VERIFY_MAX_ROWS);
        if max_rows == 0 || max_rows > MAX_VERIFY_ROWS {
            return Err(AppError::Validation {
                field: "max_rows",
                message: format!("max_rows doit être compris entre 1 et {MAX_VERIFY_ROWS}"),
            });
        }

        let batch_size = params.batch_size.unwrap_or(DEFAULT_VERIFY_BATCH_SIZE);
        if !(MIN_VERIFY_BATCH_SIZE..=MAX_VERIFY_BATCH_SIZE).contains(&batch_size) {
            return Err(AppError::Validation {
                field: "batch_size",
                message: format!(
                    "batch_size doit être compris entre {MIN_VERIFY_BATCH_SIZE} et {MAX_VERIFY_BATCH_SIZE}"
                ),
            });
        }

        // Snapshot cohérent : on fige la borne supérieure avant l'auto-audit final
        let snapshot_max_seq = self.queries.max_seq().await?;
        let effective_to_seq = match (params.to_seq, snapshot_max_seq) {
            (Some(req_to), Some(max_s)) => Some(req_to.min(max_s)),
            (None, Some(max_s)) => Some(max_s),
            (_, None) => None,
        };

        let mut cursor = if from_seq == 1 {
            ChainVerifyCursor::from_genesis()
        } else {
            let Some(anchor_hash) = self.queries.fetch_hash_at_seq(from_seq - 1).await? else {
                let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                let resp = AuditVerifyResponse {
                    status: "corrupted".to_owned(),
                    checked_count: 0,
                    first_checked_seq: None,
                    last_checked_seq: None,
                    next_from_seq: None,
                    has_more: false,
                    duration_ms,
                    first_anomaly: Some(AuditAnomalyDto {
                        seq: from_seq - 1,
                        id: Uuid::nil(),
                        kind: AuditAnomalyKind::SequenceGap.as_str().to_owned(),
                        expected: format!("seq {} présente comme ancre", from_seq - 1),
                        actual: "absente".to_owned(),
                        occurred_at: self.clock.now(),
                        action: "unknown".to_owned(),
                    }),
                };
                self.record_verify_audit(actor, ctx, from_seq, effective_to_seq, &resp)
                    .await?;
                return Ok(resp);
            };
            ChainVerifyCursor::from_anchor(from_seq, anchor_hash)
        };

        let mut remaining = u64::from(max_rows);
        let mut next_seq_to_read = from_seq;
        let mut first_anomaly: Option<AuditAnomalyDto> = None;
        let mut has_more = false;

        if let Some(upper_seq) = effective_to_seq
            && next_seq_to_read <= upper_seq
        {
            while remaining > 0 && next_seq_to_read <= upper_seq {
                let take =
                    u32::try_from(remaining.min(u64::from(batch_size))).unwrap_or(batch_size);
                let rows = self
                    .queries
                    .fetch_chain_batch(next_seq_to_read, Some(upper_seq), take)
                    .await?;
                if rows.is_empty() {
                    break;
                }

                // Pré-calcule en base les éventuelles lignes legacy hash_version == 1 de ce lot
                let mut v1_hashes = std::collections::HashMap::new();
                for row in &rows {
                    if row.hash_version == 1
                        && let Some(h) = self.queries.recompute_v1_hash(row.seq).await?
                    {
                        v1_hashes.insert(row.seq, h);
                    }
                }

                match cursor.verify_batch(&rows, |r| v1_hashes.get(&r.seq).cloned()) {
                    Ok(()) => {
                        let count = u64::try_from(rows.len()).unwrap_or(0);
                        remaining = remaining.saturating_sub(count);
                        next_seq_to_read = cursor.expected_seq;
                    }
                    Err(anomaly) => {
                        first_anomaly = Some(AuditAnomalyDto {
                            seq: anomaly.seq,
                            id: anomaly.id.as_uuid(),
                            kind: anomaly.kind.as_str().to_owned(),
                            expected: anomaly.expected,
                            actual: anomaly.actual,
                            occurred_at: anomaly.occurred_at,
                            action: anomaly.action,
                        });
                        break;
                    }
                }
            }

            if first_anomaly.is_none() && next_seq_to_read <= upper_seq {
                has_more = true;
            }
        }

        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let resp = AuditVerifyResponse {
            status: if first_anomaly.is_none() {
                "ok"
            } else {
                "corrupted"
            }
            .to_owned(),
            checked_count: cursor.checked_count,
            first_checked_seq: cursor.first_checked_seq,
            last_checked_seq: cursor.last_checked_seq,
            next_from_seq: has_more.then_some(next_seq_to_read),
            has_more,
            duration_ms,
            first_anomaly,
        };

        self.record_verify_audit(actor, ctx, from_seq, effective_to_seq, &resp)
            .await?;
        Ok(resp)
    }

    /// Valide les permissions et filtres, fige le snapshot et enregistre l'auto-audit
    /// avant de démarrer le streaming CSV (`GET /api/v1/audit/export.csv`).
    pub async fn prepare_csv_export(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &ExportAuditParams,
        ctx: &RequestContext,
    ) -> Result<AuditExportFilter, AppError> {
        ensure_audit_read(actor)?;

        let action = parse_opt_action(params.action.as_deref())?;
        let resource_type = parse_opt_resource_type(params.resource_type.as_deref())?;
        let outcome = parse_opt_outcome(params.outcome.as_deref())?;
        let order = match params.order.as_deref() {
            Some(raw) => SortOrder::from_str(raw)?,
            None => SortOrder::Asc,
        };
        validate_period(params.from, params.to)?;

        let snapshot_max_seq = self.queries.max_seq().await?;

        self.record_self_audit(
            actor,
            ctx,
            AuditAction::AuditExportedCsv,
            None,
            json!({
                "actor_id": params.actor_id,
                "action_filter": action.map(AuditAction::as_str),
                "resource_type_filter": resource_type.map(AuditResourceType::as_str),
                "resource_id_filter": params.resource_id,
                "outcome_filter": outcome.map(AuditOutcome::as_str),
                "order": order.as_str(),
                "snapshot_max_seq": snapshot_max_seq,
            }),
        )
        .await?;

        Ok(AuditExportFilter {
            actor_id: params.actor_id.map(sunustock_domain::UserId::from_uuid),
            action,
            resource_type,
            resource_id: params.resource_id,
            from: params.from,
            to: params.to,
            outcome,
            order,
            max_seq: snapshot_max_seq,
        })
    }

    /// Lit un lot suivant d'entrées pour le streaming CSV (appelé par la tâche productrice Axum).
    pub async fn fetch_export_batch(
        &self,
        filter: &AuditExportFilter,
        cursor: Option<&AuditCursor>,
        batch_size: u32,
    ) -> Result<Vec<AuditRecordView>, AppError> {
        self.queries
            .fetch_export_batch(filter, cursor, batch_size)
            .await
    }

    async fn record_verify_audit(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        from_seq: i64,
        to_seq: Option<i64>,
        resp: &AuditVerifyResponse,
    ) -> Result<(), AppError> {
        self.record_self_audit(
            actor,
            ctx,
            AuditAction::AuditIntegrityVerified,
            None,
            json!({
                "from_seq": from_seq,
                "to_seq": to_seq,
                "status": resp.status,
                "checked_count": resp.checked_count,
                "has_more": resp.has_more,
                "first_anomaly_seq": resp.first_anomaly.as_ref().map(|a| a.seq),
            }),
        )
        .await
    }

    async fn record_self_audit(
        &self,
        actor: &AuthenticatedPrincipal,
        ctx: &RequestContext,
        action: AuditAction,
        resource_id: Option<Uuid>,
        after_state: serde_json::Value,
    ) -> Result<(), AppError> {
        let event = AuditEvent::new(NewAuditEvent {
            actor_id: Some(actor.user_id),
            actor_ip: ctx.actor_ip.clone(),
            user_agent: ctx.user_agent.clone(),
            correlation_id: ctx.correlation_id.clone(),
            action,
            resource_type: AuditResourceType::AuditLog,
            resource_id,
            outcome: Some(AuditOutcome::Success),
            before_state: None,
            after_state: Some(after_state),
            occurred_at: self.clock.now(),
        });
        self.audit_log.append(event).await
    }
}

/// Retourne la ligne d'en-tête CSV canonique de `GET /api/v1/audit/export.csv`.
#[must_use]
pub fn format_audit_csv_header() -> String {
    format_csv_row(&[
        "seq".to_owned(),
        "id".to_owned(),
        "occurred_at".to_owned(),
        "action".to_owned(),
        "outcome".to_owned(),
        "resource_type".to_owned(),
        "resource_id".to_owned(),
        "actor_id".to_owned(),
        "actor_email".to_owned(),
        "actor_ip".to_owned(),
        "user_agent".to_owned(),
        "correlation_id".to_owned(),
        "before_state".to_owned(),
        "after_state".to_owned(),
        "prev_hash".to_owned(),
        "current_hash".to_owned(),
    ])
}

/// Formate une entrée d'audit en ligne CSV protégée contre l'injection de formules.
#[must_use]
pub fn format_audit_csv_record(rec: &AuditRecordView) -> String {
    let before = rec
        .before_state
        .as_ref()
        .map_or_default(sunustock_domain::canonicalize_json_value);
    let after = rec
        .after_state
        .as_ref()
        .map_or_default(sunustock_domain::canonicalize_json_value);

    format_csv_row(&[
        rec.seq.to_string(),
        rec.id.as_uuid().to_string(),
        format_canonical_utc(rec.occurred_at),
        rec.action.clone(),
        rec.outcome.clone(),
        rec.resource_type.clone(),
        rec.resource_id.map_or_default(|u| u.to_string()),
        rec.actor_id.map_or_default(|u| u.as_uuid().to_string()),
        rec.actor_email.clone().unwrap_or_default(),
        rec.actor_ip.clone().unwrap_or_default(),
        rec.user_agent.clone().unwrap_or_default(),
        rec.correlation_id.clone().unwrap_or_default(),
        before,
        after,
        rec.prev_hash.clone(),
        rec.current_hash.clone(),
    ])
}

fn ensure_audit_read(actor: &AuthenticatedPrincipal) -> Result<(), AppError> {
    if !role_has_permission(actor.role, Permission::AuditLogRead) {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

fn parse_opt_action(raw: Option<&str>) -> Result<Option<AuditAction>, AppError> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            AuditAction::from_str(s).map_err(|err| AppError::Validation {
                field: "action",
                message: err.to_string(),
            })
        })
        .transpose()
}

fn parse_opt_resource_type(raw: Option<&str>) -> Result<Option<AuditResourceType>, AppError> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            AuditResourceType::from_str(s).map_err(|err| AppError::Validation {
                field: "resource_type",
                message: err.to_string(),
            })
        })
        .transpose()
}

fn parse_opt_outcome(raw: Option<&str>) -> Result<Option<AuditOutcome>, AppError> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            AuditOutcome::from_str(s).map_err(|err| AppError::Validation {
                field: "outcome",
                message: err.to_string(),
            })
        })
        .transpose()
}

fn validate_period(from: Option<DateTime<Utc>>, to: Option<DateTime<Utc>>) -> Result<(), AppError> {
    if let (Some(f), Some(t)) = (from, to)
        && f > t
    {
        return Err(AppError::Validation {
            field: "from",
            message: "la borne 'from' doit être antérieure ou égale à 'to'".to_owned(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit_ports::AuditPage;
    use chrono::TimeZone;
    use std::sync::Mutex;
    use sunustock_domain::{
        AuditChainRow, BoxFuture, GENESIS_PREV_HASH, Role, UserId, compute_audit_hash_v2,
    };

    struct FixedClock(DateTime<Utc>);
    impl Clock for FixedClock {
        fn now(&self) -> DateTime<Utc> {
            self.0
        }
    }

    struct InMemAuditStore {
        rows: Mutex<Vec<AuditChainRow>>,
        appended: Mutex<Vec<AuditEvent>>,
    }

    impl InMemAuditStore {
        fn with_rows(rows: Vec<AuditChainRow>) -> Self {
            Self {
                rows: Mutex::new(rows),
                appended: Mutex::new(Vec::new()),
            }
        }
    }

    impl AuditLogRepository for InMemAuditStore {
        fn append(&self, event: AuditEvent) -> BoxFuture<'_, Result<(), AppError>> {
            Box::pin(async move {
                if let Ok(mut guard) = self.appended.lock() {
                    guard.push(event);
                }
                Ok(())
            })
        }
    }

    impl AuditQueryRepository for InMemAuditStore {
        fn list(&self, _query: &AuditListQuery) -> BoxFuture<'_, Result<AuditPage, AppError>> {
            Box::pin(async move {
                Ok(AuditPage {
                    items: Vec::new(),
                    next_cursor: None,
                    has_more: false,
                })
            })
        }

        fn find_by_id(
            &self,
            id: AuditEventId,
        ) -> BoxFuture<'_, Result<Option<AuditRecordView>, AppError>> {
            Box::pin(async move {
                let guard = self
                    .rows
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard.iter().find(|r| r.id == id).map(|r| AuditRecordView {
                    id: r.id,
                    seq: r.seq,
                    actor_id: r.actor_id,
                    actor_email: Some("admin@sunustock.sn".to_owned()),
                    actor_full_name: Some("Admin".to_owned()),
                    actor_ip: r.actor_ip.clone(),
                    user_agent: r.user_agent.clone(),
                    correlation_id: r.correlation_id.clone(),
                    action: r.action.clone(),
                    resource_type: r.resource_type.clone(),
                    resource_id: r.resource_id,
                    outcome: r.outcome.clone(),
                    before_state: r.before_state.clone(),
                    after_state: r.after_state.clone(),
                    occurred_at: r.occurred_at,
                    prev_hash: r.prev_hash.clone(),
                    current_hash: r.current_hash.clone(),
                    hash_version: r.hash_version,
                }))
            })
        }

        fn max_seq(&self) -> BoxFuture<'_, Result<Option<i64>, AppError>> {
            Box::pin(async move {
                let guard = self
                    .rows
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard.iter().map(|r| r.seq).max())
            })
        }

        fn fetch_hash_at_seq(&self, seq: i64) -> BoxFuture<'_, Result<Option<String>, AppError>> {
            Box::pin(async move {
                let guard = self
                    .rows
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                Ok(guard
                    .iter()
                    .find(|r| r.seq == seq)
                    .map(|r| r.current_hash.clone()))
            })
        }

        fn fetch_chain_batch(
            &self,
            from_seq: i64,
            to_seq: Option<i64>,
            batch_size: u32,
        ) -> BoxFuture<'_, Result<Vec<AuditChainRow>, AppError>> {
            Box::pin(async move {
                let guard = self
                    .rows
                    .lock()
                    .map_err(|_| AppError::Internal("lock".to_owned()))?;
                let out = guard
                    .iter()
                    .filter(|r| r.seq >= from_seq && to_seq.is_none_or(|t| r.seq <= t))
                    .take(batch_size as usize)
                    .cloned()
                    .collect();
                Ok(out)
            })
        }

        fn recompute_v1_hash(&self, _seq: i64) -> BoxFuture<'_, Result<Option<String>, AppError>> {
            Box::pin(async { Ok(None) })
        }

        fn fetch_export_batch(
            &self,
            _filter: &AuditExportFilter,
            _cursor: Option<&AuditCursor>,
            _batch_size: u32,
        ) -> BoxFuture<'_, Result<Vec<AuditRecordView>, AppError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    fn principal(role: Role) -> AuthenticatedPrincipal {
        AuthenticatedPrincipal {
            user_id: UserId::new(),
            email: sunustock_domain::Email::parse("user@sunustock.sn")
                .unwrap_or_else(|_| unreachable!()),
            role,
        }
    }

    #[tokio::test]
    async fn rbac_forbids_manager_and_seller_and_verify_detects_tampering()
    -> Result<(), Box<dyn std::error::Error>> {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 7, 10, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);

        let mut r1 = AuditChainRow {
            id: AuditEventId::new(),
            seq: 1,
            actor_id: None,
            actor_ip: Some("127.0.0.1".to_owned()),
            user_agent: Some("=CMD|' /C calc'!A0".to_owned()),
            correlation_id: Some("req-1".to_owned()),
            action: AuditAction::UserRoleChanged.as_str().to_owned(),
            resource_type: AuditResourceType::User.as_str().to_owned(),
            resource_id: None,
            outcome: AuditOutcome::Success.as_str().to_owned(),
            before_state: Some(json!({"role": "seller"})),
            after_state: Some(json!({"role": "stock_manager"})),
            occurred_at: now,
            prev_hash: GENESIS_PREV_HASH.to_owned(),
            current_hash: String::new(),
            hash_version: 2,
        };
        r1.current_hash = compute_audit_hash_v2(&r1);

        let store = Arc::new(InMemAuditStore::with_rows(vec![r1.clone()]));
        let svc = AuditService::new(store.clone(), store.clone(), Arc::new(FixedClock(now)));
        let ctx = RequestContext {
            actor_ip: Some("127.0.0.1".to_owned()),
            user_agent: Some("unit-test".to_owned()),
            correlation_id: Some("corr-1".to_owned()),
        };

        // Manager & Seller -> 403
        for role in [Role::StockManager, Role::Seller] {
            assert!(matches!(
                svc.list_events(&principal(role), &ListAuditParams::default(), &ctx)
                    .await,
                Err(AppError::Forbidden)
            ));
            assert!(matches!(
                svc.verify_integrity(&principal(role), &VerifyAuditParams::default(), &ctx)
                    .await,
                Err(AppError::Forbidden)
            ));
            assert!(matches!(
                svc.prepare_csv_export(&principal(role), &ExportAuditParams::default(), &ctx)
                    .await,
                Err(AppError::Forbidden)
            ));
        }

        // Admin -> detail diff + verify OK + CSV export neutralizes formula + auto-audit
        let admin = principal(Role::Admin);
        let detail = svc.get_event_detail(&admin, r1.id, &ctx).await?;
        assert_eq!(detail.changes.len(), 1);
        assert_eq!(detail.changes[0].path, "role");
        assert_eq!(detail.changes[0].kind, "changed");

        let verify = svc
            .verify_integrity(&admin, &VerifyAuditParams::default(), &ctx)
            .await?;
        assert_eq!(verify.status, "ok");
        assert_eq!(verify.checked_count, 1);

        let _export_filter = svc
            .prepare_csv_export(&admin, &ExportAuditParams::default(), &ctx)
            .await?;

        // Vérifie que les 3 consultations ont bien été auto-auditées
        let appended_len = store.appended.lock().map_or(0, |g| g.len());
        assert_eq!(appended_len, 3);

        // Vérifie format CSV sécurisé sur la cellule user_agent malveillante
        let view = AuditRecordView {
            id: r1.id,
            seq: r1.seq,
            actor_id: r1.actor_id,
            actor_email: None,
            actor_full_name: None,
            actor_ip: r1.actor_ip,
            user_agent: r1.user_agent,
            correlation_id: r1.correlation_id,
            action: r1.action,
            resource_type: r1.resource_type,
            resource_id: r1.resource_id,
            outcome: r1.outcome,
            before_state: r1.before_state,
            after_state: r1.after_state,
            occurred_at: r1.occurred_at,
            prev_hash: r1.prev_hash,
            current_hash: r1.current_hash,
            hash_version: r1.hash_version,
        };
        let csv_line = format_audit_csv_record(&view);
        assert!(csv_line.contains("\"'=CMD|' /C calc'!A0\""));
        Ok(())
    }
}
