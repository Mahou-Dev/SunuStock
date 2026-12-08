//! Modèle métier pur du sous-domaine **Approvisionnement** (`SunuStock`).
//!
//! Sources de vérité : `docs/domain-model.md` (`RG-01`, `RG-02`, `RG-05`, `RG-08`, `RG-10`,
//! `RG-14`, `RG-15`, `RG-20`, `RG-25`) et `docs/uml/state-diagrams.md`.
//! Zéro dépendance I/O, HTTP ou base de données.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

use crate::{
    DomainError, Email, Money, Product, ProductId, Quantity, UserId, VatRate, WarehouseId,
};

/// Alias explicite du taux de TVA applicable aux lignes de commande (`RG-02` : 0 ou 1800 bps).
pub type TaxRate = VatRate;

/// Longueur minimale d'un motif métier (annulation BC, clôture manuelle de reliquat).
pub const MIN_PURCHASING_REASON_LEN: usize = 5;

/// Identifiant fortement typé d'un fournisseur (`UUIDv7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SupplierId(Uuid);

impl SupplierId {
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

impl Default for SupplierId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for SupplierId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Code unique normalisé d'un fournisseur (`2..=32` car., majuscules `[A-Z0-9_-]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SupplierCode(String);

impl SupplierCode {
    pub const MIN_LEN: usize = 2;
    pub const MAX_LEN: usize = 32;

    /// Valide et normalise (trim + majuscules ASCII) un code fournisseur.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let normalized = raw.trim().to_ascii_uppercase();
        if normalized.len() < Self::MIN_LEN
            || normalized.len() > Self::MAX_LEN
            || !normalized
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        {
            return Err(DomainError::InvalidSupplierCode(raw.to_owned()));
        }
        Ok(Self(normalized))
    }

    /// Retourne la chaîne normalisée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SupplierCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Raison sociale validée d'un fournisseur (`2..=160` car.).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SupplierName(String);

impl SupplierName {
    pub const MIN_LEN: usize = 2;
    pub const MAX_LEN: usize = 160;

    /// Valide et nettoie (trim) le nom d'un fournisseur.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        let len = trimmed.chars().count();
        if !(Self::MIN_LEN..=Self::MAX_LEN).contains(&len) {
            return Err(DomainError::InvalidSupplierName(raw.to_owned()));
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Retourne le nom validé.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SupplierName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Numéro de téléphone normalisé (priorité format E.164 Sénégal `+221...`, `6..=20` car.).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PhoneNumber(String);

impl PhoneNumber {
    pub const MIN_LEN: usize = 6;
    pub const MAX_LEN: usize = 20;

    /// Valide et nettoie (supprime espaces et tirets) un numéro de téléphone.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let cleaned: String = raw
            .trim()
            .chars()
            .filter(|c| !matches!(c, ' ' | '-' | '.'))
            .collect();
        let bytes = cleaned.as_bytes();
        let valid_prefix = bytes
            .first()
            .is_some_and(|b| *b == b'+' || b.is_ascii_digit());
        let valid_rest = bytes.iter().skip(1).all(u8::is_ascii_digit);
        let digit_count = bytes.iter().filter(|b| b.is_ascii_digit()).count();

        if cleaned.len() < Self::MIN_LEN
            || cleaned.len() > Self::MAX_LEN
            || digit_count < Self::MIN_LEN
            || !valid_prefix
            || !valid_rest
        {
            return Err(DomainError::InvalidPhoneNumber(raw.to_owned()));
        }
        Ok(Self(cleaned))
    }

    /// Retourne la chaîne normalisée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PhoneNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Décision métier lors d'un `DELETE /suppliers/{id}` (`RG-25`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupplierDeletionMode {
    /// Aucun BC ni paiement historique : suppression physique autorisée.
    Delete,
    /// Historique présent : archivage logique (`is_active = false`, `deleted_at = NOW()`).
    Archive,
}

impl SupplierDeletionMode {
    /// Représentation API canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delete => "deleted",
            Self::Archive => "archived",
        }
    }
}

/// Délai de livraison par défaut d'un fournisseur (en jours).
pub const DEFAULT_SUPPLIER_LEAD_TIME_DAYS: i16 = 7;

/// Délai maximal acceptable de livraison fournisseur (en jours).
pub const MAX_SUPPLIER_LEAD_TIME_DAYS: i16 = 365;

/// Agrégat `Supplier` (fournisseur d'approvisionnement, `US-APP-01`, `RG-25`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supplier {
    pub id: SupplierId,
    pub code: SupplierCode,
    pub name: SupplierName,
    pub contact_name: Option<String>,
    pub phone: PhoneNumber,
    pub email: Option<Email>,
    pub address: Option<String>,
    pub wave_phone: Option<PhoneNumber>,
    pub wave_phone_changed_at: Option<DateTime<Utc>>,
    pub payment_terms_days: i16,
    pub lead_time_days: i16,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

impl Supplier {
    /// Vérifie que le fournisseur est actif (non archivé) avant création d'un bon de commande.
    pub const fn ensure_active(&self) -> Result<(), DomainError> {
        if !self.is_active || self.deleted_at.is_some() {
            return Err(DomainError::InactiveSupplier(self.id));
        }
        Ok(())
    }

