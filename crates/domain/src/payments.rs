//! Modèle métier pur du sous-domaine **Paiements fournisseurs Wave** (`SunuStock` — P13).
//!
//! Sources de vérité : `docs/domain-model.md` (`RG-01`, `RG-14`, `RG-20`, `RG-21`),
//! `docs/permissions-matrix.md`, `docs/adr/0004-gestion-concurrence-stock.md`.
//! Zéro dépendance I/O, HTTP ou base de données. Arithmétique entière exacte (centimes de FCFA).

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

use crate::{
    DomainError, Money, PhoneNumber, PurchaseOrderId, PurchaseOrderStatus, SupplierId, UserId,
};

/// Longueur minimale d'un motif métier de litige ou de régularisation.
pub const MIN_PAYMENT_REASON_LEN: usize = 5;

/// Longueur maximale d'un motif métier de litige ou de régularisation.
pub const MAX_PAYMENT_REASON_LEN: usize = 1_000;

/// Longueur maximale d'une référence passerelle Wave (`supplier_payments.wave_reference`).
pub const MAX_PAYMENT_REFERENCE_LEN: usize = 120;

/// Fenêtre de surveillance anti-fraude après modification de `suppliers.wave_phone` (24 heures).
pub const RECENT_WAVE_PHONE_CHANGE_WINDOW_HOURS: i64 = 24;

/// Identifiant fortement typé d'un règlement fournisseur (`UUIDv7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PaymentId(Uuid);

impl PaymentId {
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

    /// Extrait l'`Uuid` sous-jacent.
    #[must_use]
    pub const fn as_uuid(self) -> Uuid {
        self.0
    }
}

impl Default for PaymentId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for PaymentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Clé d'idempotence UUID obligatoire à l'initiation d'un règlement (`RG-21`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PaymentIdempotencyKey(Uuid);

impl PaymentIdempotencyKey {
    /// Génère une nouvelle clé d'idempotence `UUIDv7`.
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }

    /// Encapsule un `Uuid` existant.
    #[must_use]
    pub const fn from_uuid(id: Uuid) -> Self {
        Self(id)
    }

    /// Parse une chaîne UUID stricte (depuis l'en-tête HTTP `Idempotency-Key`).
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        let uuid = Uuid::parse_str(trimmed)
            .map_err(|_| DomainError::InvalidPaymentIdempotencyKey(raw.to_owned()))?;
        if uuid.is_nil() {
            return Err(DomainError::InvalidPaymentIdempotencyKey(raw.to_owned()));
        }
        Ok(Self(uuid))
    }

    /// Retourne l'`Uuid` sous-jacent.
    #[must_use]
    pub const fn as_uuid(self) -> Uuid {
        self.0
    }
}

impl Default for PaymentIdempotencyKey {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for PaymentIdempotencyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Montant strictement positif d'un règlement fournisseur en centimes de FCFA (`RG-01`).
///
/// Wave XOF traite uniquement des entiers FCFA : le montant en centimes doit être `> 0`
/// et multiple exact de `100` (`1 FCFA = 100 centimes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PaymentAmount(i64);

impl PaymentAmount {
    /// Construit un montant de règlement en centimes de FCFA (strictement positif et multiple de 100).
    pub fn from_centimes(centimes: i64) -> Result<Self, DomainError> {
        if centimes <= 0 {
            return Err(DomainError::NonPositivePaymentAmount(centimes));
        }
        if centimes % 100 != 0 {
            return Err(DomainError::NonIntegerFcfaPaymentAmount(centimes));
        }
        Ok(Self(centimes))
    }

    /// Construit un montant de règlement à partir d'un entier FCFA strictement positif.
    pub fn from_fcfa(fcfa: i64) -> Result<Self, DomainError> {
        if fcfa <= 0 {
            return Err(DomainError::NonPositivePaymentAmount(fcfa));
        }
        let centimes = fcfa
            .checked_mul(100)
            .ok_or(DomainError::ArithmeticOverflow)?;
        Ok(Self(centimes))
    }

    /// Retourne la valeur exacte en centimes de FCFA.
    #[must_use]
    pub const fn centimes(self) -> i64 {
        self.0
    }

    /// Retourne la valeur exacte en FCFA entiers.
    #[must_use]
    pub const fn fcfa(self) -> i64 {
        self.0 / 100
    }

    /// Formate le montant au format chaîne entier FCFA attendu par Wave (`receive_amount`).
    #[must_use]
    pub fn to_wave_receive_amount(self) -> String {
        self.fcfa().to_string()
    }

    /// Convertit en [`Money`] domaine.
    pub fn as_money(self) -> Result<Money, DomainError> {
        Money::from_centimes(self.0)
    }
}

/// Les 3 états métier canoniques d'un règlement fournisseur (`docs/domain-model.md`, `RG-20`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentStatus {
    /// `en_attente` : règlement initié en attente de confirmation ou échoué côté passerelle.
    Pending,
    /// `payé` : décaissement confirmé par Wave ou régularisé en faveur du fournisseur.
    Paid,
    /// `litige` : incident ouvert en arbitrage ou clôturé en remboursement / annulation.
    Dispute,
}

