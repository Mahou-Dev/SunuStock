//! Dépôts PostgreSQL (`SQLx`) du sous-domaine **Alertes & Notifications** (`alert_rules`,
//! `alerts`, `notification_outbox` et `RecipientResolver`).

use crate::audit_repos::{AuditWriteFaultHook, AuditedTx};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use sunustock_application::{
    AlertCursor, AlertListQuery, AlertPage, AlertRepository, AlertRuleRepository, AppError,
    ClaimedNotification, NewOutboxNotification, NotificationListQuery,
    NotificationOutboxRepository, NotificationPage, RecipientResolver, ResolvedRecipient,
};
use sunustock_domain::{
    AlertChannel, AlertId, AlertRule, AlertRuleId, AlertRuleType, AuditEvent, BoxFuture,
    CategoryId, Email, ExpiryThreshold, NotificationId, PhoneNumberE164, ProductId, Quantity, Role,
    UserId, WarehouseId,
};
use sunustock_shared::{AlertDto, NotificationOutboxDto};
use uuid::Uuid;

// =============================================================================
// 1. PgAlertRuleRepository (`alert_rules`)
// =============================================================================

#[derive(Clone)]
pub struct PgAlertRuleRepository {
    pool: PgPool,
    audit_fault_hook: Option<AuditWriteFaultHook>,
}

impl PgAlertRuleRepository {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self {
            pool,
            audit_fault_hook: None,
        }
    }

    #[must_use]
    pub fn with_audit_fault_hook(mut self, hook: AuditWriteFaultHook) -> Self {
        self.audit_fault_hook = Some(hook);
        self
    }
}

