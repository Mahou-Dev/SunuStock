//! Modèle métier pur du sous-domaine **Catalogue** (`SunuStock`).
//!
//! Sources de vérité : `docs/domain-model.md` (`RG-01` à `RG-05`, `RG-08`, `RG-18`, `RG-25`).
//! Zéro dépendance I/O, HTTP ou base de données.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

use crate::{Barcode, DomainError, Money, Quantity};

/// Profondeur maximale de la hiérarchie de catégories : Famille (1) → Sous-famille (2) (`RG-04`).
pub const MAX_CATEGORY_DEPTH: usize = 2;

/// Identifiant fortement typé d'une catégorie (`UUIDv7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CategoryId(Uuid);

impl CategoryId {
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

impl Default for CategoryId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for CategoryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Identifiant fortement typé d'un produit (`UUIDv7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProductId(Uuid);

impl ProductId {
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

impl Default for ProductId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ProductId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Identifiant fortement typé d'un dépôt (`UUIDv7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WarehouseId(Uuid);

impl WarehouseId {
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

impl fmt::Display for WarehouseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Code unique normalisé d'une catégorie (ex. `FAM-GROS`, `CAT-CIM`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CategoryCode(String);

impl CategoryCode {
    /// Longueur minimale d'un code catégorie.
    pub const MIN_LEN: usize = 2;
    /// Longueur maximale (alignée sur `VARCHAR(32)`).
    pub const MAX_LEN: usize = 32;

    /// Valide et normalise (trim + majuscules ASCII) un code catégorie.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let normalized = raw.trim().to_ascii_uppercase();
        if normalized.len() < Self::MIN_LEN
            || normalized.len() > Self::MAX_LEN
            || !normalized
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        {
            return Err(DomainError::InvalidCategoryCode(raw.to_owned()));
        }
        Ok(Self(normalized))
    }

    /// Retourne la chaîne normalisée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CategoryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Libellé validé d'une catégorie (`2..=120` caractères, aligné sur `VARCHAR(120)`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CategoryName(String);

impl CategoryName {
    /// Longueur minimale en caractères.
    pub const MIN_LEN: usize = 2;
    /// Longueur maximale en caractères.
    pub const MAX_LEN: usize = 120;

