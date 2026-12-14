//! Modèle métier pur du sous-domaine **Stock, Multi-dépôts, Ventes comptoir, Transferts & Inventaires** (`SunuStock`).
//!
//! Sources de vérité : `docs/domain-model.md` (`RG-01`, `RG-02`, `RG-05` à `RG-13`, `RG-16` à `RG-19`, `RG-23`, `RG-25`),
//! `docs/permissions-matrix.md` et `docs/adr/0004-gestion-concurrence-stock.md`.
//! Zéro dépendance I/O, HTTP ou base de données.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

use crate::{
    BatchNumber, DomainError, Money, PaymentId, ProductId, PurchaseOrderId, Quantity, Role,
    StockStatus, UserId, VatRate, WarehouseId,
};

/// Longueur minimale d'un motif obligatoire sur mouvement de stock (`RG-17` et contrainte SQL).
pub const MIN_MOVEMENT_REASON_LEN: usize = 5;

/// Longueur maximale d'un motif de mouvement de stock.
pub const MAX_MOVEMENT_REASON_LEN: usize = 500;

/// Plafond de remise autorisé pour le rôle `Seller` (`1000 bps` = 10 %, `RG-11`).
pub const SELLER_MAX_DISCOUNT_BPS: i16 = 1_000;

/// Seuil d'alerte péremption préventive (J-30, `RG-19`).
pub const EXPIRY_WARNING_DAYS: i64 = 30;

/// Seuil d'alerte péremption critique (J-7, `RG-19`).
pub const EXPIRY_CRITICAL_DAYS: i64 = 7;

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

            /// Extrait l'`Uuid` sous-jacent.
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
    BatchId,
    "Identifiant fortement typé d'un lot (`product_batches.id`)."
);
define_uuid_id!(
    StockMovementId,
    "Identifiant fortement typé d'un mouvement de stock immuable (`stock_movements.id`)."
);
define_uuid_id!(
    SaleId,
    "Identifiant fortement typé d'une vente comptoir (`sales.id`)."
);
define_uuid_id!(
    TransferId,
    "Identifiant fortement typé d'un transfert inter-dépôts (`transfers.id`)."
);
define_uuid_id!(
    InventorySessionId,
    "Identifiant fortement typé d'une session d'inventaire physique (`inventory_sessions.id`)."
);

/// Valide un numéro de document au format `<PREFIX>-<AAAA>-<NNNN+>`.
fn parse_prefixed_doc_ref(prefix: &str, raw: &str) -> Result<String, DomainError> {
    let normalized = raw.trim().to_ascii_uppercase();
    let expected_prefix = format!("{prefix}-");
    let Some(rest) = normalized.strip_prefix(&expected_prefix) else {
        return Err(DomainError::InvalidDocumentReference(raw.to_owned()));
    };
    let Some((year_str, seq_str)) = rest.split_once('-') else {
        return Err(DomainError::InvalidDocumentReference(raw.to_owned()));
    };
    if year_str.len() != 4
        || !year_str.bytes().all(|b| b.is_ascii_digit())
        || seq_str.len() < 4
        || seq_str.len() > 10
        || !seq_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(DomainError::InvalidDocumentReference(raw.to_owned()));
    }
    let year: u16 = year_str
        .parse()
        .map_err(|_| DomainError::InvalidDocumentReference(raw.to_owned()))?;
    let seq: u32 = seq_str
        .parse()
        .map_err(|_| DomainError::InvalidDocumentReference(raw.to_owned()))?;
    if !(2000..=9999).contains(&year) || seq == 0 {
        return Err(DomainError::InvalidDocumentReference(raw.to_owned()));
    }
    Ok(normalized)
}

macro_rules! define_doc_ref {
    ($name:ident, $prefix:literal, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Valide et normalise une référence documentaire.
            pub fn parse(raw: &str) -> Result<Self, DomainError> {
                parse_prefixed_doc_ref($prefix, raw).map(Self)
            }

            /// Retourne la chaîne canonique.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

define_doc_ref!(
    SaleReceiptNumber,
    "VNT",
    "Numéro de reçu de vente comptoir (`VNT-AAAA-NNNN`)."
);
define_doc_ref!(
    TransferReference,
    "TRF",
    "Référence de transfert inter-dépôts (`TRF-AAAA-NNNN`)."
);
define_doc_ref!(
    InventoryReference,
    "INV",
    "Référence de session d'inventaire physique (`INV-AAAA-NNNN`)."
);

/// Type de mouvement du grand livre immuable (aligné 1-à-1 avec l'enum PostgreSQL `movement_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MovementType {
    Reception,
    Sale,
    Breakage,
    Theft,
    Adjustment,
    TransferIn,
    TransferOut,
    CustomerReturn,
}

impl MovementType {
    /// Tous les types de mouvement reconnus.
    pub const ALL: [Self; 8] = [
        Self::Reception,
        Self::Sale,
        Self::Breakage,
        Self::Theft,
        Self::Adjustment,
        Self::TransferIn,
        Self::TransferOut,
        Self::CustomerReturn,
    ];

    /// Représentation SQL/API canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reception => "reception",
            Self::Sale => "sale",
            Self::Breakage => "breakage",
            Self::Theft => "theft",
            Self::Adjustment => "adjustment",
            Self::TransferIn => "transfer_in",
            Self::TransferOut => "transfer_out",
            Self::CustomerReturn => "customer_return",
        }
    }

    /// Indique si ce type exige un motif obligatoire (`>= 5` caractères — `RG-17`).
    #[must_use]
    pub const fn requires_reason(self) -> bool {
        matches!(
            self,
            Self::Breakage | Self::Theft | Self::Adjustment | Self::CustomerReturn
        )
    }

    /// Indique si une quantité strictement positive est autorisée pour ce type.
    #[must_use]
    pub const fn allows_positive(self) -> bool {
        matches!(
            self,
            Self::Reception | Self::TransferIn | Self::CustomerReturn | Self::Adjustment
        )
    }

    /// Indique si une quantité strictement négative est autorisée pour ce type.
    #[must_use]
    pub const fn allows_negative(self) -> bool {
        matches!(
            self,
            Self::Sale | Self::Breakage | Self::Theft | Self::TransferOut | Self::Adjustment
        )
    }
}

impl fmt::Display for MovementType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MovementType {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "reception" => Ok(Self::Reception),
            "sale" => Ok(Self::Sale),
            "breakage" => Ok(Self::Breakage),
            "theft" => Ok(Self::Theft),
            "adjustment" => Ok(Self::Adjustment),
            "transfer_in" => Ok(Self::TransferIn),
            "transfer_out" => Ok(Self::TransferOut),
            "customer_return" => Ok(Self::CustomerReturn),
            other => Err(DomainError::InvalidMovementType(other.to_owned())),
        }
    }
}

/// Nature d'une sortie exceptionnelle de démarque (`POST /stock/outputs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    /// Casse, avarie ou destruction de lot périmé.
    Breakage,
    /// Vol ou démarque inconnue.
    Theft,
}

impl OutputKind {
    /// Convertit en `MovementType` correspondant.
    #[must_use]
    pub const fn to_movement_type(self) -> MovementType {
        match self {
            Self::Breakage => MovementType::Breakage,
            Self::Theft => MovementType::Theft,
        }
    }