impl PaymentStatus {
    /// Identifiant SQL/API canonique (`pending`, `paid`, `dispute`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Paid => "paid",
            Self::Dispute => "dispute",
        }
    }

    /// Libellé métier français canonique (`docs/domain-model.md`).
    #[must_use]
    pub const fn label_fr(self) -> &'static str {
        match self {
            Self::Pending => "en_attente",
            Self::Paid => "payé",
            Self::Dispute => "litige",
        }
    }
}

impl fmt::Display for PaymentStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PaymentStatus {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pending" | "en_attente" => Ok(Self::Pending),
            "paid" | "payé" | "paye" => Ok(Self::Paid),
            "dispute" | "litige" => Ok(Self::Dispute),
            other => Err(DomainError::InvalidPaymentStatus(other.to_owned())),
        }
    }
}

/// Sous-état opérationnel précis couplé aux 3 états métier (`supplier_payments.sub_status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentSubStatus {
    /// Règlement initié auprès de la passerelle, en attente de confirmation asynchrone.
    Initiated,
    /// Décaissement confirmé par webhook Wave signé ou réconciliation.
    Succeeded,
    /// Échec définitif côté passerelle (ne consomme plus le solde du BC).
    Failed,
    /// Litige ouvert par l'Administrateur (bloque le passage du BC à `settled`).
    DisputeOpened,
    /// Litige résolu en faveur du fournisseur : règlement considéré `payé`.
    ResolvedSupplier,
    /// Litige clôturé en remboursement / annulation : ne compte plus comme payé et libère le solde.
    RefundedCancelled,
}

impl PaymentSubStatus {
    /// Identifiant SQL/API canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Initiated => "initiated",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::DisputeOpened => "dispute_opened",
            Self::ResolvedSupplier => "resolved_supplier",
            Self::RefundedCancelled => "refunded_cancelled",
        }
    }

    /// État métier canonique (`en_attente`, `payé`, `litige`) correspondant à ce sous-état.
    #[must_use]
    pub const fn business_status(self) -> PaymentStatus {
        match self {
            Self::Initiated | Self::Failed => PaymentStatus::Pending,
            Self::Succeeded | Self::ResolvedSupplier => PaymentStatus::Paid,
            Self::DisputeOpened | Self::RefundedCancelled => PaymentStatus::Dispute,
        }
    }

    /// Libellé d'affichage français explicite (Amendement 3 : libellé clair pour `refunded_cancelled`).
    #[must_use]
    pub const fn label_fr(self) -> &'static str {
        match self {
            Self::Initiated => "En attente (initié)",
            Self::Succeeded => "Payé (confirmé)",
            Self::Failed => "En attente (échec passerelle)",
            Self::DisputeOpened => "Litige ouvert",
            Self::ResolvedSupplier => "Payé (régularisé après litige)",
            Self::RefundedCancelled => "Remboursé / Annulé (litige)",
        }
    }

    /// Indique si le sous-état est terminal pour cette ligne de paiement.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Failed | Self::RefundedCancelled)
    }
}

impl fmt::Display for PaymentSubStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PaymentSubStatus {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "initiated" => Ok(Self::Initiated),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "dispute_opened" => Ok(Self::DisputeOpened),
            "resolved_supplier" => Ok(Self::ResolvedSupplier),
            "refunded_cancelled" => Ok(Self::RefundedCancelled),
            other => Err(DomainError::InvalidPaymentSubStatus(other.to_owned())),
        }
    }
}

/// Issue d'arbitrage d'un litige de règlement (`POST /payments/{id}/resolve-dispute`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisputeResolutionOutcome {
    /// Confirmation / régularisation du paiement en faveur du fournisseur (`paid` / `resolved_supplier`).
    PaySupplier,
    /// Remboursement ou annulation du paiement en litige (`dispute` / `refunded_cancelled`).
    RefundCancel,
}

impl DisputeResolutionOutcome {
    /// Représentation canonique API.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PaySupplier => "pay_supplier",
            Self::RefundCancel => "refund_cancel",
        }
    }
}

impl fmt::Display for DisputeResolutionOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DisputeResolutionOutcome {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pay_supplier" => Ok(Self::PaySupplier),
            "refund_cancel" => Ok(Self::RefundCancel),
            other => Err(DomainError::InvalidDisputeResolution(other.to_owned())),
        }
    }
}

/// Référence passerelle Wave validée (`1..=120` caractères imprimables sans contrôle).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PaymentReference(String);