struct AlertRuleRow {
    id: Uuid,
    rule_type: String,
    product_id: Option<Uuid>,
    category_id: Option<Uuid>,
    warehouse_id: Option<Uuid>,
    min_threshold_millis: Option<i64>,
    expiry_warning_days: Option<i16>,
    expiry_critical_days: Option<i16>,
    channels: Vec<String>,
    recipient_roles: Vec<String>,
    recipient_user_ids: Vec<Uuid>,
    is_active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn map_rule_row(r: AlertRuleRow) -> Result<AlertRule, AppError> {
    let rule_type =
        AlertRuleType::from_str(&r.rule_type).map_err(|err| AppError::Internal(err.to_string()))?;
    let min_threshold = r
        .min_threshold_millis
        .map(Quantity::from_millis)
        .transpose()
        .map_err(|err| AppError::Internal(err.to_string()))?;
    let expiry_threshold = match (r.expiry_warning_days, r.expiry_critical_days) {
        (Some(w), Some(c)) => {
            let warn =
                u16::try_from(w).map_err(|_| AppError::Internal("warning_days".to_owned()))?;
            let crit =
                u16::try_from(c).map_err(|_| AppError::Internal("critical_days".to_owned()))?;
            Some(
                ExpiryThreshold::new(warn, crit)
                    .map_err(|err| AppError::Internal(err.to_string()))?,
            )
        }
        _ => None,
    };
    let channels = r
        .channels
        .iter()
        .map(|s| AlertChannel::from_str(s))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| AppError::Internal(err.to_string()))?;
    let recipient_roles = r
        .recipient_roles
        .iter()
        .map(|s| Role::from_str(s))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| AppError::Internal(err.to_string()))?;
    let recipient_user_ids = r
        .recipient_user_ids
        .into_iter()
        .map(UserId::from_uuid)
        .collect();

    Ok(AlertRule {
        id: AlertRuleId::from_uuid(r.id),
        rule_type,
        product_id: r.product_id.map(ProductId::from_uuid),
        category_id: r.category_id.map(CategoryId::from_uuid),
        warehouse_id: r.warehouse_id.map(WarehouseId::from_uuid),
        min_threshold,
        expiry_threshold,
        channels,
        recipient_roles,
        recipient_user_ids,
        is_active: r.is_active,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

fn map_alert_rule_sqlx_error(err: &sqlx::Error) -> AppError {
    if let Some(db_err) = err.as_database_error()
        && let Some(code) = db_err.code()
    {
        if code == "23503" {
            return AppError::NotFound {
                resource: "target_reference",
            };
        }
        if code == "23514" {
            return AppError::Validation {
                field: "alert_rule",
                message: format!("contrainte métier violée: {}", db_err.message()),
            };
        }
    }
    AppError::Internal(format!("erreur SQL alert_rules: {err}"))
}

impl AlertRuleRepository for PgAlertRuleRepository {
    fn list_all(&self) -> BoxFuture<'_, Result<Vec<AlertRule>, AppError>> {
        Box::pin(async move {
            let rows = sqlx::query_as!(
                AlertRuleRow,
                r#"
                SELECT
                    id,
                    rule_type::TEXT AS "rule_type!",
                    product_id,
                    category_id,
                    warehouse_id,
                    (min_threshold * 1000)::BIGINT AS "min_threshold_millis?",
                    expiry_warning_days,
                    expiry_critical_days,
                    channels::TEXT[] AS "channels!",
                    recipient_roles::TEXT[] AS "recipient_roles!",
                    recipient_user_ids AS "recipient_user_ids!",
                    is_active,
                    created_at,
                    updated_at
                FROM alert_rules
                ORDER BY created_at DESC, id DESC
                "#
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("lecture alert_rules: {err}")))?;

            rows.into_iter().map(map_rule_row).collect()
        })
    }

    fn find_by_id(&self, id: AlertRuleId) -> BoxFuture<'_, Result<Option<AlertRule>, AppError>> {
        Box::pin(async move {
            let row = sqlx::query_as!(
                AlertRuleRow,
                r#"
                SELECT
                    id,
                    rule_type::TEXT AS "rule_type!",
                    product_id,
                    category_id,
                    warehouse_id,
                    (min_threshold * 1000)::BIGINT AS "min_threshold_millis?",
                    expiry_warning_days,
                    expiry_critical_days,
                    channels::TEXT[] AS "channels!",
                    recipient_roles::TEXT[] AS "recipient_roles!",
                    recipient_user_ids AS "recipient_user_ids!",
                    is_active,
                    created_at,
                    updated_at
                FROM alert_rules
                WHERE id = $1
                "#,
                id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("lecture alert_rule: {err}")))?;

            row.map(map_rule_row).transpose()
        })
    }

    fn create(
        &self,
        rule: &AlertRule,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<AlertRule, AppError>> {
        let rule = rule.clone();
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let rule_type_str = rule.rule_type.as_str();
            let min_millis = rule.min_threshold.map(Quantity::millis);
            let warn_days = rule
                .expiry_threshold
                .and_then(|e| i16::try_from(e.warning_days()).ok());
            let crit_days = rule
                .expiry_threshold
                .and_then(|e| i16::try_from(e.critical_days()).ok());
            let channels: Vec<String> = rule
                .channels
                .iter()
                .map(|c| c.as_str().to_owned())
                .collect();
            let roles: Vec<String> = rule
                .recipient_roles
                .iter()
                .map(|r| r.as_str().to_owned())
                .collect();
            let user_ids: Vec<Uuid> = rule
                .recipient_user_ids
                .iter()
                .map(|u| u.as_uuid())
                .collect();

            let row = sqlx::query_as!(
                AlertRuleRow,
                r#"
                INSERT INTO alert_rules (
                    id, rule_type, product_id, category_id, warehouse_id,
                    min_threshold, days_before_expiry, expiry_warning_days, expiry_critical_days,
                    channels, recipient_roles, recipient_user_ids, is_active, created_at, updated_at
                )
                VALUES (
                    $1,
                    $2::TEXT::alert_rule_type,
                    $3, $4, $5,
                    CASE WHEN $6::BIGINT IS NULL THEN NULL ELSE ($6::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3) END,
                    $8,
                    $7,
                    $8,
                    $9::TEXT[]::notification_channel[],
                    $10::TEXT[]::user_role[],
                    $11,
                    $12,
                    $13,
                    $14
                )
                RETURNING
                    id,
                    rule_type::TEXT AS "rule_type!",
                    product_id,
                    category_id,
                    warehouse_id,
                    (min_threshold * 1000)::BIGINT AS "min_threshold_millis?",
                    expiry_warning_days,
                    expiry_critical_days,
                    channels::TEXT[] AS "channels!",
                    recipient_roles::TEXT[] AS "recipient_roles!",
                    recipient_user_ids AS "recipient_user_ids!",
                    is_active,
                    created_at,
                    updated_at
                "#,
                rule.id.as_uuid(),
                rule_type_str,
                rule.product_id.map(ProductId::as_uuid),
                rule.category_id.map(CategoryId::as_uuid),
                rule.warehouse_id.map(WarehouseId::as_uuid),
                min_millis,
                warn_days,
                crit_days,
                &channels,
                &roles,
                &user_ids,
                rule.is_active,
                rule.created_at,
                rule.updated_at
            )
            .fetch_one(tx.conn())
            .await
            .map_err(|err| map_alert_rule_sqlx_error(&err))?;

            tx.commit_with_audit(&[audit]).await?;
            map_rule_row(row)
        })
    }

    fn update(
        &self,
        rule: &AlertRule,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<AlertRule, AppError>> {
        let rule = rule.clone();
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let min_millis = rule.min_threshold.map(Quantity::millis);
            let warn_days = rule
                .expiry_threshold
                .and_then(|e| i16::try_from(e.warning_days()).ok());
            let crit_days = rule
                .expiry_threshold
                .and_then(|e| i16::try_from(e.critical_days()).ok());
            let channels: Vec<String> = rule
                .channels
                .iter()
                .map(|c| c.as_str().to_owned())
                .collect();
            let roles: Vec<String> = rule
                .recipient_roles
                .iter()
                .map(|r| r.as_str().to_owned())
                .collect();
            let user_ids: Vec<Uuid> = rule
                .recipient_user_ids
                .iter()
                .map(|u| u.as_uuid())
                .collect();

            let row = sqlx::query_as!(
                AlertRuleRow,
                r#"
                UPDATE alert_rules
                SET
                    min_threshold = CASE WHEN $2::BIGINT IS NULL THEN NULL ELSE ($2::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3) END,
                    days_before_expiry = $4,
                    expiry_warning_days = $3,
                    expiry_critical_days = $4,
                    channels = $5::TEXT[]::notification_channel[],
                    recipient_roles = $6::TEXT[]::user_role[],
                    recipient_user_ids = $7,
                    is_active = $8,
                    updated_at = $9
                WHERE id = $1
                RETURNING
                    id,
                    rule_type::TEXT AS "rule_type!",
                    product_id,
                    category_id,
                    warehouse_id,
                    (min_threshold * 1000)::BIGINT AS "min_threshold_millis?",
                    expiry_warning_days,
                    expiry_critical_days,
                    channels::TEXT[] AS "channels!",
                    recipient_roles::TEXT[] AS "recipient_roles!",
                    recipient_user_ids AS "recipient_user_ids!",
                    is_active,
                    created_at,
                    updated_at
                "#,
                rule.id.as_uuid(),
                min_millis,
                warn_days,
                crit_days,
                &channels,
                &roles,
                &user_ids,
                rule.is_active,
                rule.updated_at
            )
            .fetch_optional(tx.conn())
            .await
            .map_err(|err| map_alert_rule_sqlx_error(&err))?
            .ok_or(AppError::NotFound {
                resource: "alert_rule",
            })?;

            tx.commit_with_audit(&[audit]).await?;
            map_rule_row(row)
        })
    }

    fn delete(&self, id: AlertRuleId, audit: &AuditEvent) -> BoxFuture<'_, Result<bool, AppError>> {
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let res = sqlx::query!("DELETE FROM alert_rules WHERE id = $1", id.as_uuid())
                .execute(tx.conn())
                .await
                .map_err(|err| AppError::Internal(format!("suppression alert_rule: {err}")))?;

            if res.rows_affected() == 0 {
                return Ok(false);
            }
            tx.commit_with_audit(&[audit]).await?;
            Ok(true)
        })
    }
}

