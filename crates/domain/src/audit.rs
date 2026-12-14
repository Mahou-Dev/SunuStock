//! Modèle domaine pur de la piste d'audit immuable, chaînée et vérifiable (`RG-24`).
//!
//! Zéro I/O : contient le catalogue typé des actions (`AuditAction`), les types de ressources
//! (`AuditResourceType`), la rédaction obligatoire des données sensibles (`redact_json_value`),
//! la sérialisation JSON canonique déterministe, le calcul SHA-256 chaîné, le vérificateur
//! d'intégrité par lots, le calcul de diff avant/après et l'échappement CSV sécurisé.

use crate::DomainError;
use crate::auth::UserId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

/// Hash initial (64 zéros hexadécimaux) précédant l'entrée `seq = 1`.
pub const GENESIS_PREV_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// Valeur de remplacement appliquée à tout champ sensible lors de la rédaction obligatoire.
pub const REDACTED_VALUE: &str = "[REDACTED]";

/// Longueur maximale conservée pour l'en-tête `User-Agent`.
pub const MAX_USER_AGENT_LEN: usize = 512;

/// Longueur maximale conservée pour l'identifiant de corrélation (`X-Request-Id`).
pub const MAX_CORRELATION_ID_LEN: usize = 64;

/// Jetons de noms de clés JSON considérés comme sensibles (comparaison insensible à la casse
/// après normalisation `_`/`-`).
pub const SENSITIVE_KEY_TOKENS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "passphrase",
    "secret",
    "token",
    "jwt",
    "authorization",
    "apikey",
    "privatekey",
    "signingkey",
    "encryptionkey",
    "masterkey",
    "hmac",
    "cookie",
    "credential",
    "salt",
    "cvv",
    "pin",
    "bearer",
    "wavekey",
    "wavesecret",
    "webhooksecret",
];

/// Identifiant unique d'une entrée d'audit (`UUIDv7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AuditEventId(Uuid);

impl AuditEventId {
    /// Génère un nouvel identifiant `UUIDv7`.
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }

    /// Construit l'identifiant à partir d'un `Uuid` existant.
    #[must_use]
    pub const fn from_uuid(id: Uuid) -> Self {
        Self(id)
    }

    /// Retourne l'`Uuid` sous-jacent.
    #[must_use]
    pub const fn as_uuid(self) -> Uuid {
        self.0
    }
}

impl Default for AuditEventId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for AuditEventId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Résultat d'une opération auditée (`success` ou `failure`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    Success,
    Failure,
}

impl AuditOutcome {
    /// Représentation canonique persistée en base et exposée dans l'API.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
        }
    }
}

impl fmt::Display for AuditOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AuditOutcome {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "success" => Ok(Self::Success),
            "failure" => Ok(Self::Failure),
            other => Err(DomainError::InvalidAuditOutcome(other.to_owned())),
        }
    }
}

/// Catalogue typé des ressources auditées (zéro chaîne libre).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditResourceType {
    User,
    RefreshToken,
    Category,
    Product,
    Supplier,
    PurchaseOrder,
    SupplierPayment,
    Webhook,
    Sale,
    StockLevel,
    Transfer,
    InventorySession,
    AlertRule,
    Alert,
    Notification,
    AuditLog,
    Report,
    System,
}

impl AuditResourceType {
    /// Représentation canonique persistée en base.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::RefreshToken => "refresh_token",
            Self::Category => "category",
            Self::Product => "product",
            Self::Supplier => "supplier",
            Self::PurchaseOrder => "purchase_order",
            Self::SupplierPayment => "supplier_payment",
            Self::Webhook => "webhook",
            Self::Sale => "sale",
            Self::StockLevel => "stock_level",
            Self::Transfer => "transfer",
            Self::InventorySession => "inventory_session",
            Self::AlertRule => "alert_rule",
            Self::Alert => "alert",
            Self::Notification => "notification",
            Self::AuditLog => "audit_log",
            Self::Report => "report",
            Self::System => "system",
        }
    }

    /// Ensemble complet des types de ressources supportés.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::User,
            Self::RefreshToken,
            Self::Category,
            Self::Product,
            Self::Supplier,
            Self::PurchaseOrder,
            Self::SupplierPayment,
            Self::Webhook,
            Self::Sale,
            Self::StockLevel,
            Self::Transfer,
            Self::InventorySession,
            Self::AlertRule,
            Self::Alert,
            Self::Notification,
            Self::AuditLog,
            Self::Report,
            Self::System,
        ]
    }
}

impl fmt::Display for AuditResourceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AuditResourceType {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "user" => Ok(Self::User),
            "refresh_token" => Ok(Self::RefreshToken),
            "category" => Ok(Self::Category),
            "product" => Ok(Self::Product),
            "supplier" => Ok(Self::Supplier),
            "purchase_order" => Ok(Self::PurchaseOrder),
            "supplier_payment" => Ok(Self::SupplierPayment),
            "webhook" => Ok(Self::Webhook),
            "sale" => Ok(Self::Sale),
            "stock_level" => Ok(Self::StockLevel),
            "transfer" => Ok(Self::Transfer),
            "inventory_session" => Ok(Self::InventorySession),
            "alert_rule" => Ok(Self::AlertRule),
            "alert" => Ok(Self::Alert),
            "notification" => Ok(Self::Notification),
            "audit_log" => Ok(Self::AuditLog),
            "report" => Ok(Self::Report),
            "system" => Ok(Self::System),
            other => Err(DomainError::InvalidAuditResourceType(other.to_owned())),
        }
    }
}