    /// Représentation SQL/API canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.to_movement_type().as_str()
    }
}

impl FromStr for OutputKind {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "breakage" => Ok(Self::Breakage),
            "theft" => Ok(Self::Theft),
            other => Err(DomainError::InvalidMovementType(other.to_owned())),
        }
    }
}

/// Quantité signée en millièmes d'unité, garantie cohérente avec un [`MovementType`] (`RG-07`).
///
/// - Entrées (`reception`, `transfer_in`, `customer_return`) : strictement `> 0`.
/// - Sorties (`sale`, `breakage`, `theft`, `transfer_out`) : strictement `< 0`.
/// - Ajustement (`adjustment`) : strictement `!= 0` (positif ou négatif).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SignedQuantity(i64);

impl SignedQuantity {
    /// Construit une quantité signée validée pour un type de mouvement donné.
    pub fn for_movement(
        movement_type: MovementType,
        signed_millis: i64,
    ) -> Result<Self, DomainError> {
        if signed_millis == 0
            || signed_millis == i64::MIN
            || signed_millis.abs() > Quantity::MAX_MILLIS
        {
            return Err(DomainError::InvalidSignedQuantityForMovement {
                movement_type,
                signed_millis,
            });
        }

        let valid = if signed_millis > 0 {
            movement_type.allows_positive()
        } else {
            movement_type.allows_negative()
        };

        if !valid {
            return Err(DomainError::InvalidSignedQuantityForMovement {
                movement_type,
                signed_millis,
            });
        }

        Ok(Self(signed_millis))
    }

    /// Construit une sortie négative depuis une [`Quantity`] strictement positive.
    pub fn outflow(movement_type: MovementType, qty: Quantity) -> Result<Self, DomainError> {
        if qty.is_zero() {
            return Err(DomainError::NonPositiveQuantity(0));
        }
        let neg = qty
            .millis()
            .checked_neg()
            .ok_or(DomainError::ArithmeticOverflow)?;
        Self::for_movement(movement_type, neg)
    }

    /// Construit une entrée positive depuis une [`Quantity`] strictement positive.
    pub fn inflow(movement_type: MovementType, qty: Quantity) -> Result<Self, DomainError> {
        if qty.is_zero() {
            return Err(DomainError::NonPositiveQuantity(0));
        }
        Self::for_movement(movement_type, qty.millis())
    }

    /// Retourne la valeur signée en millièmes.
    #[must_use]
    pub const fn signed_millis(self) -> i64 {
        self.0
    }

    /// Retourne la magnitude non négative sous forme de [`Quantity`].
    pub fn abs_quantity(self) -> Result<Quantity, DomainError> {
        let abs_val = self
            .0
            .checked_abs()
            .ok_or(DomainError::ArithmeticOverflow)?;
        Quantity::from_positive_millis(abs_val)
    }

    /// Indique s'il s'agit d'une entrée (`> 0`).
    #[must_use]
    pub const fn is_inflow(self) -> bool {
        self.0 > 0
    }

    /// Indique s'il s'agit d'une sortie (`< 0`).
    #[must_use]
    pub const fn is_outflow(self) -> bool {
        self.0 < 0
    }
}

/// Motif validé d'un mouvement sensible (casse, vol, ajustement, retour client, annulation — `RG-17`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MovementReason(String);

impl MovementReason {
    /// Valide un motif obligatoire (`5..=500` caractères utiles).
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        let len = trimmed.chars().count();
        if len < MIN_MOVEMENT_REASON_LEN {
            return Err(DomainError::ReasonTooShort {
                min_len: MIN_MOVEMENT_REASON_LEN,
            });
        }
        if len > MAX_MOVEMENT_REASON_LEN {
            let truncated: String = trimmed.chars().take(MAX_MOVEMENT_REASON_LEN).collect();
            return Ok(Self(truncated));
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Compose un motif structuré pour les sorties casse/vol exigeant motif ET commentaire obligatoires.
    pub fn compose(reason_label: &str, comment: &str) -> Result<Self, DomainError> {
        let r = reason_label.trim();
        let c = comment.trim();
        if r.chars().count() < 2 || c.chars().count() < MIN_MOVEMENT_REASON_LEN {
            return Err(DomainError::ReasonTooShort {
                min_len: MIN_MOVEMENT_REASON_LEN,
            });
        }
        Self::parse(&format!("[{r}] {c}"))
    }

    /// Valide un motif optionnel en fonction du [`MovementType`].
    pub fn validate_for(
        movement_type: MovementType,
        raw: Option<&str>,
    ) -> Result<Option<Self>, DomainError> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            Some(text) => Self::parse(text).map(Some),
            None if movement_type.requires_reason() => Err(DomainError::ReasonTooShort {
                min_len: MIN_MOVEMENT_REASON_LEN,
            }),
            None => Ok(None),
        }
    }

    /// Retourne le texte nettoyé.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MovementReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Moyen d'encaissement comptoir au comptant (aligné avec l'enum PostgreSQL `payment_method`, `RG-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentMethod {
    Cash,
    Wave,
    OrangeMoney,
    Card,
}

impl PaymentMethod {
    /// Représentation SQL/API canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cash => "cash",
            Self::Wave => "wave",
            Self::OrangeMoney => "orange_money",
            Self::Card => "card",
        }
    }
}

impl fmt::Display for PaymentMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PaymentMethod {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cash" => Ok(Self::Cash),
            "wave" => Ok(Self::Wave),
            "orange_money" => Ok(Self::OrangeMoney),
            "card" => Ok(Self::Card),
            other => Err(DomainError::InvalidPaymentMethod(other.to_owned())),
        }
    }
}

/// Taux de remise en points de base (`0..=10_000`, `1000` = 10 % — `RG-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct DiscountRate(i16);

impl DiscountRate {
    /// Remise nulle (`0 %`).
    pub const ZERO: Self = Self(0);

    /// Construit un taux de remise validé (`0..=10000` bps).
    pub const fn from_bps(bps: i16) -> Result<Self, DomainError> {
        if bps < 0 || bps > 10_000 {
            return Err(DomainError::InvalidDiscountRate(bps));
        }
        Ok(Self(bps))
    }

    /// Retourne le taux en points de base.
    #[must_use]
    pub const fn bps(self) -> i16 {
        self.0
    }

    /// Vérifie si le rôle est autorisé à accorder cette remise (`RG-11` : Vendeur <= 10 %).
    pub const fn ensure_allowed_for_role(self, role: Role) -> Result<(), DomainError> {
        if matches!(role, Role::Seller) && self.0 > SELLER_MAX_DISCOUNT_BPS {
            return Err(DomainError::DiscountExceedsSellerLimit {
                requested_bps: self.0,
                max_bps: SELLER_MAX_DISCOUNT_BPS,
            });
        }
        Ok(())
    }
}

/// Lot de stock disponible dans un dépôt (entrée de l'algorithme FEFO pur).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lot {
    pub batch_id: BatchId,
    pub product_id: ProductId,
    pub batch_number: BatchNumber,
    pub expiry_date: Option<NaiveDate>,
    pub available_qty: Quantity,
    pub unit_cost: Money,
}