    /// Valide et nettoie (trim) un libellé de catégorie.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        let len = trimmed.chars().count();
        if !(Self::MIN_LEN..=Self::MAX_LEN).contains(&len) {
            return Err(DomainError::InvalidCategoryName(raw.to_owned()));
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Retourne le libellé validé.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CategoryName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Référence interne produit unique normalisée (ex. `SUNU-01-001`, `PRD-000142`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sku(String);

impl Sku {
    /// Longueur minimale d'un SKU.
    pub const MIN_LEN: usize = 2;
    /// Longueur maximale (alignée sur `VARCHAR(64)`).
    pub const MAX_LEN: usize = 64;

    /// Valide et normalise (trim + majuscules ASCII) un SKU produit.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let normalized = raw.trim().to_ascii_uppercase();
        if normalized.len() < Self::MIN_LEN
            || normalized.len() > Self::MAX_LEN
            || !normalized
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        {
            return Err(DomainError::InvalidSku(raw.to_owned()));
        }
        Ok(Self(normalized))
    }

    /// Retourne la chaîne normalisée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sku {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Nom validé d'un produit (`2..=200` caractères, aligné sur `VARCHAR(200)`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProductName(String);

impl ProductName {
    /// Longueur minimale en caractères.
    pub const MIN_LEN: usize = 2;
    /// Longueur maximale en caractères.
    pub const MAX_LEN: usize = 200;

    /// Valide et nettoie (trim) un nom de produit.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        let len = trimmed.chars().count();
        if !(Self::MIN_LEN..=Self::MAX_LEN).contains(&len) {
            return Err(DomainError::InvalidProductName(raw.to_owned()));
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Retourne le nom validé.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProductName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Unité de mesure de base d'un produit (alignée sur l'enum PostgreSQL `unit_of_measure`, `RG-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitOfMeasure {
    Unit,
    Kg,
    G,
    M,
    L,
    Box,
    Pack,
    Bag,
}

impl UnitOfMeasure {
    /// Représentation SQL/API canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unit => "unit",
            Self::Kg => "kg",
            Self::G => "g",
            Self::M => "m",
            Self::L => "l",
            Self::Box => "box",
            Self::Pack => "pack",
            Self::Bag => "bag",
        }
    }
}

impl fmt::Display for UnitOfMeasure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for UnitOfMeasure {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "unit" => Ok(Self::Unit),
            "kg" => Ok(Self::Kg),
            "g" => Ok(Self::G),
            "m" => Ok(Self::M),
            "l" => Ok(Self::L),
            "box" => Ok(Self::Box),
            "pack" => Ok(Self::Pack),
            "bag" => Ok(Self::Bag),
            other => Err(DomainError::InvalidUnitOfMeasure(other.to_owned())),
        }
    }
}

/// Taux de TVA Sénégal en points de base (`0` = exonéré, `1800` = 18 % normal — `RG-02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VatRate {
    /// Exonéré (0 %).
    Exempt,
    /// Taux normal Sénégal (18 %, soit `1800 bps`).
    Standard,
}

impl VatRate {
    /// Construit un taux de TVA depuis des points de base (`0` ou `1800`).
    pub const fn from_bps(bps: i16) -> Result<Self, DomainError> {
        match bps {
            0 => Ok(Self::Exempt),
            1800 => Ok(Self::Standard),
            other => Err(DomainError::InvalidVatRate(other)),
        }
    }

    /// Retourne le taux en points de base (`0` ou `1800`).
    #[must_use]
    pub const fn bps(self) -> i16 {
        match self {
            Self::Exempt => 0,
            Self::Standard => 1800,
        }
    }
}

/// Conditionnement d'achat fournisseur (ex. *Carton de 24*, facteur strictement positif — `RG-05`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagingConversion {
    label: String,
    factor: Quantity,
}

impl PackagingConversion {
    /// Longueur maximale du libellé de conditionnement (alignée sur `VARCHAR(50)`).
    pub const MAX_LABEL_LEN: usize = 50;

    /// Valide et construit un conditionnement fournisseur (`factor > 0`).
    pub fn new(label: &str, factor: Quantity) -> Result<Self, DomainError> {
        let trimmed = label.trim();
        let len = trimmed.chars().count();
        if trimmed.is_empty() || len > Self::MAX_LABEL_LEN {
            return Err(DomainError::InvalidPackaging(
                "le libellé de conditionnement doit contenir entre 1 et 50 caractères".to_owned(),
            ));
        }
        if factor.is_zero() {
            return Err(DomainError::NonPositiveQuantity(factor.millis()));
        }
        Ok(Self {
            label: trimmed.to_owned(),
            factor,
        })
    }

    /// Libellé du conditionnement (ex. `Carton 24`).
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Facteur de conversion vers l'unité de base (en millièmes, strictement > 0).
    #[must_use]
    pub const fn factor(&self) -> Quantity {
        self.factor
    }
}

/// Statut de stock canonique d'un produit (**source de vérité unique** Catalogue + Alertes P10, `RG-18`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockStatus {
    /// Stock strictement supérieur au seuil minimum (ou > 0 si le seuil vaut 0).
    Ok,
    /// Stock non nul mais inférieur ou égal au seuil minimum configuré (`0 < stock <= seuil`).
    Low,
    /// Rupture totale (`stock == 0`).
    OutOfStock,
}

impl StockStatus {
    /// Représentation textuelle canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Low => "low",
            Self::OutOfStock => "out_of_stock",
        }
    }

    /// Évalue le statut de stock à partir du stock disponible et du seuil minimum.
    ///
    /// Définition unique partagée par le filtre catalogue (P6) et le moteur d'alertes (P10) :
    /// - `OutOfStock` si `available_qty == 0` ;
    /// - `Low` si `0 < available_qty <= min_threshold` (avec `min_threshold > 0`) ;
    /// - `Ok` sinon (`available_qty > min_threshold`, ou `available_qty > 0` lorsque `min_threshold == 0`).
    #[must_use]
    pub const fn evaluate(available_qty: Quantity, min_threshold: Quantity) -> Self {
        evaluate_stock_status(available_qty, min_threshold)
    }

    /// Indique si le statut courant déclenche une alerte de seuil bas (`RG-18`, réutilisable en P10).
    ///
    /// Vrai dès qu'un seuil positif est configuré et que le stock disponible est `<= seuil`
    /// (couvre donc `Low` ainsi que `OutOfStock` lorsqu'un seuil minimum est défini).
    #[must_use]
    pub const fn triggers_low_stock_alert(
        available_qty: Quantity,
        min_threshold: Quantity,
    ) -> bool {
        min_threshold.millis() > 0 && available_qty.millis() <= min_threshold.millis()
    }
}

impl fmt::Display for StockStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for StockStatus {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ok" => Ok(Self::Ok),
            "low" => Ok(Self::Low),
            "out_of_stock" => Ok(Self::OutOfStock),
            other => Err(DomainError::InvalidStockStatus(other.to_owned())),
        }
    }
}

/// Fonction pure canonique d'évaluation du statut de stock (`K6` / `RG-18`).
#[must_use]
pub const fn evaluate_stock_status(
    available_qty: Quantity,
    min_threshold: Quantity,
) -> StockStatus {
    if available_qty.millis() == 0 {
        StockStatus::OutOfStock
    } else if min_threshold.millis() > 0 && available_qty.millis() <= min_threshold.millis() {
        StockStatus::Low
    } else {
        StockStatus::Ok
    }
}

/// Décision métier lors d'un `DELETE /categories/{id}` (`RG-25` + arbitrage P6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryDeletionMode {
    /// Aucune référence (ni enfant, ni produit actif/archivé) : suppression physique autorisée.
    Delete,
    /// Aucun enfant ni produit actif, mais historique présent : archivage (`deleted_at = NOW()`).
    Archive,
}

impl CategoryDeletionMode {
    /// Représentation API canonique (`"deleted"` ou `"archived"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delete => "deleted",
            Self::Archive => "archived",
        }
    }
}