    /// Tranche suppression physique vs archivage selon l'existence d'historique (`RG-25`).
    #[must_use]
    pub const fn evaluate_deletion(has_history: bool) -> SupplierDeletionMode {
        if has_history {
            SupplierDeletionMode::Archive
        } else {
            SupplierDeletionMode::Delete
        }
    }
}

/// Numéro de lot validé (`1..=64` car., alphanumérique + `-`/`_`/`/`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BatchNumber(String);

impl BatchNumber {
    pub const MAX_LEN: usize = 64;

    /// Valide et normalise (trim) un numéro de lot.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.len() > Self::MAX_LEN
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/' | b'.'))
        {
            return Err(DomainError::InvalidBatchNumber(raw.to_owned()));
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Retourne la chaîne validée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BatchNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Identifiant fortement typé d'un bon de commande (`UUIDv7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PurchaseOrderId(Uuid);

impl PurchaseOrderId {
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

impl Default for PurchaseOrderId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for PurchaseOrderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Identifiant fortement typé d'une ligne de bon de commande (`UUIDv7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PurchaseOrderLineId(Uuid);

impl PurchaseOrderLineId {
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

impl Default for PurchaseOrderLineId {
    fn default() -> Self {
        Self::new()
    }
}

/// Numéro séquentiel officiel d'un bon de commande (`BC-AAAA-NNNN`, remise à zéro annuelle).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PurchaseOrderNumber(String);

impl PurchaseOrderNumber {
    /// Valide le format strict `BC-AAAA-NNNN` (année `2020..=2999`, compteur `>= 1`, >= 4 chiffres).
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        let parts: Vec<&str> = trimmed.split('-').collect();
        if parts.len() != 3 || parts[0] != "BC" {
            return Err(DomainError::InvalidPurchaseOrderNumber(raw.to_owned()));
        }

        let year_str = parts[1];
        let seq_str = parts[2];
        if year_str.len() != 4
            || !year_str.bytes().all(|b| b.is_ascii_digit())
            || seq_str.len() < 4
            || !seq_str.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(DomainError::InvalidPurchaseOrderNumber(raw.to_owned()));
        }

        let year: u16 = year_str
            .parse()
            .map_err(|_| DomainError::InvalidPurchaseOrderNumber(raw.to_owned()))?;
        let seq: u32 = seq_str
            .parse()
            .map_err(|_| DomainError::InvalidPurchaseOrderNumber(raw.to_owned()))?;

        if !(2020..=2999).contains(&year) || seq == 0 {
            return Err(DomainError::InvalidPurchaseOrderNumber(raw.to_owned()));
        }

        Ok(Self(trimmed.to_owned()))
    }

    /// Retourne la chaîne normalisée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Extrait l'année civile `AAAA`.
    #[must_use]
    pub fn year(&self) -> u16 {
        self.0[3..7].parse().unwrap_or(0)
    }

    /// Extrait le rang séquentiel annuel `NNNN`.
    #[must_use]
    pub fn sequence(&self) -> u32 {
        self.0[8..].parse().unwrap_or(0)
    }
}

impl fmt::Display for PurchaseOrderNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Machine à états stricte du Bon de commande (alignée sur l'enum PostgreSQL `purchase_order_status`
/// et `docs/uml/state-diagrams.md` — `RG-14`, `RG-15`, `RG-20`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PurchaseOrderStatus {
    /// Brouillon modifiable (lignes, prix, fournisseur, dépôt).
    Draft,
    /// Validé et verrouillé (lignes/prix/fournisseur immuables ; annulable uniquement avant réception).
    Validated,
    /// Réception partielle enregistrée (reliquat > 0 ; annulation interdite).
    PartiallyReceived,
    /// Totalement reçu (ou reliquat clôturé par Admin) ; prêt pour règlement fournisseur.
    Received,
    /// Soldé après confirmation du paiement fournisseur `paid` (état terminal).
    Settled,
    /// Annulé avec motif avant toute réception (état terminal).
    Cancelled,
}

impl PurchaseOrderStatus {
    /// Liste exhaustive des 6 états (utilisée pour tester la matrice complète 6 × 6).
    pub const ALL: [Self; 6] = [
        Self::Draft,
        Self::Validated,
        Self::PartiallyReceived,
        Self::Received,
        Self::Settled,
        Self::Cancelled,
    ];

    /// Représentation SQL/API canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Validated => "validated",
            Self::PartiallyReceived => "partially_received",
            Self::Received => "received",
            Self::Settled => "settled",
            Self::Cancelled => "cancelled",
        }
    }

    /// Indique si la transition `self -> target` est légale selon `docs/uml/state-diagrams.md`.
    #[must_use]
    pub const fn can_transition_to(self, target: Self) -> bool {
        matches!(
            (self, target),
            (Self::Draft, Self::Validated | Self::Cancelled)
                | (
                    Self::Validated,
                    Self::PartiallyReceived | Self::Received | Self::Cancelled
                )
                | (
                    Self::PartiallyReceived,
                    Self::PartiallyReceived | Self::Received
                )
                | (Self::Received, Self::Settled)
        )
    }

