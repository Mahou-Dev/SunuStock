//! Modèle domaine pur du sous-domaine **Exports PDF & Excel (`.xlsx`)** (`SunuStock` — P12).
//!
//! Sources de vérité : `docs/domain-model.md` (`RG-01`, `RG-14`, `RG-15`), `docs/exports.md`
//! et `docs/permissions-matrix.md`.
//!
//! Zéro dépendance I/O, HTTP, SQL ou flottant (`f32`/`f64`) : les modèles conservent
//! toutes les valeurs exactes en **centimes (`i64`)** et quantités en **millièmes (`i64`)**,
//! et l'arrondi `RG-01` au FCFA entier (*half-up* / *half-away-from-zero*) s'applique
//! exclusivement lors de l'affichage.

use crate::DomainError;
use crate::analytics::round_half_away_from_zero_i128_to_i64;
use crate::auth::Role;
use crate::catalog::{CategoryId, ProductId, WarehouseId};
use crate::purchasing::PurchaseOrderStatus;
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use chrono_tz::Africa::Dakar;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use uuid::Uuid;

// =============================================================================
// Constantes métier, limites DoS & tokens visuels isolés (`RP1`)
// =============================================================================

/// Plafond par défaut du nombre de lignes d'un export PDF (`REPORT_MAX_PDF_ROWS`).
pub const DEFAULT_MAX_PDF_ROWS: usize = 2_000;

/// Plafond par défaut du nombre de lignes d'un export Excel `.xlsx` (`REPORT_MAX_XLSX_ROWS`).
pub const DEFAULT_MAX_XLSX_ROWS: usize = 10_000;

/// Concurrence maximale d'exports simultanés sur l'instance (`REPORT_MAX_CONCURRENT`).
pub const DEFAULT_MAX_CONCURRENT_REPORTS: usize = 4;

/// Plage calendaire maximale autorisée pour l'export des mouvements de stock (jours).
pub const MAX_REPORT_DATE_RANGE_DAYS: i64 = 366;

/// Délai suggéré dans l'en-tête HTTP `Retry-After` en cas de saturation (503).
pub const DEFAULT_REPORT_RETRY_AFTER_SECONDS: u32 = 5;

/// Couleur principale du design system : **Vert mangrove** (`#134E4A`), isolée pour le logo PDF (`RP1`).
pub const BRAND_MANGROVE_GREEN_RGB: (u8, u8, u8) = (19, 78, 74);

/// Couleur d'accentuation du design system : **Ocre** (`#D97706`), isolée pour le logo PDF (`RP1`).
pub const BRAND_OCHRE_RGB: (u8, u8, u8) = (217, 119, 6);

/// Couleur de fond claire pour les en-têtes de tableaux PDF (`#F0FDFA`).
pub const BRAND_LIGHT_MINT_RGB: (u8, u8, u8) = (240, 253, 250);

/// Couleur texte principale (`#1E293B`).
pub const BRAND_SLATE_DARK_RGB: (u8, u8, u8) = (30, 41, 59);

/// Couleur texte secondaire (`#64748B`).
pub const BRAND_MUTED_GRAY_RGB: (u8, u8, u8) = (100, 116, 139);

/// Couleur de bordure / séparateur (`#CBD5E1`).
pub const BRAND_BORDER_GRAY_RGB: (u8, u8, u8) = (203, 213, 225);

/// Mention obligatoire d'historique d'inventaire (`RP2`).
pub const VALUATION_CUMP_NOTE: &str = "Valorisé au CUMP courant";

/// Note explicite d'arrondi `RG-01` affichée dans les pieds de rapport / feuille `Métadonnées`.
pub const ROUNDING_NOTE_RG01: &str = "Note RG-01 : les valeurs sont conservées en centimes exacts dans le modèle puis arrondies au FCFA entier (half-up) à l'affichage ; chaque total est arrondi une seule fois depuis son total exact en centimes, pouvant entraîner un écart d'arrondi de ±1 FCFA par rapport à la somme des lignes arrondies individuellement.";

// =============================================================================
// Profil entreprise (zéro identifiant légal inventé — RP1)
// =============================================================================

