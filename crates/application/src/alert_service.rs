//! Services applicatifs du sous-domaine **Alertes automatiques & Notifications** (`SunuStock` — P10).
//!
//! - [`AlertService`] : cas d'usage exposés sur HTTP (`/api/v1/alerts*`, `/api/v1/alert-rules*`,
//!   `/api/v1/notifications*`) avec RBAC strict, cloisonnement par dépôt et audit atomique.
//! - [`AlertProcessorService`] : moteur d'arrière-plan (`sunustock-worker`) combinant consommation
//!   idempotente de `domain_events_outbox`, balayage planifié `07:00 Africa/Dakar` et expédition
//!   persistée (`notification_outbox`) avec digest SMS, plafond journalier avec bascule email/`in_app`
//!   et retry backoff exponentiel + jitter.

use crate::alert_ports::{
    AlertCursor, AlertEvaluationEngine, AlertListQuery, AlertRepository, AlertRuleRepository,
    ClaimedNotification, DEFAULT_ALERTS_LIMIT, DEFAULT_PROCESSING_LEASE_SECS,
    DEFAULT_SMS_DAILY_LIMIT, DispatchSummary, EmailMessage, EmailSender, MAX_ALERTS_LIMIT,
    NewOutboxNotification, NotificationListQuery, NotificationOutboxRepository,
    OutboxProcessSummary, RecipientResolver, SmsMessage, SmsSender, SweepSummary,
};
use crate::auth_service::{AuthenticatedPrincipal, RequestContext};
use crate::catalog_ports::WarehouseAccessRepository;
use crate::error::AppError;
use crate::ports::Clock;
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use sunustock_domain::{
    AlertChannel, AlertId, AlertRule, AlertRuleId, AlertRuleType, AlertStatus, AlertType,
    AuditAction, AuditResourceType, CategoryId, DEFAULT_NOTIFICATION_MAX_ATTEMPTS,
    DEFAULT_RETRY_BASE_SECONDS, DEFAULT_RETRY_MAX_SECONDS, Email, ExpiryThreshold, NotificationId,
    NotificationStatus, Permission, PhoneNumberE164, ProductId, Quantity, Role, UserId,
    WarehouseId, compute_retry_delay_seconds, dakar_day_start_utc, escape_html,
    role_has_permission,
};
use sunustock_shared::{
    AlertDto, AlertListResponse, AlertRuleDto, AlertRuleListResponse, CreateAlertRuleRequest,
    NotificationListResponse, NotificationOutboxDto, UpdateAlertRuleRequest,
};
use uuid::Uuid;