impl PaymentReference {
    /// Valide et normalise une référence passerelle Wave.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        let len = trimmed.chars().count();
        if trimmed.is_empty()
            || len > MAX_PAYMENT_REFERENCE_LEN
            || trimmed.chars().any(char::is_control)
        {
            return Err(DomainError::InvalidPaymentReference(raw.to_owned()));
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Retourne la chaîne validée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PaymentReference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Motif métier validé d'ouverture ou de résolution de litige (`5..=1000` caractères).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DisputeReason(String);

impl DisputeReason {
    /// Valide et nettoie (trim) un motif de litige ou de régularisation.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        let len = trimmed.chars().count();
        if len < MIN_PAYMENT_REASON_LEN {
            return Err(DomainError::ReasonTooShort {
                min_len: MIN_PAYMENT_REASON_LEN,
            });
        }
        if len > MAX_PAYMENT_REASON_LEN {
            return Err(DomainError::InvalidDisputeReason(format!(
                "le motif ne doit pas dépasser {MAX_PAYMENT_REASON_LEN} caractères"
            )));
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Retourne le texte nettoyé.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DisputeReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Numéro Mobile Money Wave Sénégal validé au format E.164 (`+2217[05678][0-9]{7}`).
///
/// Provient **exclusivement** de la fiche fournisseur (`suppliers.wave_phone`, Amendement 4).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WavePhoneNumber(String);

impl WavePhoneNumber {
    /// Valide et normalise un numéro Mobile Money Sénégal (`+221` + `70|75|76|77|78` + 7 chiffres).
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let cleaned: String = raw
            .trim()
            .chars()
            .filter(|c| !matches!(c, ' ' | '-' | '.'))
            .collect();
        let bytes = cleaned.as_bytes();
        // Exactement 13 octets ASCII : "+221" (4) + "7[05678]" (2) + 7 chiffres
        let valid = bytes.len() == 13
            && bytes.starts_with(b"+2217")
            && matches!(bytes[5], b'0' | b'5' | b'6' | b'7' | b'8')
            && bytes[6..].iter().all(u8::is_ascii_digit);

        if !valid {
            return Err(DomainError::InvalidWavePhoneNumber(raw.to_owned()));
        }
        Ok(Self(cleaned))
    }

    /// Extrait et valide le numéro Wave configuré sur la fiche fournisseur.
    pub fn from_supplier_wave_phone(phone: Option<&PhoneNumber>) -> Result<Self, DomainError> {
        let Some(p) = phone else {
            return Err(DomainError::MissingSupplierWavePhone);
        };
        Self::parse(p.as_str())
    }

    /// Retourne le numéro E.164 normalisé.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WavePhoneNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Machine à états stricte d'un règlement fournisseur couplant `(PaymentStatus, PaymentSubStatus)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PaymentState {
    status: PaymentStatus,
    sub_status: PaymentSubStatus,
}

impl PaymentState {
    /// État initial d'un règlement fraîchement initié (`en_attente` / `initiated`).
    #[must_use]
    pub const fn new_initiated() -> Self {
        Self {
            status: PaymentStatus::Pending,
            sub_status: PaymentSubStatus::Initiated,
        }
    }

    /// Reconstruit un état valide depuis la base en vérifiant la cohérence `(status, sub_status)`.
    pub const fn from_parts(
        status: PaymentStatus,
        sub_status: PaymentSubStatus,
    ) -> Result<Self, DomainError> {
        if !matches!(
            (status, sub_status),
            (
                PaymentStatus::Pending,
                PaymentSubStatus::Initiated | PaymentSubStatus::Failed
            ) | (
                PaymentStatus::Paid,
                PaymentSubStatus::Succeeded | PaymentSubStatus::ResolvedSupplier
            ) | (
                PaymentStatus::Dispute,
                PaymentSubStatus::DisputeOpened | PaymentSubStatus::RefundedCancelled
            )
        ) {
            return Err(DomainError::InconsistentPaymentState { status, sub_status });
        }
        Ok(Self { status, sub_status })
    }

    /// Retourne l'état métier canonique (`en_attente`, `payé`, `litige`).
    #[must_use]
    pub const fn status(self) -> PaymentStatus {
        self.status
    }

    /// Retourne le sous-état opérationnel précis.
    #[must_use]
    pub const fn sub_status(self) -> PaymentSubStatus {
        self.sub_status
    }

    /// Transition `(pending, initiated) -> (paid, succeeded)` suite à confirmation Wave.
    pub const fn confirm(self) -> Result<Self, DomainError> {
        match (self.status, self.sub_status) {
            (PaymentStatus::Pending, PaymentSubStatus::Initiated) => Ok(Self {
                status: PaymentStatus::Paid,
                sub_status: PaymentSubStatus::Succeeded,
            }),
            _ => Err(DomainError::InvalidPaymentTransition {
                from_status: self.status,
                from_sub_status: self.sub_status,
                to_status: PaymentStatus::Paid,
                to_sub_status: PaymentSubStatus::Succeeded,
            }),
        }
    }

    /// Transition `(pending, initiated) -> (pending, failed)` suite à rejet définitif passerelle.
    pub const fn fail(self) -> Result<Self, DomainError> {
        match (self.status, self.sub_status) {
            (PaymentStatus::Pending, PaymentSubStatus::Initiated) => Ok(Self {
                status: PaymentStatus::Pending,
                sub_status: PaymentSubStatus::Failed,
            }),
            _ => Err(DomainError::InvalidPaymentTransition {
                from_status: self.status,
                from_sub_status: self.sub_status,
                to_status: PaymentStatus::Pending,
                to_sub_status: PaymentSubStatus::Failed,
            }),
        }
    }

    /// Transition vers `(dispute, dispute_opened)`.
    ///
    /// **Amendement 9** : l'ouverture d'un litige est **interdite** une fois le bon de commande
    /// soldé (`PurchaseOrderStatus::Settled`), état comptable terminal verrouillé (`RG-14`).
    pub const fn open_dispute(self, po_status: PurchaseOrderStatus) -> Result<Self, DomainError> {
        if matches!(po_status, PurchaseOrderStatus::Settled) {
            return Err(DomainError::DisputeForbiddenOnSettledPurchaseOrder);
        }
        match (self.status, self.sub_status) {
            (PaymentStatus::Pending, PaymentSubStatus::Initiated)
            | (
                PaymentStatus::Paid,
                PaymentSubStatus::Succeeded | PaymentSubStatus::ResolvedSupplier,
            ) => Ok(Self {
                status: PaymentStatus::Dispute,
                sub_status: PaymentSubStatus::DisputeOpened,
            }),
            _ => Err(DomainError::InvalidPaymentTransition {
                from_status: self.status,
                from_sub_status: self.sub_status,
                to_status: PaymentStatus::Dispute,
                to_sub_status: PaymentSubStatus::DisputeOpened,
            }),
        }
    }

    /// Résolution d'un litige ouvert (`dispute_opened` -> `resolved_supplier` ou `refunded_cancelled`).
    pub const fn resolve_dispute(
        self,
        outcome: DisputeResolutionOutcome,
    ) -> Result<Self, DomainError> {
        let (target_status, target_sub) = match outcome {
            DisputeResolutionOutcome::PaySupplier => {
                (PaymentStatus::Paid, PaymentSubStatus::ResolvedSupplier)
            }
            DisputeResolutionOutcome::RefundCancel => {
                (PaymentStatus::Dispute, PaymentSubStatus::RefundedCancelled)
            }
        };

        match (self.status, self.sub_status) {
            (PaymentStatus::Dispute, PaymentSubStatus::DisputeOpened) => Ok(Self {
                status: target_status,
                sub_status: target_sub,
            }),
            _ => Err(DomainError::InvalidPaymentTransition {
                from_status: self.status,
                from_sub_status: self.sub_status,
                to_status: target_status,
                to_sub_status: target_sub,
            }),
        }
    }

    /// Indique si ce règlement compte dans le total payé du bon de commande.
    #[must_use]
    pub const fn counts_as_paid(self) -> bool {
        matches!(self.status, PaymentStatus::Paid)
    }

    /// Indique si ce règlement consomme encore la capacité de paiement du bon de commande.
    ///
    /// Les paiements `failed` et `refunded_cancelled` libèrent leur montant.
    #[must_use]
    pub const fn counts_as_engaged(self) -> bool {
        !matches!(
            self.sub_status,
            PaymentSubStatus::Failed | PaymentSubStatus::RefundedCancelled
        )
    }

    /// Indique si ce règlement empêche le passage du bon de commande au statut `settled`.
    #[must_use]
    pub const fn blocks_settlement(self) -> bool {
        matches!(
            self.sub_status,
            PaymentSubStatus::Initiated | PaymentSubStatus::DisputeOpened
        )
    }
}

/// Vue synthétique d'une ligne de paiement pour le calcul pur du grand livre d'un BC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaymentLedgerItem {
    pub amount_centimes: i64,
    pub status: PaymentStatus,
    pub sub_status: PaymentSubStatus,
}

/// Synthèse financière pure des règlements d'un bon de commande (`RG-20`, paiements partiels).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PurchaseOrderPaymentSummary {
    /// Total TTC du bon de commande en centimes de FCFA.
    pub order_total_centimes: i64,
    /// Cumul des règlements confirmés (`paid` : `succeeded` + `resolved_supplier`).
    pub paid_centimes: i64,
    /// Cumul des règlements initiés en cours (`pending` + `initiated`).
    pub pending_centimes: i64,
    /// Cumul des règlements en litige ouvert (`dispute` + `dispute_opened`).
    pub open_dispute_centimes: i64,
    /// Montant total engagé (`paid + pending + open_dispute`, hors `failed` et `refunded_cancelled`).
    pub engaged_centimes: i64,
    /// Reste à payer confirmé (`max(0, order_total - paid)`).
    pub remaining_due_centimes: i64,
    /// Capacité maximale encore initiable (`max(0, order_total - engaged)`).
    pub remaining_initiatable_centimes: i64,
    /// Présence d'au moins un paiement en attente de confirmation passerelle (`initiated`).
    pub has_pending_initiated: bool,
    /// Présence d'au moins un litige ouvert (`dispute_opened`).
    pub has_open_dispute: bool,
    /// Indique si le BC remplit l'ensemble des conditions pour passer à `settled`.
    pub is_fully_settled_for_po: bool,
}

impl PurchaseOrderPaymentSummary {
    /// Calcule de façon déterministe et sans flottant le bilan de règlement d'un BC.
    pub fn compute(
        order_total_centimes: i64,
        items: &[PaymentLedgerItem],
    ) -> Result<Self, DomainError> {
        if order_total_centimes < 0 {
            return Err(DomainError::NegativeMoney(order_total_centimes));
        }

        let mut paid: i64 = 0;
        let mut pending: i64 = 0;
        let mut open_dispute: i64 = 0;
        let mut has_pending_initiated = false;
        let mut has_open_dispute = false;

        for item in items {
            let state = PaymentState::from_parts(item.status, item.sub_status)?;
            if item.amount_centimes <= 0 {
                return Err(DomainError::NonPositivePaymentAmount(item.amount_centimes));
            }
            match state.sub_status() {
                PaymentSubStatus::Succeeded | PaymentSubStatus::ResolvedSupplier => {
                    paid = paid
                        .checked_add(item.amount_centimes)
                        .ok_or(DomainError::ArithmeticOverflow)?;
                }
                PaymentSubStatus::Initiated => {
                    pending = pending
                        .checked_add(item.amount_centimes)
                        .ok_or(DomainError::ArithmeticOverflow)?;
                    has_pending_initiated = true;
                }
                PaymentSubStatus::DisputeOpened => {
                    open_dispute = open_dispute
                        .checked_add(item.amount_centimes)
                        .ok_or(DomainError::ArithmeticOverflow)?;
                    has_open_dispute = true;
                }
                PaymentSubStatus::Failed | PaymentSubStatus::RefundedCancelled => {
                    // Montant libéré : ne compte ni comme payé ni comme engagé.
                }
            }
        }

        let engaged = paid
            .checked_add(pending)
            .and_then(|v| v.checked_add(open_dispute))
            .ok_or(DomainError::ArithmeticOverflow)?;

        let remaining_due = order_total_centimes.saturating_sub(paid).max(0);
        let remaining_initiatable = order_total_centimes.saturating_sub(engaged).max(0);
        let is_fully_settled_for_po = order_total_centimes > 0
            && paid == order_total_centimes
            && !has_pending_initiated
            && !has_open_dispute;

        Ok(Self {
            order_total_centimes,
            paid_centimes: paid,
            pending_centimes: pending,
            open_dispute_centimes: open_dispute,
            engaged_centimes: engaged,
            remaining_due_centimes: remaining_due,
            remaining_initiatable_centimes: remaining_initiatable,
            has_pending_initiated,
            has_open_dispute,
            is_fully_settled_for_po,
        })
    }
}

/// Vérifie qu'un bon de commande est dans un état éligible au règlement (`received` uniquement — `RG-20`).
pub const fn ensure_po_payable(po_status: PurchaseOrderStatus) -> Result<(), DomainError> {
    if matches!(po_status, PurchaseOrderStatus::Received) {
        Ok(())
    } else {
        Err(DomainError::PurchaseOrderNotPayable(po_status))
    }
}

/// Vérifie l'ensemble des règles métier avant d'initier un nouveau règlement sur un BC (`RG-20`).
pub fn ensure_can_initiate_payment(
    po_status: PurchaseOrderStatus,
    summary: &PurchaseOrderPaymentSummary,
    amount: PaymentAmount,
) -> Result<(), DomainError> {
    ensure_po_payable(po_status)?;
    if summary.has_open_dispute {
        return Err(DomainError::PurchaseOrderHasOpenDispute);
    }
    let projected = summary
        .engaged_centimes
        .checked_add(amount.centimes())
        .ok_or(DomainError::ArithmeticOverflow)?;
    if projected > summary.order_total_centimes {
        return Err(DomainError::PaymentAmountExceedsPurchaseOrder {
            requested_centimes: amount.centimes(),
            remaining_centimes: summary.remaining_initiatable_centimes,
            order_total_centimes: summary.order_total_centimes,
        });
    }
    Ok(())
}

/// Vérifie que les règlements d'un BC autorisent son passage terminal à `settled` (`RG-20`).
pub const fn ensure_po_ready_for_settlement(
    summary: &PurchaseOrderPaymentSummary,
) -> Result<(), DomainError> {
    if summary.has_open_dispute {
        return Err(DomainError::PurchaseOrderHasOpenDispute);
    }
    if summary.has_pending_initiated {
        return Err(DomainError::PaymentPendingBlocksSettlement);
    }
    if summary.order_total_centimes <= 0 || summary.paid_centimes != summary.order_total_centimes {
        return Err(DomainError::PaymentNotSettled);
    }
    Ok(())
}

/// Détermine si le numéro Wave du fournisseur a été modifié il y a moins de 24 h (Amendement 4).
#[must_use]
pub fn is_recent_wave_phone_change(changed_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    changed_at.is_some_and(|at| {
        now >= at && (now - at) < Duration::hours(RECENT_WAVE_PHONE_CHANGE_WINDOW_HOURS)
    })
}

/// Entité domaine complète d'un règlement fournisseur (`supplier_payments`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierPayment {
    pub id: PaymentId,
    pub purchase_order_id: PurchaseOrderId,
    pub supplier_id: SupplierId,
    pub amount: PaymentAmount,
    pub state: PaymentState,
    pub recipient_phone: String,
    pub wave_reference: Option<PaymentReference>,
    pub wave_checkout_url: Option<String>,
    pub idempotency_key: PaymentIdempotencyKey,
    pub dispute_reason: Option<String>,
    pub failure_reason: Option<String>,
    pub resolution_reason: Option<String>,
    pub version: i64,
    pub gateway_attempt_locked_until: Option<DateTime<Utc>>,
    pub initiated_by: UserId,
    pub initiated_at: DateTime<Utc>,
    pub settled_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

impl SupplierPayment {
    /// Convertit en ligne synthétique pour le calcul du grand livre d'un BC.
    #[must_use]
    pub const fn to_ledger_item(&self) -> PaymentLedgerItem {
        PaymentLedgerItem {
            amount_centimes: self.amount.centimes(),
            status: self.state.status(),
            sub_status: self.state.sub_status(),
        }
    }
}

/// Entrée de l'historique des transitions d'un règlement (`payment_status_history`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentStatusHistoryEntry {
    pub id: Uuid,
    pub payment_id: PaymentId,
    pub from_status: Option<PaymentStatus>,
    pub to_status: PaymentStatus,
    pub from_sub_status: Option<PaymentSubStatus>,
    pub to_sub_status: PaymentSubStatus,
    pub changed_by: Option<UserId>,
    pub reason: Option<String>,
    pub metadata: Option<Value>,
    pub changed_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn payment_amount_enforces_positive_integer_fcfa() -> Result<(), DomainError> {
        let amt = PaymentAmount::from_centimes(48_380_000)?;
        assert_eq!(amt.centimes(), 48_380_000);
        assert_eq!(amt.fcfa(), 483_800);
        assert_eq!(amt.to_wave_receive_amount(), "483800");
        assert_eq!(amt.as_money()?.centimes(), 48_380_000);

        assert_eq!(PaymentAmount::from_fcfa(10_000)?.centimes(), 1_000_000);

        assert!(matches!(
            PaymentAmount::from_centimes(0),
            Err(DomainError::NonPositivePaymentAmount(0))
        ));
        assert!(matches!(
            PaymentAmount::from_centimes(-100),
            Err(DomainError::NonPositivePaymentAmount(-100))
        ));
        assert!(matches!(
            PaymentAmount::from_centimes(150),
            Err(DomainError::NonIntegerFcfaPaymentAmount(150))
        ));
        assert!(matches!(
            PaymentAmount::from_fcfa(0),
            Err(DomainError::NonPositivePaymentAmount(0))
        ));
        assert!(matches!(
            PaymentAmount::from_fcfa(i64::MAX),
            Err(DomainError::ArithmeticOverflow)
        ));
        Ok(())
    }

