//! Cœur métier pur du sous-domaine **Alertes automatiques & Notifications** (`SunuStock` — P10).
//!
//! Sources de vérité : `docs/domain-model.md` (`RG-18`, `RG-19`), définition unique du statut
//! [`StockStatus`] (P6), `docs/permissions-matrix.md` (`EP-04`).
//!
//! **Zéro dépendance I/O, HTTP, SMTP ou base de données.**

use crate::{
    BatchId, CategoryId, DomainError, ProductId, Quantity, Role, StockStatus, UserId, WarehouseId,
};
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Africa::Dakar;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

/// Seuil d'avertissement de péremption par défaut en jours (`RG-19` : J-30).
pub const DEFAULT_EXPIRY_WARNING_DAYS: u16 = 30;

/// Seuil critique de péremption par défaut en jours (`RG-19` : J-7).
pub const DEFAULT_EXPIRY_CRITICAL_DAYS: u16 = 7;

/// Nombre maximal de jours configurable pour un seuil de péremption (3 ans).
pub const MAX_EXPIRY_THRESHOLD_DAYS: u16 = 1095;

/// Plafond maximal de tentatives par notification outbox par défaut.
pub const DEFAULT_NOTIFICATION_MAX_ATTEMPTS: i16 = 5;

/// Délai de base du backoff exponentiel de réessai (en secondes).
pub const DEFAULT_RETRY_BASE_SECONDS: u64 = 30;

/// Délai maximal du backoff exponentiel de réessai (en secondes : 1 heure).
pub const DEFAULT_RETRY_MAX_SECONDS: u64 = 3_600;

/// Amplitude de jitter maximale (±20 % exprimée en points de base).
pub const MAX_RETRY_JITTER_BPS: i32 = 2_000;

// =============================================================================
// Identifiants fortement typés
// =============================================================================

macro_rules! define_uuid_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            /// Génère un nouvel identifiant `UUIDv7`.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }

            /// Encapsule un `Uuid` existant.
            #[must_use]
            pub const fn from_uuid(id: Uuid) -> Self {
                Self(id)
            }

            /// Extrait le `Uuid` interne.
            #[must_use]
            pub const fn as_uuid(self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

define_uuid_id!(
    AlertRuleId,
    "Identifiant fortement typé d'une règle d'alerte (`alert_rules.id`)."
);
define_uuid_id!(
    AlertId,
    "Identifiant fortement typé d'une alerte (`alerts.id`)."
);
define_uuid_id!(
    NotificationId,
    "Identifiant fortement typé d'une entrée de file de notification (`notification_outbox.id`)."
);

// =============================================================================
// Énumérations métier
// =============================================================================

/// Type d'une règle d'alerte configurable (`alert_rules.rule_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertRuleType {
    /// Règle de seuil minimum de stock (`RG-18`).
    LowStock,
    /// Règle de surveillance de péremption de lots (`RG-19`).
    Expiry,
}

impl AlertRuleType {
    /// Représentation textuelle canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LowStock => "low_stock",
            Self::Expiry => "expiry",
        }
    }
}

impl fmt::Display for AlertRuleType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AlertRuleType {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low_stock" => Ok(Self::LowStock),
            "expiry" => Ok(Self::Expiry),
            other => Err(DomainError::InvalidAlertRuleType(other.to_owned())),
        }
    }
}

/// Type précis d'une alerte émise (`alerts.alert_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertType {
    /// Stock non nul inférieur ou égal au seuil minimum configuré (`0 < stock <= seuil`).
    LowStock,
    /// Rupture totale sur un produit disposant d'un seuil configuré (`stock == 0`, `seuil > 0`).
    OutOfStock,
    /// Lot périssable entrant dans la fenêtre d'avertissement (`critical_days < j <= warning_days`).
    ExpiryJ30,
    /// Lot périssable entrant dans la fenêtre critique (`0 <= j <= critical_days`, incluant le jour J).
    ExpiryJ7,
    /// Lot périssable déjà expiré (`j < 0`, bloqué à la vente selon `RG-09`).
    Expired,
}

impl AlertType {
    /// Ensemble complet des types d'alertes.
    pub const ALL: [Self; 5] = [
        Self::LowStock,
        Self::OutOfStock,
        Self::ExpiryJ30,
        Self::ExpiryJ7,
        Self::Expired,
    ];