    /// Valide une transition d'état ou retourne une erreur typée (`409 Conflict` côté API).
    pub const fn ensure_transition(self, target: Self) -> Result<(), DomainError> {
        if self.can_transition_to(target) {
            Ok(())
        } else {
            Err(DomainError::InvalidPurchaseOrderTransition {
                from: self,
                to: target,
            })
        }
    }

    /// Seul un bon à l'état `Draft` peut être modifié (lignes, prix, fournisseur, dépôt).
    #[must_use]
    pub const fn is_editable(self) -> bool {
        matches!(self, Self::Draft)
    }

    /// Indique si le bon accepte une réception marchandise.
    #[must_use]
    pub const fn is_receivable(self) -> bool {
        matches!(self, Self::Validated | Self::PartiallyReceived)
    }
}

impl fmt::Display for PurchaseOrderStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PurchaseOrderStatus {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "draft" => Ok(Self::Draft),
            "validated" => Ok(Self::Validated),
            "partially_received" => Ok(Self::PartiallyReceived),
            "received" => Ok(Self::Received),
            "settled" => Ok(Self::Settled),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(DomainError::InvalidPurchaseOrderStatus(other.to_owned())),
        }
    }
}

/// Ligne d'un bon de commande fournisseur (quantités en millièmes d'unité de base, prix unitaire HT en centimes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderLine {
    pub id: PurchaseOrderLineId,
    pub product_id: ProductId,
    pub ordered_quantity: Quantity,
    pub received_quantity: Quantity,
    pub unit_cost: Money,
    pub tax_rate: TaxRate,
}

impl OrderLine {
    /// Construit une ligne validée (`ordered_quantity > 0` et `received_quantity <= ordered_quantity`).
    pub fn new(
        id: PurchaseOrderLineId,
        product_id: ProductId,
        ordered_quantity: Quantity,
        received_quantity: Quantity,
        unit_cost: Money,
        tax_rate: TaxRate,
    ) -> Result<Self, DomainError> {
        if ordered_quantity.is_zero() {
            return Err(DomainError::NonPositiveQuantity(ordered_quantity.millis()));
        }
        if received_quantity > ordered_quantity {
            return Err(DomainError::OverReceipt {
                product_id,
                ordered_millis: ordered_quantity.millis(),
                attempted_total_millis: received_quantity.millis(),
            });
        }
        Ok(Self {
            id,
            product_id,
            ordered_quantity,
            received_quantity,
            unit_cost,
            tax_rate,
        })
    }

    /// Quantité restant à réceptionner sur cette ligne.
    #[must_use]
    pub fn remaining_quantity(&self) -> Quantity {
        self.ordered_quantity
            .checked_sub(self.received_quantity)
            .unwrap_or(Quantity::ZERO)
    }

    /// Indique si la ligne est totalement réceptionnée.
    #[must_use]
    pub const fn is_fully_received(&self) -> bool {
        self.received_quantity.millis() == self.ordered_quantity.millis()
    }

    /// Montant HT de la ligne en centimes exacts (`round_half_up(ordered_millis × unit_cost / 1000)`).
    pub fn subtotal_ht_centimes(&self) -> Result<i64, DomainError> {
        let num = i128::from(self.ordered_quantity.millis())
            .checked_mul(i128::from(self.unit_cost.centimes()))
            .ok_or(DomainError::ArithmeticOverflow)?;
        round_half_up_i128_to_i64(num, 1_000)
    }

    /// Montant TVA de la ligne en centimes exacts (`round_half_up(line_ht × vat_bps / 10_000)`).
    pub fn vat_centimes(&self) -> Result<i64, DomainError> {
        let ht = self.subtotal_ht_centimes()?;
        let num = i128::from(ht)
            .checked_mul(i128::from(self.tax_rate.bps()))
            .ok_or(DomainError::ArithmeticOverflow)?;
        round_half_up_i128_to_i64(num, 10_000)
    }

    /// Montant TTC de la ligne en centimes exacts (`line_ht + line_vat`).
    pub fn total_ttc_centimes(&self) -> Result<i64, DomainError> {
        let ht = self.subtotal_ht_centimes()?;
        let vat = self.vat_centimes()?;
        ht.checked_add(vat).ok_or(DomainError::ArithmeticOverflow)
    }

    /// Applique une réception incrémentale en vérifiant `received + delta <= ordered` (tolérance 0 %, `RG-15`).
    pub fn apply_receipt(&self, delta: Quantity) -> Result<Self, DomainError> {
        if delta.is_zero() {
            return Err(DomainError::NonPositiveQuantity(delta.millis()));
        }
        let next = self.received_quantity.checked_add(delta)?;
        if next > self.ordered_quantity {
            return Err(DomainError::OverReceipt {
                product_id: self.product_id,
                ordered_millis: self.ordered_quantity.millis(),
                attempted_total_millis: next.millis(),
            });
        }
        let mut updated = self.clone();
        updated.received_quantity = next;
        Ok(updated)
    }
}

/// Totaux financiers d'un bon de commande en centimes de FCFA (`total == subtotal + vat`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PurchaseOrderTotals {
    /// Sous-total HT arrondi au FCFA entier (multiple de 100 centimes).
    pub subtotal_centimes: Money,
    /// TVA totale arrondie au FCFA entier (multiple de 100 centimes).
    pub vat_centimes: Money,
    /// Total TTC = `subtotal_centimes + vat_centimes` (garantit `CHECK` SQL migration 7).
    pub total_centimes: Money,
}

