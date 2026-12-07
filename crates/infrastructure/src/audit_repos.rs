//! Adaptateur PostgreSQL (`SQLx`) de la piste d'audit immuable et chaînée (`audit_log`),
//! incluant le wrapper transactionnel linéaire [`AuditedTx`] garantissant l'atomicité métier + audit.

use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use std::sync::Arc;
use sunustock_application::{
    AppError, AuditCursor, AuditExportFilter, AuditListQuery, AuditLogRepository, AuditPage,
    AuditQueryRepository, AuditRecordView, SortOrder,
};
use sunustock_domain::{
    AuditAction, AuditChainRow, AuditEvent, AuditEventId, AuditOutcome, AuditResourceType,
    BoxFuture, UserId,
};
use sunustock_shared::AuditEntrySummaryDto;
use uuid::Uuid;

/// Hook optionnel d'injection d'erreur au moment d'écrire dans `audit_log`
/// (utilisé par les tests d'intégration pour prouver le rollback métier complet).
pub type AuditWriteFaultHook = Arc<dyn Fn(&AuditEvent) -> Result<(), AppError> + Send + Sync>;

/// Wrapper linéaire sur une transaction PostgreSQL garantissant qu'aucune mutation métier
/// ne peut être validée (`COMMIT`) sans écrire son/ses [`AuditEvent`] dans la même transaction.
///
/// En cas d'erreur métier ou d'erreur d'audit, la transaction est automatiquement annulée (`Drop`).
/// L'écriture `audit_log` est toujours exécutée **en dernier avant `COMMIT`**, respectant ainsi
/// l'ordre canonique de verrouillage `ADR-0004` et minimisant la durée du verrou consultatif.
pub struct AuditedTx<'a> {
    tx: Transaction<'a, Postgres>,
    fault_hook: Option<AuditWriteFaultHook>,
}

impl<'a> AuditedTx<'a> {
    /// Démarre une nouvelle transaction PostgreSQL auditée.
    pub async fn begin(pool: &'a PgPool) -> Result<Self, AppError> {
        Self::begin_with_fault_hook(pool, None).await
    }

    /// Démarre une transaction PostgreSQL auditée avec un hook optionnel d'injection de panne.
    pub async fn begin_with_fault_hook(
        pool: &'a PgPool,
        fault_hook: Option<AuditWriteFaultHook>,
    ) -> Result<Self, AppError> {
        let tx = pool
            .begin()
            .await
            .map_err(|err| AppError::Internal(format!("ouverture transaction auditée: {err}")))?;
        Ok(Self { tx, fault_hook })
    }

    /// Enveloppe une transaction PostgreSQL déjà ouverte (ex. avec `SET LOCAL lock_timeout`).
    #[must_use]
    pub fn from_tx(tx: Transaction<'a, Postgres>, fault_hook: Option<AuditWriteFaultHook>) -> Self {
        Self { tx, fault_hook }
    }

    /// Accès mutable à la connexion transactionnelle pour exécuter les requêtes métier.
    pub fn conn(&mut self) -> &mut PgConnection {
        &mut self.tx
    }

    /// Accès mutable à la transaction sous-jacente (helpers internes).
    pub fn tx_mut(&mut self) -> &mut Transaction<'a, Postgres> {
        &mut self.tx
    }

    /// Inscrit obligatoirement un ou plusieurs [`AuditEvent`] dans la transaction courante,
    /// puis exécute le `COMMIT` atomique.
    ///
    /// Échoue et annule toute la transaction si `events` est vide ou si une insertion échoue.
    pub async fn commit_with_audit(mut self, events: &[AuditEvent]) -> Result<(), AppError> {
        if events.is_empty() {
            return Err(AppError::Internal(
                "commit_with_audit exige au moins un événement d'audit".to_owned(),
            ));
        }

        for event in events {
            if let Some(ref hook) = self.fault_hook {
                hook(event)?;
            }
            insert_audit_event_in_tx(&mut self.tx, event).await?;
        }

        self.tx
            .commit()
            .await
            .map_err(|err| AppError::Internal(format!("commit transaction auditée: {err}")))
    }
}