    /// Représentation canonique (identique à l'enum PostgreSQL `alert_type_kind`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LowStock => "low_stock",
            Self::OutOfStock => "out_of_stock",
            Self::ExpiryJ30 => "expiry_j30",
            Self::ExpiryJ7 => "expiry_j7",
            Self::Expired => "expired",
        }
    }

    /// Niveau de gravité intrinsèque de ce type d'alerte (`RG-18`, `RG-19`).
    #[must_use]
    pub const fn severity(self) -> AlertSeverity {
        match self {
            Self::LowStock | Self::ExpiryJ30 => AlertSeverity::Warning,
            Self::OutOfStock | Self::ExpiryJ7 | Self::Expired => AlertSeverity::Critical,
        }
    }

    /// Indique si cette alerte est de nature critique absolue (ne doit jamais être supprimée
    /// silencieusement par un plafond SMS — bascule obligatoire vers `email` / `in_app`).
    #[must_use]
    pub const fn is_bypass_critical_for_quota_fallback(self) -> bool {
        matches!(self, Self::OutOfStock | Self::Expired)
    }

    /// Indique si l'alerte porte sur le niveau de stock (par opposition à un lot périssable).
    #[must_use]
    pub const fn is_stock_threshold(self) -> bool {
        matches!(self, Self::LowStock | Self::OutOfStock)
    }

    /// Indique si l'alerte porte sur la péremption d'un lot.
    #[must_use]
    pub const fn is_expiry(self) -> bool {
        matches!(self, Self::ExpiryJ30 | Self::ExpiryJ7 | Self::Expired)
    }

    /// Libellé français lisible pour les notifications et messages.
    #[must_use]
    pub const fn label_fr(self) -> &'static str {
        match self {
            Self::LowStock => "Stock bas",
            Self::OutOfStock => "Rupture de stock",
            Self::ExpiryJ30 => "Péremption proche (J-30)",
            Self::ExpiryJ7 => "Péremption imminente (J-7)",
            Self::Expired => "Lot périmé",
        }
    }
}

impl fmt::Display for AlertType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AlertType {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low_stock" => Ok(Self::LowStock),
            "out_of_stock" => Ok(Self::OutOfStock),
            "expiry_j30" => Ok(Self::ExpiryJ30),
            "expiry_j7" => Ok(Self::ExpiryJ7),
            "expired" => Ok(Self::Expired),
            other => Err(DomainError::InvalidAlertType(other.to_owned())),
        }
    }
}

/// Niveau de gravité d'une alerte (`alert_severity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertSeverity {
    Warning,
    Critical,
}

impl AlertSeverity {
    /// Représentation canonique PostgreSQL.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }
}

impl fmt::Display for AlertSeverity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AlertSeverity {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "warning" => Ok(Self::Warning),
            "critical" => Ok(Self::Critical),
            other => Err(DomainError::InvalidAlertSeverity(other.to_owned())),
        }
    }
}

/// Machine à états stricte d'une alerte (`open → acknowledged → resolved` ou `open → resolved`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertStatus {
    /// Alerte active nouvellement déclenchée, en attente de prise en compte.
    Open,
    /// Alerte prise en compte par un opérateur habilité (`Admin` / `StockManager`).
    Acknowledged,
    /// État terminal : la cause a disparu (résolution automatique) ; une réapparition crée une nouvelle alerte.
    Resolved,
}

impl AlertStatus {
    /// Ensemble complet des statuts.
    pub const ALL: [Self; 3] = [Self::Open, Self::Acknowledged, Self::Resolved];

    /// Représentation canonique PostgreSQL.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Acknowledged => "acknowledged",
            Self::Resolved => "resolved",
        }
    }

    /// Indique si l'alerte bloque la création de doublons (`open` ou `acknowledged`).
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Open | Self::Acknowledged)
    }

    /// Vérifie si la transition `self -> target` est légale dans la machine à états.
    #[must_use]
    pub const fn can_transition_to(self, target: Self) -> bool {
        matches!(
            (self, target),
            (Self::Open, Self::Acknowledged | Self::Resolved)
                | (Self::Acknowledged, Self::Resolved)
        )
    }

    /// Applique une transition ou retourne une erreur typée si elle est illégale.
    pub const fn transition_to(self, target: Self) -> Result<Self, DomainError> {
        if self.can_transition_to(target) {
            Ok(target)
        } else {
            Err(DomainError::InvalidAlertTransition {
                from: self,
                to: target,
            })
        }
    }
}

impl fmt::Display for AlertStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AlertStatus {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "open" => Ok(Self::Open),
            "acknowledged" => Ok(Self::Acknowledged),
            "resolved" => Ok(Self::Resolved),
            other => Err(DomainError::InvalidAlertStatus(other.to_owned())),
        }
    }
}

/// Canal de diffusion d'une alerte (`notification_channel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertChannel {
    /// Notification par courrier électronique (SMTP `lettre` / Mailpit).
    Email,
    /// Notification par SMS (Twilio / `SendFlash` / Console).
    Sms,
    /// Alerte consultable directement dans l'application (`GET /api/v1/alerts`).
    InApp,
}

impl AlertChannel {
    /// Représentation canonique PostgreSQL.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Sms => "sms",
            Self::InApp => "in_app",
        }
    }

    /// Indique si ce canal nécessite une expédition asynchrone dans `notification_outbox`.
    #[must_use]
    pub const fn requires_external_dispatch(self) -> bool {
        matches!(self, Self::Email | Self::Sms)
    }
}