/// Catalogue exhaustif et typé des actions sensibles auditées dans `SunuStock`.
///
/// Aucune chaîne libre n'est autorisée à l'écriture dans `audit_log`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AuditAction {
    // --- Authentification & Sécurité (P5 / PQ) ---
    AuthLoginSuccess,
    AuthLoginFailed,
    AuthLoginDisabled,
    AuthLoginLocked,
    AuthAccountLocked,
    AuthPasswordRehashed,
    AuthRefreshRotated,
    AuthRefreshGraceAccepted,
    AuthRefreshInvalid,
    AuthRefreshExpired,
    AuthRefreshReuseDetected,
    AuthLogout,
    AuthPasswordChanged,
    AuthPasswordChangeFailed,
    // --- Administration Utilisateurs (P5) ---
    UserCreated,
    UserRoleChanged,
    UserActivated,
    UserDeactivated,
    UserPasswordReset,
    AdminCreatedCli,
    // --- Catalogue (P6) ---
    CategoryCreated,
    CategoryUpdated,
    CategoryArchived,
    CategoryDeleted,
    ProductCreated,
    ProductUpdated,
    ProductArchived,
    ProductRestored,
    ProductPhotoUpdated,
    ProductPhotoDeleted,
    // --- Approvisionnement (P7) ---
    SupplierCreated,
    SupplierUpdated,
    SupplierArchived,
    SupplierDeleted,
    PurchaseOrderCreated,
    PurchaseOrderUpdated,
    PurchaseOrderValidated,
    PurchaseOrderCancelled,
    PurchaseOrderReceived,
    PurchaseOrderReceiveCloseRemainder,
    PurchaseOrderSettled,
    // --- Stock, Ventes, Transferts & Inventaires (P8) ---
    SaleCreated,
    SaleBelowCumpDiscount,
    StockOutputBreakage,
    StockOutputTheft,
    StockAdjustment,
    TransferCreated,
    TransferReceived,
    TransferCancelled,
    InventoryOpened,
    InventoryCountsRecorded,
    InventoryValidated,
    InventoryCancelled,
    // --- Alertes & Notifications (P10) ---
    AlertRuleCreated,
    AlertRuleUpdated,
    AlertRuleDeleted,
    AlertAcknowledged,
    AlertOpenedAuto,
    AlertResolvedAuto,
    NotificationRetried,
    // --- Consultation & Vérification de l'Audit (P9) ---
    AuditListViewed,
    AuditEntryViewed,
    AuditIntegrityVerified,
    AuditExportedCsv,
    // --- Exports PDF & Excel (.xlsx) (P12) ---
    ReportInventoryPdfExported,
    ReportInventoryXlsxExported,
    PurchaseOrderPdfExported,
    ReportProductsXlsxExported,
    ReportStockMovementsXlsxExported,
    ReportPurchaseOrdersXlsxExported,
    ReportAnalyticsXlsxExported,
    // --- Paiements fournisseurs Wave (P13) ---
    PaymentInitiated,
    PaymentConfirmed,
    PaymentFailed,
    PaymentDisputed,
    PaymentDisputeResolved,
    PaymentReconciled,
    PaymentWebhookReceived,
    PaymentSecurityAnomaly,
    // --- Système / Initialisation ---
    SystemSeedInitialized,
}

impl AuditAction {
    /// Identifiant canonique unique persisté dans `audit_log.action`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuthLoginSuccess => "auth.login.success",
            Self::AuthLoginFailed => "auth.login.failed",
            Self::AuthLoginDisabled => "auth.login.disabled",
            Self::AuthLoginLocked => "auth.login.locked",
            Self::AuthAccountLocked => "auth.account.locked",
            Self::AuthPasswordRehashed => "auth.password.rehashed",
            Self::AuthRefreshRotated => "auth.refresh.rotated",
            Self::AuthRefreshGraceAccepted => "auth.refresh.grace_accepted",
            Self::AuthRefreshInvalid => "auth.refresh.invalid",
            Self::AuthRefreshExpired => "auth.refresh.expired",
            Self::AuthRefreshReuseDetected => "auth.refresh.reuse_detected",
            Self::AuthLogout => "auth.logout",
            Self::AuthPasswordChanged => "auth.password.changed",
            Self::AuthPasswordChangeFailed => "auth.password.change_failed",
            Self::UserCreated => "user.created",
            Self::UserRoleChanged => "user.role.changed",
            Self::UserActivated => "user.activated",
            Self::UserDeactivated => "user.deactivated",
            Self::UserPasswordReset => "user.password.reset",
            Self::AdminCreatedCli => "user.admin_created_cli",
            Self::CategoryCreated => "category.created",
            Self::CategoryUpdated => "category.updated",
            Self::CategoryArchived => "category.archived",
            Self::CategoryDeleted => "category.deleted",
            Self::ProductCreated => "product.created",
            Self::ProductUpdated => "product.updated",
            Self::ProductArchived => "product.archived",
            Self::ProductRestored => "product.restored",
            Self::ProductPhotoUpdated => "product.photo.updated",
            Self::ProductPhotoDeleted => "product.photo.deleted",
            Self::SupplierCreated => "supplier.created",
            Self::SupplierUpdated => "supplier.updated",
            Self::SupplierArchived => "supplier.archived",
            Self::SupplierDeleted => "supplier.deleted",
            Self::PurchaseOrderCreated => "purchase_order.created",
            Self::PurchaseOrderUpdated => "purchase_order.updated",
            Self::PurchaseOrderValidated => "purchase_order.validated",
            Self::PurchaseOrderCancelled => "purchase_order.cancelled",
            Self::PurchaseOrderReceived => "purchase_order.received",
            Self::PurchaseOrderReceiveCloseRemainder => "purchase_order.receive_close_remainder",
            Self::PurchaseOrderSettled => "purchase_order.settled",
            Self::SaleCreated => "sale.created",
            Self::SaleBelowCumpDiscount => "sale.below_cump_discount",
            Self::StockOutputBreakage => "stock.output.breakage",
            Self::StockOutputTheft => "stock.output.theft",
            Self::StockAdjustment => "stock.adjustment",
            Self::TransferCreated => "transfer.created",
            Self::TransferReceived => "transfer.received",
            Self::TransferCancelled => "transfer.cancelled",
            Self::InventoryOpened => "inventory.opened",
            Self::InventoryCountsRecorded => "inventory.counts_recorded",
            Self::InventoryValidated => "inventory.validated",
            Self::InventoryCancelled => "inventory.cancelled",
            Self::AlertRuleCreated => "alert_rule.created",
            Self::AlertRuleUpdated => "alert_rule.updated",
            Self::AlertRuleDeleted => "alert_rule.deleted",
            Self::AlertAcknowledged => "alert.acknowledged",
            Self::AlertOpenedAuto => "alert.opened_auto",
            Self::AlertResolvedAuto => "alert.resolved_auto",
            Self::NotificationRetried => "notification.retried",
            Self::AuditListViewed => "audit.list",
            Self::AuditEntryViewed => "audit.read",
            Self::AuditIntegrityVerified => "audit.verify",
            Self::AuditExportedCsv => "audit.export_csv",
            Self::ReportInventoryPdfExported => "report.inventory.export_pdf",
            Self::ReportInventoryXlsxExported => "report.inventory.export_xlsx",
            Self::PurchaseOrderPdfExported => "purchase_order.export_pdf",
            Self::ReportProductsXlsxExported => "report.products.export_xlsx",
            Self::ReportStockMovementsXlsxExported => "report.stock_movements.export_xlsx",
            Self::ReportPurchaseOrdersXlsxExported => "report.purchase_orders.export_xlsx",
            Self::ReportAnalyticsXlsxExported => "report.analytics.export_xlsx",
            Self::PaymentInitiated => "payment.initiated",
            Self::PaymentConfirmed => "payment.confirmed",
            Self::PaymentFailed => "payment.failed",
            Self::PaymentDisputed => "payment.disputed",
            Self::PaymentDisputeResolved => "payment.dispute_resolved",
            Self::PaymentReconciled => "payment.reconciled",
            Self::PaymentWebhookReceived => "payment.webhook_received",
            Self::PaymentSecurityAnomaly => "payment.security_anomaly",
            Self::SystemSeedInitialized => "system.seed_initialized",
        }
    }

    /// Résultat par défaut associé à l'action (`Failure` pour les rejets/alertes de sécurité).
    #[must_use]
    pub const fn default_outcome(self) -> AuditOutcome {
        match self {
            Self::AuthLoginFailed
            | Self::AuthLoginDisabled
            | Self::AuthLoginLocked
            | Self::AuthAccountLocked
            | Self::AuthRefreshInvalid
            | Self::AuthRefreshExpired
            | Self::AuthRefreshReuseDetected
            | Self::AuthPasswordChangeFailed
            | Self::PaymentFailed
            | Self::PaymentSecurityAnomaly => AuditOutcome::Failure,
            _ => AuditOutcome::Success,
        }
    }

    /// Liste exhaustive de toutes les actions du catalogue.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::AuthLoginSuccess,
            Self::AuthLoginFailed,
            Self::AuthLoginDisabled,
            Self::AuthLoginLocked,
            Self::AuthAccountLocked,
            Self::AuthPasswordRehashed,
            Self::AuthRefreshRotated,
            Self::AuthRefreshGraceAccepted,
            Self::AuthRefreshInvalid,
            Self::AuthRefreshExpired,
            Self::AuthRefreshReuseDetected,
            Self::AuthLogout,
            Self::AuthPasswordChanged,
            Self::AuthPasswordChangeFailed,
            Self::UserCreated,
            Self::UserRoleChanged,
            Self::UserActivated,
            Self::UserDeactivated,
            Self::UserPasswordReset,
            Self::AdminCreatedCli,
            Self::CategoryCreated,
            Self::CategoryUpdated,
            Self::CategoryArchived,
            Self::CategoryDeleted,
            Self::ProductCreated,
            Self::ProductUpdated,
            Self::ProductArchived,
            Self::ProductRestored,
            Self::ProductPhotoUpdated,
            Self::ProductPhotoDeleted,
            Self::SupplierCreated,
            Self::SupplierUpdated,
            Self::SupplierArchived,
            Self::SupplierDeleted,
            Self::PurchaseOrderCreated,
            Self::PurchaseOrderUpdated,
            Self::PurchaseOrderValidated,
            Self::PurchaseOrderCancelled,
            Self::PurchaseOrderReceived,
            Self::PurchaseOrderReceiveCloseRemainder,
            Self::PurchaseOrderSettled,
            Self::SaleCreated,
            Self::SaleBelowCumpDiscount,
            Self::StockOutputBreakage,
            Self::StockOutputTheft,
            Self::StockAdjustment,
            Self::TransferCreated,
            Self::TransferReceived,
            Self::TransferCancelled,
            Self::InventoryOpened,
            Self::InventoryCountsRecorded,
            Self::InventoryValidated,
            Self::InventoryCancelled,
            Self::AlertRuleCreated,
            Self::AlertRuleUpdated,
            Self::AlertRuleDeleted,
            Self::AlertAcknowledged,
            Self::AlertOpenedAuto,
            Self::AlertResolvedAuto,
            Self::NotificationRetried,
            Self::AuditListViewed,
            Self::AuditEntryViewed,
            Self::AuditIntegrityVerified,
            Self::AuditExportedCsv,
            Self::ReportInventoryPdfExported,
            Self::ReportInventoryXlsxExported,
            Self::PurchaseOrderPdfExported,
            Self::ReportProductsXlsxExported,
            Self::ReportStockMovementsXlsxExported,
            Self::ReportPurchaseOrdersXlsxExported,
            Self::ReportAnalyticsXlsxExported,
            Self::PaymentInitiated,
            Self::PaymentConfirmed,
            Self::PaymentFailed,
            Self::PaymentDisputed,
            Self::PaymentDisputeResolved,
            Self::PaymentReconciled,
            Self::PaymentWebhookReceived,
            Self::PaymentSecurityAnomaly,
            Self::SystemSeedInitialized,
        ]
    }
}