/// Informations d'en-tête d'entreprise injectées depuis la configuration applicative (`COMPANY_*`).
///
/// Ne contient par défaut que des valeurs de substitution explicites (`"… : à renseigner"`)
/// tant que l'exploitant n'a pas configuré ses identifiants légaux réels (`NINEA`, `RCCM`, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanyProfile {
    pub name: String,
    pub ninea: String,
    pub rccm: String,
    pub address: String,
    pub phone: String,
    pub email: String,
    pub legal_footer: String,
}

impl CompanyProfile {
    /// Retourne les valeurs de substitution explicites (aucun identifiant légal fictif).
    #[must_use]
    pub fn placeholder_default() -> Self {
        Self {
            name: "Quincaillerie SunuStock".to_owned(),
            ninea: "NINEA : à renseigner".to_owned(),
            rccm: "RCCM : à renseigner".to_owned(),
            address: "Adresse : à renseigner".to_owned(),
            phone: "Téléphone : à renseigner".to_owned(),
            email: "Email : à renseigner".to_owned(),
            legal_footer: "Mentions légales : à renseigner".to_owned(),
        }
    }
}

impl Default for CompanyProfile {
    fn default() -> Self {
        Self::placeholder_default()
    }
}

// =============================================================================
// Formats, métadonnées & filigranes
// =============================================================================

/// Format de fichier d'export supporté.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportFormat {
    Pdf,
    Xlsx,
}

impl ReportFormat {
    /// Type MIME HTTP normalisé.
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        }
    }

    /// Extension de fichier sans point.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Xlsx => "xlsx",
        }
    }

    /// Représentation textuelle canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.extension()
    }
}

impl fmt::Display for ReportFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Filigrane / bandeau d'état sur le PDF d'un bon de commande (`RP` / Amendement 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PurchaseOrderWatermark {
    None,
    Draft,
    Cancelled,
}

impl PurchaseOrderWatermark {
    /// Détermine le filigrane à afficher selon le statut du bon de commande.
    #[must_use]
    pub const fn from_status(status: PurchaseOrderStatus) -> Self {
        match status {
            PurchaseOrderStatus::Draft => Self::Draft,
            PurchaseOrderStatus::Cancelled => Self::Cancelled,
            PurchaseOrderStatus::Validated
            | PurchaseOrderStatus::PartiallyReceived
            | PurchaseOrderStatus::Received
            | PurchaseOrderStatus::Settled => Self::None,
        }
    }

    /// Libellé français affiché en filigrane/bandeau sur le PDF, le cas échéant.
    #[must_use]
    pub const fn label(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Draft => Some("BROUILLON"),
            Self::Cancelled => Some("ANNULÉ"),
        }
    }
}

/// Métadonnées communes de traçabilité embarquées dans chaque PDF / feuille `Métadonnées` XLSX.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportMetadata {
    pub title: String,
    pub subtitle: Option<String>,
    pub generated_by_name: String,
    pub generated_by_email: String,
    pub generated_by_role: Role,
    pub generated_at_utc: DateTime<Utc>,
    pub filters_summary: String,
    pub row_count: usize,
    pub valuation_note: Option<String>,
    pub rounding_note: Option<String>,
}

// =============================================================================
// Modèles de lecture purs (`ReportModel`) découplés du rendu
// =============================================================================

/// Ligne atomique d'inventaire (lot ou agrégat sans lot) en centimes et millièmes exacts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryReportLine {
    pub warehouse_id: WarehouseId,
    pub warehouse_code: String,
    pub warehouse_name: String,
    pub category_id: CategoryId,
    pub category_name: String,
    pub product_id: ProductId,
    pub sku: String,
    pub product_name: String,
    pub unit: String,
    pub batch_number: Option<String>,
    pub expiry_date: Option<NaiveDate>,
    pub is_expired: bool,
    pub quantity_millis: i64,
    /// CUMP courant en centimes exacts par unité de base.
    pub avg_purchase_price_centimes: i64,
    /// Valeur exacte en centimes (`round(quantity_millis * avg_purchase_price_centimes / 1000)`).
    pub stock_value_centimes: i64,
}

/// Sous-groupe catégorie au sein d'un dépôt dans l'état d'inventaire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryCategoryGroup {
    pub category_id: CategoryId,
    pub category_name: String,
    pub sellable_quantity_millis: i64,
    pub expired_quantity_millis: i64,
    pub total_physical_quantity_millis: i64,
    pub sellable_value_centimes: i64,
    pub expired_value_centimes: i64,
    pub total_physical_value_centimes: i64,
    pub lines: Vec<InventoryReportLine>,
}