impl fmt::Display for AlertChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AlertChannel {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "email" => Ok(Self::Email),
            "sms" => Ok(Self::Sms),
            "in_app" => Ok(Self::InApp),
            other => Err(DomainError::InvalidAlertChannel(other.to_owned())),
        }
    }
}

/// Statut d'une entrée dans la file d'envoi persistée (`notification_outbox.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationStatus {
    Pending,
    Processing,
    Sent,
    Failed,
}

impl NotificationStatus {
    /// Représentation canonique PostgreSQL.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Processing => "processing",
            Self::Sent => "sent",
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for NotificationStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for NotificationStatus {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pending" => Ok(Self::Pending),
            "processing" => Ok(Self::Processing),
            "sent" => Ok(Self::Sent),
            "failed" => Ok(Self::Failed),
            other => Err(DomainError::InvalidNotificationStatus(other.to_owned())),
        }
    }
}

// =============================================================================
// Objets-valeurs : ExpiryThreshold, DedupKey, PhoneNumberE164
// =============================================================================

/// Seuils configurables de péremption (`warning_days` > `critical_days` >= 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpiryThreshold {
    warning_days: u16,
    critical_days: u16,
}

impl ExpiryThreshold {
    /// Seuils par défaut du cadrage `RG-19` : 30 jours (avertissement) et 7 jours (critique).
    pub const DEFAULT: Self = Self {
        warning_days: DEFAULT_EXPIRY_WARNING_DAYS,
        critical_days: DEFAULT_EXPIRY_CRITICAL_DAYS,
    };

    /// Valide et construit une paire de seuils `(warning_days, critical_days)`.
    pub fn new(warning_days: u16, critical_days: u16) -> Result<Self, DomainError> {
        if critical_days == 0
            || warning_days <= critical_days
            || warning_days > MAX_EXPIRY_THRESHOLD_DAYS
        {
            return Err(DomainError::InvalidExpiryThreshold {
                warning_days,
                critical_days,
            });
        }
        Ok(Self {
            warning_days,
            critical_days,
        })
    }

    /// Fenêtre d'avertissement en jours (défaut `30`).
    #[must_use]
    pub const fn warning_days(self) -> u16 {
        self.warning_days
    }

    /// Fenêtre critique en jours (défaut `7`).
    #[must_use]
    pub const fn critical_days(self) -> u16 {
        self.critical_days
    }
}

impl Default for ExpiryThreshold {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Clé de déduplication déterministe d'une alerte (`type:product_id:warehouse_id[:batch_id]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DedupKey(String);

impl DedupKey {
    /// Construit la clé canonique pour une alerte de stock (`low_stock` ou `out_of_stock`).
    #[must_use]
    pub fn for_stock(
        alert_type: AlertType,
        product_id: ProductId,
        warehouse_id: WarehouseId,
    ) -> Self {
        Self(format!(
            "{}:{}:{}",
            alert_type.as_str(),
            product_id.as_uuid(),
            warehouse_id.as_uuid()
        ))
    }

    /// Construit la clé canonique pour une alerte de péremption sur un lot précis.
    #[must_use]
    pub fn for_batch(
        alert_type: AlertType,
        product_id: ProductId,
        warehouse_id: WarehouseId,
        batch_id: BatchId,
    ) -> Self {
        Self(format!(
            "{}:{}:{}:{}",
            alert_type.as_str(),
            product_id.as_uuid(),
            warehouse_id.as_uuid(),
            batch_id.as_uuid()
        ))
    }

    /// Retourne la chaîne canonique stockée dans `alerts.deduplication_key`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DedupKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Numéro de téléphone strictement conforme au format international **E.164** (avec validation
/// renforcée pour l'indicatif Sénégal `+221`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PhoneNumberE164(String);

impl PhoneNumberE164 {
    /// Parse, normalise (suppression des espaces et tirets) et valide un numéro E.164.
    ///
    /// - Format général E.164 : `+[1-9][0-9]{7,14}` (8 à 15 chiffres après `+`).
    /// - Si indicatif Sénégal (`+221`) : exige exactement 9 chiffres locaux (`+221` + 9 chiffres)
    ///   débutant par un préfixe sénégalais valide (`70`, `75`, `76`, `77`, `78`, `33`).
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let cleaned: String = raw
            .trim()
            .chars()
            .filter(|c| !matches!(c, ' ' | '-' | '.' | '\t'))
            .collect();

        let Some(digits) = cleaned.strip_prefix('+') else {
            return Err(DomainError::InvalidPhoneNumber(raw.to_owned()));
        };

        if !(8..=15).contains(&digits.len())
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || digits.starts_with('0')
        {
            return Err(DomainError::InvalidPhoneNumber(raw.to_owned()));
        }

        if let Some(sn_local) = digits.strip_prefix("221") {
            let valid_prefix = sn_local.starts_with("70")
                || sn_local.starts_with("75")
                || sn_local.starts_with("76")
                || sn_local.starts_with("77")
                || sn_local.starts_with("78")
                || sn_local.starts_with("33");
            if sn_local.len() != 9 || !valid_prefix {
                return Err(DomainError::InvalidPhoneNumber(raw.to_owned()));
            }
        }