impl fmt::Display for AuditAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AuditAction {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "auth.login.success" => Ok(Self::AuthLoginSuccess),
            "auth.login.failed" => Ok(Self::AuthLoginFailed),
            "auth.login.disabled" => Ok(Self::AuthLoginDisabled),
            "auth.login.locked" => Ok(Self::AuthLoginLocked),
            "auth.account.locked" => Ok(Self::AuthAccountLocked),
            "auth.password.rehashed" => Ok(Self::AuthPasswordRehashed),
            "auth.refresh.rotated" => Ok(Self::AuthRefreshRotated),
            "auth.refresh.grace_accepted" => Ok(Self::AuthRefreshGraceAccepted),
            "auth.refresh.invalid" => Ok(Self::AuthRefreshInvalid),
            "auth.refresh.expired" => Ok(Self::AuthRefreshExpired),
            "auth.refresh.reuse_detected" => Ok(Self::AuthRefreshReuseDetected),
            "auth.logout" => Ok(Self::AuthLogout),
            "auth.password.changed" => Ok(Self::AuthPasswordChanged),
            "auth.password.change_failed" => Ok(Self::AuthPasswordChangeFailed),
            "user.created" => Ok(Self::UserCreated),
            "user.role.changed" => Ok(Self::UserRoleChanged),
            "user.activated" => Ok(Self::UserActivated),
            "user.deactivated" => Ok(Self::UserDeactivated),
            "user.password.reset" => Ok(Self::UserPasswordReset),
            "user.admin_created_cli" => Ok(Self::AdminCreatedCli),
            "category.created" => Ok(Self::CategoryCreated),
            "category.updated" => Ok(Self::CategoryUpdated),
            "category.archived" => Ok(Self::CategoryArchived),
            "category.deleted" => Ok(Self::CategoryDeleted),
            "product.created" => Ok(Self::ProductCreated),
            "product.updated" => Ok(Self::ProductUpdated),
            "product.archived" => Ok(Self::ProductArchived),
            "product.restored" => Ok(Self::ProductRestored),
            "product.photo.updated" => Ok(Self::ProductPhotoUpdated),
            "product.photo.deleted" => Ok(Self::ProductPhotoDeleted),
            "supplier.created" => Ok(Self::SupplierCreated),
            "supplier.updated" => Ok(Self::SupplierUpdated),
            "supplier.archived" => Ok(Self::SupplierArchived),
            "supplier.deleted" => Ok(Self::SupplierDeleted),
            "purchase_order.created" => Ok(Self::PurchaseOrderCreated),
            "purchase_order.updated" => Ok(Self::PurchaseOrderUpdated),
            "purchase_order.validated" => Ok(Self::PurchaseOrderValidated),
            "purchase_order.cancelled" => Ok(Self::PurchaseOrderCancelled),
            "purchase_order.received" => Ok(Self::PurchaseOrderReceived),
            "purchase_order.receive_close_remainder" => {
                Ok(Self::PurchaseOrderReceiveCloseRemainder)
            }
            "purchase_order.settled" => Ok(Self::PurchaseOrderSettled),
            "sale.created" => Ok(Self::SaleCreated),
            "sale.below_cump_discount" => Ok(Self::SaleBelowCumpDiscount),
            "stock.output.breakage" => Ok(Self::StockOutputBreakage),
            "stock.output.theft" => Ok(Self::StockOutputTheft),
            "stock.adjustment" => Ok(Self::StockAdjustment),
            "transfer.created" => Ok(Self::TransferCreated),
            "transfer.received" => Ok(Self::TransferReceived),
            "transfer.cancelled" => Ok(Self::TransferCancelled),
            "inventory.opened" => Ok(Self::InventoryOpened),
            "inventory.counts_recorded" => Ok(Self::InventoryCountsRecorded),
            "inventory.validated" => Ok(Self::InventoryValidated),
            "inventory.cancelled" => Ok(Self::InventoryCancelled),
            "alert_rule.created" => Ok(Self::AlertRuleCreated),
            "alert_rule.updated" => Ok(Self::AlertRuleUpdated),
            "alert_rule.deleted" => Ok(Self::AlertRuleDeleted),
            "alert.acknowledged" => Ok(Self::AlertAcknowledged),
            "alert.opened_auto" => Ok(Self::AlertOpenedAuto),
            "alert.resolved_auto" => Ok(Self::AlertResolvedAuto),
            "notification.retried" => Ok(Self::NotificationRetried),
            "audit.list" => Ok(Self::AuditListViewed),
            "audit.read" => Ok(Self::AuditEntryViewed),
            "audit.verify" => Ok(Self::AuditIntegrityVerified),
            "audit.export_csv" => Ok(Self::AuditExportedCsv),
            "report.inventory.export_pdf" => Ok(Self::ReportInventoryPdfExported),
            "report.inventory.export_xlsx" => Ok(Self::ReportInventoryXlsxExported),
            "purchase_order.export_pdf" => Ok(Self::PurchaseOrderPdfExported),
            "report.products.export_xlsx" => Ok(Self::ReportProductsXlsxExported),
            "report.stock_movements.export_xlsx" => Ok(Self::ReportStockMovementsXlsxExported),
            "report.purchase_orders.export_xlsx" => Ok(Self::ReportPurchaseOrdersXlsxExported),
            "report.analytics.export_xlsx" => Ok(Self::ReportAnalyticsXlsxExported),
            "payment.initiated" => Ok(Self::PaymentInitiated),
            "payment.confirmed" => Ok(Self::PaymentConfirmed),
            "payment.failed" => Ok(Self::PaymentFailed),
            "payment.disputed" => Ok(Self::PaymentDisputed),
            "payment.dispute_resolved" => Ok(Self::PaymentDisputeResolved),
            "payment.reconciled" => Ok(Self::PaymentReconciled),
            "payment.webhook_received" => Ok(Self::PaymentWebhookReceived),
            "payment.security_anomaly" => Ok(Self::PaymentSecurityAnomaly),
            "system.seed_initialized" => Ok(Self::SystemSeedInitialized),
            other => Err(DomainError::InvalidAuditAction(other.to_owned())),
        }
    }
}