/// Compteurs de rattachement d'une catégorie utilisés pour trancher suppression vs archivage vs refus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CategoryUsageCounts {
    pub active_children: i64,
    pub archived_children: i64,
    pub active_products: i64,
    pub archived_products: i64,
}

/// Agrégat `Category` (hiérarchie stricte 2 niveaux Famille → Sous-famille, `RG-04`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub id: CategoryId,
    pub code: CategoryCode,
    pub name: CategoryName,
    pub parent_id: Option<CategoryId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

impl Category {
    /// Indique si la catégorie est archivée.
    #[must_use]
    pub const fn is_archived(&self) -> bool {
        self.deleted_at.is_some()
    }

    /// Indique s'il s'agit d'une Famille racine (`parent_id == None`).
    #[must_use]
    pub const fn is_family(&self) -> bool {
        self.parent_id.is_none()
    }

    /// Valide le rattachement d'une catégorie à un parent proposé (anti-cycle + profondeur max 2, `RG-04`).
    pub fn validate_parent_assignment(
        category_id: CategoryId,
        proposed_parent: Option<&Self>,
        has_any_children: bool,
    ) -> Result<(), DomainError> {
        let Some(parent) = proposed_parent else {
            return Ok(());
        };

        if parent.id == category_id || parent.parent_id == Some(category_id) {
            return Err(DomainError::CategoryCycle);
        }

        if parent.is_archived() {
            return Err(DomainError::ArchivedCategory);
        }

        if parent.parent_id.is_some() {
            return Err(DomainError::CategoryMaxDepthExceeded);
        }

        if has_any_children {
            return Err(DomainError::CategoryMaxDepthExceeded);
        }

        Ok(())
    }