/// Sous-groupe dépôt dans l'état d'inventaire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryWarehouseGroup {
    pub warehouse_id: WarehouseId,
    pub warehouse_code: String,
    pub warehouse_name: String,
    pub sellable_quantity_millis: i64,
    pub expired_quantity_millis: i64,
    pub total_physical_quantity_millis: i64,
    pub sellable_value_centimes: i64,
    pub expired_value_centimes: i64,
    pub total_physical_value_centimes: i64,
    pub categories: Vec<InventoryCategoryGroup>,
}

#[derive(Debug, Clone, Copy, Default)]
struct StockValuationTotals {
    sellable_qty: i64,
    expired_qty: i64,
    physical_qty: i64,
    sellable_val: i64,
    expired_val: i64,
    physical_val: i64,
}

impl StockValuationTotals {
    fn accumulate(&mut self, line: &InventoryReportLine) -> Result<(), DomainError> {
        let (sell_qty, exp_qty, sell_val, exp_val) = if line.is_expired {
            (0, line.quantity_millis, 0, line.stock_value_centimes)
        } else {
            (line.quantity_millis, 0, line.stock_value_centimes, 0)
        };
        self.sellable_qty = self
            .sellable_qty
            .checked_add(sell_qty)
            .ok_or(DomainError::ArithmeticOverflow)?;
        self.expired_qty = self
            .expired_qty
            .checked_add(exp_qty)
            .ok_or(DomainError::ArithmeticOverflow)?;
        self.physical_qty = self
            .physical_qty
            .checked_add(line.quantity_millis)
            .ok_or(DomainError::ArithmeticOverflow)?;
        self.sellable_val = self
            .sellable_val
            .checked_add(sell_val)
            .ok_or(DomainError::ArithmeticOverflow)?;
        self.expired_val = self
            .expired_val
            .checked_add(exp_val)
            .ok_or(DomainError::ArithmeticOverflow)?;
        self.physical_val = self
            .physical_val
            .checked_add(line.stock_value_centimes)
            .ok_or(DomainError::ArithmeticOverflow)?;
        Ok(())
    }
}

/// Modèle métier complet de l'état d'inventaire valorisé au CUMP (`inventory.pdf` & `inventory.xlsx`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryReportModel {
    pub company: CompanyProfile,
    pub metadata: ReportMetadata,
    pub as_of_dakar_date: NaiveDate,
    pub warehouse_filter: Option<WarehouseId>,
    pub category_filter: Option<CategoryId>,
    pub valuation_note: String,
    pub sellable_quantity_millis: i64,
    pub expired_quantity_millis: i64,
    pub total_physical_quantity_millis: i64,
    pub sellable_value_centimes: i64,
    pub expired_value_centimes: i64,
    pub total_physical_value_centimes: i64,
    pub warehouses: Vec<InventoryWarehouseGroup>,
}