        Ok(Self(cleaned))
    }

    /// Représentation E.164 normalisée sans espaces (ex. `+221771001002`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Indique si le numéro appartient au plan de numérotation sénégalais (`+221`).
    #[must_use]
    pub fn is_senegal(&self) -> bool {
        self.0.starts_with("+221")
    }
}

impl fmt::Display for PhoneNumberE164 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

// =============================================================================
// Entités domaine : AlertRule & Alert
// =============================================================================

/// Règle d'alerte validée (`alert_rules`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertRule {
    pub id: AlertRuleId,
    pub rule_type: AlertRuleType,
    pub product_id: Option<ProductId>,
    pub category_id: Option<CategoryId>,
    pub warehouse_id: Option<WarehouseId>,
    pub min_threshold: Option<Quantity>,
    pub expiry_threshold: Option<ExpiryThreshold>,
    pub channels: Vec<AlertChannel>,
    pub recipient_roles: Vec<Role>,
    pub recipient_user_ids: Vec<UserId>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl AlertRule {
    /// Valide les invariants structurels d'une règle d'alerte :
    /// - Jamais `product_id` ET `category_id` simultanément ;
    /// - `low_stock` exige `min_threshold` (sans `expiry_threshold`) ;
    /// - `expiry` exige `expiry_threshold` (sans `min_threshold`) ;
    /// - Au moins 1 canal et au moins 1 destinataire (rôle habilité ou utilisateur validé) ;
    /// - Le rôle `Seller` est strictement interdit dans `recipient_roles`.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.product_id.is_some() && self.category_id.is_some() {
            return Err(DomainError::InvalidAlertRule(
                "une règle ne peut pas cibler simultanément un produit et une catégorie".to_owned(),
            ));
        }

        match self.rule_type {
            AlertRuleType::LowStock => {
                if self.min_threshold.is_none() || self.expiry_threshold.is_some() {
                    return Err(DomainError::InvalidAlertRule(
                        "une règle low_stock exige min_threshold et interdit les seuils de péremption"
                            .to_owned(),
                    ));
                }
            }
            AlertRuleType::Expiry => {
                if self.expiry_threshold.is_none() || self.min_threshold.is_some() {
                    return Err(DomainError::InvalidAlertRule(
                        "une règle expiry exige expiry_warning_days/expiry_critical_days et interdit min_threshold"
                            .to_owned(),
                    ));
                }
            }
        }

        if self.channels.is_empty() {
            return Err(DomainError::InvalidAlertRule(
                "une règle d'alerte doit activer au moins un canal (email, sms, in_app)".to_owned(),
            ));
        }

        if self.recipient_roles.contains(&Role::Seller) {
            return Err(DomainError::InvalidAlertRule(
                "le rôle 'seller' ne peut pas être configuré comme destinataire de règles d'alerte"
                    .to_owned(),
            ));
        }

        if self.recipient_roles.is_empty() && self.recipient_user_ids.is_empty() {
            return Err(DomainError::InvalidAlertRule(
                "au moins un rôle destinataire (admin, stock_manager) ou un utilisateur habilité est requis"
                    .to_owned(),
            ));
        }

        Ok(())
    }
}

/// Agrégat d'une alerte émise avec machine à états stricte (`open → acknowledged → resolved`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub id: AlertId,
    pub alert_rule_id: Option<AlertRuleId>,
    pub alert_type: AlertType,
    pub severity: AlertSeverity,
    pub status: AlertStatus,
    pub product_id: ProductId,
    pub warehouse_id: WarehouseId,
    pub batch_id: Option<BatchId>,
    pub deduplication_key: DedupKey,
    pub message: String,
    pub acknowledged_by: Option<UserId>,
    pub acknowledged_at: Option<DateTime<Utc>>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Alert {
    /// Acquitte une alerte ouverte (`open → acknowledged`).
    pub fn acknowledge(&mut self, actor_id: UserId, now: DateTime<Utc>) -> Result<(), DomainError> {
        let next = self.status.transition_to(AlertStatus::Acknowledged)?;
        self.status = next;
        self.acknowledged_by = Some(actor_id);
        self.acknowledged_at = Some(now);
        self.updated_at = now;
        Ok(())
    }

    /// Résout automatiquement une alerte (`open | acknowledged → resolved`).
    pub fn resolve(&mut self, now: DateTime<Utc>) -> Result<(), DomainError> {
        let next = self.status.transition_to(AlertStatus::Resolved)?;
        self.status = next;
        self.resolved_at = Some(now);
        self.updated_at = now;
        Ok(())
    }
}

// =============================================================================
// Fonctions pures d'évaluation, fuseau Africa/Dakar, backoff & échappement HTML
// =============================================================================

/// Convertit un horodatage UTC en date civile locale du fuseau **`Africa/Dakar`**.
#[must_use]
pub fn dakar_date(now_utc: DateTime<Utc>) -> NaiveDate {
    now_utc.with_timezone(&Dakar).date_naive()
}