impl Lot {
    /// Indique si le lot est périmé à la date `today` (`expiry_date < today`, `RG-09`).
    #[must_use]
    pub fn is_expired_on(&self, today: NaiveDate) -> bool {
        self.expiry_date.is_some_and(|exp| exp < today)
    }

    /// Nombre de jours restants avant péremption (`< 0` si expiré, `None` si non périssable).
    #[must_use]
    pub fn days_until_expiry(&self, today: NaiveDate) -> Option<i64> {
        self.expiry_date.map(|exp| (exp - today).num_days())
    }
}

/// Ventilation résultant de l'allocation FEFO pour un lot donné.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LotAllocation {
    pub batch_id: BatchId,
    pub batch_number: BatchNumber,
    pub expiry_date: Option<NaiveDate>,
    pub quantity: Quantity,
    pub unit_cost: Money,
}

/// Algorithme **FEFO** (*First Expired, First Out*) pur et déterministe (`RG-06`, `RG-09`).
///
/// - Sélectionne les lots avec `available_qty > 0` triés par `(expiry_date ASC NULLS LAST, batch_id ASC)`.
/// - Lorsque `include_expired == false` (ventes comptoir et transferts), tout lot dont
///   `expiry_date < today` est **strictement exclu** et comptabilisé dans `expired_millis`.
/// - Lorsque `include_expired == true` (casse/destruction de périmés, ajustement négatif), les lots
///   périmés sont éligibles et consommés en priorité (date la plus ancienne d'abord).
pub fn allocate_fefo(
    product_id: ProductId,
    lots: &[Lot],
    requested: Quantity,
    today: NaiveDate,
    include_expired: bool,
) -> Result<Vec<LotAllocation>, DomainError> {
    if requested.is_zero() {
        return Err(DomainError::NonPositiveQuantity(0));
    }

    let mut eligible: Vec<&Lot> = Vec::new();
    let mut available_valid_millis: i64 = 0;
    let mut expired_millis: i64 = 0;

    for lot in lots {
        if lot.product_id != product_id || lot.available_qty.is_zero() {
            continue;
        }
        let is_expired = lot.is_expired_on(today);
        if is_expired {
            expired_millis = expired_millis
                .checked_add(lot.available_qty.millis())
                .ok_or(DomainError::ArithmeticOverflow)?;
            if include_expired {
                eligible.push(lot);
                available_valid_millis = available_valid_millis
                    .checked_add(lot.available_qty.millis())
                    .ok_or(DomainError::ArithmeticOverflow)?;
            }
        } else {
            eligible.push(lot);
            available_valid_millis = available_valid_millis
                .checked_add(lot.available_qty.millis())
                .ok_or(DomainError::ArithmeticOverflow)?;
        }
    }

    if available_valid_millis < requested.millis() {
        return Err(DomainError::InsufficientStock {
            product_id,
            requested_millis: requested.millis(),
            available_millis: available_valid_millis,
            expired_millis,
        });
    }

    eligible.sort_by_key(|lot| (lot.expiry_date.unwrap_or(NaiveDate::MAX), lot.batch_id));

    let mut remaining = requested.millis();
    let mut allocations = Vec::new();

    for lot in eligible {
        if remaining == 0 {
            break;
        }
        let take_millis = remaining.min(lot.available_qty.millis());
        if take_millis > 0 {
            allocations.push(LotAllocation {
                batch_id: lot.batch_id,
                batch_number: lot.batch_number.clone(),
                expiry_date: lot.expiry_date,
                quantity: Quantity::from_positive_millis(take_millis)?,
                unit_cost: lot.unit_cost,
            });
            remaining -= take_millis;
        }
    }

    Ok(allocations)
}

/// Niveau de stock atomique pour un triplet `(product_id, warehouse_id, batch_id)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockLevel {
    pub product_id: ProductId,
    pub warehouse_id: WarehouseId,
    pub batch_id: Option<BatchId>,
    pub quantity: Quantity,
    pub version: i64,
}

impl StockLevel {
    /// Applique une variation signée en garantissant l'invariant `quantity >= 0` (`RG-06`).
    pub fn apply(&self, delta: SignedQuantity) -> Result<Self, DomainError> {
        let next_millis = self
            .quantity
            .millis()
            .checked_add(delta.signed_millis())
            .ok_or(DomainError::ArithmeticOverflow)?;
        if next_millis < 0 {
            return Err(DomainError::InsufficientStock {
                product_id: self.product_id,
                requested_millis: delta.abs_quantity()?.millis(),
                available_millis: self.quantity.millis(),
                expired_millis: 0,
            });
        }
        Ok(Self {
            product_id: self.product_id,
            warehouse_id: self.warehouse_id,
            batch_id: self.batch_id,
            quantity: Quantity::from_millis(next_millis)?,
            version: self.version.saturating_add(1),
        })
    }
}

/// Vérifie qu'un transfert porte bien sur deux dépôts distincts (`RG-16`).
pub fn ensure_distinct_warehouses(
    source: WarehouseId,
    destination: WarehouseId,
) -> Result<(), DomainError> {
    if source == destination {
        return Err(DomainError::TransferSameWarehouse(source));
    }
    Ok(())
}

/// Cycle de vie strict d'un transfert inter-dépôts (`in_transit → received | cancelled`, `RG-16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    InTransit,
    Received,
    Cancelled,
}

impl TransferStatus {
    /// Tous les statuts de transfert.
    pub const ALL: [Self; 3] = [Self::InTransit, Self::Received, Self::Cancelled];

    /// Représentation SQL/API canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InTransit => "in_transit",
            Self::Received => "received",
            Self::Cancelled => "cancelled",
        }
    }

    /// Vérifie si la transition `self -> next` est autorisée.
    #[must_use]
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::InTransit, Self::Received | Self::Cancelled)
        )
    }

    /// Valide la transition `self -> next` ou retourne une erreur typée.
    pub const fn ensure_transition(self, next: Self) -> Result<(), DomainError> {
        if self.can_transition_to(next) {
            Ok(())
        } else {
            Err(DomainError::InvalidTransferTransition {
                from: self,
                to: next,
            })
        }
    }
}

impl fmt::Display for TransferStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TransferStatus {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "in_transit" => Ok(Self::InTransit),
            "received" => Ok(Self::Received),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(DomainError::InvalidTransferStatus(other.to_owned())),
        }
    }
}

/// Cycle de vie strict d'une session d'inventaire physique (`open → counting → validated | cancelled`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InventorySessionStatus {
    Open,
    Counting,
    Validated,
    Cancelled,
}

impl InventorySessionStatus {
    /// Tous les statuts de session d'inventaire.
    pub const ALL: [Self; 4] = [Self::Open, Self::Counting, Self::Validated, Self::Cancelled];

    /// Représentation SQL/API canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Counting => "counting",
            Self::Validated => "validated",
            Self::Cancelled => "cancelled",
        }
    }

    /// Indique si la session accepte encore la saisie / mise à jour des comptages.
    #[must_use]
    pub const fn accepts_counts(self) -> bool {
        matches!(self, Self::Open | Self::Counting)
    }

    /// Vérifie si la transition `self -> next` est autorisée.
    #[must_use]
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Open, Self::Counting | Self::Cancelled)
                | (
                    Self::Counting,
                    Self::Counting | Self::Validated | Self::Cancelled
                )
        )
    }

    /// Valide la transition `self -> next` ou retourne une erreur typée.
    pub const fn ensure_transition(self, next: Self) -> Result<(), DomainError> {
        if self.can_transition_to(next) {
            Ok(())
        } else {
            Err(DomainError::InvalidInventoryTransition {
                from: self,
                to: next,
            })
        }
    }
}

