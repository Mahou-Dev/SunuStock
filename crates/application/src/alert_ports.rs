//! Ports (traits) hexagonaux, pagination keyset et requêtes du module **Alertes & Notifications**.

use crate::error::AppError;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sunustock_domain::{
    AlertChannel, AlertId, AlertRule, AlertRuleId, AlertStatus, AlertType, AuditEvent, BoxFuture,
    Email, NotificationId, NotificationStatus, PhoneNumberE164, ProductId, Role, UserId,
    WarehouseId,
};
use sunustock_shared::{AlertDto, NotificationOutboxDto};
use uuid::Uuid;

/// Taille de page par défaut pour `GET /api/v1/alerts` et `GET /api/v1/notifications`.
pub const DEFAULT_ALERTS_LIMIT: u32 = 25;

/// Plafond strict de `limit` pour les listes d'alertes et notifications.
pub const MAX_ALERTS_LIMIT: u32 = 100;

/// Plafond journalier par défaut de SMS par destinataire (jour civil `Africa/Dakar`).
pub const DEFAULT_SMS_DAILY_LIMIT: u32 = 20;

/// Durée de lease par défaut (en secondes) avant reprise d'une notification bloquée en `processing`.
pub const DEFAULT_PROCESSING_LEASE_SECS: i64 = 60;

/// Curseur opaque base64url pour la pagination keyset sur `(created_at DESC, id DESC)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertCursor {
    pub created_at: DateTime<Utc>,
    pub id: Uuid,
}

impl AlertCursor {
    /// Construit un curseur à partir de la dernière entrée retournée.
    #[must_use]
    pub const fn from_parts(created_at: DateTime<Utc>, id: Uuid) -> Self {
        Self { created_at, id }
    }

    /// Encode ce curseur en base64url sans padding.
    pub fn encode(&self) -> Result<String, AppError> {
        let json = serde_json::to_vec(self)
            .map_err(|err| AppError::Internal(format!("encodage curseur alertes: {err}")))?;
        Ok(URL_SAFE_NO_PAD.encode(json))
    }

    /// Décode un curseur opaque base64url.
    pub fn decode(raw: &str) -> Result<Self, AppError> {
        let bytes = URL_SAFE_NO_PAD
            .decode(raw.trim())
            .map_err(|_| AppError::Validation {
                field: "cursor",
                message: "curseur de pagination invalide (base64url attendu)".to_owned(),
            })?;
        serde_json::from_slice(&bytes).map_err(|_| AppError::Validation {
            field: "cursor",
            message: "curseur de pagination malformé".to_owned(),
        })
    }
}

/// Requête validée de liste paginée d'alertes (`GET /api/v1/alerts`).
#[derive(Debug, Clone)]
pub struct AlertListQuery {
    pub status: Option<AlertStatus>,
    pub alert_type: Option<AlertType>,
    pub product_id: Option<ProductId>,
    /// Filtrage par liste de dépôts autorisés (`None` = tous dépôts, `Some(vec)` = cloisonné).
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
    pub limit: u32,
    pub cursor: Option<AlertCursor>,
}

/// Page retournée par `AlertRepository::list`.
#[derive(Debug, Clone)]
pub struct AlertPage {
    pub items: Vec<AlertDto>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// Requête validée de liste paginée de la file d'envoi (`GET /api/v1/notifications`).
#[derive(Debug, Clone)]
pub struct NotificationListQuery {
    pub status: Option<NotificationStatus>,
    pub channel: Option<AlertChannel>,
    pub alert_id: Option<AlertId>,
    pub limit: u32,
    pub cursor: Option<AlertCursor>,
}

/// Page retournée par `NotificationOutboxRepository::list`.
#[derive(Debug, Clone)]
pub struct NotificationPage {
    pub items: Vec<NotificationOutboxDto>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// Destinataire résolu en base (toujours un utilisateur actif `Admin` ou `StockManager`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRecipient {
    pub user_id: UserId,
    pub full_name: String,
    pub role: Role,
    pub email: Email,
    pub phone: Option<PhoneNumberE164>,
}

/// Message email formaté prêt à être transmis par [`EmailSender`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailMessage {
    pub to: Email,
    pub subject: String,
    pub text_body: String,
    pub html_body: String,
    pub idempotency_key: Option<String>,
}

/// Message SMS formaté prêt à être transmis par [`SmsSender`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmsMessage {
    pub to: PhoneNumberE164,
    pub body: String,
    pub idempotency_key: Option<String>,
}