    /// Valide l'absence de cycle de longueur arbitraire et la profondeur maximale (2 niveaux)
    /// sur un graphe complet de catégories (`RG-04`).
    pub fn validate_hierarchy_in_graph(
        category_id: CategoryId,
        proposed_parent_id: Option<CategoryId>,
        categories: &[Self],
    ) -> Result<(), DomainError> {
        let Some(parent_id) = proposed_parent_id else {
            return Ok(());
        };

        if parent_id == category_id {
            return Err(DomainError::CategoryCycle);
        }

        let by_id: HashMap<CategoryId, &Self> = categories.iter().map(|c| (c.id, c)).collect();

        // Remonte la chaîne des ancêtres pour détecter tout cycle de longueur N et mesurer la profondeur.
        let mut visited = HashSet::new();
        visited.insert(category_id);

        let mut cursor = Some(parent_id);
        let mut depth: usize = 1; // La catégorie elle-même compte pour 1.

        while let Some(curr_id) = cursor {
            if !visited.insert(curr_id) {
                return Err(DomainError::CategoryCycle);
            }
            depth += 1;

            let Some(curr) = by_id.get(&curr_id).copied() else {
                break;
            };
            if curr.is_archived() {
                return Err(DomainError::ArchivedCategory);
            }
            cursor = curr.parent_id;
        }

        if depth > MAX_CATEGORY_DEPTH {
            return Err(DomainError::CategoryMaxDepthExceeded);
        }

        // Si la catégorie possède déjà des enfants, la rattacher sous un parent créerait un 3e niveau.
        let has_children = categories.iter().any(|c| c.parent_id == Some(category_id));
        if has_children {
            return Err(DomainError::CategoryMaxDepthExceeded);
        }

        Ok(())
    }

    /// Tranche la suppression ou l'archivage d'une catégorie (`RG-25`).
    ///
    /// - Refusée si la catégorie contient des sous-catégories actives ou des produits actifs.
    /// - Archivée (`deleted_at`) si des produits ou sous-catégories historiques y ont été rattachés.
    /// - Supprimée physiquement uniquement si aucune référence n'existe.
    pub const fn evaluate_deletion(
        usage: CategoryUsageCounts,
    ) -> Result<CategoryDeletionMode, DomainError> {
        if usage.active_children > 0 {
            return Err(DomainError::CategoryHasChildren);
        }
        if usage.active_products > 0 {
            return Err(DomainError::CategoryHasProducts);
        }
        if usage.archived_children > 0 || usage.archived_products > 0 {
            return Ok(CategoryDeletionMode::Archive);
        }
        Ok(CategoryDeletionMode::Delete)
    }
}

/// Agrégat `Product` du catalogue `SunuStock` (`RG-01` à `RG-05`, `RG-08`, `RG-25`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Product {
    pub id: ProductId,
    pub sku: Sku,
    pub barcode: Option<Barcode>,
    pub name: ProductName,
    pub description: Option<String>,
    pub category_id: CategoryId,
    pub unit: UnitOfMeasure,
    pub allow_fractional: bool,
    pub purchase_packaging: Option<PackagingConversion>,
    pub avg_purchase_price: Money,
    pub sale_price: Money,
    pub vat_rate: VatRate,
    pub min_stock_threshold: Quantity,
    pub is_perishable: bool,
    /// Clé interne de stockage média (ex. `products/<uuid>.webp`), jamais un chemin disque brut.
    pub photo_key: Option<String>,
    pub is_archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

impl Product {
    /// Garantit qu'un produit archivé ne peut plus recevoir de mouvements de stock (`RG-25`).
    ///
    /// Règle métier posée dès P6 pour être invoquée systématiquement par le moteur de stock (P7/P8).
    pub const fn ensure_accepts_stock_movement(&self) -> Result<(), DomainError> {
        if self.is_archived || self.deleted_at.is_some() {
            return Err(DomainError::ArchivedProductMovementForbidden(self.id));
        }
        Ok(())
    }