/// Calcule les totaux HT, TVA et TTC d'un bon de commande (`RG-01`, `RG-02`, amendement `P6`).
///
/// Règle d'arrondi documentée :
/// 1. Chaque ligne est calculée en centimes exacts (`round_half_up`).
/// 2. Les centimes HT et TVA sont sommés sur l'ensemble des lignes sans perte intermédiaire.
/// 3. Le sous-total HT et la TVA totale sont arrondis *half-up* au FCFA entier (multiple de 100 centimes).
/// 4. `total_centimes = subtotal_centimes + vat_centimes`.
pub fn compute_purchase_order_totals(
    lines: &[OrderLine],
) -> Result<PurchaseOrderTotals, DomainError> {
    let mut raw_subtotal: i128 = 0;
    let mut raw_vat: i128 = 0;

    for line in lines {
        raw_subtotal = raw_subtotal
            .checked_add(i128::from(line.subtotal_ht_centimes()?))
            .ok_or(DomainError::ArithmeticOverflow)?;
        raw_vat = raw_vat
            .checked_add(i128::from(line.vat_centimes()?))
            .ok_or(DomainError::ArithmeticOverflow)?;
    }

    let subtotal_i64 = i64::try_from(raw_subtotal).map_err(|_| DomainError::ArithmeticOverflow)?;
    let vat_i64 = i64::try_from(raw_vat).map_err(|_| DomainError::ArithmeticOverflow)?;

    let subtotal = Money::from_centimes(subtotal_i64)?.round_fcfa()?;
    let vat = Money::from_centimes(vat_i64)?.round_fcfa()?;
    let total = subtotal.checked_add(vat)?;

    Ok(PurchaseOrderTotals {
        subtotal_centimes: subtotal,
        vat_centimes: vat,
        total_centimes: total,
    })
}

/// Recalcule le Coût Unitaire Moyen Pondéré (CUMP) en centimes FCFA exacts lors d'une réception (`RG-10`).
///
/// Formule : `round_half_up((Q_actuel × CUMP_actuel + Q_in × C_in) / (Q_actuel + Q_in))`.
/// Conservé au centime près (et non arrondi au FCFA entier) conformément à `RG-01` afin d'éviter
/// toute dérive d'arrondi cumulative sur les coûts unitaires.
pub fn recalculate_cump(
    current_stock: Quantity,
    current_cump: Money,
    received_qty: Quantity,
    received_unit_cost: Money,
) -> Result<Money, DomainError> {
    if received_qty.is_zero() {
        return Err(DomainError::NonPositiveQuantity(received_qty.millis()));
    }
    if current_stock.is_zero() {
        return Ok(received_unit_cost);
    }

    let existing_val = i128::from(current_stock.millis())
        .checked_mul(i128::from(current_cump.centimes()))
        .ok_or(DomainError::ArithmeticOverflow)?;
    let incoming_val = i128::from(received_qty.millis())
        .checked_mul(i128::from(received_unit_cost.centimes()))
        .ok_or(DomainError::ArithmeticOverflow)?;
    let total_val = existing_val
        .checked_add(incoming_val)
        .ok_or(DomainError::ArithmeticOverflow)?;
    let total_qty = i128::from(current_stock.millis())
        .checked_add(i128::from(received_qty.millis()))
        .ok_or(DomainError::ArithmeticOverflow)?;

    let new_cump_centimes = round_half_up_i128_to_i64(total_val, total_qty)?;
    Money::from_centimes(new_cump_centimes)
}

/// Valide les informations de lot / date de péremption lors d'une réception (`RG-08`).
///
/// - Si `is_perishable == true` : `batch_number` et `expiry_date > today` obligatoires.
/// - Si `is_perishable == false` : aucune `expiry_date` ne doit être fournie (`batch_id = NULL`).
pub fn validate_receipt_batch(
    product_id: ProductId,
    is_perishable: bool,
    batch_number: Option<&str>,
    expiry_date: Option<NaiveDate>,
    today: NaiveDate,
) -> Result<Option<(BatchNumber, NaiveDate)>, DomainError> {
    if is_perishable {
        let raw_batch = batch_number
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(DomainError::MissingBatchForPerishable(product_id))?;
        let parsed_batch = BatchNumber::parse(raw_batch)?;

        let exp = expiry_date.ok_or(DomainError::MissingExpiryForPerishable(product_id))?;
        if exp <= today {
            return Err(DomainError::ExpiredBatchNotAllowed {
                product_id,
                expiry_date: exp,
                today,
            });
        }
        Ok(Some((parsed_batch, exp)))
    } else {
        if expiry_date.is_some() {
            return Err(DomainError::UnexpectedExpiryForNonPerishable(product_id));
        }
        Ok(None)
    }
}

/// Vérifie qu'un motif obligatoire contient au moins 5 caractères utiles (`RG-14`, `P4`).
pub fn validate_mandatory_reason(raw: &str) -> Result<String, DomainError> {
    let trimmed = raw.trim();
    if trimmed.chars().count() < MIN_PURCHASING_REASON_LEN {
        return Err(DomainError::ReasonTooShort {
            min_len: MIN_PURCHASING_REASON_LEN,
        });
    }
    Ok(trimmed.to_owned())
}