/// Enregistrement d'une notification réclamée (`status = 'processing'`) pour expédition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedNotification {
    pub id: NotificationId,
    pub alert_id: Option<AlertId>,
    pub channel: AlertChannel,
    pub recipient: String,
    pub payload: Value,
    pub attempts: i16,
    pub max_attempts: i16,
    pub idempotency_key: Option<String>,
}

/// Nouvelle notification à insérer de manière idempotente (ex. bascule fallback email).
#[derive(Debug, Clone)]
pub struct NewOutboxNotification {
    pub alert_id: Option<AlertId>,
    pub channel: AlertChannel,
    pub recipient: String,
    pub payload: Value,
    pub max_attempts: i16,
    pub next_retry_at: DateTime<Utc>,
    pub idempotency_key: String,
    pub digest_alert_ids: Vec<Uuid>,
}

/// Synthèse d'un lot de consommation de `domain_events_outbox`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutboxProcessSummary {
    pub events_processed: usize,
    pub alerts_opened: usize,
    pub alerts_resolved: usize,
    pub notifications_enqueued: usize,
}

/// Synthèse d'un balayage global planifié (seuils + péremptions).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SweepSummary {
    /// `false` si un autre worker détenait déjà le verrou consultatif `pg_try_advisory_xact_lock`.
    pub lock_acquired: bool,
    pub stock_pairs_evaluated: usize,
    pub batches_evaluated: usize,
    pub alerts_opened: usize,
    pub alerts_resolved: usize,
    pub notifications_enqueued: usize,
}

/// Synthèse d'un cycle de distribution de `notification_outbox`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DispatchSummary {
    pub recovered_stale: u64,
    pub claimed: usize,
    pub sent: usize,
    pub retried: usize,
    pub failed: usize,
    pub quota_fallbacks: usize,
    pub digests_merged: usize,
}