/// Paramètres de requête de `GET /api/v1/alerts`.
#[derive(Debug, Clone, Default)]
pub struct ListAlertsParams {
    pub status: Option<String>,
    pub alert_type: Option<String>,
    pub product_id: Option<Uuid>,
    pub warehouse_id: Option<Uuid>,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/notifications`.
#[derive(Debug, Clone, Default)]
pub struct ListNotificationsParams {
    pub status: Option<String>,
    pub channel: Option<String>,
    pub alert_id: Option<Uuid>,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

/// Service applicatif HTTP du module Alertes (`/api/v1/alerts*`, `/alert-rules*`, `/notifications*`).
#[derive(Clone)]
pub struct AlertService {
    rules: Arc<dyn AlertRuleRepository>,
    alerts: Arc<dyn AlertRepository>,
    notifications: Arc<dyn NotificationOutboxRepository>,
    recipients: Arc<dyn RecipientResolver>,
    warehouse_access: Arc<dyn WarehouseAccessRepository>,
    clock: Arc<dyn Clock>,
}

impl AlertService {
    /// Construit le service applicatif d'alertes.
    #[must_use]
    pub fn new(
        rules: Arc<dyn AlertRuleRepository>,
        alerts: Arc<dyn AlertRepository>,
        notifications: Arc<dyn NotificationOutboxRepository>,
        recipients: Arc<dyn RecipientResolver>,
        warehouse_access: Arc<dyn WarehouseAccessRepository>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            rules,
            alerts,
            notifications,
            recipients,
            warehouse_access,
            clock,
        }
    }

    /// Liste paginée et filtrée des alertes (`GET /api/v1/alerts`).
    ///
    /// - `Admin` & `StockManager` : accès complet (filtrable par `warehouse_id`), DTO complet.
    /// - `Seller` : lecture seule **fail-closed** sur ses dépôts `user_warehouses`, réduite au
    ///   DTO minimal de bandeau caisse (type, produit, dépôt, sévérité — aucun coût).
    pub async fn list_alerts(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &ListAlertsParams,
    ) -> Result<AlertListResponse, AppError> {
        ensure_permission(actor, Permission::AlertBannerRead)?;

        let status = params
            .status
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                AlertStatus::from_str(s).map_err(|err| AppError::Validation {
                    field: "status",
                    message: err.to_string(),
                })
            })
            .transpose()?;

        let alert_type = params
            .alert_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                AlertType::from_str(s).map_err(|err| AppError::Validation {
                    field: "alert_type",
                    message: err.to_string(),
                })
            })
            .transpose()?;

        let limit = parse_limit(params.limit)?;
        let cursor = params
            .cursor
            .as_deref()
            .map(AlertCursor::decode)
            .transpose()?;

        let allowed_warehouses = self
            .resolve_alert_warehouse_scope(actor, params.warehouse_id)
            .await?;

        if let Some(ref whs) = allowed_warehouses
            && whs.is_empty()
        {
            return Ok(AlertListResponse {
                items: Vec::new(),
                next_cursor: None,
                has_more: false,
                limit: i64::from(limit),
            });
        }

        let query = AlertListQuery {
            status,
            alert_type,
            product_id: params.product_id.map(ProductId::from_uuid),
            allowed_warehouses,
            limit,
            cursor,
        };

        let page = self.alerts.list(&query).await?;
        let items = if actor.role == Role::Seller {
            page.items
                .into_iter()
                .map(AlertDto::into_seller_banner)
                .collect()
        } else {
            page.items
        };

        Ok(AlertListResponse {
            items,
            next_cursor: page.next_cursor,
            has_more: page.has_more,
            limit: i64::from(limit),
        })
    }

    /// Détail d'une alerte (`GET /api/v1/alerts/{id}`) avec cloisonnement dépôt et masquage Vendeur.
    pub async fn get_alert(
        &self,
        actor: &AuthenticatedPrincipal,
        id: AlertId,
    ) -> Result<AlertDto, AppError> {
        ensure_permission(actor, Permission::AlertBannerRead)?;

        let alert = self
            .alerts
            .find_by_id(id)
            .await?
            .ok_or(AppError::NotFound { resource: "alert" })?;

        if actor.role == Role::Seller {
            let assigned = self
                .warehouse_access
                .list_assigned_warehouses(actor.user_id)
                .await?;
            let wh_id = WarehouseId::from_uuid(alert.warehouse_id);
            if !assigned.contains(&wh_id) {
                return Err(AppError::Forbidden);
            }
            return Ok(alert.into_seller_banner());
        }

        Ok(alert)
    }

    /// Acquitte une alerte ouverte (`POST /api/v1/alerts/{id}/acknowledge`), audité dans la même TX.
    pub async fn acknowledge_alert(
        &self,
        actor: &AuthenticatedPrincipal,
        id: AlertId,
        ctx: &RequestContext,
    ) -> Result<AlertDto, AppError> {
        ensure_permission(actor, Permission::AlertManage)?;

        let existing = self
            .alerts
            .find_by_id(id)
            .await?
            .ok_or(AppError::NotFound { resource: "alert" })?;
        let current_status = AlertStatus::from_str(&existing.status)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        current_status
            .transition_to(AlertStatus::Acknowledged)
            .map_err(|err| AppError::Conflict(err.to_string()))?;

        let now = self.clock.now();
        let audit = ctx.build_audit_event(
            Some(actor.user_id),
            AuditAction::AlertAcknowledged,
            AuditResourceType::Alert,
            Some(id.as_uuid()),
            Some(json!({ "status": existing.status })),
            Some(json!({
                "status": AlertStatus::Acknowledged.as_str(),
                "alert_type": existing.alert_type,
                "product_id": existing.product_id,
                "warehouse_id": existing.warehouse_id,
                "acknowledged_by": actor.user_id.as_uuid(),
            })),
            now,
        );

        self.alerts
            .acknowledge(id, actor.user_id, now, &audit)
            .await
    }

    /// Liste l'ensemble des règles d'alertes configurées (`GET /api/v1/alert-rules`).
    pub async fn list_alert_rules(
        &self,
        actor: &AuthenticatedPrincipal,
    ) -> Result<AlertRuleListResponse, AppError> {
        ensure_permission(actor, Permission::AlertManage)?;

        let rules = self.rules.list_all().await?;
        let items: Vec<AlertRuleDto> = rules.iter().map(to_alert_rule_dto).collect();
        let total = items.len();
        Ok(AlertRuleListResponse { items, total })
    }

    /// Crée une nouvelle règle d'alerte (`POST /api/v1/alert-rules`), audité dans la même TX.
    pub async fn create_alert_rule(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &CreateAlertRuleRequest,
        ctx: &RequestContext,
    ) -> Result<AlertRuleDto, AppError> {
        ensure_permission(actor, Permission::AlertManage)?;

        let rule_type =
            AlertRuleType::from_str(&req.rule_type).map_err(|err| AppError::Validation {
                field: "rule_type",
                message: err.to_string(),
            })?;

        let (min_threshold, expiry_threshold) = match rule_type {
            AlertRuleType::LowStock => {
                if req.expiry_warning_days.is_some() || req.expiry_critical_days.is_some() {
                    return Err(AppError::Validation {
                        field: "expiry_warning_days",
                        message:
                            "les seuils de péremption ne s'appliquent pas à une règle low_stock"
                                .to_owned(),
                    });
                }
                let raw_millis = req
                    .min_threshold_millis
                    .ok_or_else(|| AppError::Validation {
                        field: "min_threshold_millis",
                        message: "min_threshold_millis est obligatoire pour une règle low_stock"
                            .to_owned(),
                    })?;
                let qty =
                    Quantity::from_millis(raw_millis).map_err(|err| AppError::Validation {
                        field: "min_threshold_millis",
                        message: err.to_string(),
                    })?;
                (Some(qty), None)
            }
            AlertRuleType::Expiry => {
                if req.min_threshold_millis.is_some() {
                    return Err(AppError::Validation {
                        field: "min_threshold_millis",
                        message: "min_threshold_millis ne s'applique pas à une règle expiry"
                            .to_owned(),
                    });
                }
                let warn = req
                    .expiry_warning_days
                    .unwrap_or(ExpiryThreshold::DEFAULT.warning_days());
                let crit = req
                    .expiry_critical_days
                    .unwrap_or(ExpiryThreshold::DEFAULT.critical_days());
                let threshold =
                    ExpiryThreshold::new(warn, crit).map_err(|err| AppError::Validation {
                        field: "expiry_warning_days",
                        message: err.to_string(),
                    })?;
                (None, Some(threshold))
            }
        };

        let channels = parse_channels(&req.channels)?;
        let recipient_roles = parse_recipient_roles(&req.recipient_roles)?;
        let recipient_user_ids = dedup_user_ids(&req.recipient_user_ids);

        // Amendement 2 : validation en base à l'écriture que chaque recipient_user_id est actif et Admin/StockManager
        if !recipient_user_ids.is_empty() {
            let _ = self
                .recipients
                .validate_recipient_users(&recipient_user_ids)
                .await?;
        }

        let now = self.clock.now();
        let rule = AlertRule {
            id: AlertRuleId::new(),
            rule_type,
            product_id: req.product_id.map(ProductId::from_uuid),
            category_id: req.category_id.map(CategoryId::from_uuid),
            warehouse_id: req.warehouse_id.map(WarehouseId::from_uuid),
            min_threshold,
            expiry_threshold,
            channels,
            recipient_roles,
            recipient_user_ids,
            is_active: req.is_active,
            created_at: now,
            updated_at: now,
        };
        rule.validate().map_err(|err| AppError::Validation {
            field: "alert_rule",
            message: err.to_string(),
        })?;

        let audit = ctx.build_audit_event(
            Some(actor.user_id),
            AuditAction::AlertRuleCreated,
            AuditResourceType::AlertRule,
            Some(rule.id.as_uuid()),
            None,
            Some(alert_rule_audit_snapshot(&rule)),
            now,
        );
        let created = self.rules.create(&rule, &audit).await?;
        Ok(to_alert_rule_dto(&created))
    }

    /// Met à jour partiellement une règle d'alerte (`PATCH /api/v1/alert-rules/{id}`), audité dans la même TX.
    pub async fn update_alert_rule(
        &self,
        actor: &AuthenticatedPrincipal,
        id: AlertRuleId,
        req: &UpdateAlertRuleRequest,
        ctx: &RequestContext,
    ) -> Result<AlertRuleDto, AppError> {
        ensure_permission(actor, Permission::AlertManage)?;

        let existing = self.rules.find_by_id(id).await?.ok_or(AppError::NotFound {
            resource: "alert_rule",
        })?;
        let before = alert_rule_audit_snapshot(&existing);
        let mut updated = existing.clone();

        if let Some(raw_millis) = req.min_threshold_millis {
            updated.min_threshold =
                Some(
                    Quantity::from_millis(raw_millis).map_err(|err| AppError::Validation {
                        field: "min_threshold_millis",
                        message: err.to_string(),
                    })?,
                );
        }

        if req.expiry_warning_days.is_some() || req.expiry_critical_days.is_some() {
            let cur = updated.expiry_threshold.unwrap_or(ExpiryThreshold::DEFAULT);
            let warn = req.expiry_warning_days.unwrap_or(cur.warning_days());
            let crit = req.expiry_critical_days.unwrap_or(cur.critical_days());
            updated.expiry_threshold =
                Some(
                    ExpiryThreshold::new(warn, crit).map_err(|err| AppError::Validation {
                        field: "expiry_warning_days",
                        message: err.to_string(),
                    })?,
                );
        }

        if let Some(ref raw_channels) = req.channels {
            updated.channels = parse_channels(raw_channels)?;
        }
        if let Some(ref raw_roles) = req.recipient_roles {
            updated.recipient_roles = parse_recipient_roles(raw_roles)?;
        }
        if let Some(ref raw_users) = req.recipient_user_ids {
            let ids = dedup_user_ids(raw_users);
            if !ids.is_empty() {
                let _ = self.recipients.validate_recipient_users(&ids).await?;
            }
            updated.recipient_user_ids = ids;
        }
        if let Some(active) = req.is_active {
            updated.is_active = active;
        }

        let now = self.clock.now();
        updated.updated_at = now;
        updated.validate().map_err(|err| AppError::Validation {
            field: "alert_rule",
            message: err.to_string(),
        })?;

        let audit = ctx.build_audit_event(
            Some(actor.user_id),
            AuditAction::AlertRuleUpdated,
            AuditResourceType::AlertRule,
            Some(id.as_uuid()),
            Some(before),
            Some(alert_rule_audit_snapshot(&updated)),
            now,
        );
        let saved = self.rules.update(&updated, &audit).await?;
        Ok(to_alert_rule_dto(&saved))
    }

    /// Supprime une règle d'alerte (`DELETE /api/v1/alert-rules/{id}`), audité dans la même TX.
    pub async fn delete_alert_rule(
        &self,
        actor: &AuthenticatedPrincipal,
        id: AlertRuleId,
        ctx: &RequestContext,
    ) -> Result<(), AppError> {
        ensure_permission(actor, Permission::AlertManage)?;

        let existing = self.rules.find_by_id(id).await?.ok_or(AppError::NotFound {
            resource: "alert_rule",
        })?;
        let now = self.clock.now();
        let audit = ctx.build_audit_event(
            Some(actor.user_id),
            AuditAction::AlertRuleDeleted,
            AuditResourceType::AlertRule,
            Some(id.as_uuid()),
            Some(alert_rule_audit_snapshot(&existing)),
            Some(json!({ "deleted": true })),
            now,
        );

        let deleted = self.rules.delete(id, &audit).await?;
        if !deleted {
            return Err(AppError::NotFound {
                resource: "alert_rule",
            });
        }
        Ok(())
    }

    /// Liste paginée de la file d'envoi de notifications (`GET /api/v1/notifications`, Admin uniquement).
    pub async fn list_notifications(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &ListNotificationsParams,
    ) -> Result<NotificationListResponse, AppError> {
        ensure_permission(actor, Permission::NotificationsManage)?;

        let status = params
            .status
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                NotificationStatus::from_str(s).map_err(|err| AppError::Validation {
                    field: "status",
                    message: err.to_string(),
                })
            })
            .transpose()?;

        let channel = params
            .channel
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                AlertChannel::from_str(s).map_err(|err| AppError::Validation {
                    field: "channel",
                    message: err.to_string(),
                })
            })
            .transpose()?;

        let limit = parse_limit(params.limit)?;
        let cursor = params
            .cursor
            .as_deref()
            .map(AlertCursor::decode)
            .transpose()?;

        let query = NotificationListQuery {
            status,
            channel,
            alert_id: params.alert_id.map(AlertId::from_uuid),
            limit,
            cursor,
        };
        let page = self.notifications.list(&query).await?;

        Ok(NotificationListResponse {
            items: page.items,
            next_cursor: page.next_cursor,
            has_more: page.has_more,
            limit: i64::from(limit),
        })
    }

    /// Relance manuellement une notification en échec (`POST /api/v1/notifications/{id}/retry`, Admin).
    pub async fn retry_notification(
        &self,
        actor: &AuthenticatedPrincipal,
        id: NotificationId,
        ctx: &RequestContext,
    ) -> Result<NotificationOutboxDto, AppError> {
        ensure_permission(actor, Permission::NotificationsManage)?;

        let existing = self
            .notifications
            .find_by_id(id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "notification",
            })?;

        if existing.status != NotificationStatus::Failed.as_str() {
            return Err(AppError::Conflict(format!(
                "seule une notification au statut 'failed' peut être relancée (statut actuel : '{}')",
                existing.status
            )));
        }

        let now = self.clock.now();
        let audit = ctx.build_audit_event(
            Some(actor.user_id),
            AuditAction::NotificationRetried,
            AuditResourceType::Notification,
            Some(id.as_uuid()),
            Some(json!({
                "status": existing.status,
                "attempts": existing.attempts,
                "quota_exceeded": existing.quota_exceeded,
            })),
            Some(json!({
                "status": NotificationStatus::Pending.as_str(),
                "attempts": 0,
                "channel": existing.channel,
                "recipient": existing.recipient,
            })),
            now,
        );

        self.notifications.retry_failed(id, now, &audit).await
    }

    async fn resolve_alert_warehouse_scope(
        &self,
        actor: &AuthenticatedPrincipal,
        requested_warehouse_id: Option<Uuid>,
    ) -> Result<Option<Vec<WarehouseId>>, AppError> {
        let requested = requested_warehouse_id.map(WarehouseId::from_uuid);
        if actor.role == Role::Seller {
            let assigned = self
                .warehouse_access
                .list_assigned_warehouses(actor.user_id)
                .await?;
            if let Some(req_wh) = requested {
                if !assigned.contains(&req_wh) {
                    return Err(AppError::Forbidden);
                }
                return Ok(Some(vec![req_wh]));
            }
            return Ok(Some(assigned));
        }

        // Conformément à `docs/permissions-matrix.md` (`EP-04` & `RG-23`), Admin et Gestionnaire
        // de stock opèrent sur l'ensemble des dépôts (comme P6 et P8).
        Ok(requested.map(|w| vec![w]))
    }
}

// =============================================================================
// AlertProcessorService (moteur worker : outbox, balayage CRON, dispatch SMTP/SMS)
// =============================================================================

/// Paramètres de fonctionnement du moteur de traitement d'alertes (`sunustock-worker`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertProcessorConfig {
    /// Plafond journalier de SMS par destinataire (jour civil `Africa/Dakar`).
    pub sms_daily_limit_per_recipient: u32,
    /// Délai de base du backoff exponentiel (en secondes).
    pub retry_base_seconds: u64,
    /// Plafond du backoff exponentiel (en secondes).
    pub retry_max_seconds: u64,
    /// Durée du lease `processing` avant reprise automatique après crash (en secondes).
    pub processing_lease_seconds: i64,
    /// Amplitude de jitter maximale en bps (ex. `2000` = `±20 %`, `0` pour déterminisme strict).
    pub retry_jitter_max_bps: i32,
}

impl Default for AlertProcessorConfig {
    fn default() -> Self {
        Self {
            sms_daily_limit_per_recipient: DEFAULT_SMS_DAILY_LIMIT,
            retry_base_seconds: DEFAULT_RETRY_BASE_SECONDS,
            retry_max_seconds: DEFAULT_RETRY_MAX_SECONDS,
            processing_lease_seconds: DEFAULT_PROCESSING_LEASE_SECS,
            retry_jitter_max_bps: 2_000,
        }
    }
}

/// Service applicatif du worker d'alertes (consommateur outbox, balayage quotidien, dispatch).
#[derive(Clone)]
pub struct AlertProcessorService {
    engine: Arc<dyn AlertEvaluationEngine>,
    notifications: Arc<dyn NotificationOutboxRepository>,
    email_sender: Arc<dyn EmailSender>,
    sms_sender: Arc<dyn SmsSender>,
    clock: Arc<dyn Clock>,
    config: AlertProcessorConfig,
}

impl AlertProcessorService {
    /// Construit le service de traitement d'arrière-plan.
    #[must_use]
    pub fn new(
        engine: Arc<dyn AlertEvaluationEngine>,
        notifications: Arc<dyn NotificationOutboxRepository>,
        email_sender: Arc<dyn EmailSender>,
        sms_sender: Arc<dyn SmsSender>,
        clock: Arc<dyn Clock>,
        config: AlertProcessorConfig,
    ) -> Self {
        Self {
            engine,
            notifications,
            email_sender,
            sms_sender,
            clock,
            config,
        }
    }

    /// Consomme un lot d'événements de stock depuis `domain_events_outbox` (déclenchement immédiat).
    pub async fn process_domain_events(
        &self,
        batch_size: i64,
    ) -> Result<OutboxProcessSummary, AppError> {
        let now = self.clock.now();
        self.engine.process_outbox_batch(now, batch_size).await
    }

    /// Exécute le balayage global planifié (seuils + péremptions `Africa/Dakar`).
    pub async fn run_scheduled_sweep(&self) -> Result<SweepSummary, AppError> {
        let now = self.clock.now();
        self.engine.run_global_sweep(now).await
    }

    /// Dépile et expédie les notifications en attente (`notification_outbox`) avec reprise après crash,
    /// regroupement digest SMS, contrôle du plafond journalier avec bascule email/`in_app` et backoff.
    #[allow(clippy::too_many_lines)]
    pub async fn dispatch_pending_notifications(
        &self,
        batch_size: i64,
    ) -> Result<DispatchSummary, AppError> {
        let now = self.clock.now();
        let stale_before = now - Duration::seconds(self.config.processing_lease_seconds.max(1));
        let recovered_stale = self
            .notifications
            .recover_stale_processing(stale_before)
            .await?;

        let claimed = self.notifications.claim_due_batch(now, batch_size).await?;
        let mut summary = DispatchSummary {
            recovered_stale,
            claimed: claimed.len(),
            ..DispatchSummary::default()
        };
        if claimed.is_empty() {
            return Ok(summary);
        }

        // Sépare emails et SMS pour regrouper les SMS d'un même destinataire en digest unique
        let mut emails: Vec<ClaimedNotification> = Vec::new();
        let mut sms_by_recipient: BTreeMap<String, Vec<ClaimedNotification>> = BTreeMap::new();
        for item in claimed {
            match item.channel {
                AlertChannel::Email => emails.push(item),
                AlertChannel::Sms => {
                    sms_by_recipient
                        .entry(item.recipient.clone())
                        .or_default()
                        .push(item);
                }
                AlertChannel::InApp => {
                    self.notifications.mark_sent(item.id, now, None).await?;
                    summary.sent += 1;
                }
            }
        }

        // 1. Expédition des emails (individuels, riches texte + HTML échappé)
        for item in emails {
            let msg = match build_email_message(&item) {
                Ok(m) => m,
                Err(err) => {
                    self.notifications
                        .mark_failed(item.id, item.attempts + 1, &err.to_string())
                        .await?;
                    summary.failed += 1;
                    continue;
                }
            };
            match self.email_sender.send(&msg).await {
                Ok(()) => {
                    self.notifications.mark_sent(item.id, now, None).await?;
                    summary.sent += 1;
                }
                Err(err) => {
                    self.handle_delivery_error(&item, now, &err.to_string(), &mut summary)
                        .await?;
                }
            }
        }

        // 2. Expédition des SMS avec regroupement digest + contrôle du plafond journalier Africa/Dakar
        let dakar_day_start = dakar_day_start_utc(now);
        for (recipient_str, group) in sms_by_recipient {
            let sent_today = self
                .notifications
                .count_sent_since(AlertChannel::Sms, &recipient_str, dakar_day_start)
                .await?;

            if sent_today >= self.config.sms_daily_limit_per_recipient {
                // Amendement 7 : aucune alerte (et en particulier out_of_stock / expired) n'est
                // supprimée silencieusement -> exposition explicite + bascule email / in_app !
                for item in &group {
                    let fallback_email = item
                        .payload
                        .get("fallback_email")
                        .and_then(Value::as_str)
                        .and_then(|s| Email::parse(s).ok());
                    let (fallback_channel, fallback_notif) = match fallback_email {
                        Some(email) => {
                            let idem = format!(
                                "fallback:email:{}:{}",
                                item.alert_id
                                    .map_or_else(|| item.id.as_uuid(), AlertId::as_uuid),
                                email.as_str()
                            );
                            (
                                AlertChannel::Email,
                                Some(NewOutboxNotification {
                                    alert_id: item.alert_id,
                                    channel: AlertChannel::Email,
                                    recipient: email.as_str().to_owned(),
                                    payload: item.payload.clone(),
                                    max_attempts: DEFAULT_NOTIFICATION_MAX_ATTEMPTS,
                                    next_retry_at: now,
                                    idempotency_key: idem,
                                    digest_alert_ids: Vec::new(),
                                }),
                            )
                        }
                        None => (AlertChannel::InApp, None),
                    };
                    let err_msg = format!(
                        "Plafond journalier SMS atteint ({sent_today}/{}) — bascule vers {}",
                        self.config.sms_daily_limit_per_recipient,
                        fallback_channel.as_str()
                    );
                    self.notifications
                        .mark_quota_exceeded_with_fallback(
                            item.id,
                            &err_msg,
                            fallback_channel,
                            fallback_notif.as_ref(),
                        )
                        .await?;
                    summary.quota_fallbacks += 1;
                }
                continue;
            }

            let Some((primary, siblings)) = group.split_first() else {
                continue;
            };
            let sms_msg = match build_sms_message(primary, siblings) {
                Ok(m) => m,
                Err(err) => {
                    for item in &group {
                        self.notifications
                            .mark_failed(item.id, item.attempts + 1, &err.to_string())
                            .await?;
                        summary.failed += 1;
                    }
                    continue;
                }
            };

            match self.sms_sender.send(&sms_msg).await {
                Ok(()) => {
                    let digest_ids: Vec<Uuid> = group
                        .iter()
                        .filter_map(|n| n.alert_id.map(AlertId::as_uuid))
                        .collect();
                    let digest_ref = if siblings.is_empty() {
                        None
                    } else {
                        Some(digest_ids.as_slice())
                    };
                    self.notifications
                        .mark_sent(primary.id, now, digest_ref)
                        .await?;
                    summary.sent += 1;
                    for sib in siblings {
                        self.notifications
                            .mark_merged_into_digest(sib.id, primary.id, now)
                            .await?;
                        summary.digests_merged += 1;
                    }
                }
                Err(err) => {
                    let err_text = err.to_string();
                    for item in &group {
                        self.handle_delivery_error(item, now, &err_text, &mut summary)
                            .await?;
                    }
                }
            }
        }

        Ok(summary)
    }

    async fn handle_delivery_error(
        &self,
        item: &ClaimedNotification,
        now: DateTime<Utc>,
        err_text: &str,
        summary: &mut DispatchSummary,
    ) -> Result<(), AppError> {
        let next_attempt = item.attempts.saturating_add(1);
        if next_attempt >= item.max_attempts {
            self.notifications
                .mark_failed(item.id, next_attempt, err_text)
                .await?;
            summary.failed += 1;
        } else {
            let jitter_bps = deterministic_jitter_bps(
                item.id.as_uuid(),
                next_attempt,
                self.config.retry_jitter_max_bps,
            );
            let delay_secs = compute_retry_delay_seconds(
                next_attempt,
                self.config.retry_base_seconds,
                self.config.retry_max_seconds,
                jitter_bps,
            );
            let next_retry_at = now + Duration::seconds(i64::try_from(delay_secs).unwrap_or(3_600));
            self.notifications
                .schedule_retry(item.id, next_attempt, next_retry_at, err_text)
                .await?;
            summary.retried += 1;
        }
        Ok(())
    }
}

// =============================================================================
// Modèles de messages (Français, échappement HTML, zéro donnée sensible)
// =============================================================================

/// Construit le mail complet (texte brut + HTML simple échappé) à partir du payload de notification.
pub fn build_email_message(item: &ClaimedNotification) -> Result<EmailMessage, AppError> {
    let to = Email::parse(&item.recipient).map_err(|err| AppError::Validation {
        field: "recipient",
        message: err.to_string(),
    })?;
    if item.payload.get("kind").and_then(Value::as_str) == Some("supplier_payment") {
        return Ok(build_supplier_payment_email_message(to, item));
    }
    let alert_type_raw = item
        .payload
        .get("alert_type")
        .and_then(Value::as_str)
        .unwrap_or("low_stock");
    let alert_label =
        AlertType::from_str(alert_type_raw).map_or("Alerte stock", AlertType::label_fr);
    let severity = item
        .payload
        .get("severity")
        .and_then(Value::as_str)
        .unwrap_or("warning");
    let product_name = item
        .payload
        .get("product_name")
        .and_then(Value::as_str)
        .unwrap_or("Produit");
    let product_sku = item
        .payload
        .get("product_sku")
        .and_then(Value::as_str)
        .unwrap_or("-");
    let warehouse_name = item
        .payload
        .get("warehouse_name")
        .and_then(Value::as_str)
        .unwrap_or("Dépôt");
    let message = item
        .payload
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Une alerte SunuStock nécessite votre attention.");

    let severity_fr = if severity == "critical" {
        "CRITIQUE"
    } else {
        "AVERTISSEMENT"
    };
    let subject = format!("[SunuStock][{severity_fr}] {alert_label} — {product_name}");

    let text_body = format!(
        "Bonjour,\n\n\
         Une nouvelle alerte SunuStock a été déclenchée :\n\
         - Type : {alert_label} ({severity_fr})\n\
         - Produit : {product_name} (SKU : {product_sku})\n\
         - Dépôt : {warehouse_name}\n\
         - Détail : {message}\n\n\
         Connectez-vous à SunuStock pour consulter ou acquitter cette alerte.\n"
    );

    let html_body = format!(
        "<!DOCTYPE html><html lang=\"fr\"><head><meta charset=\"utf-8\"></head>\
         <body style=\"font-family:sans-serif;color:#1f2937;\">\
         <h2>[SunuStock] {}</h2>\
         <p><strong>Gravité :</strong> {}</p>\
         <ul>\
           <li><strong>Produit :</strong> {} ({})</li>\
           <li><strong>Dépôt :</strong> {}</li>\
         </ul>\
         <p>{}</p>\
         <p style=\"color:#6b7280;font-size:12px;\">Notification automatique SunuStock — aucune donnée financière sensible incluse.</p>\
         </body></html>",
        escape_html(alert_label),
        escape_html(severity_fr),
        escape_html(product_name),
        escape_html(product_sku),
        escape_html(warehouse_name),
        escape_html(message),
    );

    Ok(EmailMessage {
        to,
        subject,
        text_body,
        html_body,
        idempotency_key: item.idempotency_key.clone(),
    })
}

fn build_supplier_payment_email_message(to: Email, item: &ClaimedNotification) -> EmailMessage {
    let severity = item
        .payload
        .get("severity")
        .and_then(Value::as_str)
        .unwrap_or("info");
    let badge = match severity {
        "critical" => "ALERTE SÉCURITÉ",
        "warning" => "ATTENTION",
        _ => "PAIEMENT FOURNISSEUR",
    };
    let title = item
        .payload
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Événement règlement fournisseur Wave");
    let order_number = item
        .payload
        .get("order_number")
        .and_then(Value::as_str)
        .unwrap_or("-");
    let supplier_name = item
        .payload
        .get("supplier_name")
        .and_then(Value::as_str)
        .unwrap_or("-");
    let amount_fcfa = item
        .payload
        .get("amount_fcfa")
        .and_then(Value::as_i64)
        .map_or_else(|| "-".to_owned(), |v| format!("{v} FCFA"));
    let simulated = item
        .payload
        .get("simulated")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mode_note = if simulated {
        "Mode simulation (Wave sandbox / mock — aucun transfert réel)."
    } else {
        "Passerelle Wave."
    };
    let message = item
        .payload
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Un événement de règlement fournisseur nécessite votre attention.");

    let subject = format!("[SunuStock][{badge}] {title} — {order_number}");
    let text_body = format!(
        "Bonjour Administrateur,\n\n\
         {title}\n\
         - Bon de commande : {order_number}\n\
         - Fournisseur : {supplier_name}\n\
         - Montant : {amount_fcfa}\n\
         - Détail : {message}\n\
         - Environnement : {mode_note}\n\n\
         Connectez-vous à SunuStock pour vérifier ce règlement et la piste d'audit.\n"
    );
    let html_body = format!(
        "<!DOCTYPE html><html lang=\"fr\"><head><meta charset=\"utf-8\"></head>\
         <body style=\"font-family:sans-serif;color:#1f2937;\">\
         <h2>[SunuStock] {}</h2>\
         <ul>\
           <li><strong>Bon de commande :</strong> {}</li>\
           <li><strong>Fournisseur :</strong> {}</li>\
           <li><strong>Montant :</strong> {}</li>\
         </ul>\
         <p>{}</p>\
         <p style=\"color:#6b7280;font-size:12px;\">{}</p>\
         </body></html>",
        escape_html(title),
        escape_html(order_number),
        escape_html(supplier_name),
        escape_html(&amount_fcfa),
        escape_html(message),
        escape_html(mode_note),
    );

    EmailMessage {
        to,
        subject,
        text_body,
        html_body,
        idempotency_key: item.idempotency_key.clone(),
    }
}

/// Construit un SMS unitaire ou un digest récapitulatif français sans aucune donnée sensible.
pub fn build_sms_message(
    primary: &ClaimedNotification,
    siblings: &[ClaimedNotification],
) -> Result<SmsMessage, AppError> {
    let to = PhoneNumberE164::parse(&primary.recipient).map_err(|err| AppError::Validation {
        field: "recipient",
        message: err.to_string(),
    })?;
    let body = if siblings.is_empty() {
        let msg = primary
            .payload
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Alerte SunuStock active.");
        format!("[SunuStock] {msg}")
    } else {
        let total = 1 + siblings.len();
        let mut lines = Vec::with_capacity(total.min(4) + 1);
        lines.push(format!("[SunuStock] Récapitulatif ({total} alertes) :"));
        for item in std::iter::once(primary).chain(siblings.iter()).take(3) {
            let label = item
                .payload
                .get("alert_type")
                .and_then(Value::as_str)
                .and_then(|s| AlertType::from_str(s).ok())
                .map_or("Alerte", AlertType::label_fr);
            let prod = item
                .payload
                .get("product_name")
                .and_then(Value::as_str)
                .unwrap_or("Produit");
            let wh = item
                .payload
                .get("warehouse_name")
                .and_then(Value::as_str)
                .unwrap_or("Dépôt");
            lines.push(format!("- {label}: {prod} ({wh})"));
        }
        if total > 3 {
            lines.push(format!("+ {} autre(s) alerte(s) sur SunuStock.", total - 3));
        }
        lines.join("\n")
    };

    Ok(SmsMessage {
        to,
        body,
        idempotency_key: primary.idempotency_key.clone(),
    })
}

// =============================================================================
// Fonctions utilitaires
// =============================================================================

/// Convertit un [`AlertRule`] domaine en [`AlertRuleDto`].
#[must_use]
pub fn to_alert_rule_dto(rule: &AlertRule) -> AlertRuleDto {
    AlertRuleDto {
        id: rule.id.as_uuid(),
        rule_type: rule.rule_type.as_str().to_owned(),
        product_id: rule.product_id.map(ProductId::as_uuid),
        category_id: rule.category_id.map(CategoryId::as_uuid),
        warehouse_id: rule.warehouse_id.map(WarehouseId::as_uuid),
        min_threshold_millis: rule.min_threshold.map(Quantity::millis),
        expiry_warning_days: rule.expiry_threshold.map(ExpiryThreshold::warning_days),
        expiry_critical_days: rule.expiry_threshold.map(ExpiryThreshold::critical_days),
        channels: rule
            .channels
            .iter()
            .map(|c| c.as_str().to_owned())
            .collect(),
        recipient_roles: rule
            .recipient_roles
            .iter()
            .map(|r| r.as_str().to_owned())
            .collect(),
        recipient_user_ids: rule
            .recipient_user_ids
            .iter()
            .map(|u| u.as_uuid())
            .collect(),
        is_active: rule.is_active,
        created_at: rule.created_at,
        updated_at: rule.updated_at,
    }
}

fn alert_rule_audit_snapshot(rule: &AlertRule) -> Value {
    json!({
        "rule_type": rule.rule_type.as_str(),
        "product_id": rule.product_id.map(ProductId::as_uuid),
        "category_id": rule.category_id.map(CategoryId::as_uuid),
        "warehouse_id": rule.warehouse_id.map(WarehouseId::as_uuid),
        "min_threshold_millis": rule.min_threshold.map(Quantity::millis),
        "expiry_warning_days": rule.expiry_threshold.map(ExpiryThreshold::warning_days),
        "expiry_critical_days": rule.expiry_threshold.map(ExpiryThreshold::critical_days),
        "channels": rule.channels.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        "recipient_roles": rule.recipient_roles.iter().map(|r| r.as_str()).collect::<Vec<_>>(),
        "recipient_user_ids": rule.recipient_user_ids.iter().map(|u| u.as_uuid()).collect::<Vec<_>>(),
        "is_active": rule.is_active,
    })
}

fn ensure_permission(actor: &AuthenticatedPrincipal, perm: Permission) -> Result<(), AppError> {
    if !role_has_permission(actor.role, perm) {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

fn parse_limit(raw: Option<u32>) -> Result<u32, AppError> {
    let limit = raw.unwrap_or(DEFAULT_ALERTS_LIMIT);
    if limit == 0 || limit > MAX_ALERTS_LIMIT {
        return Err(AppError::Validation {
            field: "limit",
            message: format!("limit doit être compris entre 1 et {MAX_ALERTS_LIMIT}"),
        });
    }
    Ok(limit)
}

fn parse_channels(raw: &[String]) -> Result<Vec<AlertChannel>, AppError> {
    if raw.is_empty() {
        return Err(AppError::Validation {
            field: "channels",
            message: "au moins un canal (email, sms, in_app) est obligatoire".to_owned(),
        });
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        let ch = AlertChannel::from_str(entry).map_err(|err| AppError::Validation {
            field: "channels",
            message: err.to_string(),
        })?;
        if seen.insert(ch) {
            out.push(ch);
        }
    }
    Ok(out)
}

fn parse_recipient_roles(raw: &[String]) -> Result<Vec<Role>, AppError> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        let role = Role::from_str(entry).map_err(|err| AppError::Validation {
            field: "recipient_roles",
            message: err.to_string(),
        })?;
        if role == Role::Seller {
            return Err(AppError::Validation {
                field: "recipient_roles",
                message: "le rôle 'seller' ne peut pas être destinataire d'une règle d'alerte"
                    .to_owned(),
            });
        }
        if seen.insert(role) {
            out.push(role);
        }
    }
    Ok(out)
}

fn dedup_user_ids(raw: &[Uuid]) -> Vec<UserId> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for id in raw {
        let uid = UserId::from_uuid(*id);
        if seen.insert(uid) {
            out.push(uid);
        }
    }
    out
}

fn deterministic_jitter_bps(id: Uuid, attempt: i16, max_bps: i32) -> i32 {
    if max_bps <= 0 {
        return 0;
    }
    let bytes = id.as_bytes();
    let mix =
        u32::from(bytes[14]) ^ (u32::from(bytes[15]) << 8) ^ u32::from(attempt.unsigned_abs());
    let span = u32::try_from(max_bps)
        .unwrap_or(2_000)
        .saturating_mul(2)
        .saturating_add(1);
    let offset = i32::try_from(mix % span).unwrap_or(0);
    offset - max_bps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alert_ports::{AlertPage, NotificationPage, ResolvedRecipient};
    use chrono::TimeZone;
    use std::sync::Mutex;
    use sunustock_domain::BoxFuture;

    struct FixedClock(DateTime<Utc>);
    impl Clock for FixedClock {
        fn now(&self) -> DateTime<Utc> {
            self.0
        }
    }

    struct StubWarehouseAccess(Vec<WarehouseId>);
    impl WarehouseAccessRepository for StubWarehouseAccess {
        fn list_assigned_warehouses(
            &self,
            _: UserId,
        ) -> BoxFuture<'_, Result<Vec<WarehouseId>, AppError>> {
            let list = self.0.clone();
            Box::pin(async move { Ok(list) })
        }
    }

    struct StubRuleRepo;
    impl AlertRuleRepository for StubRuleRepo {
        fn list_all(&self) -> BoxFuture<'_, Result<Vec<AlertRule>, AppError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn find_by_id(&self, _: AlertRuleId) -> BoxFuture<'_, Result<Option<AlertRule>, AppError>> {
            Box::pin(async { Ok(None) })
        }
        fn create(
            &self,
            r: &AlertRule,
            _: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<AlertRule, AppError>> {
            let out = r.clone();
            Box::pin(async move { Ok(out) })
        }
        fn update(
            &self,
            r: &AlertRule,
            _: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<AlertRule, AppError>> {
            let out = r.clone();
            Box::pin(async move { Ok(out) })
        }
        fn delete(
            &self,
            _: AlertRuleId,
            _: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<bool, AppError>> {
            Box::pin(async { Ok(true) })
        }
    }

    struct StubAlertRepo {
        items: Vec<AlertDto>,
    }
    impl AlertRepository for StubAlertRepo {
        fn list(&self, q: &AlertListQuery) -> BoxFuture<'_, Result<AlertPage, AppError>> {
            let filtered: Vec<AlertDto> = self
                .items
                .iter()
                .filter(|a| {
                    q.allowed_warehouses
                        .as_ref()
                        .is_none_or(|whs| whs.contains(&WarehouseId::from_uuid(a.warehouse_id)))
                })
                .cloned()
                .collect();
            Box::pin(async move {
                Ok(AlertPage {
                    items: filtered,
                    next_cursor: None,
                    has_more: false,
                })
            })
        }
        fn find_by_id(&self, id: AlertId) -> BoxFuture<'_, Result<Option<AlertDto>, AppError>> {
            let found = self.items.iter().find(|a| a.id == id.as_uuid()).cloned();
            Box::pin(async move { Ok(found) })
        }
        fn acknowledge(
            &self,
            id: AlertId,
            actor_id: UserId,
            now: DateTime<Utc>,
            _: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<AlertDto, AppError>> {
            let mut found = self.items.iter().find(|a| a.id == id.as_uuid()).cloned();
            Box::pin(async move {
                let Some(ref mut a) = found else {
                    return Err(AppError::NotFound { resource: "alert" });
                };
                a.status = "acknowledged".to_owned();
                a.acknowledged_by = Some(actor_id.as_uuid());
                a.acknowledged_at = Some(now);
                Ok(a.clone())
            })
        }
    }

    struct StubNotifRepo {
        claimed: Mutex<Vec<ClaimedNotification>>,
        sent_today: u32,
        sent_ids: Mutex<Vec<NotificationId>>,
        merged_ids: Mutex<Vec<NotificationId>>,
        retried: Mutex<Vec<(NotificationId, DateTime<Utc>)>>,
        failed: Mutex<Vec<NotificationId>>,
        quota_fallbacks: Mutex<Vec<(NotificationId, AlertChannel, Option<String>)>>,
    }

    impl NotificationOutboxRepository for StubNotifRepo {
        fn list(
            &self,
            _: &NotificationListQuery,
        ) -> BoxFuture<'_, Result<NotificationPage, AppError>> {
            Box::pin(async {
                Ok(NotificationPage {
                    items: Vec::new(),
                    next_cursor: None,
                    has_more: false,
                })
            })
        }
        fn find_by_id(
            &self,
            _: NotificationId,
        ) -> BoxFuture<'_, Result<Option<NotificationOutboxDto>, AppError>> {
            Box::pin(async { Ok(None) })
        }
        fn retry_failed(
            &self,
            _: NotificationId,
            _: DateTime<Utc>,
            _: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<NotificationOutboxDto, AppError>> {
            Box::pin(async {
                Err(AppError::NotFound {
                    resource: "notification",
                })
            })
        }
        fn recover_stale_processing(
            &self,
            _: DateTime<Utc>,
        ) -> BoxFuture<'_, Result<u64, AppError>> {
            Box::pin(async { Ok(0) })
        }
        fn claim_due_batch(
            &self,
            _: DateTime<Utc>,
            _: i64,
        ) -> BoxFuture<'_, Result<Vec<ClaimedNotification>, AppError>> {
            let items = self
                .claimed
                .lock()
                .map_or_else(|_| Vec::new(), |mut g| std::mem::take(&mut *g));
            Box::pin(async move { Ok(items) })
        }
        fn count_sent_since(
            &self,
            _: AlertChannel,
            _: &str,
            _: DateTime<Utc>,
        ) -> BoxFuture<'_, Result<u32, AppError>> {
            let cnt = self.sent_today;
            Box::pin(async move { Ok(cnt) })
        }
        fn mark_sent(
            &self,
            id: NotificationId,
            _: DateTime<Utc>,
            _: Option<&[Uuid]>,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            if let Ok(mut g) = self.sent_ids.lock() {
                g.push(id);
            }
            Box::pin(async { Ok(()) })
        }
        fn mark_merged_into_digest(
            &self,
            id: NotificationId,
            _: NotificationId,
            _: DateTime<Utc>,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            if let Ok(mut g) = self.merged_ids.lock() {
                g.push(id);
            }
            Box::pin(async { Ok(()) })
        }
        fn schedule_retry(
            &self,
            id: NotificationId,
            _: i16,
            next_retry_at: DateTime<Utc>,
            _: &str,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            if let Ok(mut g) = self.retried.lock() {
                g.push((id, next_retry_at));
            }
            Box::pin(async { Ok(()) })
        }
        fn mark_failed(
            &self,
            id: NotificationId,
            _: i16,
            _: &str,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            if let Ok(mut g) = self.failed.lock() {
                g.push(id);
            }
            Box::pin(async { Ok(()) })
        }
        fn mark_quota_exceeded_with_fallback(
            &self,
            id: NotificationId,
            _: &str,
            fallback_channel: AlertChannel,
            fallback_notif: Option<&NewOutboxNotification>,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            if let Ok(mut g) = self.quota_fallbacks.lock() {
                g.push((
                    id,
                    fallback_channel,
                    fallback_notif.map(|n| n.recipient.clone()),
                ));
            }
            Box::pin(async { Ok(()) })
        }
    }

    struct StubRecipients;
    impl RecipientResolver for StubRecipients {
        fn validate_recipient_users(
            &self,
            _: &[UserId],
        ) -> BoxFuture<'_, Result<Vec<ResolvedRecipient>, AppError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn resolve_for_warehouse(
            &self,
            _: WarehouseId,
            _: &[Role],
            _: &[UserId],
        ) -> BoxFuture<'_, Result<Vec<ResolvedRecipient>, AppError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    struct NoopEngine;
    impl AlertEvaluationEngine for NoopEngine {
        fn process_outbox_batch(
            &self,
            _: DateTime<Utc>,
            _: i64,
        ) -> BoxFuture<'_, Result<OutboxProcessSummary, AppError>> {
            Box::pin(async { Ok(OutboxProcessSummary::default()) })
        }
        fn run_global_sweep(
            &self,
            _: DateTime<Utc>,
        ) -> BoxFuture<'_, Result<SweepSummary, AppError>> {
            Box::pin(async { Ok(SweepSummary::default()) })
        }
    }

    struct RecordingEmailSender(Mutex<Vec<EmailMessage>>);
    impl EmailSender for RecordingEmailSender {
        fn send(&self, message: &EmailMessage) -> BoxFuture<'_, Result<(), AppError>> {
            if let Ok(mut g) = self.0.lock() {
                g.push(message.clone());
            }
            Box::pin(async { Ok(()) })
        }
    }

    struct MockSmsSender {
        fail: bool,
        sent: Mutex<Vec<SmsMessage>>,
    }
    impl SmsSender for MockSmsSender {
        fn provider_name(&self) -> &'static str {
            "mock"
        }
        fn send(&self, message: &SmsMessage) -> BoxFuture<'_, Result<(), AppError>> {
            let fail = self.fail;
            if !fail && let Ok(mut g) = self.sent.lock() {
                g.push(message.clone());
            }
            Box::pin(async move {
                if fail {
                    Err(AppError::Internal("provider 503".to_owned()))
                } else {
                    Ok(())
                }
            })
        }
    }

    fn principal(role: Role) -> AuthenticatedPrincipal {
        AuthenticatedPrincipal {
            user_id: UserId::new(),
            email: Email::parse("user@sunustock.sn").unwrap_or_else(|_| unreachable!()),
            role,
        }
    }

    #[tokio::test]
    async fn seller_gets_minimal_scoped_banner_and_forbidden_on_rules_and_notifications()
    -> Result<(), AppError> {
        let now = Utc::now();
        let wh_allowed = Uuid::now_v7();
        let wh_other = Uuid::now_v7();
        let make_alert = |wh: Uuid| AlertDto {
            id: Uuid::now_v7(),
            alert_type: "low_stock".to_owned(),
            severity: "warning".to_owned(),
            status: "open".to_owned(),
            product_id: Uuid::now_v7(),
            product_sku: Some("CIM-50".to_owned()),
            product_name: "Ciment 50kg".to_owned(),
            warehouse_id: wh,
            warehouse_code: Some("MAG-A".to_owned()),
            warehouse_name: "Magasin A".to_owned(),
            alert_rule_id: Some(Uuid::now_v7()),
            batch_id: None,
            batch_number: None,
            expiry_date: None,
            deduplication_key: Some("k".to_owned()),
            message: Some("Message interne".to_owned()),
            acknowledged_by: None,
            acknowledged_at: None,
            resolved_at: None,
            created_at: now,
            updated_at: Some(now),
        };
        let a1 = make_alert(wh_allowed);
        let a2 = make_alert(wh_other);

        let notif_repo = Arc::new(StubNotifRepo {
            claimed: Mutex::new(Vec::new()),
            sent_today: 0,
            sent_ids: Mutex::new(Vec::new()),
            merged_ids: Mutex::new(Vec::new()),
            retried: Mutex::new(Vec::new()),
            failed: Mutex::new(Vec::new()),
            quota_fallbacks: Mutex::new(Vec::new()),
        });
        let svc = AlertService::new(
            Arc::new(StubRuleRepo),
            Arc::new(StubAlertRepo {
                items: vec![a1.clone(), a2.clone()],
            }),
            notif_repo,
            Arc::new(StubRecipients),
            Arc::new(StubWarehouseAccess(vec![WarehouseId::from_uuid(
                wh_allowed,
            )])),
            Arc::new(FixedClock(now)),
        );

        let seller = principal(Role::Seller);
        let list = svc
            .list_alerts(&seller, &ListAlertsParams::default())
            .await?;
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].warehouse_id, wh_allowed);
        assert!(list.items[0].alert_rule_id.is_none());
        assert!(list.items[0].message.is_none());

        // Dépôt non affecté -> 403
        assert!(matches!(
            svc.get_alert(&seller, AlertId::from_uuid(a2.id)).await,
            Err(AppError::Forbidden)
        ));
        // Acquittement, règles et notifications -> 403 pour Vendeur
        assert!(matches!(
            svc.acknowledge_alert(
                &seller,
                AlertId::from_uuid(a1.id),
                &RequestContext::default()
            )
            .await,
            Err(AppError::Forbidden)
        ));
        assert!(matches!(
            svc.list_alert_rules(&seller).await,
            Err(AppError::Forbidden)
        ));
        assert!(matches!(
            svc.list_notifications(&seller, &ListNotificationsParams::default())
                .await,
            Err(AppError::Forbidden)
        ));
        // Notifications -> 403 pour StockManager aussi (Admin uniquement)
        let manager = principal(Role::StockManager);
        assert!(matches!(
            svc.list_notifications(&manager, &ListNotificationsParams::default())
                .await,
            Err(AppError::Forbidden)
        ));
        Ok(())
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn processor_groups_sms_digest_handles_quota_fallback_and_retry_backoff()
    -> Result<(), AppError> {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 7, 10, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);

        // 1. Digest SMS : 2 alertes pour le même numéro -> 1 seul SMS envoyé + 1 fusionnée
        let n1 = ClaimedNotification {
            id: NotificationId::new(),
            alert_id: Some(AlertId::new()),
            channel: AlertChannel::Sms,
            recipient: "+221771001002".to_owned(),
            payload: json!({
                "alert_type": "low_stock",
                "product_name": "Ciment 50kg",
                "warehouse_name": "Boucotte",
                "message": "Stock bas Ciment"
            }),
            attempts: 0,
            max_attempts: 5,
            idempotency_key: Some("k1".to_owned()),
        };
        let n2 = ClaimedNotification {
            id: NotificationId::new(),
            alert_id: Some(AlertId::new()),
            channel: AlertChannel::Sms,
            recipient: "+221771001002".to_owned(),
            payload: json!({
                "alert_type": "expiry_j7",
                "product_name": "Colle PVC",
                "warehouse_name": "Boucotte",
                "message": "Péremption J-7 Colle"
            }),
            attempts: 0,
            max_attempts: 5,
            idempotency_key: Some("k2".to_owned()),
        };
        let repo_digest = Arc::new(StubNotifRepo {
            claimed: Mutex::new(vec![n1, n2]),
            sent_today: 0,
            sent_ids: Mutex::new(Vec::new()),
            merged_ids: Mutex::new(Vec::new()),
            retried: Mutex::new(Vec::new()),
            failed: Mutex::new(Vec::new()),
            quota_fallbacks: Mutex::new(Vec::new()),
        });
        let sms_ok = Arc::new(MockSmsSender {
            fail: false,
            sent: Mutex::new(Vec::new()),
        });
        let proc_digest = AlertProcessorService::new(
            Arc::new(NoopEngine),
            repo_digest.clone(),
            Arc::new(RecordingEmailSender(Mutex::new(Vec::new()))),
            sms_ok.clone(),
            Arc::new(FixedClock(now)),
            AlertProcessorConfig {
                retry_jitter_max_bps: 0,
                ..AlertProcessorConfig::default()
            },
        );
        let sum = proc_digest.dispatch_pending_notifications(50).await?;
        assert_eq!(sum.sent, 1);
        assert_eq!(sum.digests_merged, 1);
        let sent_sms = sms_ok
            .sent
            .lock()
            .map_or_else(|_| Vec::new(), |g| g.clone());
        assert_eq!(sent_sms.len(), 1);
        assert!(sent_sms[0].body.contains("Récapitulatif (2 alertes)"));

        // 2. Plafond SMS dépassé sur out_of_stock -> JAMAIS silencieux, bascule email enregistrée !
        let n_crit = ClaimedNotification {
            id: NotificationId::new(),
            alert_id: Some(AlertId::new()),
            channel: AlertChannel::Sms,
            recipient: "+221771001002".to_owned(),
            payload: json!({
                "alert_type": "out_of_stock",
                "severity": "critical",
                "product_name": "Ciment 50kg",
                "warehouse_name": "Boucotte",
                "message": "Rupture Ciment",
                "fallback_email": "gestionnaire@sunustock.sn"
            }),
            attempts: 0,
            max_attempts: 5,
            idempotency_key: Some("k3".to_owned()),
        };
        let repo_quota = Arc::new(StubNotifRepo {
            claimed: Mutex::new(vec![n_crit]),
            sent_today: 20,
            sent_ids: Mutex::new(Vec::new()),
            merged_ids: Mutex::new(Vec::new()),
            retried: Mutex::new(Vec::new()),
            failed: Mutex::new(Vec::new()),
            quota_fallbacks: Mutex::new(Vec::new()),
        });
        let proc_quota = AlertProcessorService::new(
            Arc::new(NoopEngine),
            repo_quota.clone(),
            Arc::new(RecordingEmailSender(Mutex::new(Vec::new()))),
            Arc::new(MockSmsSender {
                fail: false,
                sent: Mutex::new(Vec::new()),
            }),
            Arc::new(FixedClock(now)),
            AlertProcessorConfig::default(),
        );
        let sum_q = proc_quota.dispatch_pending_notifications(50).await?;
        assert_eq!(sum_q.quota_fallbacks, 1);
        let fallbacks = repo_quota
            .quota_fallbacks
            .lock()
            .map_or_else(|_| Vec::new(), |g| g.clone());
        assert_eq!(fallbacks.len(), 1);
        assert_eq!(fallbacks[0].1, AlertChannel::Email);
        assert_eq!(fallbacks[0].2.as_deref(), Some("gestionnaire@sunustock.sn"));

        // 3. Échec SMS -> backoff puis failed à max_attempts
        let n_retry = ClaimedNotification {
            id: NotificationId::new(),
            alert_id: Some(AlertId::new()),
            channel: AlertChannel::Sms,
            recipient: "+221771001002".to_owned(),
            payload: json!({ "message": "Test retry" }),
            attempts: 0,
            max_attempts: 2,
            idempotency_key: Some("k4".to_owned()),
        };
        let repo_retry = Arc::new(StubNotifRepo {
            claimed: Mutex::new(vec![n_retry.clone()]),
            sent_today: 0,
            sent_ids: Mutex::new(Vec::new()),
            merged_ids: Mutex::new(Vec::new()),
            retried: Mutex::new(Vec::new()),
            failed: Mutex::new(Vec::new()),
            quota_fallbacks: Mutex::new(Vec::new()),
        });
        let proc_fail = AlertProcessorService::new(
            Arc::new(NoopEngine),
            repo_retry.clone(),
            Arc::new(RecordingEmailSender(Mutex::new(Vec::new()))),
            Arc::new(MockSmsSender {
                fail: true,
                sent: Mutex::new(Vec::new()),
            }),
            Arc::new(FixedClock(now)),
            AlertProcessorConfig {
                retry_base_seconds: 30,
                retry_jitter_max_bps: 0,
                ..AlertProcessorConfig::default()
            },
        );
        let s1 = proc_fail.dispatch_pending_notifications(50).await?;
        assert_eq!(s1.retried, 1);
        assert_eq!(
            repo_retry
                .retried
                .lock()
                .map_or(None, |g| g.first().map(|(_, t)| *t)),
            Some(now + Duration::seconds(30))
        );

        // 2e tentative échoue -> statut final failed
        let mut n_last = n_retry;
        n_last.attempts = 1;
        if let Ok(mut g) = repo_retry.claimed.lock() {
            g.push(n_last);
        }
        let s2 = proc_fail.dispatch_pending_notifications(50).await?;
        assert_eq!(s2.failed, 1);
        Ok(())
    }
}