/// Agrégat racine `PurchaseOrder` (Bon de commande fournisseur).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseOrder {
    pub id: PurchaseOrderId,
    pub order_number: PurchaseOrderNumber,
    pub supplier_id: SupplierId,
    pub warehouse_id: WarehouseId,
    pub status: PurchaseOrderStatus,
    pub version: i64,
    pub totals: PurchaseOrderTotals,
    pub lines: Vec<OrderLine>,
    pub created_by: UserId,
    pub validated_by: Option<UserId>,
    pub validated_at: Option<DateTime<Utc>>,
    pub received_at: Option<DateTime<Utc>>,
    pub settled_at: Option<DateTime<Utc>>,
    pub cancelled_at: Option<DateTime<Utc>>,
    pub cancellation_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl PurchaseOrder {
    /// Vérifie qu'un bon de commande est encore modifiable (strictement `Draft`).
    pub const fn ensure_editable(&self) -> Result<(), DomainError> {
        if self.status.is_editable() {
            Ok(())
        } else {
            Err(DomainError::PurchaseOrderLocked(self.status))
        }
    }

    /// Vérifie que les produits commandés ne sont pas archivés et qu'il n'y a aucun doublon de produit.
    pub fn validate_order_products(
        lines: &[OrderLine],
        products: &[&Product],
    ) -> Result<(), DomainError> {
        let mut seen = HashSet::with_capacity(lines.len());
        for line in lines {
            if !seen.insert(line.product_id) {
                return Err(DomainError::DuplicatePurchaseOrderLine(line.product_id));
            }
        }
        for prod in products {
            prod.ensure_accepts_stock_movement()?;
        }
        Ok(())
    }

    /// Vérifie les préconditions de validation `Draft -> Validated` (`>= 1` ligne, quantités `> 0`).
    pub fn ensure_can_validate(&self) -> Result<(), DomainError> {
        self.status
            .ensure_transition(PurchaseOrderStatus::Validated)?;
        if self.lines.is_empty() {
            return Err(DomainError::EmptyPurchaseOrder);
        }
        let mut seen = HashSet::with_capacity(self.lines.len());
        for line in &self.lines {
            if line.ordered_quantity.is_zero() {
                return Err(DomainError::NonPositiveQuantity(
                    line.ordered_quantity.millis(),
                ));
            }
            if !seen.insert(line.product_id) {
                return Err(DomainError::DuplicatePurchaseOrderLine(line.product_id));
            }
        }
        Ok(())
    }

    /// Vérifie les préconditions d'annulation (`Draft` ou `Validated` sans aucune réception, motif >= 5 car.).
    pub fn ensure_can_cancel(&self, raw_reason: &str) -> Result<String, DomainError> {
        self.status
            .ensure_transition(PurchaseOrderStatus::Cancelled)?;
        let has_any_receipt = self
            .lines
            .iter()
            .any(|line| !line.received_quantity.is_zero());
        if has_any_receipt {
            return Err(DomainError::CannotCancelAfterReceipt);
        }
        validate_mandatory_reason(raw_reason)
    }

    /// Détermine le statut cible après mise à jour des quantités reçues (`PartiallyReceived` vs `Received`).
    pub fn evaluate_reception_status(
        &self,
        updated_lines: &[OrderLine],
        close_remainder: bool,
        close_reason: Option<&str>,
    ) -> Result<PurchaseOrderStatus, DomainError> {
        if !self.status.is_receivable() {
            return Err(DomainError::InvalidPurchaseOrderTransition {
                from: self.status,
                to: PurchaseOrderStatus::Received,
            });
        }

        let all_received =
            !updated_lines.is_empty() && updated_lines.iter().all(OrderLine::is_fully_received);
        let any_received = updated_lines
            .iter()
            .any(|line| !line.received_quantity.is_zero());

        let target = if all_received {
            PurchaseOrderStatus::Received
        } else if close_remainder {
            if !any_received {
                return Err(DomainError::CannotCloseRemainderWithoutReceipt);
            }
            let reason = close_reason.unwrap_or("");
            let _ = validate_mandatory_reason(reason)?;
            PurchaseOrderStatus::Received
        } else {
            PurchaseOrderStatus::PartiallyReceived
        };

        self.status.ensure_transition(target)?;
        Ok(target)
    }

    /// Vérifie les préconditions de passage à `Settled` (statut `Received` + paiement `paid` confirmé — `RG-20`).
    pub const fn ensure_can_settle(&self, payment_is_paid: bool) -> Result<(), DomainError> {
        if !self.status.can_transition_to(PurchaseOrderStatus::Settled) {
            return Err(DomainError::InvalidPurchaseOrderTransition {
                from: self.status,
                to: PurchaseOrderStatus::Settled,
            });
        }
        if !payment_is_paid {
            return Err(DomainError::PaymentNotSettled);
        }
        Ok(())
    }
}