/// Port de persistance des règles d'alerte (`alert_rules`), atomique avec `audit_log`.
pub trait AlertRuleRepository: Send + Sync {
    fn list_all(&self) -> BoxFuture<'_, Result<Vec<AlertRule>, AppError>>;
    fn find_by_id(&self, id: AlertRuleId) -> BoxFuture<'_, Result<Option<AlertRule>, AppError>>;
    fn create(
        &self,
        rule: &AlertRule,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<AlertRule, AppError>>;
    fn update(
        &self,
        rule: &AlertRule,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<AlertRule, AppError>>;
    fn delete(&self, id: AlertRuleId, audit: &AuditEvent) -> BoxFuture<'_, Result<bool, AppError>>;
}

/// Port de persistance et de consultation des alertes (`alerts`), atomique avec `audit_log`.
pub trait AlertRepository: Send + Sync {
    fn list(&self, query: &AlertListQuery) -> BoxFuture<'_, Result<AlertPage, AppError>>;
    fn find_by_id(&self, id: AlertId) -> BoxFuture<'_, Result<Option<AlertDto>, AppError>>;
    fn acknowledge(
        &self,
        id: AlertId,
        actor_id: UserId,
        now: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<AlertDto, AppError>>;
}

/// Port de gestion de la file persistée `notification_outbox`.
pub trait NotificationOutboxRepository: Send + Sync {
    fn list(
        &self,
        query: &NotificationListQuery,
    ) -> BoxFuture<'_, Result<NotificationPage, AppError>>;

    fn find_by_id(
        &self,
        id: NotificationId,
    ) -> BoxFuture<'_, Result<Option<NotificationOutboxDto>, AppError>>;

    /// Relance manuellement une notification `failed` (Admin uniquement, atomique avec `audit_log`).
    fn retry_failed(
        &self,
        id: NotificationId,
        now: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<NotificationOutboxDto, AppError>>;

    /// Remet en `pending` les lignes bloquées en `processing` au-delà du lease (reprise après crash).
    fn recover_stale_processing(
        &self,
        stale_before: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<u64, AppError>>;

    /// Réclame jusqu'à `batch_size` notifications prêtes (`FOR UPDATE SKIP LOCKED`, `status = 'processing'`).
    fn claim_due_batch(
        &self,
        now: DateTime<Utc>,
        batch_size: i64,
    ) -> BoxFuture<'_, Result<Vec<ClaimedNotification>, AppError>>;

    /// Compte les SMS déjà envoyés avec succès à `recipient` depuis `day_start_utc` (plafond journalier).
    fn count_sent_since(
        &self,
        channel: AlertChannel,
        recipient: &str,
        since_utc: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<u32, AppError>>;

    /// Marque une notification comme envoyée avec succès (`sent`), en enregistrant optionnellement
    /// la liste consolidée des alertes d'un digest SMS.
    fn mark_sent(
        &self,
        id: NotificationId,
        sent_at: DateTime<Utc>,
        digest_alert_ids: Option<&[Uuid]>,
    ) -> BoxFuture<'_, Result<(), AppError>>;

    /// Marque une notification SMS absorbée dans un digest primaire envoyé.
    fn mark_merged_into_digest(
        &self,
        id: NotificationId,
        primary_id: NotificationId,
        sent_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<(), AppError>>;

    /// Planifie un nouvel essai (`pending` + `next_retry_at`) après erreur transitoire.
    fn schedule_retry(
        &self,
        id: NotificationId,
        attempts: i16,
        next_retry_at: DateTime<Utc>,
        last_error: &str,
    ) -> BoxFuture<'_, Result<(), AppError>>;

    /// Passe une notification au statut final `failed` (nombre maximal de tentatives atteint).
    fn mark_failed(
        &self,
        id: NotificationId,
        attempts: i16,
        last_error: &str,
    ) -> BoxFuture<'_, Result<(), AppError>>;

    /// Marque un dépassement de plafond journalier SMS (`quota_exceeded = true`, `fallback_channel`)
    /// et enregistre atomiquement la notification de bascule (email) si fournie.
    fn mark_quota_exceeded_with_fallback(
        &self,
        id: NotificationId,
        last_error: &str,
        fallback_channel: AlertChannel,
        fallback_notification: Option<&NewOutboxNotification>,
    ) -> BoxFuture<'_, Result<(), AppError>>;
}

/// Port de résolution et validation des destinataires d'alertes (jamais de texte libre).
pub trait RecipientResolver: Send + Sync {
    /// Vérifie que tous les `user_ids` existent, sont actifs (`is_active = TRUE`, non archivés)
    /// et portent le rôle `Admin` ou `StockManager` (rejet `422` sinon).
    fn validate_recipient_users(
        &self,
        user_ids: &[UserId],
    ) -> BoxFuture<'_, Result<Vec<ResolvedRecipient>, AppError>>;

    /// Résout les destinataires actifs habilités pour un dépôt selon les rôles et/ou utilisateurs configurés.
    fn resolve_for_warehouse(
        &self,
        warehouse_id: WarehouseId,
        roles: &[Role],
        explicit_user_ids: &[UserId],
    ) -> BoxFuture<'_, Result<Vec<ResolvedRecipient>, AppError>>;
}

/// Port d'évaluation transactionnelle des alertes (consommateur outbox P8 + balayage quotidien).
pub trait AlertEvaluationEngine: Send + Sync {
    /// Consomme jusqu'à `batch_size` événements de `domain_events_outbox` (`FOR UPDATE SKIP LOCKED`),
    /// chaque événement étant traité et marqué `published_at = now()` dans la **même transaction**
    /// que la création/escalade/résolution d'alerte, la mise en file `notification_outbox` et l'audit.
    fn process_outbox_batch(
        &self,
        now: DateTime<Utc>,
        batch_size: i64,
    ) -> BoxFuture<'_, Result<OutboxProcessSummary, AppError>>;

    /// Exécute le balayage global (seuils + péremptions `Africa/Dakar`) protégé par
    /// `pg_try_advisory_xact_lock` dans la transaction de balayage.
    fn run_global_sweep(&self, now: DateTime<Utc>)
    -> BoxFuture<'_, Result<SweepSummary, AppError>>;
}

/// Port sortant d'envoi d'emails (ex. `lettre` SMTP / Mailpit).
pub trait EmailSender: Send + Sync {
    fn send(&self, message: &EmailMessage) -> BoxFuture<'_, Result<(), AppError>>;
}

/// Port sortant d'envoi de SMS (Twilio, `SendFlash`, Console).
pub trait SmsSender: Send + Sync {
    fn provider_name(&self) -> &'static str;
    fn send(&self, message: &SmsMessage) -> BoxFuture<'_, Result<(), AppError>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn alert_cursor_roundtrips_and_rejects_corrupted_input() -> Result<(), AppError> {
        let ts = Utc
            .with_ymd_and_hms(2026, 12, 7, 7, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let id = Uuid::now_v7();
        let cur = AlertCursor::from_parts(ts, id);
        let encoded = cur.encode()?;
        assert_eq!(AlertCursor::decode(&encoded)?, cur);
        assert!(AlertCursor::decode("@@@invalid@@@").is_err());
        Ok(())
    }
}