    #[test]
    fn wave_phone_number_validates_strict_senegal_mobile_e164() -> Result<(), DomainError> {
        for valid in [
            "+221775101001",
            "+221 78 123-45.67",
            "+221761112233",
            "+221701234567",
            "+221751234567",
        ] {
            let parsed = WavePhoneNumber::parse(valid)?;
            assert!(parsed.as_str().starts_with("+2217"));
            assert_eq!(parsed.as_str().len(), 13);
        }

        for invalid in [
            "",
            "+221338201122", // fixe Dakar
            "+221711234567", // préfixe mobile inexistant
            "775101001",     // sans +221
            "+33612345678",  // hors Sénégal
            "+22177510100",  // trop court
            "+2217751010019",
            "+22177510100A",
        ] {
            assert!(
                WavePhoneNumber::parse(invalid).is_err(),
                "Numéro Wave invalide accepté: {invalid}"
            );
        }

        assert!(matches!(
            WavePhoneNumber::from_supplier_wave_phone(None),
            Err(DomainError::MissingSupplierWavePhone)
        ));
        let sup_phone = PhoneNumber::parse("+221 77 510 10 01")?;
        assert_eq!(
            WavePhoneNumber::from_supplier_wave_phone(Some(&sup_phone))?.as_str(),
            "+221775101001"
        );
        Ok(())
    }