/// Événement d'audit domaine prêt à être persisté dans `audit_log`.
///
/// Tous les états `before_state` / `after_state` sont **automatiquement passés dans le
/// moteur de rédaction obligatoire (`redact_json_value`)** à la construction : aucun secret
/// (`password_hash`, `token`, clé Wave, etc.) ne peut être conservé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEvent {
    actor_id: Option<UserId>,
    actor_ip: Option<String>,
    user_agent: Option<String>,
    correlation_id: Option<String>,
    action: AuditAction,
    resource_type: AuditResourceType,
    resource_id: Option<Uuid>,
    outcome: AuditOutcome,
    before_state: Option<Value>,
    after_state: Option<Value>,
    occurred_at: DateTime<Utc>,
}

/// Paramètres d'entrée pour construire un [`AuditEvent`] systématiquement rédigé.
#[derive(Debug, Clone)]
pub struct NewAuditEvent {
    pub actor_id: Option<UserId>,
    pub actor_ip: Option<String>,
    pub user_agent: Option<String>,
    pub correlation_id: Option<String>,
    pub action: AuditAction,
    pub resource_type: AuditResourceType,
    pub resource_id: Option<Uuid>,
    pub outcome: Option<AuditOutcome>,
    pub before_state: Option<Value>,
    pub after_state: Option<Value>,
    pub occurred_at: DateTime<Utc>,
}

impl AuditEvent {
    /// Construit un événement d'audit en appliquant **obligatoirement** la rédaction sur
    /// `before_state` / `after_state` ainsi que l'assainissement de `user_agent` et `correlation_id`.
    #[must_use]
    pub fn new(input: NewAuditEvent) -> Self {
        let outcome = input
            .outcome
            .unwrap_or_else(|| input.action.default_outcome());
        Self {
            actor_id: input.actor_id,
            actor_ip: input.actor_ip.and_then(|s| sanitize_optional(&s, 64)),
            user_agent: input
                .user_agent
                .and_then(|s| sanitize_optional(&s, MAX_USER_AGENT_LEN)),
            correlation_id: input
                .correlation_id
                .and_then(|s| sanitize_optional(&s, MAX_CORRELATION_ID_LEN)),
            action: input.action,
            resource_type: input.resource_type,
            resource_id: input.resource_id,
            outcome,
            before_state: input.before_state.map(redact_json_value),
            after_state: input.after_state.map(redact_json_value),
            occurred_at: input.occurred_at,
        }
    }

    #[must_use]
    pub const fn actor_id(&self) -> Option<UserId> {
        self.actor_id
    }

    #[must_use]
    pub fn actor_ip(&self) -> Option<&str> {
        self.actor_ip.as_deref()
    }

    #[must_use]
    pub fn user_agent(&self) -> Option<&str> {
        self.user_agent.as_deref()
    }

    #[must_use]
    pub fn correlation_id(&self) -> Option<&str> {
        self.correlation_id.as_deref()
    }

    #[must_use]
    pub const fn action(&self) -> AuditAction {
        self.action
    }

    #[must_use]
    pub const fn resource_type(&self) -> AuditResourceType {
        self.resource_type
    }

    #[must_use]
    pub const fn resource_id(&self) -> Option<Uuid> {
        self.resource_id
    }