/// Retourne le début (00:00:00) du jour civil courant **`Africa/Dakar`** converti en UTC.
#[must_use]
pub fn dakar_day_start_utc(now_utc: DateTime<Utc>) -> DateTime<Utc> {
    use chrono::TimeZone;
    let today = dakar_date(now_utc);
    let naive_midnight = today.and_hms_opt(0, 0, 0).unwrap_or_default();
    Dakar
        .from_local_datetime(&naive_midnight)
        .single()
        .map_or(now_utc, |dt| dt.with_timezone(&Utc))
}

/// Évalue si un niveau de stock déclenche une alerte de seuil en **réutilisant strictement**
/// la définition unique [`StockStatus`] du P6 (aucune duplication de règle).
///
/// - Si `min_threshold == 0` : retourne `None` (aucune alerte de seuil ni de rupture —
///   sémantique P6 `StockStatus::triggers_low_stock_alert` confirmée par l'arbitrage `AL5`).
/// - Si `min_threshold > 0` et `available_qty == 0` (`StockStatus::OutOfStock`) :
///   retourne `Some((AlertType::OutOfStock, AlertSeverity::Critical))`.
/// - Si `min_threshold > 0` et `0 < available_qty <= min_threshold` (`StockStatus::Low`) :
///   retourne `Some((AlertType::LowStock, AlertSeverity::Warning))`.
/// - Sinon (`StockStatus::Ok`) : retourne `None` (déclenche la résolution automatique des
///   alertes de stock actives).
#[must_use]
pub const fn evaluate_stock_alert(
    available_qty: Quantity,
    min_threshold: Quantity,
) -> Option<(AlertType, AlertSeverity)> {
    if !StockStatus::triggers_low_stock_alert(available_qty, min_threshold) {
        return None;
    }
    match StockStatus::evaluate(available_qty, min_threshold) {
        StockStatus::OutOfStock => Some((AlertType::OutOfStock, AlertSeverity::Critical)),
        StockStatus::Low => Some((AlertType::LowStock, AlertSeverity::Warning)),
        StockStatus::Ok => None,
    }
}

/// Résultat pur de classification de l'échéance d'un lot périssable (`RG-19`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpiryEvaluation {
    pub alert_type: AlertType,
    pub severity: AlertSeverity,
    pub days_remaining: i64,
}

/// Classifie l'échéance d'un lot actif par rapport à la date civile courante **`Africa/Dakar`**.
///
/// - `days_remaining = expiry_date - today_dakar` :
///   - `days_remaining < 0` → `Expired` (`Critical`)
///   - `0 <= days_remaining <= threshold.critical_days()` → `ExpiryJ7` (`Critical`, inclut le jour J)
///   - `threshold.critical_days() < days_remaining <= threshold.warning_days()` → `ExpiryJ30` (`Warning`)
///   - `days_remaining > threshold.warning_days()` → `None` (pas d'alerte)
#[must_use]
pub fn classify_batch_expiry(
    expiry_date: NaiveDate,
    now_utc: DateTime<Utc>,
    threshold: ExpiryThreshold,
) -> Option<ExpiryEvaluation> {
    let today = dakar_date(now_utc);
    let days_remaining = (expiry_date - today).num_days();
    let critical = i64::from(threshold.critical_days());
    let warning = i64::from(threshold.warning_days());

    let alert_type = if days_remaining < 0 {
        AlertType::Expired
    } else if days_remaining <= critical {
        AlertType::ExpiryJ7
    } else if days_remaining <= warning {
        AlertType::ExpiryJ30
    } else {
        return None;
    };

    Some(ExpiryEvaluation {
        alert_type,
        severity: alert_type.severity(),
        days_remaining,
    })
}

/// Calcule le délai de réessai en secondes avec **backoff exponentiel borné + jitter**.
///
/// - `attempt` : numéro de la tentative qui vient d'échouer (`>= 1`).
/// - Formule : `min(base_secs * 2^(attempt - 1), max_secs)` ajusté de `jitter_bps / 10_000`
///   (borné à `[-MAX_RETRY_JITTER_BPS, +MAX_RETRY_JITTER_BPS]` soit `±20 %`, résultat `>= 1s`).
#[must_use]
pub fn compute_retry_delay_seconds(
    attempt: i16,
    base_secs: u64,
    max_secs: u64,
    jitter_bps: i32,
) -> u64 {
    let exp = u32::try_from(attempt.saturating_sub(1).max(0))
        .unwrap_or(0)
        .min(16);
    let factor = 1_u64.checked_shl(exp).unwrap_or(u64::MAX);
    let raw = base_secs.max(1).saturating_mul(factor).min(max_secs.max(1));

    let clamped_jitter = i64::from(jitter_bps.clamp(-MAX_RETRY_JITTER_BPS, MAX_RETRY_JITTER_BPS));
    let scale = 10_000_i64 + clamped_jitter;
    let adjusted = i128::from(raw) * i128::from(scale) / 10_000_i128;
    u64::try_from(adjusted.max(1)).unwrap_or(max_secs.max(1))
}