    #[test]
    fn payment_state_machine_enforces_every_legal_and_illegal_transition() -> Result<(), DomainError>
    {
        let init = PaymentState::new_initiated();
        assert_eq!(init.status(), PaymentStatus::Pending);
        assert_eq!(init.sub_status(), PaymentSubStatus::Initiated);
        assert_eq!(init.status().label_fr(), "en_attente");
        assert!(init.counts_as_engaged());
        assert!(!init.counts_as_paid());
        assert!(init.blocks_settlement());

        // initiated -> succeeded
        let paid = init.confirm()?;
        assert_eq!(paid.status(), PaymentStatus::Paid);
        assert_eq!(paid.sub_status(), PaymentSubStatus::Succeeded);
        assert_eq!(paid.status().label_fr(), "payé");
        assert!(paid.counts_as_paid());
        assert!(!paid.blocks_settlement());
        // double confirm interdit
        assert!(paid.confirm().is_err());
        // paid -> failed interdit
        assert!(paid.fail().is_err());

        // initiated -> failed (terminal, libère la capacité)
        let failed = init.fail()?;
        assert_eq!(failed.status(), PaymentStatus::Pending);
        assert_eq!(failed.sub_status(), PaymentSubStatus::Failed);
        assert!(failed.sub_status().is_terminal());
        assert!(!failed.counts_as_engaged());
        assert!(!failed.blocks_settlement());
        assert!(failed.confirm().is_err());
        assert!(failed.open_dispute(PurchaseOrderStatus::Received).is_err());

        // paid -> dispute_opened (autorisé sur BC received, interdit sur BC settled — Amendement 9)
        assert!(matches!(
            paid.open_dispute(PurchaseOrderStatus::Settled),
            Err(DomainError::DisputeForbiddenOnSettledPurchaseOrder)
        ));
        let disputed = paid.open_dispute(PurchaseOrderStatus::Received)?;
        assert_eq!(disputed.status(), PaymentStatus::Dispute);
        assert_eq!(disputed.sub_status(), PaymentSubStatus::DisputeOpened);
        assert_eq!(disputed.status().label_fr(), "litige");
        assert!(disputed.blocks_settlement());
        assert!(disputed.confirm().is_err());
        assert!(disputed.fail().is_err());
        assert!(
            disputed
                .open_dispute(PurchaseOrderStatus::Received)
                .is_err()
        );

        // dispute_opened -> resolved_supplier
        let resolved_sup = disputed.resolve_dispute(DisputeResolutionOutcome::PaySupplier)?;
        assert_eq!(resolved_sup.status(), PaymentStatus::Paid);
        assert_eq!(
            resolved_sup.sub_status(),
            PaymentSubStatus::ResolvedSupplier
        );
        assert!(resolved_sup.counts_as_paid());
        assert!(!resolved_sup.blocks_settlement());
        // re-litige autorisé tant que BC non soldé, interdit si soldé
        assert!(
            resolved_sup
                .open_dispute(PurchaseOrderStatus::Received)
                .is_ok()
        );
        assert!(matches!(
            resolved_sup.open_dispute(PurchaseOrderStatus::Settled),
            Err(DomainError::DisputeForbiddenOnSettledPurchaseOrder)
        ));

        // dispute_opened -> refunded_cancelled (libère le solde, libellé explicite)
        let refunded = disputed.resolve_dispute(DisputeResolutionOutcome::RefundCancel)?;
        assert_eq!(refunded.status(), PaymentStatus::Dispute);
        assert_eq!(refunded.sub_status(), PaymentSubStatus::RefundedCancelled);
        assert_eq!(
            refunded.sub_status().label_fr(),
            "Remboursé / Annulé (litige)"
        );
        assert!(refunded.sub_status().is_terminal());
        assert!(!refunded.counts_as_paid());
        assert!(!refunded.counts_as_engaged());
        assert!(!refunded.blocks_settlement());
        assert!(
            refunded
                .resolve_dispute(DisputeResolutionOutcome::PaySupplier)
                .is_err()
        );

        // Combinaison (status, sub_status) incohérente refusée
        assert!(matches!(
            PaymentState::from_parts(PaymentStatus::Paid, PaymentSubStatus::Initiated),
            Err(DomainError::InconsistentPaymentState { .. })
        ));
        assert!(matches!(
            PaymentState::from_parts(PaymentStatus::Pending, PaymentSubStatus::RefundedCancelled),
            Err(DomainError::InconsistentPaymentState { .. })
        ));

        Ok(())
    }