impl InventoryReportModel {
    /// Construit l'arbre `(dépôt -> catégorie -> lignes)` et agrège tous les sous-totaux
    /// en centimes exacts sans aucune perte intermédiaire (`RG-01`).
    pub fn build_from_flat_lines(
        company: CompanyProfile,
        metadata: ReportMetadata,
        as_of_dakar_date: NaiveDate,
        warehouse_filter: Option<WarehouseId>,
        category_filter: Option<CategoryId>,
        flat_lines: Vec<InventoryReportLine>,
    ) -> Result<Self, DomainError> {
        let mut by_wh: BTreeMap<(String, Uuid), (InventoryWarehouseGroup, StockValuationTotals)> =
            BTreeMap::new();
        let mut by_wh_cat: BTreeMap<
            (String, Uuid, String, Uuid),
            (InventoryCategoryGroup, StockValuationTotals),
        > = BTreeMap::new();
        let mut grand_totals = StockValuationTotals::default();

        for line in flat_lines {
            grand_totals.accumulate(&line)?;

            let wh_key = (line.warehouse_code.clone(), line.warehouse_id.as_uuid());
            let (_, wh_totals) = by_wh.entry(wh_key).or_insert_with(|| {
                (
                    InventoryWarehouseGroup {
                        warehouse_id: line.warehouse_id,
                        warehouse_code: line.warehouse_code.clone(),
                        warehouse_name: line.warehouse_name.clone(),
                        sellable_quantity_millis: 0,
                        expired_quantity_millis: 0,
                        total_physical_quantity_millis: 0,
                        sellable_value_centimes: 0,
                        expired_value_centimes: 0,
                        total_physical_value_centimes: 0,
                        categories: Vec::new(),
                    },
                    StockValuationTotals::default(),
                )
            });
            wh_totals.accumulate(&line)?;

            let cat_key = (
                line.warehouse_code.clone(),
                line.warehouse_id.as_uuid(),
                line.category_name.clone(),
                line.category_id.as_uuid(),
            );
            let (cat_entry, cat_totals) = by_wh_cat.entry(cat_key).or_insert_with(|| {
                (
                    InventoryCategoryGroup {
                        category_id: line.category_id,
                        category_name: line.category_name.clone(),
                        sellable_quantity_millis: 0,
                        expired_quantity_millis: 0,
                        total_physical_quantity_millis: 0,
                        sellable_value_centimes: 0,
                        expired_value_centimes: 0,
                        total_physical_value_centimes: 0,
                        lines: Vec::new(),
                    },
                    StockValuationTotals::default(),
                )
            });
            cat_totals.accumulate(&line)?;
            cat_entry.lines.push(line);
        }

        for ((wh_code, wh_uuid, _, _), (mut cat_group, cat_totals)) in by_wh_cat {
            cat_group.sellable_quantity_millis = cat_totals.sellable_qty;
            cat_group.expired_quantity_millis = cat_totals.expired_qty;
            cat_group.total_physical_quantity_millis = cat_totals.physical_qty;
            cat_group.sellable_value_centimes = cat_totals.sellable_val;
            cat_group.expired_value_centimes = cat_totals.expired_val;
            cat_group.total_physical_value_centimes = cat_totals.physical_val;
            if let Some((wh_group, _)) = by_wh.get_mut(&(wh_code, wh_uuid)) {
                wh_group.categories.push(cat_group);
            }
        }

        let warehouses = by_wh
            .into_values()
            .map(|(mut wh_group, wh_totals)| {
                wh_group.sellable_quantity_millis = wh_totals.sellable_qty;
                wh_group.expired_quantity_millis = wh_totals.expired_qty;
                wh_group.total_physical_quantity_millis = wh_totals.physical_qty;
                wh_group.sellable_value_centimes = wh_totals.sellable_val;
                wh_group.expired_value_centimes = wh_totals.expired_val;
                wh_group.total_physical_value_centimes = wh_totals.physical_val;
                wh_group
            })
            .collect();

        Ok(Self {
            company,
            metadata,
            as_of_dakar_date,
            warehouse_filter,
            category_filter,
            valuation_note: VALUATION_CUMP_NOTE.to_owned(),
            sellable_quantity_millis: grand_totals.sellable_qty,
            expired_quantity_millis: grand_totals.expired_qty,
            total_physical_quantity_millis: grand_totals.physical_qty,
            sellable_value_centimes: grand_totals.sellable_val,
            expired_value_centimes: grand_totals.expired_val,
            total_physical_value_centimes: grand_totals.physical_val,
            warehouses,
        })
    }

    /// Retourne toutes les lignes à plat dans l'ordre d'affichage `(dépôt -> catégorie -> lignes)`.
    pub fn iter_flat_lines(&self) -> impl Iterator<Item = &InventoryReportLine> {
        self.warehouses
            .iter()
            .flat_map(|wh| wh.categories.iter().flat_map(|cat| cat.lines.iter()))
    }

    /// Indique si la somme des valeurs de lignes arrondies individuellement au FCFA diffère de
    /// l'arrondi du total exact en centimes (`RG-01` / Amendement 4).
    pub fn has_line_rounding_discrepancy(&self) -> Result<bool, DomainError> {
        let total_rounded_once = round_centimes_to_fcfa(self.total_physical_value_centimes)?;
        let mut sum_rounded_lines: i64 = 0;
        for line in self.iter_flat_lines() {
            sum_rounded_lines = sum_rounded_lines
                .checked_add(round_centimes_to_fcfa(line.stock_value_centimes)?)
                .ok_or(DomainError::ArithmeticOverflow)?;
        }
        Ok(total_rounded_once != sum_rounded_lines)
    }
}