    #[must_use]
    pub const fn outcome(&self) -> AuditOutcome {
        self.outcome
    }

    #[must_use]
    pub const fn before_state(&self) -> Option<&Value> {
        self.before_state.as_ref()
    }

    #[must_use]
    pub const fn after_state(&self) -> Option<&Value> {
        self.after_state.as_ref()
    }

    #[must_use]
    pub const fn occurred_at(&self) -> DateTime<Utc> {
        self.occurred_at
    }
}

fn sanitize_optional(raw: &str, max_len: usize) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|&c| !c.is_control() || c == ' ')
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(max_len).collect())
}

// =============================================================================
// Rédaction obligatoire (Redaction)
// =============================================================================

/// Détermine si un nom de clé JSON correspond à une donnée sensible devant être masquée.
#[must_use]
pub fn is_sensitive_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();

    if normalized.is_empty() {
        return false;
    }

    // Exceptions explicites non sensibles (identifiants ou compteurs métier, jamais des secrets)
    if matches!(
        normalized.as_str(),
        "pinning" | "shipping" | "shopping" | "opening" | "counting" | "receiptnumber"
    ) {
        return false;
    }

    SENSITIVE_KEY_TOKENS
        .iter()
        .any(|token| normalized.contains(token))
}

/// Rédige récursivement toutes les clés sensibles d'une valeur JSON (`before_state` / `after_state`).
#[must_use]
pub fn redact_json_value(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if is_sensitive_key(&k) {
                    out.insert(k, Value::String(REDACTED_VALUE.to_owned()));
                } else {
                    out.insert(k, redact_json_value(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(redact_json_value).collect()),
        other => other,
    }
}

// =============================================================================
// Sérialisation JSON canonique & Chaînage SHA-256
// =============================================================================

/// Enregistrement complet lu depuis `audit_log` pour vérification cryptographique de la chaîne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditChainRow {
    pub id: AuditEventId,
    pub seq: i64,
    pub actor_id: Option<UserId>,
    pub actor_ip: Option<String>,
    pub user_agent: Option<String>,
    pub correlation_id: Option<String>,
    pub action: String,
    pub resource_type: String,
    pub resource_id: Option<Uuid>,
    pub outcome: String,
    pub before_state: Option<Value>,
    pub after_state: Option<Value>,
    pub occurred_at: DateTime<Utc>,
    pub prev_hash: String,
    pub current_hash: String,
    pub hash_version: i16,
}

/// Sérialise une valeur JSON en forme canonique déterministe :
/// - clés d'objets triées lexicographiquement en UTF-8 binaire (`BTreeMap`, identique à `COLLATE "C"` PostgreSQL)
/// - zéro espace superflu après `:` ou `,`
/// - échappement minimal RFC 8259.
#[must_use]
pub fn canonicalize_json_value(value: &Value) -> String {
    let mut buf = String::new();
    write_canonical_json(value, &mut buf);
    buf
}

fn write_canonical_json(value: &Value, buf: &mut String) {
    match value {
        Value::Null => buf.push_str("null"),
        Value::Bool(b) => buf.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => buf.push_str(&n.to_string()),
        Value::String(s) => {
            if let Ok(encoded) = serde_json::to_string(s) {
                buf.push_str(&encoded);
            }
        }
        Value::Array(arr) => {
            buf.push('[');
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    buf.push(',');
                }
                write_canonical_json(item, buf);
            }
            buf.push(']');
        }
        Value::Object(map) => {
            let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            buf.push('{');
            for (idx, (k, v)) in sorted.into_iter().enumerate() {
                if idx > 0 {
                    buf.push(',');
                }
                if let Ok(encoded_key) = serde_json::to_string(k) {
                    buf.push_str(&encoded_key);
                }
                buf.push(':');
                write_canonical_json(v, buf);
            }
            buf.push('}');
        }
    }
}

/// Formate un horodatage UTC en chaîne ISO 8601 fixe à la microseconde (identique à
/// `to_char(ts AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')` de PostgreSQL).
#[must_use]
pub fn format_canonical_utc(ts: DateTime<Utc>) -> String {
    ts.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}

/// Sérialise l'enveloppe complète d'une entrée `audit_log` (v2) en JSON canonique déterministe.
///
/// L'ordre des 12 clés correspond exactement au tri binaire UTF-8 (`COLLATE "C"`):
/// `action`, `actor_id`, `actor_ip`, `after_state`, `before_state`, `correlation_id`,
/// `occurred_at`, `outcome`, `resource_id`, `resource_type`, `seq`, `user_agent`.
#[must_use]
pub fn canonical_audit_json_v2(row: &AuditChainRow) -> String {
    let mut buf = String::with_capacity(256);
    buf.push('{');
    buf.push_str("\"action\":");
    write_opt_str(Some(row.action.as_str()), &mut buf);
    buf.push_str(",\"actor_id\":");
    let actor_str = row.actor_id.map(|id| id.as_uuid().to_string());
    write_opt_str(actor_str.as_deref(), &mut buf);
    buf.push_str(",\"actor_ip\":");
    write_opt_str(row.actor_ip.as_deref(), &mut buf);
    buf.push_str(",\"after_state\":");
    match &row.after_state {
        Some(v) => write_canonical_json(v, &mut buf),
        None => buf.push_str("null"),
    }
    buf.push_str(",\"before_state\":");
    match &row.before_state {
        Some(v) => write_canonical_json(v, &mut buf),
        None => buf.push_str("null"),
    }
    buf.push_str(",\"correlation_id\":");
    write_opt_str(row.correlation_id.as_deref(), &mut buf);
    buf.push_str(",\"occurred_at\":");
    let ts_str = format_canonical_utc(row.occurred_at);
    write_opt_str(Some(ts_str.as_str()), &mut buf);
    buf.push_str(",\"outcome\":");
    write_opt_str(Some(row.outcome.as_str()), &mut buf);
    buf.push_str(",\"resource_id\":");
    let res_str = row.resource_id.map(|id| id.to_string());
    write_opt_str(res_str.as_deref(), &mut buf);
    buf.push_str(",\"resource_type\":");
    write_opt_str(Some(row.resource_type.as_str()), &mut buf);
    buf.push_str(",\"seq\":");
    buf.push_str(&row.seq.to_string());
    buf.push_str(",\"user_agent\":");
    write_opt_str(row.user_agent.as_deref(), &mut buf);
    buf.push('}');
    buf
}

fn write_opt_str(val: Option<&str>, buf: &mut String) {
    match val {
        Some(s) => {
            if let Ok(encoded) = serde_json::to_string(s) {
                buf.push_str(&encoded);
            }
        }
        None => buf.push_str("null"),
    }
}