    /// Calcule le statut de stock canonique du produit (`K6` / `RG-18`).
    #[must_use]
    pub const fn stock_status(&self, available_qty: Quantity) -> StockStatus {
        evaluate_stock_status(available_qty, self.min_stock_threshold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sample_time() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 3, 12, 0, 0)
            .single()
            .unwrap_or_else(Utc::now)
    }

    fn make_category(
        code: &str,
        name: &str,
        parent_id: Option<CategoryId>,
        deleted_at: Option<DateTime<Utc>>,
    ) -> Result<Category, DomainError> {
        let now = sample_time();
        Ok(Category {
            id: CategoryId::new(),
            code: CategoryCode::parse(code)?,
            name: CategoryName::parse(name)?,
            parent_id,
            created_at: now,
            updated_at: now,
            deleted_at,
        })
    }

    fn make_product(is_archived: bool) -> Result<Product, DomainError> {
        let now = sample_time();
        Ok(Product {
            id: ProductId::new(),
            sku: Sku::parse("sunu-01-001")?,
            barcode: Some(Barcode::parse("4006381333931")?),
            name: ProductName::parse("Ciment Portland CEM II 32.5R 50kg")?,
            description: Some("Sac de ciment 50kg".to_owned()),
            category_id: CategoryId::new(),
            unit: UnitOfMeasure::Bag,
            allow_fractional: false,
            purchase_packaging: Some(PackagingConversion::new(
                "Palette 40 sacs",
                Quantity::from_units(40)?,
            )?),
            avg_purchase_price: Money::from_fcfa(4_100)?,
            sale_price: Money::from_fcfa(4_650)?,
            vat_rate: VatRate::Standard,
            min_stock_threshold: Quantity::from_units(10)?,
            is_perishable: false,
            photo_key: None,
            is_archived,
            created_at: now,
            updated_at: now,
            deleted_at: if is_archived { Some(now) } else { None },
        })
    }

    #[test]
    fn validates_sku_category_code_product_name_unit_and_vat() -> Result<(), DomainError> {
        assert_eq!(Sku::parse(" sunu-01_a ")?.as_str(), "SUNU-01_A");
        assert!(Sku::parse("A").is_err());
        assert!(Sku::parse("BAD SKU!").is_err());
        assert!(Sku::parse(&"A".repeat(65)).is_err());

        assert_eq!(CategoryCode::parse(" cat-cim ")?.as_str(), "CAT-CIM");
        assert!(CategoryCode::parse("C").is_err());
        assert!(CategoryCode::parse("CAT CIM").is_err());

        assert_eq!(CategoryName::parse("  Ciments  ")?.as_str(), "Ciments");
        assert!(CategoryName::parse("C").is_err());
        assert!(CategoryName::parse(&"X".repeat(121)).is_err());

        assert_eq!(ProductName::parse("  Clou 80mm  ")?.as_str(), "Clou 80mm");
        assert!(ProductName::parse("A").is_err());
        assert!(ProductName::parse(&"X".repeat(201)).is_err());

        for raw in ["unit", "kg", "g", "m", "l", "box", "pack", "bag"] {
            let parsed = UnitOfMeasure::from_str(raw)?;
            assert_eq!(parsed.as_str(), raw);
        }
        assert!(UnitOfMeasure::from_str("tonne").is_err());

        assert_eq!(VatRate::from_bps(0)?.bps(), 0);
        assert_eq!(VatRate::from_bps(1800)?.bps(), 1800);
        assert!(VatRate::from_bps(2000).is_err());

        assert!(PackagingConversion::new("", Quantity::from_units(1)?).is_err());
        assert!(PackagingConversion::new("Carton", Quantity::ZERO).is_err());
        let pack = PackagingConversion::new("Carton 24", Quantity::from_units(24)?)?;
        assert_eq!(pack.label(), "Carton 24");
        assert_eq!(pack.factor().millis(), 24_000);
        Ok(())
    }