/// Ligne de bon de commande dans le modèle PDF officiel (`PurchaseOrderDocumentModel`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseOrderDocLine {
    pub sku: String,
    pub product_name: String,
    pub unit: String,
    pub is_perishable: bool,
    pub ordered_quantity_millis: i64,
    pub received_quantity_millis: i64,
    pub remaining_quantity_millis: i64,
    pub unit_cost_centimes: i64,
    pub vat_rate_bps: i16,
    pub line_subtotal_centimes: i64,
    pub line_vat_centimes: i64,
    pub line_total_centimes: i64,
}

/// Historique synthétique d'une réception physique figurant sur le PDF du bon de commande.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseOrderDocReceipt {
    pub warehouse_name: String,
    pub received_by_name: String,
    pub delivery_note_ref: Option<String>,
    pub notes: Option<String>,
    pub received_at: DateTime<Utc>,
}

/// Modèle métier complet du bon de commande PDF (`GET /api/v1/purchase-orders/{id}/pdf`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseOrderDocumentModel {
    pub company: CompanyProfile,
    pub metadata: ReportMetadata,
    pub purchase_order_id: Uuid,
    pub order_number: String,
    pub status: PurchaseOrderStatus,
    pub watermark: PurchaseOrderWatermark,
    pub version: i64,
    pub supplier_code: String,
    pub supplier_name: String,
    pub supplier_phone: String,
    pub supplier_email: Option<String>,
    pub supplier_address: Option<String>,
    pub warehouse_code: String,
    pub warehouse_name: String,
    pub subtotal_centimes: i64,
    pub vat_centimes: i64,
    pub total_centimes: i64,
    pub created_by_name: String,
    pub validated_by_name: Option<String>,
    pub created_at: DateTime<Utc>,
    pub validated_at: Option<DateTime<Utc>>,
    pub received_at: Option<DateTime<Utc>>,
    pub settled_at: Option<DateTime<Utc>>,
    pub cancelled_at: Option<DateTime<Utc>>,
    pub cancellation_reason: Option<String>,
    pub lines: Vec<PurchaseOrderDocLine>,
    pub receipts: Vec<PurchaseOrderDocReceipt>,
}

/// Ligne du classeur catalogue produits (`GET /api/v1/reports/products.xlsx`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductExportRow {
    pub sku: String,
    pub barcode: Option<String>,
    pub name: String,
    pub category_name: String,
    pub unit: String,
    pub allow_fractional: bool,
    pub is_perishable: bool,
    pub avg_purchase_price_centimes: i64,
    pub sale_price_centimes: i64,
    pub vat_rate_bps: i16,
    pub min_stock_threshold_millis: i64,
    pub total_quantity_millis: i64,
    pub stock_value_centimes: i64,
    pub is_archived: bool,
    pub created_at: DateTime<Utc>,
}

/// Modèle complet d'export catalogue produits (`products.xlsx`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductsExportModel {
    pub company: CompanyProfile,
    pub metadata: ReportMetadata,
    pub rows: Vec<ProductExportRow>,
}

/// Ligne du journal grand livre des mouvements (`GET /api/v1/reports/stock-movements.xlsx`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StockMovementExportRow {
    pub occurred_at: DateTime<Utc>,
    pub movement_type: String,
    pub warehouse_code: String,
    pub warehouse_name: String,
    pub sku: String,
    pub product_name: String,
    pub batch_number: Option<String>,
    pub signed_quantity_millis: i64,
    pub balance_after_millis: i64,
    pub unit_cost_centimes: i64,
    pub unit_price_centimes: Option<i64>,
    pub reason: Option<String>,
    pub reference_type: Option<String>,
    pub actor_email: String,
}

/// Modèle complet d'export des mouvements de stock (`stock-movements.xlsx`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StockMovementsExportModel {
    pub company: CompanyProfile,
    pub metadata: ReportMetadata,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub rows: Vec<StockMovementExportRow>,
}