// =============================================================================
// 2. PgAlertRepository (`alerts`)
// =============================================================================

#[derive(Clone)]
pub struct PgAlertRepository {
    pool: PgPool,
    audit_fault_hook: Option<AuditWriteFaultHook>,
}

impl PgAlertRepository {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self {
            pool,
            audit_fault_hook: None,
        }
    }

    #[must_use]
    pub fn with_audit_fault_hook(mut self, hook: AuditWriteFaultHook) -> Self {
        self.audit_fault_hook = Some(hook);
        self
    }
}

struct AlertRow {
    id: Uuid,
    alert_rule_id: Option<Uuid>,
    alert_type: String,
    severity: String,
    status: String,
    product_id: Uuid,
    product_sku: String,
    product_name: String,
    warehouse_id: Uuid,
    warehouse_code: String,
    warehouse_name: String,
    batch_id: Option<Uuid>,
    batch_number: Option<String>,
    expiry_date: Option<NaiveDate>,
    deduplication_key: String,
    message: String,
    acknowledged_by: Option<Uuid>,
    acknowledged_at: Option<DateTime<Utc>>,
    resolved_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn map_alert_row(r: AlertRow) -> AlertDto {
    AlertDto {
        id: r.id,
        alert_type: r.alert_type,
        severity: r.severity,
        status: r.status,
        product_id: r.product_id,
        product_sku: Some(r.product_sku),
        product_name: r.product_name,
        warehouse_id: r.warehouse_id,
        warehouse_code: Some(r.warehouse_code),
        warehouse_name: r.warehouse_name,
        alert_rule_id: r.alert_rule_id,
        batch_id: r.batch_id,
        batch_number: r.batch_number,
        expiry_date: r.expiry_date,
        deduplication_key: Some(r.deduplication_key),
        message: Some(r.message),
        acknowledged_by: r.acknowledged_by,
        acknowledged_at: r.acknowledged_at,
        resolved_at: r.resolved_at,
        created_at: r.created_at,
        updated_at: Some(r.updated_at),
    }
}

impl AlertRepository for PgAlertRepository {
    fn list(&self, query: &AlertListQuery) -> BoxFuture<'_, Result<AlertPage, AppError>> {
        let q = query.clone();
        Box::pin(async move {
            let fetch_limit = i64::from(q.limit) + 1;
            let status_str = q.status.map(|s| s.as_str().to_owned());
            let type_str = q.alert_type.map(|t| t.as_str().to_owned());
            let prod_id = q.product_id.map(ProductId::as_uuid);
            let wh_ids: Option<Vec<Uuid>> = q
                .allowed_warehouses
                .map(|list| list.into_iter().map(WarehouseId::as_uuid).collect());
            let cur_ts = q.cursor.as_ref().map(|c| c.created_at);
            let cur_id = q.cursor.as_ref().map(|c| c.id);

            let mut rows = sqlx::query_as!(
                AlertRow,
                r#"
                SELECT
                    a.id,
                    a.alert_rule_id,
                    a.alert_type::TEXT AS "alert_type!",
                    a.severity::TEXT AS "severity!",
                    a.status::TEXT AS "status!",
                    a.product_id,
                    p.sku AS "product_sku!",
                    p.name AS "product_name!",
                    a.warehouse_id,
                    w.code AS "warehouse_code!",
                    w.name AS "warehouse_name!",
                    a.batch_id,
                    pb.batch_number AS "batch_number?",
                    pb.expiry_date AS "expiry_date?",
                    a.deduplication_key,
                    a.message,
                    a.acknowledged_by,
                    a.acknowledged_at,
                    a.resolved_at,
                    a.created_at,
                    a.updated_at
                FROM alerts a
                INNER JOIN products p ON p.id = a.product_id
                INNER JOIN warehouses w ON w.id = a.warehouse_id
                LEFT JOIN product_batches pb ON pb.id = a.batch_id
                WHERE ($1::TEXT IS NULL OR a.status::TEXT = $1)
                  AND ($2::TEXT IS NULL OR a.alert_type::TEXT = $2)
                  AND ($3::UUID IS NULL OR a.product_id = $3)
                  AND ($4::UUID[] IS NULL OR a.warehouse_id = ANY($4))
                  AND (
                      $5::TIMESTAMPTZ IS NULL
                      OR (a.created_at, a.id) < ($5, $6)
                  )
                ORDER BY a.created_at DESC, a.id DESC
                LIMIT $7
                "#,
                status_str.as_deref(),
                type_str.as_deref(),
                prod_id,
                wh_ids.as_deref(),
                cur_ts,
                cur_id,
                fetch_limit
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("lecture alerts: {err}")))?;

            let has_more = rows.len() > q.limit as usize;
            if has_more {
                rows.truncate(q.limit as usize);
            }
            let next_cursor = if has_more {
                rows.last()
                    .map(|last| AlertCursor::from_parts(last.created_at, last.id).encode())
                    .transpose()?
            } else {
                None
            };

            Ok(AlertPage {
                items: rows.into_iter().map(map_alert_row).collect(),
                next_cursor,
                has_more,
            })
        })
    }

    fn find_by_id(&self, id: AlertId) -> BoxFuture<'_, Result<Option<AlertDto>, AppError>> {
        Box::pin(async move {
            let row = sqlx::query_as!(
                AlertRow,
                r#"
                SELECT
                    a.id,
                    a.alert_rule_id,
                    a.alert_type::TEXT AS "alert_type!",
                    a.severity::TEXT AS "severity!",
                    a.status::TEXT AS "status!",
                    a.product_id,
                    p.sku AS "product_sku!",
                    p.name AS "product_name!",
                    a.warehouse_id,
                    w.code AS "warehouse_code!",
                    w.name AS "warehouse_name!",
                    a.batch_id,
                    pb.batch_number AS "batch_number?",
                    pb.expiry_date AS "expiry_date?",
                    a.deduplication_key,
                    a.message,
                    a.acknowledged_by,
                    a.acknowledged_at,
                    a.resolved_at,
                    a.created_at,
                    a.updated_at
                FROM alerts a
                INNER JOIN products p ON p.id = a.product_id
                INNER JOIN warehouses w ON w.id = a.warehouse_id
                LEFT JOIN product_batches pb ON pb.id = a.batch_id
                WHERE a.id = $1
                "#,
                id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("lecture alert detail: {err}")))?;

            Ok(row.map(map_alert_row))
        })
    }

    fn acknowledge(
        &self,
        id: AlertId,
        actor_id: UserId,
        now: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<AlertDto, AppError>> {
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let updated_id = sqlx::query_scalar!(
                r#"
                UPDATE alerts
                SET
                    status = 'acknowledged'::alert_status,
                    acknowledged_by = $2,
                    acknowledged_at = $3,
                    updated_at = $3
                WHERE id = $1 AND status = 'open'::alert_status
                RETURNING id
                "#,
                id.as_uuid(),
                actor_id.as_uuid(),
                now
            )
            .fetch_optional(tx.conn())
            .await
            .map_err(|err| AppError::Internal(format!("acquittement alerte: {err}")))?;

            if updated_id.is_none() {
                return Err(AppError::Conflict(
                    "impossible d'acquitter cette alerte (elle n'est plus au statut 'open')"
                        .to_owned(),
                ));
            }

            tx.commit_with_audit(&[audit]).await?;

            self.find_by_id(id)
                .await?
                .ok_or(AppError::NotFound { resource: "alert" })
        })
    }
}