    #[test]
    fn ledger_summary_handles_partial_payments_failures_refunds_and_settlement()
    -> Result<(), DomainError> {
        let total = 10_000_000; // 100 000 FCFA

        // 1. Paiement partiel 40 % payé + un échec 60 % (libéré) + un remboursé 20 % (libéré)
        let items = vec![
            PaymentLedgerItem {
                amount_centimes: 4_000_000,
                status: PaymentStatus::Paid,
                sub_status: PaymentSubStatus::Succeeded,
            },
            PaymentLedgerItem {
                amount_centimes: 6_000_000,
                status: PaymentStatus::Pending,
                sub_status: PaymentSubStatus::Failed,
            },
            PaymentLedgerItem {
                amount_centimes: 2_000_000,
                status: PaymentStatus::Dispute,
                sub_status: PaymentSubStatus::RefundedCancelled,
            },
        ];
        let summary = PurchaseOrderPaymentSummary::compute(total, &items)?;
        assert_eq!(summary.paid_centimes, 4_000_000);
        assert_eq!(summary.engaged_centimes, 4_000_000);
        assert_eq!(summary.remaining_due_centimes, 6_000_000);
        assert_eq!(summary.remaining_initiatable_centimes, 6_000_000);
        assert!(!summary.is_fully_settled_for_po);

        // 60 % restants autorisés, 60 % + 100 FCFA refusé
        ensure_can_initiate_payment(
            PurchaseOrderStatus::Received,
            &summary,
            PaymentAmount::from_centimes(6_000_000)?,
        )?;
        assert!(matches!(
            ensure_can_initiate_payment(
                PurchaseOrderStatus::Received,
                &summary,
                PaymentAmount::from_centimes(6_010_000)?,
            ),
            Err(DomainError::PaymentAmountExceedsPurchaseOrder {
                requested_centimes: 6_010_000,
                remaining_centimes: 6_000_000,
                order_total_centimes: 10_000_000,
            })
        ));
        assert!(matches!(
            ensure_po_ready_for_settlement(&summary),
            Err(DomainError::PaymentNotSettled)
        ));

        // 2. BC non `received` refusé
        for non_payable in [
            PurchaseOrderStatus::Draft,
            PurchaseOrderStatus::Validated,
            PurchaseOrderStatus::PartiallyReceived,
            PurchaseOrderStatus::Settled,
            PurchaseOrderStatus::Cancelled,
        ] {
            assert!(matches!(
                ensure_can_initiate_payment(
                    non_payable,
                    &summary,
                    PaymentAmount::from_centimes(100_000)?,
                ),
                Err(DomainError::PurchaseOrderNotPayable(_))
            ));
        }

        // 3. Complément 60 % payé via resolved_supplier -> prêt pour `/settle`
        let full_items = vec![
            PaymentLedgerItem {
                amount_centimes: 4_000_000,
                status: PaymentStatus::Paid,
                sub_status: PaymentSubStatus::Succeeded,
            },
            PaymentLedgerItem {
                amount_centimes: 6_000_000,
                status: PaymentStatus::Paid,
                sub_status: PaymentSubStatus::ResolvedSupplier,
            },
        ];
        let full_summary = PurchaseOrderPaymentSummary::compute(total, &full_items)?;
        assert!(full_summary.is_fully_settled_for_po);
        ensure_po_ready_for_settlement(&full_summary)?;
        Ok(())
    }