/// Ligne du suivi des bons de commande (`GET /api/v1/reports/purchase-orders.xlsx`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseOrderExportRow {
    pub order_number: String,
    pub status: PurchaseOrderStatus,
    pub supplier_code: String,
    pub supplier_name: String,
    pub warehouse_code: String,
    pub warehouse_name: String,
    pub line_count: i64,
    pub subtotal_centimes: i64,
    pub vat_centimes: i64,
    pub total_centimes: i64,
    pub created_by_name: String,
    pub created_at: DateTime<Utc>,
    pub validated_at: Option<DateTime<Utc>>,
    pub received_at: Option<DateTime<Utc>>,
    pub settled_at: Option<DateTime<Utc>>,
    pub cancelled_at: Option<DateTime<Utc>>,
}

/// Modèle complet d'export des bons de commande (`purchase-orders.xlsx`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseOrdersExportModel {
    pub company: CompanyProfile,
    pub metadata: ReportMetadata,
    pub rows: Vec<PurchaseOrderExportRow>,
}

// =============================================================================
// Fonctions pures de formatage FCFA (`RG-01`), dates Dakar & noms de fichiers sûrs
// =============================================================================

/// Arrondit un montant exprimé en **centimes exacts** au **FCFA entier** selon la règle `RG-01`
/// (*half-up* pour les montants positifs / symétrique *half-away-from-zero*).
///
/// Aucun calcul en flottant (`f32`/`f64`) n'est effectué.
pub fn round_centimes_to_fcfa(centimes: i64) -> Result<i64, DomainError> {
    round_half_away_from_zero_i128_to_i64(i128::from(centimes), 100)
}

/// Formate un entier signé avec séparateur de milliers (espace insécable `\u{00A0}`).
#[must_use]
pub fn format_integer_with_nbsp(value: i64) -> String {
    let negative = value < 0;
    let digits = value.unsigned_abs().to_string();
    let len = digits.len();
    let mut grouped = String::with_capacity(len + len / 3 + 2);
    if negative {
        grouped.push('-');
    }
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            grouped.push('\u{00A0}');
        }
        grouped.push(ch);
    }
    grouped
}

/// Formate un montant en centimes au format d'affichage `RG-01` :
/// arrondi au FCFA entier, séparateur de milliers espace insécable `\u{00A0}` + `" FCFA"`.
///
/// Exemple : `125_000_050` centimes -> `"1\u{00A0}250\u{00A0}001 FCFA"`.
pub fn format_fcfa(centimes: i64) -> Result<String, DomainError> {
    let fcfa = round_centimes_to_fcfa(centimes)?;
    Ok(format!("{} FCFA", format_integer_with_nbsp(fcfa)))
}

/// Formate une quantité en millièmes au format français (espace insécable milliers, virgule
/// décimale uniquement si la partie fractionnaire est non nulle).
#[must_use]
pub fn format_quantity_fr(millis: i64) -> String {
    let negative = millis < 0;
    let abs = millis.unsigned_abs();
    let whole_u64 = abs / 1_000;
    let frac = abs % 1_000;
    let whole = i64::try_from(whole_u64).unwrap_or(i64::MAX);
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(&format_integer_with_nbsp(whole));
    if frac != 0 {
        let frac_str = format!("{frac:03}");
        let trimmed_frac = frac_str.trim_end_matches('0');
        out.push(',');
        out.push_str(trimmed_frac);
    }
    out
}

/// Formate un taux en points de base (`1800` -> `"18 %"`, `0` -> `"0 %"`).
#[must_use]
pub fn format_bps_percent_fr(bps: i16) -> String {
    let whole = bps / 100;
    let rem = (bps % 100).abs();
    if rem == 0 {
        format!("{whole} %")
    } else {
        let dec = format!("{rem:02}");
        format!("{whole},{} %", dec.trim_end_matches('0'))
    }
}

/// Formate une date calendaire au format français `JJ/MM/AAAA`.
#[must_use]
pub fn format_date_fr(date: NaiveDate) -> String {
    format!("{:02}/{:02}/{:04}", date.day(), date.month(), date.year())
}

/// Formate un horodatage UTC converti dans le fuseau horaire métier `Africa/Dakar` (`JJ/MM/AAAA à HH:MM`).
#[must_use]
pub fn format_datetime_dakar_fr(ts: DateTime<Utc>) -> String {
    let local = ts.with_timezone(&Dakar);
    format!(
        "{:02}/{:02}/{:04} à {:02}:{:02}",
        local.day(),
        local.month(),
        local.year(),
        local.hour(),
        local.minute()
    )
}