// =============================================================================
// 3. PgNotificationOutboxRepository (`notification_outbox`)
// =============================================================================

#[derive(Clone)]
pub struct PgNotificationOutboxRepository {
    pool: PgPool,
    audit_fault_hook: Option<AuditWriteFaultHook>,
}

impl PgNotificationOutboxRepository {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self {
            pool,
            audit_fault_hook: None,
        }
    }

    #[must_use]
    pub fn with_audit_fault_hook(mut self, hook: AuditWriteFaultHook) -> Self {
        self.audit_fault_hook = Some(hook);
        self
    }
}

struct NotificationRow {
    id: Uuid,
    alert_id: Option<Uuid>,
    channel: String,
    recipient: String,
    status: String,
    attempts: i16,
    max_attempts: i16,
    next_retry_at: DateTime<Utc>,
    last_error: Option<String>,
    quota_exceeded: bool,
    fallback_channel: Option<String>,
    digest_alert_ids: Vec<Uuid>,
    payload: Value,
    sent_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn map_notification_row(r: NotificationRow) -> NotificationOutboxDto {
    NotificationOutboxDto {
        id: r.id,
        alert_id: r.alert_id,
        channel: r.channel,
        recipient: r.recipient,
        status: r.status,
        attempts: r.attempts,
        max_attempts: r.max_attempts,
        next_retry_at: r.next_retry_at,
        last_error: r.last_error,
        quota_exceeded: r.quota_exceeded,
        fallback_channel: r.fallback_channel,
        digest_alert_ids: r.digest_alert_ids,
        payload: r.payload,
        sent_at: r.sent_at,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

impl NotificationOutboxRepository for PgNotificationOutboxRepository {
    fn list(
        &self,
        query: &NotificationListQuery,
    ) -> BoxFuture<'_, Result<NotificationPage, AppError>> {
        let q = query.clone();
        Box::pin(async move {
            let fetch_limit = i64::from(q.limit) + 1;
            let status_str = q.status.map(|s| s.as_str().to_owned());
            let channel_str = q.channel.map(|c| c.as_str().to_owned());
            let alert_id = q.alert_id.map(AlertId::as_uuid);
            let cur_ts = q.cursor.as_ref().map(|c| c.created_at);
            let cur_id = q.cursor.as_ref().map(|c| c.id);

            let mut rows = sqlx::query_as!(
                NotificationRow,
                r#"
                SELECT
                    id,
                    alert_id,
                    channel::TEXT AS "channel!",
                    recipient,
                    status::TEXT AS "status!",
                    attempts,
                    max_attempts,
                    next_retry_at,
                    last_error,
                    quota_exceeded,
                    fallback_channel::TEXT AS "fallback_channel?",
                    digest_alert_ids AS "digest_alert_ids!",
                    payload,
                    sent_at,
                    created_at,
                    updated_at
                FROM notification_outbox
                WHERE ($1::TEXT IS NULL OR status::TEXT = $1)
                  AND ($2::TEXT IS NULL OR channel::TEXT = $2)
                  AND ($3::UUID IS NULL OR alert_id = $3)
                  AND (
                      $4::TIMESTAMPTZ IS NULL
                      OR (created_at, id) < ($4, $5)
                  )
                ORDER BY created_at DESC, id DESC
                LIMIT $6
                "#,
                status_str.as_deref(),
                channel_str.as_deref(),
                alert_id,
                cur_ts,
                cur_id,
                fetch_limit
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("lecture notification_outbox: {err}")))?;

            let has_more = rows.len() > q.limit as usize;
            if has_more {
                rows.truncate(q.limit as usize);
            }
            let next_cursor = if has_more {
                rows.last()
                    .map(|last| AlertCursor::from_parts(last.created_at, last.id).encode())
                    .transpose()?
            } else {
                None
            };

            Ok(NotificationPage {
                items: rows.into_iter().map(map_notification_row).collect(),
                next_cursor,
                has_more,
            })
        })
    }

    fn find_by_id(
        &self,
        id: NotificationId,
    ) -> BoxFuture<'_, Result<Option<NotificationOutboxDto>, AppError>> {
        Box::pin(async move {
            let row = sqlx::query_as!(
                NotificationRow,
                r#"
                SELECT
                    id,
                    alert_id,
                    channel::TEXT AS "channel!",
                    recipient,
                    status::TEXT AS "status!",
                    attempts,
                    max_attempts,
                    next_retry_at,
                    last_error,
                    quota_exceeded,
                    fallback_channel::TEXT AS "fallback_channel?",
                    digest_alert_ids AS "digest_alert_ids!",
                    payload,
                    sent_at,
                    created_at,
                    updated_at
                FROM notification_outbox
                WHERE id = $1
                "#,
                id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("lecture notification: {err}")))?;

            Ok(row.map(map_notification_row))
        })
    }

    fn retry_failed(
        &self,
        id: NotificationId,
        now: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<NotificationOutboxDto, AppError>> {
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let row = sqlx::query_as!(
                NotificationRow,
                r#"
                UPDATE notification_outbox
                SET
                    status = 'pending'::outbox_status,
                    attempts = 0,
                    next_retry_at = $2,
                    locked_at = NULL,
                    last_error = NULL,
                    quota_exceeded = FALSE,
                    updated_at = $2
                WHERE id = $1 AND status = 'failed'::outbox_status
                RETURNING
                    id,
                    alert_id,
                    channel::TEXT AS "channel!",
                    recipient,
                    status::TEXT AS "status!",
                    attempts,
                    max_attempts,
                    next_retry_at,
                    last_error,
                    quota_exceeded,
                    fallback_channel::TEXT AS "fallback_channel?",
                    digest_alert_ids AS "digest_alert_ids!",
                    payload,
                    sent_at,
                    created_at,
                    updated_at
                "#,
                id.as_uuid(),
                now
            )
            .fetch_optional(tx.conn())
            .await
            .map_err(|err| AppError::Internal(format!("relance notification: {err}")))?
            .ok_or_else(|| {
                AppError::Conflict(
                    "seule une notification au statut 'failed' peut être relancée".to_owned(),
                )
            })?;

            tx.commit_with_audit(&[audit]).await?;
            Ok(map_notification_row(row))
        })
    }

    fn recover_stale_processing(
        &self,
        stale_before: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<u64, AppError>> {
        Box::pin(async move {
            let res = sqlx::query!(
                r#"
                UPDATE notification_outbox
                SET
                    status = 'pending'::outbox_status,
                    locked_at = NULL
                WHERE status = 'processing'::outbox_status
                  AND COALESCE(locked_at, updated_at) < $1
                "#,
                stale_before
            )
            .execute(&self.pool)
            .await
            .map_err(|err| {
                AppError::Internal(format!("reprise notifications processing: {err}"))
            })?;
            Ok(res.rows_affected())
        })
    }

    fn claim_due_batch(
        &self,
        now: DateTime<Utc>,
        batch_size: i64,
    ) -> BoxFuture<'_, Result<Vec<ClaimedNotification>, AppError>> {
        Box::pin(async move {
            let limit = batch_size.clamp(1, 200);
            let rows = sqlx::query!(
                r#"
                WITH due AS (
                    SELECT id
                    FROM notification_outbox
                    WHERE status = 'pending'::outbox_status
                      AND next_retry_at <= $1
                    ORDER BY next_retry_at ASC, created_at ASC, id ASC
                    LIMIT $2
                    FOR UPDATE SKIP LOCKED
                )
                UPDATE notification_outbox n
                SET
                    status = 'processing'::outbox_status,
                    locked_at = $1,
                    updated_at = $1
                FROM due
                WHERE n.id = due.id
                RETURNING
                    n.id,
                    n.alert_id,
                    n.channel::TEXT AS "channel!",
                    n.recipient,
                    n.payload,
                    n.attempts,
                    n.max_attempts,
                    n.idempotency_key
                "#,
                now,
                limit
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("claim notification_outbox: {err}")))?;

            rows.into_iter()
                .map(|r| {
                    let channel = AlertChannel::from_str(&r.channel)
                        .map_err(|err| AppError::Internal(err.to_string()))?;
                    Ok(ClaimedNotification {
                        id: NotificationId::from_uuid(r.id),
                        alert_id: r.alert_id.map(AlertId::from_uuid),
                        channel,
                        recipient: r.recipient,
                        payload: r.payload,
                        attempts: r.attempts,
                        max_attempts: r.max_attempts,
                        idempotency_key: r.idempotency_key,
                    })
                })
                .collect()
        })
    }

    fn count_sent_since(
        &self,
        channel: AlertChannel,
        recipient: &str,
        since_utc: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<u32, AppError>> {
        let recipient = recipient.to_owned();
        Box::pin(async move {
            let cnt = sqlx::query_scalar!(
                r#"
                SELECT COUNT(*) AS "cnt!"
                FROM notification_outbox
                WHERE channel = $1::TEXT::notification_channel
                  AND recipient = $2
                  AND status = 'sent'::outbox_status
                  AND sent_at >= $3
                  AND NOT (payload ? 'digest_merged_into')
                "#,
                channel.as_str(),
                recipient,
                since_utc
            )
            .fetch_one(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("comptage quota journalier: {err}")))?;

            Ok(u32::try_from(cnt.max(0)).unwrap_or(u32::MAX))
        })
    }

    fn mark_sent(
        &self,
        id: NotificationId,
        sent_at: DateTime<Utc>,
        digest_alert_ids: Option<&[Uuid]>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let digest_ids: Vec<Uuid> = digest_alert_ids.map_or_else(Vec::new, <[Uuid]>::to_vec);
        Box::pin(async move {
            sqlx::query!(
                r#"
                UPDATE notification_outbox
                SET
                    status = 'sent'::outbox_status,
                    attempts = attempts + 1,
                    sent_at = $2,
                    locked_at = NULL,
                    last_error = NULL,
                    digest_alert_ids = CASE WHEN cardinality($3::UUID[]) > 0 THEN $3 ELSE digest_alert_ids END,
                    updated_at = $2
                WHERE id = $1
                "#,
                id.as_uuid(),
                sent_at,
                &digest_ids
            )
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("mark_sent notification: {err}")))?;
            Ok(())
        })
    }

    fn mark_merged_into_digest(
        &self,
        id: NotificationId,
        primary_id: NotificationId,
        sent_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let patch = json!({ "digest_merged_into": primary_id.as_uuid() });
            sqlx::query!(
                r#"
                UPDATE notification_outbox
                SET
                    status = 'sent'::outbox_status,
                    sent_at = $2,
                    locked_at = NULL,
                    payload = payload || $3::JSONB,
                    updated_at = $2
                WHERE id = $1
                "#,
                id.as_uuid(),
                sent_at,
                patch
            )
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("mark_merged_into_digest: {err}")))?;
            Ok(())
        })
    }

    fn schedule_retry(
        &self,
        id: NotificationId,
        attempts: i16,
        next_retry_at: DateTime<Utc>,
        last_error: &str,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let err_owned = last_error.to_owned();
        Box::pin(async move {
            sqlx::query!(
                r#"
                UPDATE notification_outbox
                SET
                    status = 'pending'::outbox_status,
                    attempts = $2,
                    next_retry_at = $3,
                    locked_at = NULL,
                    last_error = $4
                WHERE id = $1
                "#,
                id.as_uuid(),
                attempts,
                next_retry_at,
                err_owned
            )
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("schedule_retry notification: {err}")))?;
            Ok(())
        })
    }

    fn mark_failed(
        &self,
        id: NotificationId,
        attempts: i16,
        last_error: &str,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let err_owned = last_error.to_owned();
        Box::pin(async move {
            sqlx::query!(
                r#"
                UPDATE notification_outbox
                SET
                    status = 'failed'::outbox_status,
                    attempts = $2,
                    locked_at = NULL,
                    last_error = $3
                WHERE id = $1
                "#,
                id.as_uuid(),
                attempts,
                err_owned
            )
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("mark_failed notification: {err}")))?;
            Ok(())
        })
    }

    fn mark_quota_exceeded_with_fallback(
        &self,
        id: NotificationId,
        last_error: &str,
        fallback_channel: AlertChannel,
        fallback_notification: Option<&NewOutboxNotification>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let err_owned = last_error.to_owned();
        let fallback_notif = fallback_notification.cloned();
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(format!("tx quota fallback: {err}")))?;

            sqlx::query!(
                r#"
                UPDATE notification_outbox
                SET
                    status = 'failed'::outbox_status,
                    quota_exceeded = TRUE,
                    fallback_channel = $2::TEXT::notification_channel,
                    locked_at = NULL,
                    last_error = $3
                WHERE id = $1
                "#,
                id.as_uuid(),
                fallback_channel.as_str(),
                err_owned
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(format!("update quota_exceeded: {err}")))?;

            if let Some(fb) = fallback_notif {
                let fb_alert = fb.alert_id.map(AlertId::as_uuid);
                sqlx::query!(
                    r#"
                    INSERT INTO notification_outbox (
                        id, alert_id, channel, recipient, payload, status,
                        attempts, max_attempts, next_retry_at, idempotency_key, digest_alert_ids
                    )
                    VALUES (
                        $1, $2, $3::TEXT::notification_channel, $4, $5, 'pending'::outbox_status,
                        0, $6, $7, $8, $9
                    )
                    ON CONFLICT (idempotency_key) WHERE idempotency_key IS NOT NULL DO NOTHING
                    "#,
                    Uuid::now_v7(),
                    fb_alert,
                    fb.channel.as_str(),
                    fb.recipient,
                    fb.payload,
                    fb.max_attempts,
                    fb.next_retry_at,
                    fb.idempotency_key,
                    &fb.digest_alert_ids
                )
                .execute(&mut *tx)
                .await
                .map_err(|err| AppError::Internal(format!("insert fallback email: {err}")))?;
            }

            tx.commit()
                .await
                .map_err(|err| AppError::Internal(format!("commit quota fallback: {err}")))?;
            Ok(())
        })
    }
}