/// Insère un [`AuditEvent`] (déjà rédigé et typé) dans une transaction PostgreSQL ouverte.
///
/// Le trigger `trg_audit_log_chain` prend `pg_advisory_xact_lock`, assigne `seq` sans trou
/// et calcule `current_hash` en JSON canonique v2.
pub async fn insert_audit_event_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    event: &AuditEvent,
) -> Result<(), AppError> {
    let actor_uuid = event.actor_id().map(UserId::as_uuid);
    let validated_ip: Option<String> = event
        .actor_ip()
        .and_then(|raw| raw.parse::<std::net::IpAddr>().ok())
        .map(|ip| ip.to_string());

    sqlx::query!(
        r#"
        INSERT INTO audit_log (
            actor_id,
            actor_ip,
            user_agent,
            correlation_id,
            action,
            resource_type,
            resource_id,
            outcome,
            before_state,
            after_state,
            occurred_at
        )
        VALUES ($1, $2::TEXT::INET, $3, $4, $5, $6, $7, $8, $9, $10, $11)
        "#,
        actor_uuid,
        validated_ip,
        event.user_agent(),
        event.correlation_id(),
        event.action().as_str(),
        event.resource_type().as_str(),
        event.resource_id(),
        event.outcome().as_str(),
        event.before_state(),
        event.after_state(),
        event.occurred_at()
    )
    .execute(&mut **tx)
    .await
    .map(|_| ())
    .map_err(|err| AppError::Internal(format!("écriture audit_log: {err}")))
}

/// Dépôt PostgreSQL unifié du journal d'audit chaîné SHA-256 (`audit_log`).
///
/// Implémente à la fois [`AuditLogRepository`] (écriture autonome pour événements sans mutation
/// métier ou auto-audit) et [`AuditQueryRepository`] (liste keyset, détail, vérification par lots
/// et export CSV streaming).
#[derive(Clone)]
pub struct PgAuditLogRepository {
    pool: PgPool,
    fault_hook: Option<AuditWriteFaultHook>,
}

impl PgAuditLogRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            fault_hook: None,
        }
    }

    /// Attache un hook d'injection d'erreur d'audit (tests d'atomicité uniquement).
    #[must_use]
    pub fn with_fault_hook(mut self, hook: AuditWriteFaultHook) -> Self {
        self.fault_hook = Some(hook);
        self
    }
}

impl AuditLogRepository for PgAuditLogRepository {
    fn append(&self, event: AuditEvent) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let tx = AuditedTx::begin_with_fault_hook(&self.pool, self.fault_hook.clone()).await?;
            tx.commit_with_audit(&[event]).await
        })
    }
}

struct AuditSummaryRow {
    id: Uuid,
    seq: i64,
    actor_id: Option<Uuid>,
    actor_email: Option<String>,
    actor_full_name: Option<String>,
    actor_ip: Option<String>,
    user_agent: Option<String>,
    correlation_id: Option<String>,
    action: String,
    resource_type: String,
    resource_id: Option<Uuid>,
    outcome: String,
    occurred_at: DateTime<Utc>,
    prev_hash: String,
    current_hash: String,
    hash_version: i16,
}

impl From<AuditSummaryRow> for AuditEntrySummaryDto {
    fn from(r: AuditSummaryRow) -> Self {
        Self {
            id: r.id,
            seq: r.seq,
            actor_id: r.actor_id,
            actor_email: r.actor_email,
            actor_full_name: r.actor_full_name,
            actor_ip: r.actor_ip,
            user_agent: r.user_agent,
            correlation_id: r.correlation_id,
            action: r.action,
            resource_type: r.resource_type,
            resource_id: r.resource_id,
            outcome: r.outcome,
            occurred_at: r.occurred_at,
            prev_hash: r.prev_hash,
            current_hash: r.current_hash,
            hash_version: r.hash_version,
        }
    }
}

struct AuditFullRow {
    id: Uuid,
    seq: i64,
    actor_id: Option<Uuid>,
    actor_email: Option<String>,
    actor_full_name: Option<String>,
    actor_ip: Option<String>,
    user_agent: Option<String>,
    correlation_id: Option<String>,
    action: String,
    resource_type: String,
    resource_id: Option<Uuid>,
    outcome: String,
    before_state: Option<Value>,
    after_state: Option<Value>,
    occurred_at: DateTime<Utc>,
    prev_hash: String,
    current_hash: String,
    hash_version: i16,
}