    #[test]
    fn rejects_invalid_ean13_negative_money_and_negative_or_overflow_quantity() {
        // EAN-13 invalide (mauvaise clé de contrôle, longueur, lettres)
        assert!(matches!(
            Barcode::parse("4006381333932"),
            Err(DomainError::InvalidBarcode(_))
        ));
        assert!(matches!(
            Barcode::parse("604000000001"),
            Err(DomainError::InvalidBarcode(_))
        ));
        assert!(matches!(
            Barcode::parse("604000000001X"),
            Err(DomainError::InvalidBarcode(_))
        ));

        // Prix négatif
        assert!(matches!(
            Money::from_centimes(-100),
            Err(DomainError::NegativeMoney(-100))
        ));
        assert!(matches!(
            Money::from_fcfa(-1),
            Err(DomainError::NegativeMoney(-100))
        ));

        // Seuil / quantité négative et dépassement NUMERIC(14, 3)
        assert!(matches!(
            Quantity::from_millis(-1),
            Err(DomainError::NegativeQuantity(-1))
        ));
        assert!(matches!(
            Quantity::from_millis(Quantity::MAX_MILLIS + 1),
            Err(DomainError::ArithmeticOverflow)
        ));
        assert!(Quantity::from_millis(Quantity::MAX_MILLIS).is_ok());
    }

    #[test]
    fn category_hierarchy_rejects_self_parent_cycles_depth_gt_2_and_archived_parent()
    -> Result<(), DomainError> {
        let fam = make_category("FAM-GROS", "Gros Oeuvre", None, None)?;
        let sub = make_category("CAT-CIM", "Ciments", Some(fam.id), None)?;
        let archived_fam = make_category("FAM-OLD", "Ancienne", None, Some(sample_time()))?;
        let orphan = make_category("CAT-NEW", "Nouvelle", None, None)?;

        // Famille -> Sous-famille valide (profondeur 2)
        assert!(Category::validate_parent_assignment(orphan.id, Some(&fam), false).is_ok());
        assert!(
            Category::validate_hierarchy_in_graph(
                orphan.id,
                Some(fam.id),
                &[fam.clone(), sub.clone(), orphan.clone()]
            )
            .is_ok()
        );

        // Auto-parentalité (cycle 1)
        assert_eq!(
            Category::validate_parent_assignment(fam.id, Some(&fam), false),
            Err(DomainError::CategoryCycle)
        );
        assert_eq!(
            Category::validate_hierarchy_in_graph(fam.id, Some(fam.id), std::slice::from_ref(&fam)),
            Err(DomainError::CategoryCycle)
        );

        // Cycle à 2 nœuds : rattacher `fam` sous son propre enfant `sub`
        assert_eq!(
            Category::validate_parent_assignment(fam.id, Some(&sub), true),
            Err(DomainError::CategoryCycle)
        );
        assert_eq!(
            Category::validate_hierarchy_in_graph(
                fam.id,
                Some(sub.id),
                &[fam.clone(), sub.clone()]
            ),
            Err(DomainError::CategoryCycle)
        );

        // Cycle à 3 nœuds (graphe corrompu A -> B -> C -> A)
        let mut a = make_category("CAT-A", "Cat A", None, None)?;
        let b = make_category("CAT-B", "Cat B", Some(a.id), None)?;
        let c = make_category("CAT-C", "Cat C", Some(b.id), None)?;
        a.parent_id = Some(c.id);
        assert_eq!(
            Category::validate_hierarchy_in_graph(a.id, Some(c.id), &[a, b, c]),
            Err(DomainError::CategoryCycle)
        );

        // Profondeur 3 interdite : parent est déjà une sous-famille
        assert_eq!(
            Category::validate_parent_assignment(orphan.id, Some(&sub), false),
            Err(DomainError::CategoryMaxDepthExceeded)
        );
        assert_eq!(
            Category::validate_hierarchy_in_graph(
                orphan.id,
                Some(sub.id),
                &[fam.clone(), sub.clone(), orphan.clone()]
            ),
            Err(DomainError::CategoryMaxDepthExceeded)
        );

        // Déplacer une famille qui a déjà des enfants sous une autre famille -> profondeur 3 interdite
        let fam2 = make_category("FAM-PEINT", "Peinture", None, None)?;
        assert_eq!(
            Category::validate_parent_assignment(fam.id, Some(&fam2), true),
            Err(DomainError::CategoryMaxDepthExceeded)
        );
        assert_eq!(
            Category::validate_hierarchy_in_graph(fam.id, Some(fam2.id), &[fam, sub, fam2]),
            Err(DomainError::CategoryMaxDepthExceeded)
        );

        // Parent archivé interdit
        assert_eq!(
            Category::validate_parent_assignment(orphan.id, Some(&archived_fam), false),
            Err(DomainError::ArchivedCategory)
        );
        Ok(())
    }