impl fmt::Display for InventorySessionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for InventorySessionStatus {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "open" => Ok(Self::Open),
            "counting" => Ok(Self::Counting),
            "validated" => Ok(Self::Validated),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(DomainError::InvalidInventorySessionStatus(other.to_owned())),
        }
    }
}

/// Résultat pur du calcul d'écart quantitatif et valorisé (au CUMP) sur une ligne d'inventaire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InventoryLineVariance {
    /// Écart signé en millièmes (`counted - theoretical`).
    pub variance_millis: i64,
    /// Valorisation signée en centimes FCFA (`round_half_up(variance_millis * unit_cost / 1000)`).
    pub variance_value_centimes: i64,
}

/// Calcule l'écart quantitatif et sa valorisation au CUMP en arithmétique entière exacte (`RG-01`).
pub fn compute_inventory_line_variance(
    theoretical: Quantity,
    counted: Quantity,
    unit_cost: Money,
) -> Result<InventoryLineVariance, DomainError> {
    let variance_millis = counted
        .millis()
        .checked_sub(theoretical.millis())
        .ok_or(DomainError::ArithmeticOverflow)?;
    let num = i128::from(variance_millis)
        .checked_mul(i128::from(unit_cost.centimes()))
        .ok_or(DomainError::ArithmeticOverflow)?;
    let rounded = div_round_half_up_signed(num, 1_000)?;
    let variance_value_centimes =
        i64::try_from(rounded).map_err(|_| DomainError::ArithmeticOverflow)?;
    Ok(InventoryLineVariance {
        variance_millis,
        variance_value_centimes,
    })
}

/// Ligne de vente calculée en centimes FCFA sans aucun flottant (`RG-01`, `RG-02`, `RG-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComputedSaleLine {
    pub gross_ttc_centimes: Money,
    pub discount_centimes: Money,
    pub net_ttc_centimes: Money,
    pub vat_centimes: Money,
    pub net_unit_price_centimes: Money,
    pub below_cump: bool,
}

/// Totaux agrégés d'une vente comptoir (arrondis au FCFA entier sur le total — `RG-01`, `RG-02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComputedSaleTotals {
    pub subtotal_centimes: Money,
    pub discount_centimes: Money,
    pub vat_centimes: Money,
    pub total_centimes: Money,
}

/// Calcule une ligne de vente à partir du prix catalogue en base, de la quantité et de la remise.
pub fn compute_sale_line(
    product_id: ProductId,
    unit_price_ttc: Money,
    unit_cost: Money,
    qty: Quantity,
    vat_rate: VatRate,
    discount: DiscountRate,
    allow_fractional: bool,
) -> Result<ComputedSaleLine, DomainError> {
    if qty.is_zero() {
        return Err(DomainError::NonPositiveQuantity(0));
    }
    if !allow_fractional && !qty.is_whole() {
        return Err(DomainError::FractionalQuantityNotAllowed(product_id));
    }

    let gross_i128 = div_round_half_up_u128(
        u128::try_from(qty.millis()).map_err(|_| DomainError::ArithmeticOverflow)?
            * u128::try_from(unit_price_ttc.centimes())
                .map_err(|_| DomainError::ArithmeticOverflow)?,
        1_000,
    )?;
    let gross_centimes = i64::try_from(gross_i128).map_err(|_| DomainError::ArithmeticOverflow)?;

    let disc_bps = u128::try_from(discount.bps()).map_err(|_| DomainError::ArithmeticOverflow)?;
    let discount_i128 = div_round_half_up_u128(gross_i128 * disc_bps, 10_000)?;
    let discount_centimes =
        i64::try_from(discount_i128).map_err(|_| DomainError::ArithmeticOverflow)?;
    let net_ttc = gross_centimes
        .checked_sub(discount_centimes)
        .ok_or(DomainError::ArithmeticOverflow)?;

    // Prix unitaire net après remise (centimes) pour détecter une vente sous le CUMP (RG-11)
    let unit_price_u128 =
        u128::try_from(unit_price_ttc.centimes()).map_err(|_| DomainError::ArithmeticOverflow)?;
    let net_unit_u128 = div_round_half_up_u128(unit_price_u128 * (10_000 - disc_bps), 10_000)?;
    let net_unit_centimes =
        i64::try_from(net_unit_u128).map_err(|_| DomainError::ArithmeticOverflow)?;

    // TVA incluse dans le TTC (RG-02 : ht = round(ttc / (1 + taux)), vat = ttc - ht)
    let vat_bps = u128::try_from(vat_rate.bps()).map_err(|_| DomainError::ArithmeticOverflow)?;
    let net_ttc_u128 = u128::try_from(net_ttc).map_err(|_| DomainError::ArithmeticOverflow)?;
    let ht_u128 = div_round_half_up_u128(net_ttc_u128 * 10_000, 10_000 + vat_bps)?;
    let vat_centimes = i64::try_from(net_ttc_u128.saturating_sub(ht_u128))
        .map_err(|_| DomainError::ArithmeticOverflow)?;

    Ok(ComputedSaleLine {
        gross_ttc_centimes: Money::from_centimes(gross_centimes)?,
        discount_centimes: Money::from_centimes(discount_centimes)?,
        net_ttc_centimes: Money::from_centimes(net_ttc)?,
        vat_centimes: Money::from_centimes(vat_centimes)?,
        net_unit_price_centimes: Money::from_centimes(net_unit_centimes)?,
        below_cump: unit_cost.centimes() > 0 && net_unit_centimes < unit_cost.centimes(),
    })
}

/// Agrège les totaux de la vente en centimes puis arrondit au FCFA entier (`RG-01`, `RG-02`).
pub fn compute_sale_totals(lines: &[ComputedSaleLine]) -> Result<ComputedSaleTotals, DomainError> {
    if lines.is_empty() {
        return Err(DomainError::EmptyStockOperationLines);
    }
    let mut sum_gross: i64 = 0;
    let mut sum_discount: i64 = 0;
    let mut sum_vat: i64 = 0;

    for line in lines {
        sum_gross = sum_gross
            .checked_add(line.gross_ttc_centimes.centimes())
            .ok_or(DomainError::ArithmeticOverflow)?;
        sum_discount = sum_discount
            .checked_add(line.discount_centimes.centimes())
            .ok_or(DomainError::ArithmeticOverflow)?;
        sum_vat = sum_vat
            .checked_add(line.vat_centimes.centimes())
            .ok_or(DomainError::ArithmeticOverflow)?;
    }

    let subtotal_rounded = Money::from_centimes(sum_gross)?.round_fcfa()?;
    let discount_rounded = Money::from_centimes(sum_discount)?.round_fcfa()?;
    let clamped_discount = if discount_rounded.centimes() > subtotal_rounded.centimes() {
        subtotal_rounded
    } else {
        discount_rounded
    };
    let total_centimes = subtotal_rounded
        .centimes()
        .checked_sub(clamped_discount.centimes())
        .ok_or(DomainError::ArithmeticOverflow)?;
    let vat_rounded = Money::from_centimes(sum_vat)?.round_fcfa()?;
    let clamped_vat = if vat_rounded.centimes() > total_centimes {
        Money::from_centimes(total_centimes)?
    } else {
        vat_rounded
    };

    Ok(ComputedSaleTotals {
        subtotal_centimes: subtotal_rounded,
        discount_centimes: clamped_discount,
        vat_centimes: clamped_vat,
        total_centimes: Money::from_centimes(total_centimes)?,
    })
}