// =============================================================================
// 4. PgRecipientResolver (validation stricte Admin/StockManager actifs à l'écriture ET résolution)
// =============================================================================

#[derive(Clone)]
pub struct PgRecipientResolver {
    pool: PgPool,
}

impl PgRecipientResolver {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

struct RecipientUserRow {
    id: Uuid,
    full_name: String,
    email: String,
    phone: Option<String>,
    role: String,
}

fn map_recipient_row(r: RecipientUserRow) -> Result<ResolvedRecipient, AppError> {
    let email = Email::parse(&r.email).map_err(|err| AppError::Internal(err.to_string()))?;
    let role = Role::from_str(&r.role).map_err(|err| AppError::Internal(err.to_string()))?;
    let phone = r
        .phone
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| PhoneNumberE164::parse(s).ok());
    Ok(ResolvedRecipient {
        user_id: UserId::from_uuid(r.id),
        full_name: r.full_name,
        role,
        email,
        phone,
    })
}

/// Résout en base (sur une connexion/transaction existante) les destinataires actifs habilités
/// (`Admin` et `StockManager` uniquement, validés au moment de la résolution).
pub(super) async fn resolve_recipients_on_conn(
    conn: &mut PgConnection,
    warehouse_id: WarehouseId,
    roles: &[Role],
    explicit_user_ids: &[UserId],
) -> Result<Vec<ResolvedRecipient>, AppError> {
    let role_strs: Vec<String> = roles
        .iter()
        .filter(|r| matches!(r, Role::Admin | Role::StockManager))
        .map(|r| r.as_str().to_owned())
        .collect();
    let explicit_uuids: Vec<Uuid> = explicit_user_ids.iter().map(|u| u.as_uuid()).collect();

    if role_strs.is_empty() && explicit_uuids.is_empty() {
        return Ok(Vec::new());
    }

    // Règle d'éligibilité par dépôt :
    // - Admin actif -> éligible sur tous les dépôts
    // - StockManager actif -> si des lignes user_warehouses existent pour lui, doit inclure warehouse_id ;
    //   sinon (aucune affectation restrictive) éligible sur tous les dépôts conformément à RG-23 (`permissions-matrix.md`)
    // - Seller -> JAMAIS éligible
    let rows = sqlx::query_as!(
        RecipientUserRow,
        r#"
        SELECT
            u.id,
            u.full_name,
            u.email::TEXT AS "email!",
            u.phone,
            u.role::TEXT AS "role!"
        FROM users u
        WHERE u.is_active = TRUE
          AND u.deleted_at IS NULL
          AND u.role IN ('admin'::user_role, 'stock_manager'::user_role)
          AND (
              (cardinality($2::TEXT[]) > 0 AND u.role::TEXT = ANY($2))
              OR (cardinality($3::UUID[]) > 0 AND u.id = ANY($3))
          )
          AND (
              u.role = 'admin'::user_role
              OR NOT EXISTS (SELECT 1 FROM user_warehouses uw WHERE uw.user_id = u.id)
              OR EXISTS (
                  SELECT 1 FROM user_warehouses uw
                  WHERE uw.user_id = u.id AND uw.warehouse_id = $1
              )
          )
        ORDER BY u.id ASC
        "#,
        warehouse_id.as_uuid(),
        &role_strs,
        &explicit_uuids
    )
    .fetch_all(conn)
    .await
    .map_err(|err| AppError::Internal(format!("résolution destinataires alertes: {err}")))?;

    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        if seen.insert(row.id) {
            out.push(map_recipient_row(row)?);
        }
    }
    Ok(out)
}