/// Entrée chronologique d'historique de statut d'un bon de commande (`purchase_order_status_history`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseOrderStatusHistoryEntry {
    pub id: Uuid,
    pub purchase_order_id: PurchaseOrderId,
    pub from_status: Option<PurchaseOrderStatus>,
    pub to_status: PurchaseOrderStatus,
    pub changed_by: Option<UserId>,
    pub reason: Option<String>,
    pub metadata: Option<Value>,
    pub changed_at: DateTime<Utc>,
}

/// Arrondi commercial *half-up* entier (`numerator / denominator`, `denominator > 0`, `numerator >= 0`).
fn round_half_up_i128_to_i64(numerator: i128, denominator: i128) -> Result<i64, DomainError> {
    if denominator <= 0 || numerator < 0 {
        return Err(DomainError::ArithmeticOverflow);
    }
    let half = denominator / 2;
    let rounded = numerator
        .checked_add(half)
        .ok_or(DomainError::ArithmeticOverflow)?
        / denominator;
    i64::try_from(rounded).map_err(|_| DomainError::ArithmeticOverflow)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CategoryId, ProductName, Sku, UnitOfMeasure};
    use chrono::TimeZone;

    fn sample_time() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 6, 10, 0, 0)
            .single()
            .unwrap_or_else(Utc::now)
    }

    fn sample_line(
        qty_millis: i64,
        received_millis: i64,
        unit_cost_centimes: i64,
        vat_bps: i16,
    ) -> Result<OrderLine, DomainError> {
        OrderLine::new(
            PurchaseOrderLineId::new(),
            ProductId::new(),
            Quantity::from_millis(qty_millis)?,
            Quantity::from_millis(received_millis)?,
            Money::from_centimes(unit_cost_centimes)?,
            TaxRate::from_bps(vat_bps)?,
        )
    }

    fn sample_po(
        status: PurchaseOrderStatus,
        lines: Vec<OrderLine>,
    ) -> Result<PurchaseOrder, DomainError> {
        let now = sample_time();
        let totals = compute_purchase_order_totals(&lines)?;
        Ok(PurchaseOrder {
            id: PurchaseOrderId::new(),
            order_number: PurchaseOrderNumber::parse("BC-2026-0001")?,
            supplier_id: SupplierId::new(),
            warehouse_id: WarehouseId::from_uuid(Uuid::now_v7()),
            status,
            version: 1,
            totals,
            lines,
            created_by: UserId::new(),
            validated_by: None,
            validated_at: None,
            received_at: None,
            settled_at: None,
            cancelled_at: None,
            cancellation_reason: None,
            created_at: now,
            updated_at: now,
        })
    }

    #[test]
    fn exhaustive_state_machine_transition_matrix_6x6() {
        use PurchaseOrderStatus::{
            Cancelled, Draft, PartiallyReceived, Received, Settled, Validated,
        };

        let allowed: HashSet<(PurchaseOrderStatus, PurchaseOrderStatus)> = HashSet::from([
            (Draft, Validated),
            (Draft, Cancelled),
            (Validated, PartiallyReceived),
            (Validated, Received),
            (Validated, Cancelled),
            (PartiallyReceived, PartiallyReceived),
            (PartiallyReceived, Received),
            (Received, Settled),
        ]);

        let mut checked = 0;
        for from in PurchaseOrderStatus::ALL {
            for to in PurchaseOrderStatus::ALL {
                let expected = allowed.contains(&(from, to));
                assert_eq!(
                    from.can_transition_to(to),
                    expected,
                    "Mismatch sur transition {from} -> {to}"
                );
                if expected {
                    assert!(from.ensure_transition(to).is_ok());
                } else {
                    assert_eq!(
                        from.ensure_transition(to),
                        Err(DomainError::InvalidPurchaseOrderTransition { from, to })
                    );
                }
                checked += 1;
            }
        }
        assert_eq!(checked, 36);
        assert!(Draft.is_editable());
        assert!(!Validated.is_editable());
        assert!(!PartiallyReceived.is_editable());
        assert!(!Received.is_editable());
        assert!(!Settled.is_editable());
        assert!(!Cancelled.is_editable());
    }

    #[test]
    fn validates_purchase_order_number_supplier_types_and_batch_number() -> Result<(), DomainError>
    {
        let num = PurchaseOrderNumber::parse("BC-2026-0001")?;
        assert_eq!(num.as_str(), "BC-2026-0001");
        assert_eq!(num.year(), 2026);
        assert_eq!(num.sequence(), 1);

        let num5 = PurchaseOrderNumber::parse("BC-2026-10420")?;
        assert_eq!(num5.sequence(), 10_420);

        for bad in [
            "",
            "PO-2026-0001",
            "BC-26-0001",
            "BC-2026-001",
            "BC-2026-0000",
            "BC-1999-0001",
            "BC-2026-ABCD",
        ] {
            assert!(
                PurchaseOrderNumber::parse(bad).is_err(),
                "Numéro BC invalide accepté: {bad}"
            );
        }

        assert_eq!(SupplierCode::parse(" sup-soco ")?.as_str(), "SUP-SOCO");
        assert!(SupplierCode::parse("S").is_err());
        assert!(SupplierCode::parse("SUP BAD").is_err());

        assert_eq!(SupplierName::parse("  SOCOCIM  ")?.as_str(), "SOCOCIM");
        assert!(SupplierName::parse("A").is_err());

        assert_eq!(
            PhoneNumber::parse("+221 77-123.45 67")?.as_str(),
            "+221771234567"
        );
        assert!(PhoneNumber::parse("123").is_err());
        assert!(PhoneNumber::parse("+221ABC1234").is_err());

        assert_eq!(BatchNumber::parse(" LOT-2026-A1 ")?.as_str(), "LOT-2026-A1");
        assert!(BatchNumber::parse("").is_err());
        assert!(BatchNumber::parse("LOT INVALID!").is_err());

        assert_eq!(
            Supplier::evaluate_deletion(true),
            SupplierDeletionMode::Archive
        );
        assert_eq!(
            Supplier::evaluate_deletion(false),
            SupplierDeletionMode::Delete
        );
        Ok(())
    }

    /// Amendement 5 (P6) : cas limite où l'arrondi du sous-total et de la TVA au FCFA entier
    /// diffère de la somme des lignes arrondies individuellement.
    #[test]
    fn totals_rounding_edge_case_differs_from_sum_of_individually_rounded_lines()
    -> Result<(), DomainError> {
        // 2 lignes à 100,40 FCFA HT (10_040 centimes), qté 1,000, TVA 18 % :
        // - Ligne 1 HT = 10_040 centimes (arrondi individuel au FCFA = 10_000)
        // - Ligne 2 HT = 10_040 centimes (arrondi individuel au FCFA = 10_000)
        //   -> Somme des HT arrondis par ligne = 20_000 centimes (200 FCFA)
        //   -> Règle P6 (somme exacte en centimes = 20_080, puis arrondi FCFA) = 20_100 centimes (201 FCFA) !
        let l1 = sample_line(1_000, 0, 10_040, 1800)?;
        let l2 = sample_line(1_000, 0, 10_040, 1800)?;
        assert_eq!(l1.subtotal_ht_centimes()?, 10_040);
        assert_eq!(l1.vat_centimes()?, 1_807); // 10_040 * 1800 / 10_000 = 1807.2 -> 1807

        let totals = compute_purchase_order_totals(&[l1, l2])?;
        assert_eq!(totals.subtotal_centimes.centimes(), 20_100);
        assert_eq!(totals.vat_centimes.centimes(), 3_600); // 1807 + 1807 = 3614 -> 3600
        assert_eq!(
            totals.total_centimes.centimes(),
            totals.subtotal_centimes.centimes() + totals.vat_centimes.centimes()
        );
        assert_eq!(totals.total_centimes.centimes(), 23_700);

        // Second cas limite sur la TVA : 2 lignes à 102,00 FCFA HT (10_200 c), TVA 18 % :
        // - Ligne VAT = 1_836 c (arrondi individuel = 1_800 c -> somme = 3_600 c)
        // - Somme exacte en centimes = 3_672 c -> arrondi FCFA = 3_700 c !
        let v1 = sample_line(1_000, 0, 10_200, 1800)?;
        let v2 = sample_line(1_000, 0, 10_200, 1800)?;
        let totals_vat = compute_purchase_order_totals(&[v1, v2])?;
        assert_eq!(totals_vat.subtotal_centimes.centimes(), 20_400);
        assert_eq!(totals_vat.vat_centimes.centimes(), 3_700);
        assert_eq!(totals_vat.total_centimes.centimes(), 24_100);
        Ok(())
    }

    #[test]
    fn cump_recalculation_preserves_centime_precision_per_rg01_and_rg10() -> Result<(), DomainError>
    {
        // Stock initial nul -> CUMP = coût d'achat entrant
        let first = recalculate_cump(
            Quantity::ZERO,
            Money::from_centimes(0)?,
            Quantity::from_units(10)?,
            Money::from_fcfa(4_100)?,
        )?;
        assert_eq!(first.centimes(), 410_000);

        // 10 sacs @ 410_000 c + 20 sacs @ 440_000 c -> (4_100_000 + 8_800_000) / 30 = 430_000 c
        let weighted = recalculate_cump(
            Quantity::from_units(10)?,
            Money::from_centimes(410_000)?,
            Quantity::from_units(20)?,
            Money::from_centimes(440_000)?,
        )?;
        assert_eq!(weighted.centimes(), 430_000);

        // Précision au centime (RG-01 : les centimes évitent la dérive d'arrondi FCFA sur le CUMP) :
        // 1 unité @ 100 c + 2 unités @ 101 c -> 302 / 3 = 100.666... -> 101 centimes
        let fractional = recalculate_cump(
            Quantity::from_units(1)?,
            Money::from_centimes(100)?,
            Quantity::from_units(2)?,
            Money::from_centimes(101)?,
        )?;
        assert_eq!(fractional.centimes(), 101);
        Ok(())
    }

    #[test]
    fn purchase_order_business_rules_validation_cancel_receive_settle_and_archived_product()
    -> Result<(), DomainError> {
        // 1. Brouillon vide -> validation refusée
        let empty_draft = sample_po(PurchaseOrderStatus::Draft, vec![])?;
        assert_eq!(
            empty_draft.ensure_can_validate(),
            Err(DomainError::EmptyPurchaseOrder)
        );

        // 2. Produit archivé interdit en commande
        let now = sample_time();
        let archived_prod = Product {
            id: ProductId::new(),
            sku: Sku::parse("SUNU-ARC-01")?,
            barcode: None,
            name: ProductName::parse("Produit Archivé")?,
            description: None,
            category_id: CategoryId::new(),
            unit: UnitOfMeasure::Unit,
            allow_fractional: false,
            purchase_packaging: None,
            avg_purchase_price: Money::from_centimes(0)?,
            sale_price: Money::from_fcfa(1_000)?,
            vat_rate: VatRate::Standard,
            min_stock_threshold: Quantity::ZERO,
            is_perishable: false,
            photo_key: None,
            is_archived: true,
            created_at: now,
            updated_at: now,
            deleted_at: Some(now),
        };
        let line_for_archived = OrderLine::new(
            PurchaseOrderLineId::new(),
            archived_prod.id,
            Quantity::from_units(5)?,
            Quantity::ZERO,
            Money::from_fcfa(800)?,
            TaxRate::Standard,
        )?;
        assert!(matches!(
            PurchaseOrder::validate_order_products(&[line_for_archived], &[&archived_prod]),
            Err(DomainError::ArchivedProductMovementForbidden(_))
        ));

        // 3. Sur-réception strictement refusée (tolérance 0 %)
        let line = sample_line(10_000, 6_000, 400_000, 1800)?;
        assert!(matches!(
            line.apply_receipt(Quantity::from_millis(5_000)?),
            Err(DomainError::OverReceipt { .. })
        ));
        let full_line = line.apply_receipt(Quantity::from_millis(4_000)?)?;
        assert!(full_line.is_fully_received());

        // 4. Annulation motif trop court ou après réception refusée
        let valid_po = sample_po(
            PurchaseOrderStatus::Validated,
            vec![sample_line(10_000, 0, 400_000, 1800)?],
        )?;
        assert!(valid_po.ensure_can_cancel("non").is_err());
        assert!(
            valid_po
                .ensure_can_cancel("Rupture fournisseur confirmée")
                .is_ok()
        );

        let partial_po = sample_po(
            PurchaseOrderStatus::PartiallyReceived,
            vec![sample_line(10_000, 4_000, 400_000, 1800)?],
        )?;
        assert!(partial_po.ensure_can_cancel("Annulation tardive").is_err());
        assert_eq!(
            partial_po.ensure_editable(),
            Err(DomainError::PurchaseOrderLocked(
                PurchaseOrderStatus::PartiallyReceived
            ))
        );

        // 5. Clôture manuelle de reliquat exige un motif >= 5 car. et >= 1 réception
        assert_eq!(
            partial_po.evaluate_reception_status(
                &partial_po.lines,
                true,
                Some("Solde fournisseur abandonné")
            )?,
            PurchaseOrderStatus::Received
        );
        assert!(
            partial_po
                .evaluate_reception_status(&partial_po.lines, true, Some("ok"))
                .is_err()
        );
        assert_eq!(
            valid_po.evaluate_reception_status(
                &valid_po.lines,
                true,
                Some("Clôture sans rien avoir reçu")
            ),
            Err(DomainError::CannotCloseRemainderWithoutReceipt)
        );

        // 6. Solder exige statut Received ET paiement paid
        let received_po = sample_po(
            PurchaseOrderStatus::Received,
            vec![sample_line(10_000, 10_000, 400_000, 1800)?],
        )?;
        assert_eq!(
            received_po.ensure_can_settle(false),
            Err(DomainError::PaymentNotSettled)
        );
        assert!(received_po.ensure_can_settle(true).is_ok());
        assert!(valid_po.ensure_can_settle(true).is_err());
        Ok(())
    }

    #[test]
    fn validates_perishable_and_non_perishable_receipt_batches() -> Result<(), DomainError> {
        let pid = ProductId::new();
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).ok_or(DomainError::ArithmeticOverflow)?;
        let yesterday =
            NaiveDate::from_ymd_opt(2026, 12, 5).ok_or(DomainError::ArithmeticOverflow)?;
        let next_year =
            NaiveDate::from_ymd_opt(2027, 6, 30).ok_or(DomainError::ArithmeticOverflow)?;

        // Périssable sans lot ou sans date ou date passée/aujourd'hui -> refusé
        assert!(validate_receipt_batch(pid, true, None, Some(next_year), today).is_err());
        assert!(validate_receipt_batch(pid, true, Some("LOT-1"), None, today).is_err());
        assert!(validate_receipt_batch(pid, true, Some("LOT-1"), Some(yesterday), today).is_err());
        assert!(validate_receipt_batch(pid, true, Some("LOT-1"), Some(today), today).is_err());

        // Périssable valide -> OK
        let res = validate_receipt_batch(pid, true, Some("LOT-2026-A"), Some(next_year), today)?;
        assert_eq!(
            res.map(|(b, d)| (b.as_str().to_owned(), d)),
            Some(("LOT-2026-A".to_owned(), next_year))
        );

        // Non périssable avec date de péremption -> refusé ; sans date -> None
        assert!(validate_receipt_batch(pid, false, None, Some(next_year), today).is_err());
        assert_eq!(validate_receipt_batch(pid, false, None, None, today)?, None);
        Ok(())
    }
}