/// Événement de domaine persisté dans le Transactional Outbox (`domain_events_outbox`)
/// dans la **même transaction** que le mouvement de stock (consommé au P10 par `sunustock-worker`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event_type", rename_all = "snake_case")]
pub enum DomainEvent {
    /// Émis à chaque mouvement de stock (vente, casse/vol, ajustement, transfert, inventaire).
    StockChanged {
        product_id: ProductId,
        warehouse_id: WarehouseId,
        batch_id: Option<BatchId>,
        movement_id: StockMovementId,
        movement_type: MovementType,
        signed_quantity_millis: i64,
        balance_after_millis: i64,
        reference_type: String,
        reference_id: Option<Uuid>,
        actor_id: UserId,
        occurred_at: DateTime<Utc>,
    },
    /// Émis lorsqu'après un mouvement le stock valide d'un dépôt atteint ou passe sous le seuil (`RG-18`).
    StockBelowThreshold {
        product_id: ProductId,
        warehouse_id: WarehouseId,
        available_quantity_millis: i64,
        min_threshold_millis: i64,
        stock_status: StockStatus,
        occurred_at: DateTime<Utc>,
    },
    /// Émis lorsqu'un lot actif manipulé approche de sa date de péremption (`<= 30 j` ou expiré, `RG-19`).
    LotNearExpiry {
        product_id: ProductId,
        warehouse_id: WarehouseId,
        batch_id: BatchId,
        batch_number: String,
        expiry_date: NaiveDate,
        days_remaining: i64,
        severity: String,
        available_quantity_millis: i64,
        occurred_at: DateTime<Utc>,
    },
    /// Émis lorsqu'un règlement fournisseur Wave est confirmé (`paid` / `succeeded` ou `resolved_supplier`).
    SupplierPaymentConfirmed {
        payment_id: PaymentId,
        purchase_order_id: PurchaseOrderId,
        order_number: String,
        supplier_name: String,
        amount_centimes: i64,
        wave_reference: Option<String>,
        simulated: bool,
        occurred_at: DateTime<Utc>,
    },
    /// Émis lorsqu'un règlement fournisseur Wave échoue définitivement (`failed`).
    SupplierPaymentFailed {
        payment_id: PaymentId,
        purchase_order_id: PurchaseOrderId,
        order_number: String,
        supplier_name: String,
        amount_centimes: i64,
        reason: String,
        simulated: bool,
        occurred_at: DateTime<Utc>,
    },
    /// Émis lorsqu'un litige est ouvert sur un règlement fournisseur (`dispute_opened`).
    SupplierPaymentDisputed {
        payment_id: PaymentId,
        purchase_order_id: PurchaseOrderId,
        order_number: String,
        supplier_name: String,
        amount_centimes: i64,
        reason: String,
        occurred_at: DateTime<Utc>,
    },
    /// Alerte de sécurité paiement (changement récent de `wave_phone` < 24 h ou incohérence webhook).
    SupplierPaymentSecurityAlert {
        payment_id: Option<PaymentId>,
        purchase_order_id: Option<PurchaseOrderId>,
        alert_code: String,
        summary: String,
        occurred_at: DateTime<Utc>,
    },
}

impl DomainEvent {
    /// Identifiant canonique du type d'événement stocké dans `domain_events_outbox.event_type`.
    #[must_use]
    pub const fn event_type(&self) -> &'static str {
        match self {
            Self::StockChanged { .. } => "stock.changed",
            Self::StockBelowThreshold { .. } => "stock.below_threshold",
            Self::LotNearExpiry { .. } => "stock.lot_near_expiry",
            Self::SupplierPaymentConfirmed { .. } => "payment.confirmed",
            Self::SupplierPaymentFailed { .. } => "payment.failed",
            Self::SupplierPaymentDisputed { .. } => "payment.disputed",
            Self::SupplierPaymentSecurityAlert { .. } => "payment.security_alert",
        }
    }

    /// Type d'agrégat cible stocké dans `domain_events_outbox.aggregate_type`.
    #[must_use]
    pub const fn aggregate_type(&self) -> &'static str {
        match self {
            Self::StockChanged { .. } | Self::StockBelowThreshold { .. } => "stock_level",
            Self::LotNearExpiry { .. } => "product_batch",
            Self::SupplierPaymentConfirmed { .. }
            | Self::SupplierPaymentFailed { .. }
            | Self::SupplierPaymentDisputed { .. }
            | Self::SupplierPaymentSecurityAlert { .. } => "supplier_payment",
        }
    }

    /// Identifiant d'agrégat stocké dans `domain_events_outbox.aggregate_id`.
    #[must_use]
    pub const fn aggregate_id(&self) -> Uuid {
        match self {
            Self::StockChanged { product_id, .. }
            | Self::StockBelowThreshold { product_id, .. } => product_id.as_uuid(),
            Self::LotNearExpiry { batch_id, .. } => batch_id.as_uuid(),
            Self::SupplierPaymentConfirmed { payment_id, .. }
            | Self::SupplierPaymentFailed { payment_id, .. }
            | Self::SupplierPaymentDisputed { payment_id, .. } => payment_id.as_uuid(),
            Self::SupplierPaymentSecurityAlert {
                payment_id,
                purchase_order_id,
                ..
            } => {
                if let Some(id) = payment_id {
                    id.as_uuid()
                } else if let Some(po_id) = purchase_order_id {
                    po_id.as_uuid()
                } else {
                    Uuid::nil()
                }
            }
        }
    }

    /// Horodatage métier de l'événement.
    #[must_use]
    pub const fn occurred_at(&self) -> DateTime<Utc> {
        match self {
            Self::StockChanged { occurred_at, .. }
            | Self::StockBelowThreshold { occurred_at, .. }
            | Self::LotNearExpiry { occurred_at, .. }
            | Self::SupplierPaymentConfirmed { occurred_at, .. }
            | Self::SupplierPaymentFailed { occurred_at, .. }
            | Self::SupplierPaymentDisputed { occurred_at, .. }
            | Self::SupplierPaymentSecurityAlert { occurred_at, .. } => *occurred_at,
        }
    }
}

/// Évalue si un lot actif déclenche un événement `LotNearExpiry` (`J-30`, `J-7` ou expiré — `RG-19`).
#[must_use]
pub fn evaluate_lot_near_expiry(
    lot: &Lot,
    warehouse_id: WarehouseId,
    today: NaiveDate,
    occurred_at: DateTime<Utc>,
) -> Option<DomainEvent> {
    if lot.available_qty.is_zero() {
        return None;
    }
    let expiry_date = lot.expiry_date?;
    let days_remaining = (expiry_date - today).num_days();
    let severity = if days_remaining < 0 {
        "expired"
    } else if days_remaining <= EXPIRY_CRITICAL_DAYS {
        "critical"
    } else if days_remaining <= EXPIRY_WARNING_DAYS {
        "warning"
    } else {
        return None;
    };

    Some(DomainEvent::LotNearExpiry {
        product_id: lot.product_id,
        warehouse_id,
        batch_id: lot.batch_id,
        batch_number: lot.batch_number.as_str().to_owned(),
        expiry_date,
        days_remaining,
        severity: severity.to_owned(),
        available_quantity_millis: lot.available_qty.millis(),
        occurred_at,
    })
}