impl From<AuditFullRow> for AuditRecordView {
    fn from(r: AuditFullRow) -> Self {
        Self {
            id: AuditEventId::from_uuid(r.id),
            seq: r.seq,
            actor_id: r.actor_id.map(UserId::from_uuid),
            actor_email: r.actor_email,
            actor_full_name: r.actor_full_name,
            actor_ip: r.actor_ip,
            user_agent: r.user_agent,
            correlation_id: r.correlation_id,
            action: r.action,
            resource_type: r.resource_type,
            resource_id: r.resource_id,
            outcome: r.outcome,
            before_state: r.before_state,
            after_state: r.after_state,
            occurred_at: r.occurred_at,
            prev_hash: r.prev_hash,
            current_hash: r.current_hash,
            hash_version: r.hash_version,
        }
    }
}

impl AuditQueryRepository for PgAuditLogRepository {
    #[allow(clippy::too_many_lines)]
    fn list(&self, query: &AuditListQuery) -> BoxFuture<'_, Result<AuditPage, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let fetch_limit = i64::from(query.limit) + 1;
            let actor_id = query.actor_id.map(UserId::as_uuid);
            let action = query.action.map(|a| a.as_str().to_owned());
            let resource_type = query.resource_type.map(|r| r.as_str().to_owned());
            let outcome = query.outcome.map(|o| o.as_str().to_owned());
            let cursor_ts = query.cursor.as_ref().map(|c| c.occurred_at);
            let cursor_seq = query.cursor.as_ref().map(|c| c.seq);