/// Génère un nom de fichier d'export **100 % côté serveur** sans jamais intégrer d'entrée
/// utilisateur brute (prévention injection `Content-Disposition` / traversal).
#[must_use]
pub fn build_safe_report_filename(slug: &str, ts: DateTime<Utc>, format: ReportFormat) -> String {
    let mut clean: String = slug
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .map(|c| c.to_ascii_lowercase())
        .take(48)
        .collect();
    if clean.is_empty() {
        "rapport".clone_into(&mut clean);
    }
    let normalized = if clean.starts_with("sunustock-") {
        clean
    } else {
        format!("sunustock-{clean}")
    };
    format!(
        "{normalized}-{}.{}",
        ts.format("%Y%m%dT%H%M%SZ"),
        format.extension()
    )
}

/// Traduit en français le statut d'un bon de commande pour affichage PDF/XLSX.
#[must_use]
pub const fn format_po_status_fr(status: PurchaseOrderStatus) -> &'static str {
    match status {
        PurchaseOrderStatus::Draft => "Brouillon",
        PurchaseOrderStatus::Validated => "Validé",
        PurchaseOrderStatus::PartiallyReceived => "Partiellement reçu",
        PurchaseOrderStatus::Received => "Reçu",
        PurchaseOrderStatus::Settled => "Soldé",
        PurchaseOrderStatus::Cancelled => "Annulé",
    }
}