fn div_round_half_up_u128(numerator: u128, denominator: u128) -> Result<u128, DomainError> {
    if denominator == 0 {
        return Err(DomainError::ArithmeticOverflow);
    }
    let half = denominator / 2;
    numerator
        .checked_add(half)
        .map(|sum| sum / denominator)
        .ok_or(DomainError::ArithmeticOverflow)
}

fn div_round_half_up_signed(numerator: i128, denominator: i128) -> Result<i128, DomainError> {
    if denominator <= 0 {
        return Err(DomainError::ArithmeticOverflow);
    }
    let half = denominator / 2;
    if numerator >= 0 {
        numerator
            .checked_add(half)
            .map(|sum| sum / denominator)
            .ok_or(DomainError::ArithmeticOverflow)
    } else {
        let abs = numerator
            .checked_neg()
            .ok_or(DomainError::ArithmeticOverflow)?;
        let rounded_abs = abs
            .checked_add(half)
            .map(|sum| sum / denominator)
            .ok_or(DomainError::ArithmeticOverflow)?;
        rounded_abs
            .checked_neg()
            .ok_or(DomainError::ArithmeticOverflow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    fn sample_date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap_or(NaiveDate::MIN)
    }

    #[test]
    fn validates_signed_quantity_coherence_with_every_movement_type() -> Result<(), DomainError> {
        for mt in [
            MovementType::Reception,
            MovementType::TransferIn,
            MovementType::CustomerReturn,
        ] {
            assert!(SignedQuantity::for_movement(mt, 1_000)?.is_inflow());
            assert!(SignedQuantity::for_movement(mt, -1_000).is_err());
            assert!(SignedQuantity::for_movement(mt, 0).is_err());
        }

        for mt in [
            MovementType::Sale,
            MovementType::Breakage,
            MovementType::Theft,
            MovementType::TransferOut,
        ] {
            assert!(SignedQuantity::for_movement(mt, -1_000)?.is_outflow());
            assert!(SignedQuantity::for_movement(mt, 1_000).is_err());
            assert!(SignedQuantity::for_movement(mt, 0).is_err());
        }

        // Adjustment accepts both positive and negative, never zero
        assert!(SignedQuantity::for_movement(MovementType::Adjustment, 500)?.is_inflow());
        assert!(SignedQuantity::for_movement(MovementType::Adjustment, -500)?.is_outflow());
        assert!(SignedQuantity::for_movement(MovementType::Adjustment, 0).is_err());
        Ok(())
    }

    #[test]
    fn enforces_mandatory_reason_and_doc_references() -> Result<(), DomainError> {
        for mt in [
            MovementType::Breakage,
            MovementType::Theft,
            MovementType::Adjustment,
            MovementType::CustomerReturn,
        ] {
            assert!(MovementReason::validate_for(mt, None).is_err());
            assert!(MovementReason::validate_for(mt, Some("abc")).is_err());
            assert!(MovementReason::validate_for(mt, Some("Casse au déchargement"))?.is_some());
        }

        assert!(MovementReason::validate_for(MovementType::Sale, None)?.is_none());
        let composed = MovementReason::compose("casse", "Sac éventré en rayon")?;
        assert_eq!(composed.as_str(), "[casse] Sac éventré en rayon");
        assert!(MovementReason::compose("c", "trop court").is_err());

        assert_eq!(
            SaleReceiptNumber::parse("vnt-2026-0001")?.as_str(),
            "VNT-2026-0001"
        );
        assert_eq!(
            TransferReference::parse("trf-2026-0042")?.as_str(),
            "TRF-2026-0042"
        );
        assert_eq!(
            InventoryReference::parse("inv-2026-0007")?.as_str(),
            "INV-2026-0007"
        );
        assert!(SaleReceiptNumber::parse("BC-2026-0001").is_err());
        assert!(TransferReference::parse("TRF-2026-0000").is_err());
        Ok(())
    }

    #[test]
    fn fefo_allocates_earliest_non_expired_first_and_excludes_expired() -> Result<(), DomainError> {
        let pid = ProductId::new();
        let today = sample_date(2026, 12, 6);
        let cost = Money::from_fcfa(2_000)?;

        let lot_expired = Lot {
            batch_id: BatchId::new(),
            product_id: pid,
            batch_number: BatchNumber::parse("LOT-EXPIRED")?,
            expiry_date: Some(sample_date(2026, 12, 1)),
            available_qty: Quantity::from_units(10)?,
            unit_cost: cost,
        };
        let lot_far = Lot {
            batch_id: BatchId::new(),
            product_id: pid,
            batch_number: BatchNumber::parse("LOT-FAR")?,
            expiry_date: Some(sample_date(2027, 6, 1)),
            available_qty: Quantity::from_units(10)?,
            unit_cost: cost,
        };
        let lot_soon = Lot {
            batch_id: BatchId::new(),
            product_id: pid,
            batch_number: BatchNumber::parse("LOT-SOON")?,
            expiry_date: Some(sample_date(2026, 12, 20)),
            available_qty: Quantity::from_units(3)?,
            unit_cost: cost,
        };
        let lot_mid = Lot {
            batch_id: BatchId::new(),
            product_id: pid,
            batch_number: BatchNumber::parse("LOT-MID")?,
            expiry_date: Some(sample_date(2027, 2, 1)),
            available_qty: Quantity::from_units(4)?,
            unit_cost: cost,
        };

        // Désordre volontaire en entrée ; vente de 6 unités -> 3 sur LOT-SOON + 3 sur LOT-MID (LOT-EXPIRED exclu)
        let lots = vec![
            lot_far.clone(),
            lot_expired.clone(),
            lot_mid.clone(),
            lot_soon.clone(),
        ];
        let alloc = allocate_fefo(pid, &lots, Quantity::from_units(6)?, today, false)?;
        assert_eq!(alloc.len(), 2);
        assert_eq!(alloc[0].batch_id, lot_soon.batch_id);
        assert_eq!(alloc[0].quantity, Quantity::from_units(3)?);
        assert_eq!(alloc[1].batch_id, lot_mid.batch_id);
        assert_eq!(alloc[1].quantity, Quantity::from_units(3)?);

        // Si on demande 18 unités (valide = 17, périmé = 10) -> InsufficientStock précis
        let err = allocate_fefo(pid, &lots, Quantity::from_units(18)?, today, false);
        assert_eq!(
            err,
            Err(DomainError::InsufficientStock {
                product_id: pid,
                requested_millis: 18_000,
                available_millis: 17_000,
                expired_millis: 10_000,
            })
        );

        // En casse (include_expired = true), le lot périmé est bien consommé en premier !
        let breakage_alloc = allocate_fefo(pid, &lots, Quantity::from_units(8)?, today, true)?;
        assert_eq!(breakage_alloc.len(), 1);
        assert_eq!(breakage_alloc[0].batch_id, lot_expired.batch_id);
        assert_eq!(breakage_alloc[0].quantity, Quantity::from_units(8)?);
        Ok(())
    }

    #[test]
    fn exhaustive_transfer_and_inventory_state_machines() -> Result<(), DomainError> {
        for from in TransferStatus::ALL {
            for to in TransferStatus::ALL {
                let allowed = matches!(
                    (from, to),
                    (
                        TransferStatus::InTransit,
                        TransferStatus::Received | TransferStatus::Cancelled
                    )
                );
                assert_eq!(from.can_transition_to(to), allowed);
                assert_eq!(from.ensure_transition(to).is_ok(), allowed);
            }
        }

        for from in InventorySessionStatus::ALL {
            for to in InventorySessionStatus::ALL {
                let allowed = matches!(
                    (from, to),
                    (
                        InventorySessionStatus::Open,
                        InventorySessionStatus::Counting | InventorySessionStatus::Cancelled
                    ) | (
                        InventorySessionStatus::Counting,
                        InventorySessionStatus::Counting
                            | InventorySessionStatus::Validated
                            | InventorySessionStatus::Cancelled
                    )
                );
                assert_eq!(from.can_transition_to(to), allowed);
                assert_eq!(from.ensure_transition(to).is_ok(), allowed);
            }
        }

        let wh = WarehouseId::from_uuid(Uuid::now_v7());
        assert_eq!(
            ensure_distinct_warehouses(wh, wh),
            Err(DomainError::TransferSameWarehouse(wh))
        );
        ensure_distinct_warehouses(wh, WarehouseId::from_uuid(Uuid::now_v7()))?;
        Ok(())
    }

    #[test]
    fn sale_totals_discounts_below_cump_and_inventory_variance() -> Result<(), DomainError> {
        let pid = ProductId::new();
        let price = Money::from_fcfa(1_000)?;
        let cost = Money::from_fcfa(800)?;

        // Seller autorisé <= 10 %, refusé à 11 %
        let d10 = DiscountRate::from_bps(1_000)?;
        d10.ensure_allowed_for_role(Role::Seller)?;
        let d25 = DiscountRate::from_bps(2_500)?;
        assert!(d25.ensure_allowed_for_role(Role::Seller).is_err());
        d25.ensure_allowed_for_role(Role::StockManager)?;

        // Remise 25 % -> net 750 FCFA < CUMP 800 FCFA => below_cump == true
        let line = compute_sale_line(
            pid,
            price,
            cost,
            Quantity::from_units(2)?,
            VatRate::Standard,
            d25,
            false,
        )?;
        assert!(line.below_cump);
        assert_eq!(line.gross_ttc_centimes.centimes(), 200_000);
        assert_eq!(line.discount_centimes.centimes(), 50_000);
        assert_eq!(line.net_ttc_centimes.centimes(), 150_000);

        // Quantité fractionnaire refusée si allow_fractional == false
        assert!(matches!(
            compute_sale_line(
                pid,
                price,
                cost,
                Quantity::from_millis(1_500)?,
                VatRate::Standard,
                DiscountRate::ZERO,
                false,
            ),
            Err(DomainError::FractionalQuantityNotAllowed(_))
        ));

        let totals = compute_sale_totals(&[line])?;
        assert_eq!(totals.total_centimes.centimes(), 150_000);

        // Écart d'inventaire négatif et positif valorisés au CUMP
        let neg_var = compute_inventory_line_variance(
            Quantity::from_units(20)?,
            Quantity::from_units(18)?,
            Money::from_fcfa(4_100)?,
        )?;
        assert_eq!(neg_var.variance_millis, -2_000);
        assert_eq!(neg_var.variance_value_centimes, -820_000);

        let pos_var = compute_inventory_line_variance(
            Quantity::from_millis(1_000)?,
            Quantity::from_millis(2_500)?,
            Money::from_fcfa(1_000)?,
        )?;
        assert_eq!(pos_var.variance_millis, 1_500);
        assert_eq!(pos_var.variance_value_centimes, 150_000);
        Ok(())
    }

    #[test]
    fn evaluates_lot_near_expiry_severities() -> Result<(), DomainError> {
        let pid = ProductId::new();
        let wh = WarehouseId::from_uuid(Uuid::now_v7());
        let today = sample_date(2026, 12, 6);
        let now = Utc::now();

        let make_lot = |days: i64| -> Result<Lot, DomainError> {
            Ok(Lot {
                batch_id: BatchId::new(),
                product_id: pid,
                batch_number: BatchNumber::parse("LOT-TEST")?,
                expiry_date: Some(today + chrono::Duration::days(days)),
                available_qty: Quantity::from_units(5)?,
                unit_cost: Money::from_fcfa(500)?,
            })
        };

        assert!(evaluate_lot_near_expiry(&make_lot(45)?, wh, today, now).is_none());
        assert!(matches!(
            evaluate_lot_near_expiry(&make_lot(20)?, wh, today, now),
            Some(DomainEvent::LotNearExpiry { severity, .. }) if severity == "warning"
        ));
        assert!(matches!(
            evaluate_lot_near_expiry(&make_lot(5)?, wh, today, now),
            Some(DomainEvent::LotNearExpiry { severity, .. }) if severity == "critical"
        ));
        assert!(matches!(
            evaluate_lot_near_expiry(&make_lot(-1)?, wh, today, now),
            Some(DomainEvent::LotNearExpiry { severity, .. }) if severity == "expired"
        ));
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Tests de propriétés (proptest) : quelle que soit la séquence d'opérations
    // valides, stock >= 0 et SUM(mouvements) == stock_level pour chaque clé.
    // -------------------------------------------------------------------------
    #[derive(Debug, Clone)]
    enum Op {
        Receive {
            wh: usize,
            lot: usize,
            qty: i64,
        },
        Sale {
            wh: usize,
            qty: i64,
        },
        Breakage {
            wh: usize,
            lot: usize,
            qty: i64,
        },
        Adjust {
            wh: usize,
            lot: usize,
            delta: i64,
        },
        Transfer {
            from_wh: usize,
            to_wh: usize,
            qty: i64,
        },
    }

    fn op_strategy() -> impl Strategy<Value = Op> {
        prop_oneof![
            (0..2usize, 0..3usize, 1_000i64..20_000i64).prop_map(|(wh, lot, qty)| Op::Receive {
                wh,
                lot,
                qty
            }),
            (0..2usize, 1_000i64..15_000i64).prop_map(|(wh, qty)| Op::Sale { wh, qty }),
            (0..2usize, 0..3usize, 500i64..5_000i64).prop_map(|(wh, lot, qty)| Op::Breakage {
                wh,
                lot,
                qty
            }),
            (0..2usize, 0..3usize, -5_000i64..5_000i64)
                .prop_filter("non-zero delta", |&(_, _, d)| d != 0)
                .prop_map(|(wh, lot, delta)| Op::Adjust { wh, lot, delta }),
            (0..2usize, 1_000i64..10_000i64).prop_map(|(from_wh, qty)| Op::Transfer {
                from_wh,
                to_wh: 1 - from_wh,
                qty,
            }),
        ]
    }

    proptest! {
        #[test]
        fn prop_stock_always_non_negative_and_equals_sum_of_movements(
            ops in proptest::collection::vec(op_strategy(), 1..80)
        ) {
            let pid = ProductId::new();
            let warehouses = [
                WarehouseId::from_uuid(Uuid::now_v7()),
                WarehouseId::from_uuid(Uuid::now_v7()),
            ];
            let today = sample_date(2026, 12, 6);
            let lot_specs = [
                (BatchId::new(), "LOT-EXP", sample_date(2026, 12, 1)),  // expiré
                (BatchId::new(), "LOT-A",   sample_date(2027, 1, 15)),  // valide proche
                (BatchId::new(), "LOT-B",   sample_date(2027, 6, 30)),  // valide lointain
            ];
            let cost = Money::from_centimes(100_000).unwrap_or(Money::from_centimes(0).unwrap_or_else(|_| unreachable!()));

            let mut levels: BTreeMap<(WarehouseId, BatchId), StockLevel> = BTreeMap::new();
            let mut movements: Vec<(WarehouseId, BatchId, SignedQuantity)> = Vec::new();

            for op in ops {
                match op {
                    Op::Receive { wh, lot, qty } => {
                        let w = warehouses[wh];
                        let b = lot_specs[lot].0;
                        if let Ok(q) = Quantity::from_positive_millis(qty)
                            && let Ok(delta) = SignedQuantity::inflow(MovementType::Reception, q)
                        {
                            let current = levels.entry((w, b)).or_insert(StockLevel {
                                product_id: pid,
                                warehouse_id: w,
                                batch_id: Some(b),
                                quantity: Quantity::ZERO,
                                version: 1,
                            });
                            if let Ok(next) = current.apply(delta) {
                                *current = next;
                                movements.push((w, b, delta));
                            }
                        }
                    }
                    Op::Sale { wh, qty } => {
                        let w = warehouses[wh];
                        let lots_snapshot: Vec<Lot> = lot_specs
                            .iter()
                            .filter_map(|(bid, bnum, exp)| {
                                let avail = levels
                                    .get(&(w, *bid))
                                    .map_or(Quantity::ZERO, |sl| sl.quantity);
                                Some(Lot {
                                    batch_id: *bid,
                                    product_id: pid,
                                    batch_number: BatchNumber::parse(bnum).ok()?,
                                    expiry_date: Some(*exp),
                                    available_qty: avail,
                                    unit_cost: cost,
                                })
                            })
                            .collect();
                        if let Ok(req) = Quantity::from_positive_millis(qty)
                            && let Ok(allocs) = allocate_fefo(pid, &lots_snapshot, req, today, false)
                        {
                            for alloc in allocs {
                                // Aucun lot expiré ne doit jamais être vendu !
                                prop_assert!(alloc.expiry_date.is_none_or(|d| d >= today));
                                if let Ok(delta) = SignedQuantity::outflow(MovementType::Sale, alloc.quantity)
                                    && let Some(sl) = levels.get_mut(&(w, alloc.batch_id))
                                    && let Ok(next) = sl.apply(delta)
                                {
                                    *sl = next;
                                    movements.push((w, alloc.batch_id, delta));
                                }
                            }
                        }
                    }
                    Op::Breakage { wh, lot, qty } => {
                        let w = warehouses[wh];
                        let b = lot_specs[lot].0;
                        if let Ok(q) = Quantity::from_positive_millis(qty)
                            && let Ok(delta) = SignedQuantity::outflow(MovementType::Breakage, q)
                            && let Some(sl) = levels.get_mut(&(w, b))
                            && let Ok(next) = sl.apply(delta)
                        {
                            *sl = next;
                            movements.push((w, b, delta));
                        }
                    }
                    Op::Adjust { wh, lot, delta } => {
                        let w = warehouses[wh];
                        let b = lot_specs[lot].0;
                        if let Ok(sq) = SignedQuantity::for_movement(MovementType::Adjustment, delta) {
                            let current = levels.entry((w, b)).or_insert(StockLevel {
                                product_id: pid,
                                warehouse_id: w,
                                batch_id: Some(b),
                                quantity: Quantity::ZERO,
                                version: 1,
                            });
                            if let Ok(next) = current.apply(sq) {
                                *current = next;
                                movements.push((w, b, sq));
                            }
                        }
                    }
                    Op::Transfer { from_wh, to_wh, qty } => {
                        let src = warehouses[from_wh];
                        let dst = warehouses[to_wh];
                        let lots_snapshot: Vec<Lot> = lot_specs
                            .iter()
                            .filter_map(|(bid, bnum, exp)| {
                                let avail = levels
                                    .get(&(src, *bid))
                                    .map_or(Quantity::ZERO, |sl| sl.quantity);
                                Some(Lot {
                                    batch_id: *bid,
                                    product_id: pid,
                                    batch_number: BatchNumber::parse(bnum).ok()?,
                                    expiry_date: Some(*exp),
                                    available_qty: avail,
                                    unit_cost: cost,
                                })
                            })
                            .collect();
                        if ensure_distinct_warehouses(src, dst).is_ok()
                            && let Ok(req) = Quantity::from_positive_millis(qty)
                            && let Ok(allocs) = allocate_fefo(pid, &lots_snapshot, req, today, false)
                        {
                            for alloc in allocs {
                                if let (Ok(out_d), Ok(in_d)) = (
                                    SignedQuantity::outflow(MovementType::TransferOut, alloc.quantity),
                                    SignedQuantity::inflow(MovementType::TransferIn, alloc.quantity),
                                ) {
                                    if let Some(src_sl) = levels.get_mut(&(src, alloc.batch_id))
                                        && let Ok(next_src) = src_sl.apply(out_d)
                                    {
                                        *src_sl = next_src;
                                        movements.push((src, alloc.batch_id, out_d));
                                    }
                                    let dst_sl = levels.entry((dst, alloc.batch_id)).or_insert(StockLevel {
                                        product_id: pid,
                                        warehouse_id: dst,
                                        batch_id: Some(alloc.batch_id),
                                        quantity: Quantity::ZERO,
                                        version: 1,
                                    });
                                    if let Ok(next_dst) = dst_sl.apply(in_d) {
                                        *dst_sl = next_dst;
                                        movements.push((dst, alloc.batch_id, in_d));
                                    }
                                }
                            }
                        }
                    }
                }

                // Invariant vérifié APRÈS CHAQUE OPÉRATION : aucun stock négatif
                for sl in levels.values() {
                    prop_assert!(sl.quantity.millis() >= 0);
                }
            }

            // Invariant global final : SUM(mouvements) == stock_level pour chaque (warehouse, batch)
            let mut sums: BTreeMap<(WarehouseId, BatchId), i64> = BTreeMap::new();
            for (w, b, sq) in movements {
                *sums.entry((w, b)).or_insert(0) += sq.signed_millis();
            }

            for ((w, b), sl) in &levels {
                let sum_mvt = sums.get(&(*w, *b)).copied().unwrap_or(0);
                prop_assert_eq!(sl.quantity.millis(), sum_mvt);
                prop_assert!(sl.quantity.millis() >= 0);
            }
            for ((w, b), sum_mvt) in &sums {
                let lvl = levels.get(&(*w, *b)).map_or(0, |sl| sl.quantity.millis());
                prop_assert_eq!(lvl, *sum_mvt);
            }
        }
    }
}