/// Calcule `SHA-256(prev_hash || canonical_json_utf8)` en hexadécimal minuscule (64 caractères).
#[must_use]
pub fn compute_audit_hash_v2(row: &AuditChainRow) -> String {
    let canonical = canonical_audit_json_v2(row);
    let mut hasher = Sha256::new();
    hasher.update(row.prev_hash.as_bytes());
    hasher.update(canonical.as_bytes());
    hex::encode(hasher.finalize())
}

/// Nature d'une anomalie détectée dans la chaîne cryptographique d'audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditAnomalyKind {
    SequenceGap,
    PrevHashMismatch,
    HashMismatch,
}

impl AuditAnomalyKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SequenceGap => "sequence_gap",
            Self::PrevHashMismatch => "prev_hash_mismatch",
            Self::HashMismatch => "hash_mismatch",
        }
    }
}

/// Détail de la première anomalie détectée par le vérificateur d'intégrité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditChainAnomaly {
    pub seq: i64,
    pub id: AuditEventId,
    pub kind: AuditAnomalyKind,
    pub expected: String,
    pub actual: String,
    pub occurred_at: DateTime<Utc>,
    pub action: String,
}

/// État courant d'un vérificateur de chaîne incrémental (par lots).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainVerifyCursor {
    pub expected_seq: i64,
    pub expected_prev_hash: String,
    pub checked_count: u64,
    pub first_checked_seq: Option<i64>,
    pub last_checked_seq: Option<i64>,
}

impl ChainVerifyCursor {
    /// Initialise le curseur au début de la chaîne (`seq = 1`, `GENESIS_PREV_HASH`).
    #[must_use]
    pub fn from_genesis() -> Self {
        Self {
            expected_seq: 1,
            expected_prev_hash: GENESIS_PREV_HASH.to_owned(),
            checked_count: 0,
            first_checked_seq: None,
            last_checked_seq: None,
        }
    }

    /// Initialise le curseur à partir d'une ancre (`seq = from_seq`, `prev_hash = hash(from_seq - 1)`).
    #[must_use]
    pub const fn from_anchor(from_seq: i64, prev_hash: String) -> Self {
        Self {
            expected_seq: from_seq,
            expected_prev_hash: prev_hash,
            checked_count: 0,
            first_checked_seq: None,
            last_checked_seq: None,
        }
    }

    /// Vérifie un lot de lignes triées par `seq ASC`.
    ///
    /// Retourne `Ok(())` si tout le lot est intègre, ou `Err(AuditChainAnomaly)` dès la
    /// **première** ligne corrompue rencontrée.
    ///
    /// Note : pour les lignes historiques `hash_version == 1`, la vérification du chaînage
    /// (`seq` et `prev_hash`) est effectuée en Rust et le hash v1 est vérifié via le prédicat
    /// optionnel fourni (ou supposé vérifié par la base pour v1 legacy).
    pub fn verify_batch<F>(
        &mut self,
        rows: &[AuditChainRow],
        v1_verifier: F,
    ) -> Result<(), AuditChainAnomaly>
    where
        F: Fn(&AuditChainRow) -> Option<String>,
    {
        for row in rows {
            if self.first_checked_seq.is_none() {
                self.first_checked_seq = Some(row.seq);
            }

            if row.seq != self.expected_seq {
                return Err(AuditChainAnomaly {
                    seq: row.seq,
                    id: row.id,
                    kind: AuditAnomalyKind::SequenceGap,
                    expected: self.expected_seq.to_string(),
                    actual: row.seq.to_string(),
                    occurred_at: row.occurred_at,
                    action: row.action.clone(),
                });
            }

            if row.prev_hash != self.expected_prev_hash {
                return Err(AuditChainAnomaly {
                    seq: row.seq,
                    id: row.id,
                    kind: AuditAnomalyKind::PrevHashMismatch,
                    expected: self.expected_prev_hash.clone(),
                    actual: row.prev_hash.clone(),
                    occurred_at: row.occurred_at,
                    action: row.action.clone(),
                });
            }

            let recomputed = if row.hash_version == 1 {
                v1_verifier(row).unwrap_or_else(|| compute_audit_hash_v2(row))
            } else {
                compute_audit_hash_v2(row)
            };

            if row.current_hash != recomputed {
                return Err(AuditChainAnomaly {
                    seq: row.seq,
                    id: row.id,
                    kind: AuditAnomalyKind::HashMismatch,
                    expected: recomputed,
                    actual: row.current_hash.clone(),
                    occurred_at: row.occurred_at,
                    action: row.action.clone(),
                });
            }

            self.checked_count += 1;
            self.last_checked_seq = Some(row.seq);
            self.expected_seq += 1;
            row.current_hash.clone_into(&mut self.expected_prev_hash);
        }

        Ok(())
    }
}

// =============================================================================
// Diff avant/après lisible (champs modifiés uniquement)
// =============================================================================

/// Type de changement sur un champ dans le diff avant/après.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditDiffKind {
    Added,
    Removed,
    Changed,
}

impl AuditDiffKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Changed => "changed",
        }
    }
}

/// Diff élémentaire d'un champ modifié entre `before_state` et `after_state`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditFieldDiff {
    pub path: String,
    pub kind: AuditDiffKind,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

/// Calcule le diff lisible entre `before` et `after` en ne retournant **que** les champs
/// ajoutés, supprimés ou modifiés, dans l'ordre lexicographique des chemins.
#[must_use]
pub fn compute_json_diff(before: Option<&Value>, after: Option<&Value>) -> Vec<AuditFieldDiff> {
    let mut diffs = Vec::new();
    match (before, after) {
        (None, None) => {}
        (None, Some(after_val)) => collect_added("", after_val, &mut diffs),
        (Some(before_val), None) => collect_removed("", before_val, &mut diffs),
        (Some(b), Some(a)) => diff_values("", b, a, &mut diffs),
    }
    diffs
}

fn collect_added(prefix: &str, val: &Value, out: &mut Vec<AuditFieldDiff>) {
    if let Value::Object(map) = val {
        let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
        for (k, v) in sorted {
            let path = join_path(prefix, k);
            out.push(AuditFieldDiff {
                path,
                kind: AuditDiffKind::Added,
                before: None,
                after: Some(v.clone()),
            });
        }
    } else {
        out.push(AuditFieldDiff {
            path: if prefix.is_empty() {
                "$".to_owned()
            } else {
                prefix.to_owned()
            },
            kind: AuditDiffKind::Added,
            before: None,
            after: Some(val.clone()),
        });
    }
}