/// Échappe les caractères spéciaux HTML (`&`, `<`, `>`, `"`, `'`) pour prévenir toute injection
/// XSS dans les modèles d'emails HTML.
#[must_use]
pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            other => out.push(other),
        }
    }
    out
}

/// Formate une quantité en millièmes pour affichage lisible en français (ex. `5000` → `"5"`, `2500` → `"2,5"`).
#[must_use]
pub fn format_quantity_millis_fr(millis: i64) -> String {
    let sign = if millis < 0 { "-" } else { "" };
    let abs = millis.unsigned_abs();
    let whole = abs / 1_000;
    let frac = abs % 1_000;
    if frac == 0 {
        format!("{sign}{whole}")
    } else {
        let trimmed = format!("{frac:03}");
        let trimmed = trimmed.trim_end_matches('0');
        format!("{sign}{whole},{trimmed}")
    }
}

/// Construit un message d'alerte français concis et **exempt de toute donnée sensible** (aucun CUMP/coût).
#[must_use]
pub fn format_stock_alert_message(
    alert_type: AlertType,
    product_sku: &str,
    product_name: &str,
    warehouse_name: &str,
    available_millis: i64,
    threshold_millis: i64,
) -> String {
    let avail = format_quantity_millis_fr(available_millis);
    let thresh = format_quantity_millis_fr(threshold_millis);
    match alert_type {
        AlertType::OutOfStock => format!(
            "Rupture de stock pour {product_name} ({product_sku}) au dépôt {warehouse_name} : disponible {avail} (seuil {thresh})."
        ),
        _ => format!(
            "Stock bas pour {product_name} ({product_sku}) au dépôt {warehouse_name} : disponible {avail} <= seuil {thresh}."
        ),
    }
}