// =============================================================================
// Tests unitaires exhaustifs (zéro I/O)
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::sanitize_spreadsheet_text;
    use chrono::TimeZone;

    fn sample_company() -> CompanyProfile {
        CompanyProfile::placeholder_default()
    }

    fn sample_meta(title: &str, row_count: usize) -> ReportMetadata {
        ReportMetadata {
            title: title.to_owned(),
            subtitle: Some(VALUATION_CUMP_NOTE.to_owned()),
            generated_by_name: "Aïssatou Badji".to_owned(),
            generated_by_email: "gestionnaire@sunustock.sn".to_owned(),
            generated_by_role: Role::StockManager,
            generated_at_utc: Utc
                .with_ymd_and_hms(2026, 12, 7, 15, 30, 0)
                .single()
                .unwrap_or_else(Utc::now),
            filters_summary: "Tous dépôts".to_owned(),
            row_count,
            valuation_note: Some(VALUATION_CUMP_NOTE.to_owned()),
            rounding_note: Some(ROUNDING_NOTE_RG01.to_owned()),
        }
    }

    #[test]
    fn rounding_rg01_rounds_half_up_from_exact_centimes_and_formats_fcfa() -> Result<(), DomainError>
    {
        assert_eq!(round_centimes_to_fcfa(0)?, 0);
        assert_eq!(round_centimes_to_fcfa(49)?, 0);
        assert_eq!(round_centimes_to_fcfa(50)?, 1);
        assert_eq!(round_centimes_to_fcfa(150_049)?, 1_500);
        assert_eq!(round_centimes_to_fcfa(150_050)?, 1_501);
        assert_eq!(round_centimes_to_fcfa(-250_050)?, -2_501);

        assert_eq!(format_fcfa(125_000_050)?, "1\u{00A0}250\u{00A0}001 FCFA");
        assert_eq!(format_fcfa(-250_000)?, "-2\u{00A0}500 FCFA");
        Ok(())
    }

    #[test]
    fn quantities_dates_and_safe_filenames_format_correctly() {
        assert_eq!(format_quantity_fr(0), "0");
        assert_eq!(format_quantity_fr(50_000), "50");
        assert_eq!(format_quantity_fr(1_250_500), "1\u{00A0}250,5");
        assert_eq!(format_quantity_fr(-3_250), "-3,25");
        assert_eq!(format_quantity_fr(1_005), "1,005");

        assert_eq!(format_bps_percent_fr(1800), "18 %");
        assert_eq!(format_bps_percent_fr(0), "0 %");

        let d = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap_or(NaiveDate::MIN);
        assert_eq!(format_date_fr(d), "07/12/2026");

        let ts = Utc
            .with_ymd_and_hms(2026, 12, 7, 14, 5, 0)
            .single()
            .unwrap_or_else(Utc::now);
        assert_eq!(format_datetime_dakar_fr(ts), "07/12/2026 à 14:05");

        let fname = build_safe_report_filename(
            "../../evil\r\nContent-Type: inventaire",
            ts,
            ReportFormat::Pdf,
        );
        assert!(!fname.contains(".."));
        assert!(!fname.contains('\r'));
        assert!(
            std::path::Path::new(&fname)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        );
        assert!(fname.starts_with("sunustock-"));
    }

    #[test]
    fn inventory_model_detects_line_rounding_discrepancy_and_aggregates_exact_centimes()
    -> Result<(), DomainError> {
        let wh_id = WarehouseId::from_uuid(Uuid::now_v7());
        let cat_id = CategoryId::from_uuid(Uuid::now_v7());
        let p1 = ProductId::from_uuid(Uuid::now_v7());
        let p2 = ProductId::from_uuid(Uuid::now_v7());
        let d = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap_or(NaiveDate::MIN);

        // Deux lignes de 100,40 FCFA = 10 040 centimes chacune -> arrondies séparément = 100 + 100 = 200 FCFA,
        // mais total exact = 20 080 centimes -> arrondi une seule fois = 201 FCFA (écart RG-01).
        let lines = vec![
            InventoryReportLine {
                warehouse_id: wh_id,
                warehouse_code: "MAG-01".to_owned(),
                warehouse_name: "Magasin Principal".to_owned(),
                category_id: cat_id,
                category_name: "Ciment".to_owned(),
                product_id: p1,
                sku: "SKU-1".to_owned(),
                product_name: "Produit A".to_owned(),
                unit: "unit".to_owned(),
                batch_number: None,
                expiry_date: None,
                is_expired: false,
                quantity_millis: 1_000,
                avg_purchase_price_centimes: 10_040,
                stock_value_centimes: 10_040,
            },
            InventoryReportLine {
                warehouse_id: wh_id,
                warehouse_code: "MAG-01".to_owned(),
                warehouse_name: "Magasin Principal".to_owned(),
                category_id: cat_id,
                category_name: "Ciment".to_owned(),
                product_id: p2,
                sku: "SKU-2".to_owned(),
                product_name: "Produit B".to_owned(),
                unit: "unit".to_owned(),
                batch_number: Some("LOT-EXP".to_owned()),
                expiry_date: Some(d),
                is_expired: true,
                quantity_millis: 1_000,
                avg_purchase_price_centimes: 10_040,
                stock_value_centimes: 10_040,
            },
        ];

        let model = InventoryReportModel::build_from_flat_lines(
            sample_company(),
            sample_meta("Inventaire valorisé", 2),
            d,
            None,
            None,
            lines,
        )?;
        assert_eq!(model.sellable_value_centimes, 10_040);
        assert_eq!(model.expired_value_centimes, 10_040);
        assert_eq!(model.total_physical_value_centimes, 20_080);
        assert_eq!(
            round_centimes_to_fcfa(model.total_physical_value_centimes)?,
            201
        );
        assert!(model.has_line_rounding_discrepancy()?);
        Ok(())
    }

    #[test]
    fn company_placeholder_default_has_zero_invented_legal_ids() {
        let company = CompanyProfile::placeholder_default();
        assert!(company.ninea.contains("à renseigner"));
        assert!(company.rccm.contains("à renseigner"));
        assert!(company.address.contains("à renseigner"));
        assert!(company.phone.contains("à renseigner"));
        assert!(company.email.contains("à renseigner"));
        assert!(company.legal_footer.contains("à renseigner"));
    }

    #[test]
    fn watermarks_and_formula_neutralization_work_as_specified() {
        assert_eq!(
            PurchaseOrderWatermark::from_status(PurchaseOrderStatus::Draft).label(),
            Some("BROUILLON")
        );
        assert_eq!(
            PurchaseOrderWatermark::from_status(PurchaseOrderStatus::Cancelled).label(),
            Some("ANNULÉ")
        );
        assert_eq!(
            PurchaseOrderWatermark::from_status(PurchaseOrderStatus::Validated).label(),
            None
        );
        assert_eq!(
            sanitize_spreadsheet_text("=HYPERLINK(\"http://evil\")"),
            "'=HYPERLINK(\"http://evil\")"
        );
        assert_eq!(
            sanitize_spreadsheet_text("Ciment Portland"),
            "Ciment Portland"
        );
    }
}