    #[test]
    fn ledger_summary_blocks_initiation_and_settlement_when_dispute_or_pending_exists()
    -> Result<(), DomainError> {
        let total = 10_000_000;

        // 1. Un litige ouvert bloque à la fois une nouvelle initiation ET `/settle`
        let dispute_items = vec![PaymentLedgerItem {
            amount_centimes: 4_000_000,
            status: PaymentStatus::Dispute,
            sub_status: PaymentSubStatus::DisputeOpened,
        }];
        let dispute_summary = PurchaseOrderPaymentSummary::compute(total, &dispute_items)?;
        assert!(dispute_summary.has_open_dispute);
        assert!(matches!(
            ensure_can_initiate_payment(
                PurchaseOrderStatus::Received,
                &dispute_summary,
                PaymentAmount::from_centimes(1_000_000)?,
            ),
            Err(DomainError::PurchaseOrderHasOpenDispute)
        ));
        assert!(matches!(
            ensure_po_ready_for_settlement(&dispute_summary),
            Err(DomainError::PurchaseOrderHasOpenDispute)
        ));

        // 2. Un paiement initié bloque `/settle`
        let pending_items = vec![
            PaymentLedgerItem {
                amount_centimes: 10_000_000,
                status: PaymentStatus::Paid,
                sub_status: PaymentSubStatus::Succeeded,
            },
            PaymentLedgerItem {
                amount_centimes: 100_000,
                status: PaymentStatus::Pending,
                sub_status: PaymentSubStatus::Initiated,
            },
        ];
        let pending_summary = PurchaseOrderPaymentSummary::compute(total, &pending_items)?;
        assert!(matches!(
            ensure_po_ready_for_settlement(&pending_summary),
            Err(DomainError::PaymentPendingBlocksSettlement)
        ));

        Ok(())
    }