    #[test]
    fn category_deletion_distinguishes_refusal_archive_and_physical_delete() {
        assert_eq!(
            Category::evaluate_deletion(CategoryUsageCounts {
                active_children: 1,
                ..Default::default()
            }),
            Err(DomainError::CategoryHasChildren)
        );
        assert_eq!(
            Category::evaluate_deletion(CategoryUsageCounts {
                active_products: 2,
                ..Default::default()
            }),
            Err(DomainError::CategoryHasProducts)
        );
        assert_eq!(
            Category::evaluate_deletion(CategoryUsageCounts {
                archived_products: 1,
                ..Default::default()
            }),
            Ok(CategoryDeletionMode::Archive)
        );
        assert_eq!(
            Category::evaluate_deletion(CategoryUsageCounts {
                archived_children: 1,
                ..Default::default()
            }),
            Ok(CategoryDeletionMode::Archive)
        );
        assert_eq!(
            Category::evaluate_deletion(CategoryUsageCounts::default()),
            Ok(CategoryDeletionMode::Delete)
        );
    }

    #[test]
    fn archived_product_refuses_stock_movements() -> Result<(), DomainError> {
        let active = make_product(false)?;
        assert!(active.ensure_accepts_stock_movement().is_ok());

        let archived = make_product(true)?;
        assert_eq!(
            archived.ensure_accepts_stock_movement(),
            Err(DomainError::ArchivedProductMovementForbidden(archived.id))
        );
        Ok(())
    }

    #[test]
    fn stock_status_single_source_of_truth_covers_all_boundaries() -> Result<(), DomainError> {
        let zero = Quantity::ZERO;
        let q1 = Quantity::from_units(1)?;
        let q5 = Quantity::from_units(5)?;
        let q6 = Quantity::from_units(6)?;

        // Rupture : stock == 0 (avec ou sans seuil)
        assert_eq!(evaluate_stock_status(zero, zero), StockStatus::OutOfStock);
        assert_eq!(evaluate_stock_status(zero, q5), StockStatus::OutOfStock);
        assert!(!StockStatus::triggers_low_stock_alert(zero, zero));
        assert!(StockStatus::triggers_low_stock_alert(zero, q5));

        // Sous seuil : 0 < stock <= seuil (avec seuil > 0)
        assert_eq!(evaluate_stock_status(q1, q5), StockStatus::Low);
        assert_eq!(evaluate_stock_status(q5, q5), StockStatus::Low);
        assert!(StockStatus::triggers_low_stock_alert(q1, q5));
        assert!(StockStatus::triggers_low_stock_alert(q5, q5));

        // OK : stock > seuil ou (stock > 0 et seuil == 0)
        assert_eq!(evaluate_stock_status(q6, q5), StockStatus::Ok);
        assert_eq!(evaluate_stock_status(q1, zero), StockStatus::Ok);
        assert!(!StockStatus::triggers_low_stock_alert(q6, q5));
        assert!(!StockStatus::triggers_low_stock_alert(q1, zero));

        // Parsing aller-retour
        for raw in ["ok", "low", "out_of_stock"] {
            assert_eq!(StockStatus::from_str(raw)?.as_str(), raw);
        }
        assert!(StockStatus::from_str("unknown").is_err());

        let prod = make_product(false)?; // min_stock_threshold = 10
        assert_eq!(prod.stock_status(q5), StockStatus::Low);
        Ok(())
    }
}