impl RecipientResolver for PgRecipientResolver {
    fn validate_recipient_users(
        &self,
        user_ids: &[UserId],
    ) -> BoxFuture<'_, Result<Vec<ResolvedRecipient>, AppError>> {
        let uuids: Vec<Uuid> = user_ids.iter().map(|u| u.as_uuid()).collect();
        Box::pin(async move {
            if uuids.is_empty() {
                return Ok(Vec::new());
            }
            let rows = sqlx::query_as!(
                RecipientUserRow,
                r#"
                SELECT
                    id,
                    full_name,
                    email::TEXT AS "email!",
                    phone,
                    role::TEXT AS "role!"
                FROM users
                WHERE id = ANY($1)
                  AND is_active = TRUE
                  AND deleted_at IS NULL
                  AND role IN ('admin'::user_role, 'stock_manager'::user_role)
                "#,
                &uuids
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("validation recipient_user_ids: {err}")))?;

            let found_map: HashMap<Uuid, RecipientUserRow> =
                rows.into_iter().map(|r| (r.id, r)).collect();

            for req_id in &uuids {
                if !found_map.contains_key(req_id) {
                    return Err(AppError::Validation {
                        field: "recipient_user_ids",
                        message: format!(
                            "l'utilisateur {req_id} est inexistant, inactif ou ne porte pas un rôle habilité (admin/stock_manager)"
                        ),
                    });
                }
            }

            found_map.into_values().map(map_recipient_row).collect()
        })
    }

    fn resolve_for_warehouse(
        &self,
        warehouse_id: WarehouseId,
        roles: &[Role],
        explicit_user_ids: &[UserId],
    ) -> BoxFuture<'_, Result<Vec<ResolvedRecipient>, AppError>> {
        let roles = roles.to_vec();
        let explicit_user_ids = explicit_user_ids.to_vec();
        Box::pin(async move {
            let mut conn = self
                .pool
                .acquire()
                .await
                .map_err(|err| AppError::Internal(format!("acquire conn: {err}")))?;
            resolve_recipients_on_conn(&mut conn, warehouse_id, &roles, &explicit_user_ids).await
        })
    }
}