    #[test]
    fn recent_wave_phone_change_window_is_strictly_less_than_24h() -> Result<(), DomainError> {
        let t0 = Utc
            .with_ymd_and_hms(2026, 12, 8, 10, 0, 0)
            .single()
            .ok_or(DomainError::ArithmeticOverflow)?;
        assert!(!is_recent_wave_phone_change(None, t0));
        assert!(is_recent_wave_phone_change(Some(t0), t0));
        assert!(is_recent_wave_phone_change(
            Some(t0 - Duration::hours(23) - Duration::minutes(59)),
            t0
        ));
        assert!(!is_recent_wave_phone_change(
            Some(t0 - Duration::hours(24)),
            t0
        ));
        assert!(!is_recent_wave_phone_change(
            Some(t0 - Duration::hours(48)),
            t0
        ));
        Ok(())
    }

    #[test]
    fn value_objects_validate_idempotency_reference_and_reason() -> Result<(), DomainError> {
        let key = PaymentIdempotencyKey::parse("01930000-0000-7000-8820-000000000001")?;
        assert_eq!(key.to_string(), "01930000-0000-7000-8820-000000000001");
        assert!(PaymentIdempotencyKey::parse("not-a-uuid").is_err());
        assert!(PaymentIdempotencyKey::parse("00000000-0000-0000-0000-000000000000").is_err());

        assert_eq!(
            PaymentReference::parse("  WAVE-PO-123  ")?.as_str(),
            "WAVE-PO-123"
        );
        assert!(PaymentReference::parse("   ").is_err());
        assert!(PaymentReference::parse("abc\ndef").is_err());

        assert_eq!(
            DisputeReason::parse("  Doublon suspecté  ")?.as_str(),
            "Doublon suspecté"
        );
        assert!(DisputeReason::parse("trop").is_err());

        assert_eq!(
            PaymentStatus::from_str("en_attente")?,
            PaymentStatus::Pending
        );
        assert_eq!(PaymentStatus::from_str("payé")?, PaymentStatus::Paid);
        assert_eq!(PaymentStatus::from_str("litige")?, PaymentStatus::Dispute);
        assert_eq!(
            PaymentSubStatus::from_str("refunded_cancelled")?,
            PaymentSubStatus::RefundedCancelled
        );
        assert_eq!(
            DisputeResolutionOutcome::from_str("pay_supplier")?,
            DisputeResolutionOutcome::PaySupplier
        );
        assert_eq!(
            DisputeResolutionOutcome::from_str("refund_cancel")?,
            DisputeResolutionOutcome::RefundCancel
        );
        Ok(())
    }
}