/// Construit un message d'alerte de péremption français concis (sans données sensibles).
#[must_use]
pub fn format_expiry_alert_message(
    alert_type: AlertType,
    product_sku: &str,
    product_name: &str,
    warehouse_name: &str,
    batch_number: &str,
    expiry_date: NaiveDate,
    days_remaining: i64,
) -> String {
    match alert_type {
        AlertType::Expired => format!(
            "Lot périmé {batch_number} pour {product_name} ({product_sku}) au dépôt {warehouse_name} : expiré le {expiry_date} (dépassé de {} j).",
            days_remaining.unsigned_abs()
        ),
        AlertType::ExpiryJ7 if days_remaining == 0 => format!(
            "Péremption aujourd'hui (jour J) pour le lot {batch_number} de {product_name} ({product_sku}) au dépôt {warehouse_name} ({expiry_date})."
        ),
        AlertType::ExpiryJ7 => format!(
            "Péremption imminente (J-{days_remaining}) pour le lot {batch_number} de {product_name} ({product_sku}) au dépôt {warehouse_name} (échéance {expiry_date})."
        ),
        _ => format!(
            "Péremption proche (J-{days_remaining}) pour le lot {batch_number} de {product_name} ({product_sku}) au dépôt {warehouse_name} (échéance {expiry_date})."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn utc(y: i32, m: u32, d: u32, hh: u32, mm: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, hh, mm, 0)
            .single()
            .unwrap_or_else(Utc::now)
    }

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap_or_default()
    }

    #[test]
    fn stock_threshold_boundary_cases_reuse_canonical_stock_status() -> Result<(), DomainError> {
        let zero = Quantity::ZERO;
        let q5 = Quantity::from_units(5)?;
        let q6 = Quantity::from_units(6)?;

        // Seuil = 0 -> jamais d'alerte (AL5 / P6 triggers_low_stock_alert)
        assert_eq!(evaluate_stock_alert(zero, zero), None);
        assert_eq!(evaluate_stock_alert(q5, zero), None);

        // Stock == 0 avec seuil > 0 -> OutOfStock (Critical)
        assert_eq!(
            evaluate_stock_alert(zero, q5),
            Some((AlertType::OutOfStock, AlertSeverity::Critical))
        );

        // Stock exactement égal au seuil -> LowStock (Warning)
        assert_eq!(
            evaluate_stock_alert(q5, q5),
            Some((AlertType::LowStock, AlertSeverity::Warning))
        );

        // Stock strictement au-dessus du seuil -> None (résolution auto)
        assert_eq!(evaluate_stock_alert(q6, q5), None);
        Ok(())
    }

    #[test]
    fn expiry_classification_covers_all_dakar_boundaries() -> Result<(), DomainError> {
        let exp = date(2026, 7, 31);
        let th = ExpiryThreshold::DEFAULT; // 30 / 7

        // J-31 -> aucune alerte
        assert_eq!(classify_batch_expiry(exp, utc(2026, 6, 30, 7, 0), th), None);

        // J-30 exactement -> ExpiryJ30 (Warning)
        let j30 = classify_batch_expiry(exp, utc(2026, 7, 1, 7, 0), th);
        assert_eq!(
            j30,
            Some(ExpiryEvaluation {
                alert_type: AlertType::ExpiryJ30,
                severity: AlertSeverity::Warning,
                days_remaining: 30,
            })
        );

        // J-8 -> toujours ExpiryJ30
        let j8 = classify_batch_expiry(exp, utc(2026, 7, 23, 23, 59), th);
        assert_eq!(j8.map(|e| e.alert_type), Some(AlertType::ExpiryJ30));
        assert_eq!(j8.map(|e| e.days_remaining), Some(8));

        // J-7 exactement -> ExpiryJ7 (Critical)
        let j7 = classify_batch_expiry(exp, utc(2026, 7, 24, 7, 0), th);
        assert_eq!(
            j7,
            Some(ExpiryEvaluation {
                alert_type: AlertType::ExpiryJ7,
                severity: AlertSeverity::Critical,
                days_remaining: 7,
            })
        );

        // Jour de péremption (J-0) -> ExpiryJ7 (Critical)
        let j0 = classify_batch_expiry(exp, utc(2026, 7, 31, 12, 0), th);
        assert_eq!(
            j0,
            Some(ExpiryEvaluation {
                alert_type: AlertType::ExpiryJ7,
                severity: AlertSeverity::Critical,
                days_remaining: 0,
            })
        );

        // Lendemain (J+1, days_remaining = -1) -> Expired (Critical)
        let expired = classify_batch_expiry(exp, utc(2026, 8, 1, 0, 1), th);
        assert_eq!(
            expired,
            Some(ExpiryEvaluation {
                alert_type: AlertType::Expired,
                severity: AlertSeverity::Critical,
                days_remaining: -1,
            })
        );

        // Seuils personnalisés (45 / 14)
        let custom = ExpiryThreshold::new(45, 14)?;
        assert_eq!(
            classify_batch_expiry(exp, utc(2026, 6, 16, 7, 0), custom).map(|e| e.alert_type),
            Some(AlertType::ExpiryJ30)
        );
        assert!(ExpiryThreshold::new(7, 7).is_err());
        assert!(ExpiryThreshold::new(10, 0).is_err());
        assert!(ExpiryThreshold::new(2000, 7).is_err());
        Ok(())
    }

    #[test]
    fn alert_state_machine_enforces_all_legal_and_illegal_transitions() -> Result<(), DomainError> {
        let legal = [
            (AlertStatus::Open, AlertStatus::Acknowledged),
            (AlertStatus::Open, AlertStatus::Resolved),
            (AlertStatus::Acknowledged, AlertStatus::Resolved),
        ];
        for from in AlertStatus::ALL {
            for to in AlertStatus::ALL {
                let expected_ok = legal.contains(&(from, to));
                assert_eq!(
                    from.can_transition_to(to),
                    expected_ok,
                    "transition {from} -> {to}"
                );
                assert_eq!(from.transition_to(to).is_ok(), expected_ok);
            }
        }

        let now = utc(2026, 12, 7, 10, 0);
        let pid = ProductId::new();
        let wid = WarehouseId::from_uuid(Uuid::now_v7());
        let mut alert = Alert {
            id: AlertId::new(),
            alert_rule_id: None,
            alert_type: AlertType::LowStock,
            severity: AlertSeverity::Warning,
            status: AlertStatus::Open,
            product_id: pid,
            warehouse_id: wid,
            batch_id: None,
            deduplication_key: DedupKey::for_stock(AlertType::LowStock, pid, wid),
            message: "test".to_owned(),
            acknowledged_by: None,
            acknowledged_at: None,
            resolved_at: None,
            created_at: now,
            updated_at: now,
        };
        let actor = UserId::new();
        alert.acknowledge(actor, now)?;
        assert_eq!(alert.status, AlertStatus::Acknowledged);
        assert_eq!(alert.acknowledged_by, Some(actor));
        // Double acquittement interdit
        assert!(alert.acknowledge(actor, now).is_err());
        // Résolution depuis acknowledged -> OK
        alert.resolve(now)?;
        assert_eq!(alert.status, AlertStatus::Resolved);
        // Resolved est terminal
        assert!(alert.acknowledge(actor, now).is_err());
        assert!(alert.resolve(now).is_err());
        Ok(())
    }

    #[test]
    fn dedup_keys_e164_phone_rule_validation_backoff_and_html_escape() -> Result<(), DomainError> {
        let pid = ProductId::new();
        let wid = WarehouseId::from_uuid(Uuid::now_v7());
        let bid = BatchId::new();
        assert_eq!(
            DedupKey::for_stock(AlertType::OutOfStock, pid, wid).as_str(),
            format!("out_of_stock:{}:{}", pid.as_uuid(), wid.as_uuid())
        );
        assert_eq!(
            DedupKey::for_batch(AlertType::ExpiryJ7, pid, wid, bid).as_str(),
            format!(
                "expiry_j7:{}:{}:{}",
                pid.as_uuid(),
                wid.as_uuid(),
                bid.as_uuid()
            )
        );

        // E.164 Sénégal + international
        let sn = PhoneNumberE164::parse("+221 77-100-10-02")?;
        assert_eq!(sn.as_str(), "+221771001002");
        assert!(sn.is_senegal());
        assert_eq!(
            PhoneNumberE164::parse("+33612345678")?.as_str(),
            "+33612345678"
        );
        assert!(PhoneNumberE164::parse("771001002").is_err());
        assert!(PhoneNumberE164::parse("+221991001002").is_err());
        assert!(PhoneNumberE164::parse("+22177100").is_err());
        assert!(PhoneNumberE164::parse("+0123456789").is_err());

        // Validation AlertRule
        let now = utc(2026, 12, 7, 10, 0);
        let mut rule = AlertRule {
            id: AlertRuleId::new(),
            rule_type: AlertRuleType::LowStock,
            product_id: Some(pid),
            category_id: None,
            warehouse_id: Some(wid),
            min_threshold: Some(Quantity::from_units(10)?),
            expiry_threshold: None,
            channels: vec![AlertChannel::Email, AlertChannel::Sms],
            recipient_roles: vec![Role::Admin, Role::StockManager],
            recipient_user_ids: Vec::new(),
            is_active: true,
            created_at: now,
            updated_at: now,
        };
        rule.validate()?;

        // Interdit Seller dans recipient_roles
        rule.recipient_roles.push(Role::Seller);
        assert!(rule.validate().is_err());
        rule.recipient_roles.pop();

        // Interdit product_id ET category_id simultanément
        rule.category_id = Some(CategoryId::new());
        assert!(rule.validate().is_err());

        // Backoff exponentiel + jitter
        assert_eq!(compute_retry_delay_seconds(1, 30, 3600, 0), 30);
        assert_eq!(compute_retry_delay_seconds(2, 30, 3600, 0), 60);
        assert_eq!(compute_retry_delay_seconds(3, 30, 3600, 0), 120);
        assert_eq!(compute_retry_delay_seconds(10, 30, 3600, 0), 3600);
        assert_eq!(compute_retry_delay_seconds(2, 30, 3600, 2000), 72);
        assert_eq!(compute_retry_delay_seconds(2, 30, 3600, -2000), 48);

        // Échappement HTML + formatage quantité/messages
        assert_eq!(
            escape_html(r#"<script>alert("x" & 'y')</script>"#),
            "&lt;script&gt;alert(&quot;x&quot; &amp; &#x27;y&#x27;)&lt;/script&gt;"
        );
        assert_eq!(format_quantity_millis_fr(5_000), "5");
        assert_eq!(format_quantity_millis_fr(2_500), "2,5");
        let msg = format_stock_alert_message(
            AlertType::OutOfStock,
            "CIM-50",
            "Ciment 50kg",
            "Boucotte",
            0,
            5_000,
        );
        assert!(msg.contains("Rupture") && !msg.contains("CUMP"));
        let exp_msg = format_expiry_alert_message(
            AlertType::ExpiryJ7,
            "PAR-500",
            "Paracétamol",
            "Boucotte",
            "LOT-1",
            date(2026, 12, 14),
            7,
        );
        assert!(exp_msg.contains("J-7") && exp_msg.contains("LOT-1"));
        Ok(())
    }

    #[test]
    fn roundtrip_parsing_of_alert_enums() -> Result<(), DomainError> {
        for t in AlertType::ALL {
            assert_eq!(AlertType::from_str(t.as_str())?, t);
            assert_ne!(t.label_fr(), "");
        }
        assert!(AlertType::from_str("bogus").is_err());
        assert_eq!(
            AlertRuleType::from_str("low_stock")?,
            AlertRuleType::LowStock
        );
        assert_eq!(AlertRuleType::from_str("expiry")?, AlertRuleType::Expiry);
        assert!(AlertRuleType::from_str("x").is_err());
        assert_eq!(AlertSeverity::from_str("warning")?, AlertSeverity::Warning);
        assert_eq!(
            AlertSeverity::from_str("critical")?,
            AlertSeverity::Critical
        );
        assert!(AlertSeverity::from_str("x").is_err());
        assert_eq!(AlertChannel::from_str("email")?, AlertChannel::Email);
        assert_eq!(AlertChannel::from_str("sms")?, AlertChannel::Sms);
        assert_eq!(AlertChannel::from_str("in_app")?, AlertChannel::InApp);
        assert!(AlertChannel::from_str("push").is_err());
        assert_eq!(
            NotificationStatus::from_str("pending")?,
            NotificationStatus::Pending
        );
        assert_eq!(
            NotificationStatus::from_str("processing")?,
            NotificationStatus::Processing
        );
        assert_eq!(
            NotificationStatus::from_str("sent")?,
            NotificationStatus::Sent
        );
        assert_eq!(
            NotificationStatus::from_str("failed")?,
            NotificationStatus::Failed
        );
        assert!(NotificationStatus::from_str("x").is_err());
        Ok(())
    }
}