            let rows: Vec<AuditSummaryRow> = match (query.order, cursor_ts, cursor_seq) {
                (SortOrder::Desc, Some(ts), Some(seq)) => sqlx::query_as!(
                    AuditSummaryRow,
                    r#"
                    SELECT
                        a.id,
                        a.seq,
                        a.actor_id,
                        u.email AS "actor_email?",
                        u.full_name AS "actor_full_name?",
                        host(a.actor_ip) AS "actor_ip?",
                        a.user_agent,
                        a.correlation_id,
                        a.action,
                        a.resource_type,
                        a.resource_id,
                        a.outcome,
                        a.occurred_at,
                        a.prev_hash,
                        a.current_hash,
                        a.hash_version
                    FROM audit_log a
                    LEFT JOIN users u ON u.id = a.actor_id
                    WHERE (a.occurred_at, a.seq) < ($1, $2)
                      AND ($3::UUID IS NULL OR a.actor_id = $3)
                      AND ($4::TEXT IS NULL OR a.action = $4)
                      AND ($5::TEXT IS NULL OR a.resource_type = $5)
                      AND ($6::UUID IS NULL OR a.resource_id = $6)
                      AND ($7::TIMESTAMPTZ IS NULL OR a.occurred_at >= $7)
                      AND ($8::TIMESTAMPTZ IS NULL OR a.occurred_at <= $8)
                      AND ($9::TEXT IS NULL OR a.outcome = $9)
                    ORDER BY a.occurred_at DESC, a.seq DESC
                    LIMIT $10
                    "#,
                    ts,
                    seq,
                    actor_id,
                    action,
                    resource_type,
                    query.resource_id,
                    query.from,
                    query.to,
                    outcome,
                    fetch_limit
                )
                .fetch_all(&self.pool)
                .await
                .map_err(|err| AppError::Internal(format!("liste audit desc paginée: {err}")))?,
                (SortOrder::Desc, _, _) => sqlx::query_as!(
                    AuditSummaryRow,
                    r#"
                    SELECT
                        a.id,
                        a.seq,
                        a.actor_id,
                        u.email AS "actor_email?",
                        u.full_name AS "actor_full_name?",
                        host(a.actor_ip) AS "actor_ip?",
                        a.user_agent,
                        a.correlation_id,
                        a.action,
                        a.resource_type,
                        a.resource_id,
                        a.outcome,
                        a.occurred_at,
                        a.prev_hash,
                        a.current_hash,
                        a.hash_version
                    FROM audit_log a
                    LEFT JOIN users u ON u.id = a.actor_id
                    WHERE ($1::UUID IS NULL OR a.actor_id = $1)
                      AND ($2::TEXT IS NULL OR a.action = $2)
                      AND ($3::TEXT IS NULL OR a.resource_type = $3)
                      AND ($4::UUID IS NULL OR a.resource_id = $4)
                      AND ($5::TIMESTAMPTZ IS NULL OR a.occurred_at >= $5)
                      AND ($6::TIMESTAMPTZ IS NULL OR a.occurred_at <= $6)
                      AND ($7::TEXT IS NULL OR a.outcome = $7)
                    ORDER BY a.occurred_at DESC, a.seq DESC
                    LIMIT $8
                    "#,
                    actor_id,
                    action,
                    resource_type,
                    query.resource_id,
                    query.from,
                    query.to,
                    outcome,
                    fetch_limit
                )
                .fetch_all(&self.pool)
                .await
                .map_err(|err| AppError::Internal(format!("liste audit desc: {err}")))?,
                (SortOrder::Asc, Some(ts), Some(seq)) => sqlx::query_as!(
                    AuditSummaryRow,
                    r#"
                    SELECT
                        a.id,
                        a.seq,
                        a.actor_id,
                        u.email AS "actor_email?",
                        u.full_name AS "actor_full_name?",
                        host(a.actor_ip) AS "actor_ip?",
                        a.user_agent,
                        a.correlation_id,
                        a.action,
                        a.resource_type,
                        a.resource_id,
                        a.outcome,
                        a.occurred_at,
                        a.prev_hash,
                        a.current_hash,
                        a.hash_version
                    FROM audit_log a
                    LEFT JOIN users u ON u.id = a.actor_id
                    WHERE (a.occurred_at, a.seq) > ($1, $2)
                      AND ($3::UUID IS NULL OR a.actor_id = $3)
                      AND ($4::TEXT IS NULL OR a.action = $4)
                      AND ($5::TEXT IS NULL OR a.resource_type = $5)
                      AND ($6::UUID IS NULL OR a.resource_id = $6)
                      AND ($7::TIMESTAMPTZ IS NULL OR a.occurred_at >= $7)
                      AND ($8::TIMESTAMPTZ IS NULL OR a.occurred_at <= $8)
                      AND ($9::TEXT IS NULL OR a.outcome = $9)
                    ORDER BY a.occurred_at ASC, a.seq ASC
                    LIMIT $10
                    "#,
                    ts,
                    seq,
                    actor_id,
                    action,
                    resource_type,
                    query.resource_id,
                    query.from,
                    query.to,
                    outcome,
                    fetch_limit
                )
                .fetch_all(&self.pool)
                .await
                .map_err(|err| AppError::Internal(format!("liste audit asc paginée: {err}")))?,
                (SortOrder::Asc, _, _) => sqlx::query_as!(
                    AuditSummaryRow,
                    r#"
                    SELECT
                        a.id,
                        a.seq,
                        a.actor_id,
                        u.email AS "actor_email?",
                        u.full_name AS "actor_full_name?",
                        host(a.actor_ip) AS "actor_ip?",
                        a.user_agent,
                        a.correlation_id,
                        a.action,
                        a.resource_type,
                        a.resource_id,
                        a.outcome,
                        a.occurred_at,
                        a.prev_hash,
                        a.current_hash,
                        a.hash_version
                    FROM audit_log a
                    LEFT JOIN users u ON u.id = a.actor_id
                    WHERE ($1::UUID IS NULL OR a.actor_id = $1)
                      AND ($2::TEXT IS NULL OR a.action = $2)
                      AND ($3::TEXT IS NULL OR a.resource_type = $3)
                      AND ($4::UUID IS NULL OR a.resource_id = $4)
                      AND ($5::TIMESTAMPTZ IS NULL OR a.occurred_at >= $5)
                      AND ($6::TIMESTAMPTZ IS NULL OR a.occurred_at <= $6)
                      AND ($7::TEXT IS NULL OR a.outcome = $7)
                    ORDER BY a.occurred_at ASC, a.seq ASC
                    LIMIT $8
                    "#,
                    actor_id,
                    action,
                    resource_type,
                    query.resource_id,
                    query.from,
                    query.to,
                    outcome,
                    fetch_limit
                )
                .fetch_all(&self.pool)
                .await
                .map_err(|err| AppError::Internal(format!("liste audit asc: {err}")))?,
            };

            let limit_usize = query.limit as usize;
            let has_more = rows.len() > limit_usize;
            let items: Vec<AuditEntrySummaryDto> = rows
                .into_iter()
                .take(limit_usize)
                .map(AuditEntrySummaryDto::from)
                .collect();