fn collect_removed(prefix: &str, val: &Value, out: &mut Vec<AuditFieldDiff>) {
    if let Value::Object(map) = val {
        let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
        for (k, v) in sorted {
            let path = join_path(prefix, k);
            out.push(AuditFieldDiff {
                path,
                kind: AuditDiffKind::Removed,
                before: Some(v.clone()),
                after: None,
            });
        }
    } else {
        out.push(AuditFieldDiff {
            path: if prefix.is_empty() {
                "$".to_owned()
            } else {
                prefix.to_owned()
            },
            kind: AuditDiffKind::Removed,
            before: Some(val.clone()),
            after: None,
        });
    }
}

fn diff_values(prefix: &str, before: &Value, after: &Value, out: &mut Vec<AuditFieldDiff>) {
    if before == after {
        return;
    }

    if let (Value::Object(b_map), Value::Object(a_map)) = (before, after) {
        let mut keys: Vec<&str> = b_map
            .keys()
            .chain(a_map.keys())
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        keys.dedup();

        for key in keys {
            let path = join_path(prefix, key);
            match (b_map.get(key), a_map.get(key)) {
                (Some(bv), Some(av)) => diff_values(&path, bv, av, out),
                (None, Some(av)) => out.push(AuditFieldDiff {
                    path,
                    kind: AuditDiffKind::Added,
                    before: None,
                    after: Some(av.clone()),
                }),
                (Some(bv), None) => out.push(AuditFieldDiff {
                    path,
                    kind: AuditDiffKind::Removed,
                    before: Some(bv.clone()),
                    after: None,
                }),
                (None, None) => {}
            }
        }
    } else {
        out.push(AuditFieldDiff {
            path: if prefix.is_empty() {
                "$".to_owned()
            } else {
                prefix.to_owned()
            },
            kind: AuditDiffKind::Changed,
            before: Some(before.clone()),
            after: Some(after.clone()),
        });
    }
}

fn join_path(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

// =============================================================================
// Échappement CSV sécurisé (RFC 4180 + protection anti-injection de formules OWASP)
// =============================================================================

fn is_dangerous_formula_prefix(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| matches!(c, '=' | '+' | '-' | '@' | '\t' | '\r' | '\n'))
}

/// Neutralise une cellule texte destinée à un tableur (`CSV` ou `XLSX`) contre les attaques
/// d'injection de formule OWASP (`=`, `+`, `-`, `@`, `\t`, `\r`, `\n`, même précédés d'espaces).
///
/// Ne doit JAMAIS être appliqué aux colonnes numériques natives (`i64` / `f64`).
#[must_use]
pub fn sanitize_spreadsheet_text(raw: &str) -> String {
    if is_dangerous_formula_prefix(raw) || is_dangerous_formula_prefix(raw.trim_start_matches(' '))
    {
        format!("'{raw}")
    } else {
        raw.to_owned()
    }
}

/// Échappe une cellule CSV selon RFC 4180 tout en neutralisant toute tentative d'injection
/// de formule tableur (Excel / `LibreOffice` Calc / Google Sheets : `=`, `+`, `-`, `@`, `\t`,
/// `\r`, `\n` en tête de cellule ou après espaces initiaux).
#[must_use]
pub fn escape_csv_cell(raw: &str) -> String {
    let neutralized = sanitize_spreadsheet_text(raw);
    let was_prefixed = neutralized.len() != raw.len();

    let needs_quotes = was_prefixed || neutralized.contains([',', '"', '\n', '\r']);

    if needs_quotes {
        let escaped = neutralized.replace('"', "\"\"");
        format!("\"{escaped}\"")
    } else {
        neutralized
    }
}