            let next_cursor = if has_more {
                items
                    .last()
                    .map(|last| {
                        AuditCursor::from_parts(last.occurred_at, last.seq, query.order).encode()
                    })
                    .transpose()?
            } else {
                None
            };

            Ok(AuditPage {
                items,
                next_cursor,
                has_more,
            })
        })
    }

    fn find_by_id(
        &self,
        id: AuditEventId,
    ) -> BoxFuture<'_, Result<Option<AuditRecordView>, AppError>> {
        Box::pin(async move {
            let row = sqlx::query_as!(
                AuditFullRow,
                r#"
                SELECT
                    a.id,
                    a.seq,
                    a.actor_id,
                    u.email AS "actor_email?",
                    u.full_name AS "actor_full_name?",
                    host(a.actor_ip) AS "actor_ip?",
                    a.user_agent,
                    a.correlation_id,
                    a.action,
                    a.resource_type,
                    a.resource_id,
                    a.outcome,
                    a.before_state,
                    a.after_state,
                    a.occurred_at,
                    a.prev_hash,
                    a.current_hash,
                    a.hash_version
                FROM audit_log a
                LEFT JOIN users u ON u.id = a.actor_id
                WHERE a.id = $1
                "#,
                id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("lecture détail audit_log: {err}")))?;

            Ok(row.map(AuditRecordView::from))
        })
    }

    fn max_seq(&self) -> BoxFuture<'_, Result<Option<i64>, AppError>> {
        Box::pin(async move {
            sqlx::query_scalar!(r#"SELECT MAX(seq) AS "max_seq" FROM audit_log"#)
                .fetch_one(&self.pool)
                .await
                .map_err(|err| AppError::Internal(format!("lecture max(seq) audit_log: {err}")))
        })
    }

    fn fetch_hash_at_seq(&self, seq: i64) -> BoxFuture<'_, Result<Option<String>, AppError>> {
        Box::pin(async move {
            sqlx::query_scalar!(r#"SELECT current_hash FROM audit_log WHERE seq = $1"#, seq)
                .fetch_optional(&self.pool)
                .await
                .map_err(|err| AppError::Internal(format!("lecture ancre hash audit_log: {err}")))
        })
    }

    fn fetch_chain_batch(
        &self,
        from_seq: i64,
        to_seq: Option<i64>,
        batch_size: u32,
    ) -> BoxFuture<'_, Result<Vec<AuditChainRow>, AppError>> {
        Box::pin(async move {
            let limit = i64::from(batch_size);
            let rows = sqlx::query!(
                r#"
                SELECT
                    id,
                    seq,
                    actor_id,
                    host(actor_ip) AS "actor_ip?",
                    user_agent,
                    correlation_id,
                    action,
                    resource_type,
                    resource_id,
                    outcome,
                    before_state,
                    after_state,
                    occurred_at,
                    prev_hash,
                    current_hash,
                    hash_version
                FROM audit_log
                WHERE seq >= $1
                  AND ($2::BIGINT IS NULL OR seq <= $2)
                ORDER BY seq ASC
                LIMIT $3
                "#,
                from_seq,
                to_seq,
                limit
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("lecture lot chaîne audit_log: {err}")))?;

            Ok(rows
                .into_iter()
                .map(|r| AuditChainRow {
                    id: AuditEventId::from_uuid(r.id),
                    seq: r.seq,
                    actor_id: r.actor_id.map(UserId::from_uuid),
                    actor_ip: r.actor_ip,
                    user_agent: r.user_agent,
                    correlation_id: r.correlation_id,
                    action: r.action,
                    resource_type: r.resource_type,
                    resource_id: r.resource_id,
                    outcome: r.outcome,
                    before_state: r.before_state,
                    after_state: r.after_state,
                    occurred_at: r.occurred_at,
                    prev_hash: r.prev_hash,
                    current_hash: r.current_hash,
                    hash_version: r.hash_version,
                })
                .collect())
        })
    }

    fn recompute_v1_hash(&self, seq: i64) -> BoxFuture<'_, Result<Option<String>, AppError>> {
        Box::pin(async move {
            let row = sqlx::query_scalar!(
                r#"
                SELECT compute_audit_log_hash(
                    prev_hash, seq, actor_id, actor_ip, action, resource_type,
                    resource_id, before_state, after_state, occurred_at
                ) AS "hash?"
                FROM audit_log
                WHERE seq = $1
                "#,
                seq
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("recalcul v1 audit_log: {err}")))?;
            Ok(row.flatten())
        })
    }

    #[allow(clippy::too_many_lines)]
    fn fetch_export_batch(
        &self,
        filter: &AuditExportFilter,
        cursor: Option<&AuditCursor>,
        batch_size: u32,
    ) -> BoxFuture<'_, Result<Vec<AuditRecordView>, AppError>> {
        let filter = filter.clone();
        let cursor = cursor.cloned();
        Box::pin(async move {
            let limit = i64::from(batch_size);
            let actor_id = filter.actor_id.map(UserId::as_uuid);
            let action = filter.action.map(AuditAction::as_str).map(str::to_owned);
            let resource_type = filter
                .resource_type
                .map(AuditResourceType::as_str)
                .map(str::to_owned);
            let outcome = filter.outcome.map(AuditOutcome::as_str).map(str::to_owned);
            let cursor_ts = cursor.as_ref().map(|c| c.occurred_at);
            let cursor_seq = cursor.as_ref().map(|c| c.seq);

            let rows: Vec<AuditFullRow> = match (filter.order, cursor_ts, cursor_seq) {
                (SortOrder::Asc, Some(ts), Some(seq)) => sqlx::query_as!(
                    AuditFullRow,
                    r#"
                    SELECT
                        a.id,
                        a.seq,
                        a.actor_id,
                        u.email AS "actor_email?",
                        u.full_name AS "actor_full_name?",
                        host(a.actor_ip) AS "actor_ip?",
                        a.user_agent,
                        a.correlation_id,
                        a.action,
                        a.resource_type,
                        a.resource_id,
                        a.outcome,
                        a.before_state,
                        a.after_state,
                        a.occurred_at,
                        a.prev_hash,
                        a.current_hash,
                        a.hash_version
                    FROM audit_log a
                    LEFT JOIN users u ON u.id = a.actor_id
                    WHERE (a.occurred_at, a.seq) > ($1, $2)
                      AND ($3::BIGINT IS NULL OR a.seq <= $3)
                      AND ($4::UUID IS NULL OR a.actor_id = $4)
                      AND ($5::TEXT IS NULL OR a.action = $5)
                      AND ($6::TEXT IS NULL OR a.resource_type = $6)
                      AND ($7::UUID IS NULL OR a.resource_id = $7)
                      AND ($8::TIMESTAMPTZ IS NULL OR a.occurred_at >= $8)
                      AND ($9::TIMESTAMPTZ IS NULL OR a.occurred_at <= $9)
                      AND ($10::TEXT IS NULL OR a.outcome = $10)
                    ORDER BY a.occurred_at ASC, a.seq ASC
                    LIMIT $11
                    "#,
                    ts,
                    seq,
                    filter.max_seq,
                    actor_id,
                    action,
                    resource_type,
                    filter.resource_id,
                    filter.from,
                    filter.to,
                    outcome,
                    limit
                )
                .fetch_all(&self.pool)
                .await
                .map_err(|err| AppError::Internal(format!("export csv asc paginé: {err}")))?,
                (SortOrder::Asc, _, _) => sqlx::query_as!(
                    AuditFullRow,
                    r#"
                    SELECT
                        a.id,
                        a.seq,
                        a.actor_id,
                        u.email AS "actor_email?",
                        u.full_name AS "actor_full_name?",
                        host(a.actor_ip) AS "actor_ip?",
                        a.user_agent,
                        a.correlation_id,
                        a.action,
                        a.resource_type,
                        a.resource_id,
                        a.outcome,
                        a.before_state,
                        a.after_state,
                        a.occurred_at,
                        a.prev_hash,
                        a.current_hash,
                        a.hash_version
                    FROM audit_log a
                    LEFT JOIN users u ON u.id = a.actor_id
                    WHERE ($1::BIGINT IS NULL OR a.seq <= $1)
                      AND ($2::UUID IS NULL OR a.actor_id = $2)
                      AND ($3::TEXT IS NULL OR a.action = $3)
                      AND ($4::TEXT IS NULL OR a.resource_type = $4)
                      AND ($5::UUID IS NULL OR a.resource_id = $5)
                      AND ($6::TIMESTAMPTZ IS NULL OR a.occurred_at >= $6)
                      AND ($7::TIMESTAMPTZ IS NULL OR a.occurred_at <= $7)
                      AND ($8::TEXT IS NULL OR a.outcome = $8)
                    ORDER BY a.occurred_at ASC, a.seq ASC
                    LIMIT $9
                    "#,
                    filter.max_seq,
                    actor_id,
                    action,
                    resource_type,
                    filter.resource_id,
                    filter.from,
                    filter.to,
                    outcome,
                    limit
                )
                .fetch_all(&self.pool)
                .await
                .map_err(|err| AppError::Internal(format!("export csv asc: {err}")))?,
                (SortOrder::Desc, Some(ts), Some(seq)) => sqlx::query_as!(
                    AuditFullRow,
                    r#"
                    SELECT
                        a.id,
                        a.seq,
                        a.actor_id,
                        u.email AS "actor_email?",
                        u.full_name AS "actor_full_name?",
                        host(a.actor_ip) AS "actor_ip?",
                        a.user_agent,
                        a.correlation_id,
                        a.action,
                        a.resource_type,
                        a.resource_id,
                        a.outcome,
                        a.before_state,
                        a.after_state,
                        a.occurred_at,
                        a.prev_hash,
                        a.current_hash,
                        a.hash_version
                    FROM audit_log a
                    LEFT JOIN users u ON u.id = a.actor_id
                    WHERE (a.occurred_at, a.seq) < ($1, $2)
                      AND ($3::BIGINT IS NULL OR a.seq <= $3)
                      AND ($4::UUID IS NULL OR a.actor_id = $4)
                      AND ($5::TEXT IS NULL OR a.action = $5)
                      AND ($6::TEXT IS NULL OR a.resource_type = $6)
                      AND ($7::UUID IS NULL OR a.resource_id = $7)
                      AND ($8::TIMESTAMPTZ IS NULL OR a.occurred_at >= $8)
                      AND ($9::TIMESTAMPTZ IS NULL OR a.occurred_at <= $9)
                      AND ($10::TEXT IS NULL OR a.outcome = $10)
                    ORDER BY a.occurred_at DESC, a.seq DESC
                    LIMIT $11
                    "#,
                    ts,
                    seq,
                    filter.max_seq,
                    actor_id,
                    action,
                    resource_type,
                    filter.resource_id,
                    filter.from,
                    filter.to,
                    outcome,
                    limit
                )
                .fetch_all(&self.pool)
                .await
                .map_err(|err| AppError::Internal(format!("export csv desc paginé: {err}")))?,
                (SortOrder::Desc, _, _) => sqlx::query_as!(
                    AuditFullRow,
                    r#"
                    SELECT
                        a.id,
                        a.seq,
                        a.actor_id,
                        u.email AS "actor_email?",
                        u.full_name AS "actor_full_name?",
                        host(a.actor_ip) AS "actor_ip?",
                        a.user_agent,
                        a.correlation_id,
                        a.action,
                        a.resource_type,
                        a.resource_id,
                        a.outcome,
                        a.before_state,
                        a.after_state,
                        a.occurred_at,
                        a.prev_hash,
                        a.current_hash,
                        a.hash_version
                    FROM audit_log a
                    LEFT JOIN users u ON u.id = a.actor_id
                    WHERE ($1::BIGINT IS NULL OR a.seq <= $1)
                      AND ($2::UUID IS NULL OR a.actor_id = $2)
                      AND ($3::TEXT IS NULL OR a.action = $3)
                      AND ($4::TEXT IS NULL OR a.resource_type = $4)
                      AND ($5::UUID IS NULL OR a.resource_id = $5)
                      AND ($6::TIMESTAMPTZ IS NULL OR a.occurred_at >= $6)
                      AND ($7::TIMESTAMPTZ IS NULL OR a.occurred_at <= $7)
                      AND ($8::TEXT IS NULL OR a.outcome = $8)
                    ORDER BY a.occurred_at DESC, a.seq DESC
                    LIMIT $9
                    "#,
                    filter.max_seq,
                    actor_id,
                    action,
                    resource_type,
                    filter.resource_id,
                    filter.from,
                    filter.to,
                    outcome,
                    limit
                )
                .fetch_all(&self.pool)
                .await
                .map_err(|err| AppError::Internal(format!("export csv desc: {err}")))?,
            };

            Ok(rows.into_iter().map(AuditRecordView::from).collect())
        })
    }
}