/// Formate une ligne CSV complète terminée par `\r\n` (RFC 4180).
#[must_use]
pub fn format_csv_row(cells: &[String]) -> String {
    let mut line = String::new();
    for (idx, cell) in cells.iter().enumerate() {
        if idx > 0 {
            line.push(',');
        }
        line.push_str(&escape_csv_cell(cell));
    }
    line.push_str("\r\n");
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    #[test]
    fn all_audit_actions_and_resources_roundtrip_strictly() -> Result<(), DomainError> {
        for &action in AuditAction::all() {
            let parsed = AuditAction::from_str(action.as_str())?;
            assert_eq!(parsed, action);
        }
        assert!(AuditAction::from_str("free_form_action").is_err());

        for &res in AuditResourceType::all() {
            let parsed = AuditResourceType::from_str(res.as_str())?;
            assert_eq!(parsed, res);
        }
        assert!(AuditResourceType::from_str("unknown_resource").is_err());

        assert_eq!(AuditOutcome::from_str("success")?, AuditOutcome::Success);
        assert_eq!(AuditOutcome::from_str("FAILURE")?, AuditOutcome::Failure);
        assert!(AuditOutcome::from_str("maybe").is_err());
        Ok(())
    }

    #[test]
    fn redaction_strips_all_sensitive_fields_recursively() {
        let payload = json!({
            "email": "admin@sunustock.sn",
            "password_hash": "$argon2id$v=19$secret",
            "new_password": "SuperPassword#2026",
            "refresh_token": "tok_abc123",
            "jwt_secret": "ultra_secret",
            "wave_api_key": "wave_live_key_999",
            "wave_webhook_secret": "whsec_123",
            "nested": {
                "Authorization": "Bearer xyz",
                "private_key": "-----BEGIN PRIVATE KEY-----",
                "safe_count": 42,
                "items": [
                    { "access_token": "eyJhbGciOi...", "sku": "SUNU-01-001" }
                ]
            },
            "role": "admin"
        });

        let event = AuditEvent::new(NewAuditEvent {
            actor_id: None,
            actor_ip: Some("127.0.0.1".to_owned()),
            user_agent: Some("SunuStock-Test/1.0\r\nInjected: yes".to_owned()),
            correlation_id: Some("req-123".to_owned()),
            action: AuditAction::UserCreated,
            resource_type: AuditResourceType::User,
            resource_id: None,
            outcome: None,
            before_state: None,
            after_state: Some(payload),
            occurred_at: Utc::now(),
        });

        let after = event.after_state().unwrap_or(&Value::Null);
        assert_eq!(after["email"], "admin@sunustock.sn");
        assert_eq!(after["role"], "admin");
        assert_eq!(after["password_hash"], REDACTED_VALUE);
        assert_eq!(after["new_password"], REDACTED_VALUE);
        assert_eq!(after["refresh_token"], REDACTED_VALUE);
        assert_eq!(after["jwt_secret"], REDACTED_VALUE);
        assert_eq!(after["wave_api_key"], REDACTED_VALUE);
        assert_eq!(after["wave_webhook_secret"], REDACTED_VALUE);
        assert_eq!(after["nested"]["Authorization"], REDACTED_VALUE);
        assert_eq!(after["nested"]["private_key"], REDACTED_VALUE);
        assert_eq!(after["nested"]["safe_count"], 42);
        assert_eq!(after["nested"]["items"][0]["access_token"], REDACTED_VALUE);
        assert_eq!(after["nested"]["items"][0]["sku"], "SUNU-01-001");
        // User-Agent nettoyé des retours à la ligne
        assert_eq!(event.user_agent(), Some("SunuStock-Test/1.0Injected: yes"));
    }

    #[test]
    fn canonical_json_is_deterministic_independent_of_key_order() {
        let a = json!({"z": 1, "a": [true, null, "é\n\""], "b": {"y": 2, "x": 3}});
        let b = json!({"b": {"x": 3, "y": 2}, "z": 1, "a": [true, null, "é\n\""]});
        let ca = canonicalize_json_value(&a);
        let cb = canonicalize_json_value(&b);
        assert_eq!(ca, cb);
        assert_eq!(ca, r#"{"a":[true,null,"é\n\""],"b":{"x":3,"y":2},"z":1}"#);
    }

    #[test]
    fn chain_verifier_detects_tampering_gap_and_prev_hash_mismatch() {
        let ts = Utc
            .with_ymd_and_hms(2026, 12, 7, 10, 45, 0)
            .single()
            .unwrap_or_else(Utc::now);

        let mut r1 = AuditChainRow {
            id: AuditEventId::new(),
            seq: 1,
            actor_id: None,
            actor_ip: Some("127.0.0.1".to_owned()),
            user_agent: Some("curl/8.0".to_owned()),
            correlation_id: Some("corr-1".to_owned()),
            action: AuditAction::SaleCreated.as_str().to_owned(),
            resource_type: AuditResourceType::Sale.as_str().to_owned(),
            resource_id: None,
            outcome: AuditOutcome::Success.as_str().to_owned(),
            before_state: None,
            after_state: Some(json!({"total_centimes": 465_000})),
            occurred_at: ts,
            prev_hash: GENESIS_PREV_HASH.to_owned(),
            current_hash: String::new(),
            hash_version: 2,
        };
        r1.current_hash = compute_audit_hash_v2(&r1);

        let mut r2 = AuditChainRow {
            id: AuditEventId::new(),
            seq: 2,
            prev_hash: r1.current_hash.clone(),
            action: AuditAction::UserRoleChanged.as_str().to_owned(),
            resource_type: AuditResourceType::User.as_str().to_owned(),
            before_state: Some(json!({"role": "seller"})),
            after_state: Some(json!({"role": "stock_manager"})),
            current_hash: String::new(),
            ..r1.clone()
        };
        r2.current_hash = compute_audit_hash_v2(&r2);

        // Chaîne saine OK (vérification en deux lots successifs)
        let mut cursor = ChainVerifyCursor::from_genesis();
        assert!(cursor.verify_batch(&[r1.clone()], |_| None).is_ok());
        assert!(cursor.verify_batch(&[r2.clone()], |_| None).is_ok());
        assert_eq!(cursor.checked_count, 2);
        assert_eq!(cursor.last_checked_seq, Some(2));

        // Altération sur r2 -> HashMismatch pointant exactement seq 2
        let mut tampered = r2.clone();
        tampered.after_state = Some(json!({"role": "admin"}));
        let mut c_tamper = ChainVerifyCursor::from_genesis();
        let err = c_tamper.verify_batch(&[r1.clone(), tampered], |_| None);
        assert!(matches!(
            err,
            Err(AuditChainAnomaly {
                seq: 2,
                kind: AuditAnomalyKind::HashMismatch,
                ..
            })
        ));

        // Trou de séquence -> SequenceGap
        let mut gap = r2.clone();
        gap.seq = 3;
        let mut c_gap = ChainVerifyCursor::from_genesis();
        let err_gap = c_gap.verify_batch(&[r1.clone(), gap], |_| None);
        assert!(matches!(
            err_gap,
            Err(AuditChainAnomaly {
                seq: 3,
                kind: AuditAnomalyKind::SequenceGap,
                ..
            })
        ));

        // Rupture prev_hash -> PrevHashMismatch
        let mut broken_prev = r2;
        broken_prev.prev_hash = GENESIS_PREV_HASH.to_owned();
        let mut c_prev = ChainVerifyCursor::from_genesis();
        let err_prev = c_prev.verify_batch(&[r1, broken_prev], |_| None);
        assert!(matches!(
            err_prev,
            Err(AuditChainAnomaly {
                seq: 2,
                kind: AuditAnomalyKind::PrevHashMismatch,
                ..
            })
        ));
    }

    #[test]
    fn json_diff_returns_only_modified_added_and_removed_fields() {
        let before = json!({
            "sku": "SUNU-01-001",
            "name": "Ciment 50kg",
            "pricing": { "sale_price_centimes": 450_000, "vat_rate_bps": 1800 },
            "obsolete_note": "ancienne note"
        });
        let after = json!({
            "sku": "SUNU-01-001",
            "name": "Ciment Portland 50kg",
            "pricing": { "sale_price_centimes": 465_000, "vat_rate_bps": 1800 },
            "is_archived": false
        });

        let diffs = compute_json_diff(Some(&before), Some(&after));
        assert_eq!(diffs.len(), 4);
        assert_eq!(diffs[0].path, "is_archived");
        assert_eq!(diffs[0].kind, AuditDiffKind::Added);
        assert_eq!(diffs[1].path, "name");
        assert_eq!(diffs[1].kind, AuditDiffKind::Changed);
        assert_eq!(diffs[2].path, "obsolete_note");
        assert_eq!(diffs[2].kind, AuditDiffKind::Removed);
        assert_eq!(diffs[3].path, "pricing.sale_price_centimes");
        assert_eq!(diffs[3].kind, AuditDiffKind::Changed);
        // sku et vat_rate_bps (inchangés) ne doivent pas apparaître
        assert!(
            diffs
                .iter()
                .all(|d| d.path != "sku" && d.path != "pricing.vat_rate_bps")
        );
    }

    #[test]
    fn csv_escape_neutralizes_formula_injection_and_quotes_special_chars() {
        assert_eq!(escape_csv_cell("normal"), "normal");
        assert_eq!(
            escape_csv_cell("=CMD|' /C calc'!A0"),
            "\"'=CMD|' /C calc'!A0\""
        );
        assert_eq!(escape_csv_cell("+1+1"), "\"'+1+1\"");
        assert_eq!(escape_csv_cell("-2+3"), "\"'-2+3\"");
        assert_eq!(escape_csv_cell("@SUM(A1:A2)"), "\"'@SUM(A1:A2)\"");
        assert_eq!(escape_csv_cell("\t=1+1"), "\"'\t=1+1\"");
        assert_eq!(
            escape_csv_cell("  =HYPERLINK(\"evil\")"),
            "\"'  =HYPERLINK(\"\"evil\"\")\""
        );
        assert_eq!(escape_csv_cell("a,b\"c"), "\"a,b\"\"c\"");
    }
}
