//! Moteur de rendu **Excel (`.xlsx`)** via `rust_xlsxwriter 0.105` en mode `constant_memory`.
//!
//! Garanties d'ingénierie et de sécurité :
//! - Écriture streaming sur disque via `Workbook::add_worksheet_with_constant_memory()` dans un
//!   répertoire temporaire privé (`0o700` sous Unix) au nom `UUIDv7` imprévisible.
//! - Nettoyage garanti par garde RAII [`TempDirGuard`] dans `Drop`, y compris en cas d'erreur de
//!   rendu ou d'interruption anticipée.
//! - Neutralisation anti-injection de formules (`=`, `+`, `-`, `@`, `\t`, `\r`, `\n`) appliquée
//!   **exclusivement aux cellules texte**, jamais aux colonnes numériques natives (les nombres
//!   négatifs restent numériques).
//! - En-tête figé (`set_freeze_panes(1, 0)`), `autofilter(0, 0, last_row, last_col)`, types natifs
//!   et format monétaire FCFA `#,##0 "FCFA"` arrondi selon `RG-01`.

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Africa::Dakar;
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Workbook, Worksheet, XlsxError};
use std::path::{Path, PathBuf};
use sunustock_application::{AnalyticsExportModel, AppError};
use sunustock_domain::{
    BRAND_MANGROVE_GREEN_RGB, BRAND_OCHRE_RGB, CompanyProfile, InventoryReportModel,
    ProductsExportModel, PurchaseOrdersExportModel, ReportMetadata, StockMovementsExportModel,
    format_po_status_fr, round_centimes_to_fcfa, sanitize_spreadsheet_text,
};
use uuid::Uuid;

// =============================================================================
// Garde RAII sur répertoire et fichier temporaire sûr
// =============================================================================

/// Garde RAII créant un répertoire temporaire privé (`UUIDv7`) et garantissant sa suppression
/// complète à la destruction (`Drop`), même en cas d'échec du rendu `.xlsx`.
pub struct TempDirGuard {
    dir_path: PathBuf,
    output_file_path: PathBuf,
}

impl TempDirGuard {
    /// Crée un répertoire temporaire privé unique sous `std::env::temp_dir()`.
    pub fn create(prefix: &str) -> Result<Self, AppError> {
        let dir_name = format!("{prefix}-{}", Uuid::now_v7());
        let dir_path = std::env::temp_dir().join(dir_name);
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&dir_path)
            .map_err(|e| AppError::Internal(format!("création répertoire temporaire xlsx: {e}")))?;

        let output_file_path = dir_path.join(format!("export-{}.xlsx", Uuid::now_v7()));
        Ok(Self {
            dir_path,
            output_file_path,
        })
    }

    /// Retourne le chemin du répertoire temporaire privé.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir_path
    }

    /// Retourne le chemin imprévisible du fichier `.xlsx` généré.
    #[must_use]
    pub fn output_path(&self) -> &Path {
        &self.output_file_path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir_path);
    }
}

// =============================================================================
// Styles partagés & helpers d'écriture typée
// =============================================================================

struct WorkbookStyles {
    header: Format,
    text: Format,
    integer: Format,
    quantity: Format,
    fcfa: Format,
    percent: Format,
    total_label: Format,
    total_fcfa: Format,
    section: Format,
}

impl WorkbookStyles {
    fn new() -> Self {
        let green = Color::RGB(
            (u32::from(BRAND_MANGROVE_GREEN_RGB.0) << 16)
                | (u32::from(BRAND_MANGROVE_GREEN_RGB.1) << 8)
                | u32::from(BRAND_MANGROVE_GREEN_RGB.2),
        );
        let ochre = Color::RGB(
            (u32::from(BRAND_OCHRE_RGB.0) << 16)
                | (u32::from(BRAND_OCHRE_RGB.1) << 8)
                | u32::from(BRAND_OCHRE_RGB.2),
        );

        let header = Format::new()
            .set_bold()
            .set_font_color(Color::White)
            .set_background_color(green)
            .set_border(FormatBorder::Thin)
            .set_align(FormatAlign::VerticalCenter);

        let text = Format::new().set_align(FormatAlign::VerticalCenter);
        let integer = Format::new().set_num_format("#,##0");
        let quantity = Format::new().set_num_format("#,##0.###");
        let fcfa = Format::new().set_num_format("#,##0 \"FCFA\"");
        let percent = Format::new().set_num_format("0.00%");
        let total_label = Format::new()
            .set_bold()
            .set_border_top(FormatBorder::Thin)
            .set_font_color(green);
        let total_fcfa = Format::new()
            .set_bold()
            .set_border_top(FormatBorder::Thin)
            .set_num_format("#,##0 \"FCFA\"")
            .set_font_color(green);
        let section = Format::new().set_bold().set_font_color(ochre);

        Self {
            header,
            text,
            integer,
            quantity,
            fcfa,
            percent,
            total_label,
            total_fcfa,
            section,
        }
    }
}

fn xlsx_err(context: &str, err: &XlsxError) -> AppError {
    AppError::Internal(format!("erreur écriture xlsx ({context}): {err}"))
}

#[allow(clippy::cast_precision_loss)]
const fn i64_to_excel_f64(v: i64) -> f64 {
    v as f64
}

#[allow(clippy::cast_precision_loss)]
fn write_millis(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    millis: i64,
    fmt: &Format,
) -> Result<(), AppError> {
    sheet
        .write_number_with_format(row, col, (millis as f64) / 1_000.0, fmt)
        .map_err(|e| xlsx_err("write_millis", &e))?;
    Ok(())
}

fn write_fcfa_centimes(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    centimes: i64,
    fmt: &Format,
) -> Result<(), AppError> {
    let rounded_fcfa = round_centimes_to_fcfa(centimes)
        .map_err(|e| AppError::Internal(format!("arrondi RG-01 xlsx: {e}")))?;
    sheet
        .write_number_with_format(row, col, i64_to_excel_f64(rounded_fcfa), fmt)
        .map_err(|e| xlsx_err("write_fcfa", &e))?;
    Ok(())
}

fn write_int(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    value: i64,
    fmt: &Format,
) -> Result<(), AppError> {
    sheet
        .write_number_with_format(row, col, i64_to_excel_f64(value), fmt)
        .map_err(|e| xlsx_err("write_int", &e))?;
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
fn write_bps_ratio(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    bps: i64,
    fmt: &Format,
) -> Result<(), AppError> {
    sheet
        .write_number_with_format(row, col, (bps as f64) / 10_000.0, fmt)
        .map_err(|e| xlsx_err("write_bps", &e))?;
    Ok(())
}

fn write_text(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    raw: &str,
    fmt: &Format,
) -> Result<(), AppError> {
    let safe = sanitize_spreadsheet_text(raw);
    sheet
        .write_string_with_format(row, col, &safe, fmt)
        .map_err(|e| xlsx_err("write_text", &e))?;
    Ok(())
}

fn fmt_dakar_iso(ts: DateTime<Utc>) -> String {
    ts.with_timezone(&Dakar)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

fn fmt_date_iso(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn init_data_sheet<'a>(
    workbook: &'a mut Workbook,
    name: &str,
    headers: &[(&str, f64)],
    styles: &WorkbookStyles,
) -> Result<&'a mut Worksheet, AppError> {
    let sheet = workbook
        .add_worksheet_with_constant_memory()
        .map_err(|e| xlsx_err("add_worksheet_with_constant_memory", &e))?;
    sheet.set_name(name).map_err(|e| xlsx_err("set_name", &e))?;
    sheet
        .set_freeze_panes(1, 0)
        .map_err(|e| xlsx_err("set_freeze_panes", &e))?;
    for (idx, (title, width)) in headers.iter().enumerate() {
        let col = u16::try_from(idx).unwrap_or(u16::MAX);
        sheet
            .set_column_width(col, *width)
            .map_err(|e| xlsx_err("set_column_width", &e))?;
        write_text(sheet, 0, col, title, &styles.header)?;
    }
    Ok(sheet)
}

fn finalize_autofilter(
    sheet: &mut Worksheet,
    last_row: u32,
    num_cols: usize,
) -> Result<(), AppError> {
    if num_cols > 0 {
        let last_col = u16::try_from(num_cols.saturating_sub(1)).unwrap_or(0);
        sheet
            .autofilter(0, 0, last_row, last_col)
            .map_err(|e| xlsx_err("autofilter", &e))?;
    }
    Ok(())
}

fn add_metadata_sheet(
    workbook: &mut Workbook,
    company: &CompanyProfile,
    meta: &ReportMetadata,
    extra_pairs: &[(&str, String)],
    styles: &WorkbookStyles,
) -> Result<(), AppError> {
    let sheet = init_data_sheet(
        workbook,
        "Métadonnées",
        &[("Propriété", 34.0), ("Valeur", 86.0)],
        styles,
    )?;

    let mut rows: Vec<(&str, String)> = vec![
        ("Entreprise", company.name.clone()),
        ("NINEA", company.ninea.clone()),
        ("RCCM", company.rccm.clone()),
        ("Adresse", company.address.clone()),
        ("Téléphone", company.phone.clone()),
        ("Email", company.email.clone()),
        ("Mentions légales", company.legal_footer.clone()),
        ("Rapport", meta.title.clone()),
        ("Filtres appliqués", meta.filters_summary.clone()),
        ("Nombre de lignes", meta.row_count.to_string()),
        (
            "Généré par",
            format!(
                "{} ({})",
                meta.generated_by_email,
                meta.generated_by_role.as_str()
            ),
        ),
        ("Date génération (UTC)", meta.generated_at_utc.to_rfc3339()),
        (
            "Date génération (Africa/Dakar)",
            fmt_dakar_iso(meta.generated_at_utc),
        ),
    ];
    if let Some(ref val_note) = meta.valuation_note {
        rows.push(("Méthode de valorisation", val_note.clone()));
    }
    if let Some(ref rnd_note) = meta.rounding_note {
        rows.push(("Règle d'arrondi (RG-01)", rnd_note.clone()));
    }
    rows.extend_from_slice(extra_pairs);

    for (idx, (k, v)) in rows.iter().enumerate() {
        let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        write_text(sheet, r, 0, k, &styles.section)?;
        write_text(sheet, r, 1, v, &styles.text)?;
    }
    finalize_autofilter(sheet, u32::try_from(rows.len()).unwrap_or(1), 2)?;
    Ok(())
}

// =============================================================================
// Moteur XlsxReportRenderer
// =============================================================================

/// Moteur de génération `.xlsx` streaming (`constant_memory` + fichier temporaire sûr).
#[derive(Debug, Clone, Default)]
pub struct XlsxRenderer;

impl XlsxRenderer {
    /// Crée le moteur XLSX.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    fn run_with_workbook<F>(build: F) -> Result<Vec<u8>, AppError>
    where
        F: FnOnce(&mut Workbook, &WorkbookStyles) -> Result<(), AppError>,
    {
        let guard = TempDirGuard::create("sunustock-xlsx")?;
        let mut workbook = Workbook::new();
        workbook
            .set_tempdir(guard.dir())
            .map_err(|e| xlsx_err("set_tempdir", &e))?;
        let styles = WorkbookStyles::new();
        build(&mut workbook, &styles)?;
        workbook
            .save(guard.output_path())
            .map_err(|e| xlsx_err("save", &e))?;
        let bytes = std::fs::read(guard.output_path())
            .map_err(|e| AppError::Internal(format!("lecture fichier xlsx temporaire: {e}")))?;
        Ok(bytes)
    }

    /// Rend l'état d'inventaire en `.xlsx` (`Inventaire`, `Synthèse dépôts`, `Métadonnées`).
    pub fn render_inventory(&self, model: &InventoryReportModel) -> Result<Vec<u8>, AppError> {
        Self::run_with_workbook(|workbook, styles| {
            write_inventory_detail_sheet(workbook, model, styles)?;
            write_inventory_summary_sheet(workbook, model, styles)?;
            let discrepancy = model
                .has_line_rounding_discrepancy()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let extras = [
                (
                    "Date d'arrêté (Africa/Dakar)",
                    fmt_date_iso(model.as_of_dakar_date),
                ),
                (
                    "Stock vendable exact (centimes)",
                    model.sellable_value_centimes.to_string(),
                ),
                (
                    "Stock périmé exact (centimes)",
                    model.expired_value_centimes.to_string(),
                ),
                (
                    "Stock physique total exact (centimes)",
                    model.total_physical_value_centimes.to_string(),
                ),
                (
                    "Écart d'arrondi lignes vs total détecté",
                    discrepancy.to_string(),
                ),
            ];
            add_metadata_sheet(workbook, &model.company, &model.metadata, &extras, styles)
        })
    }

    /// Rend le catalogue produits en `.xlsx`.
    pub fn render_products(&self, model: &ProductsExportModel) -> Result<Vec<u8>, AppError> {
        Self::run_with_workbook(|workbook, styles| {
            let cols = [
                ("SKU", 16.0),
                ("Code-barres EAN-13", 16.0),
                ("Désignation", 38.0),
                ("Catégorie", 22.0),
                ("Unité", 10.0),
                ("Fractionnable", 13.0),
                ("Périssable", 11.0),
                ("CUMP courant (FCFA)", 19.0),
                ("Prix vente TTC (FCFA)", 21.0),
                ("TVA (%)", 10.0),
                ("Seuil min", 12.0),
                ("Stock physique", 15.0),
                ("Valeur CUMP (FCFA)", 20.0),
                ("Archivé", 10.0),
                ("Créé le (Dakar)", 20.0),
            ];
            let sheet = init_data_sheet(workbook, "Produits", &cols, styles)?;
            for (idx, p) in model.rows.iter().enumerate() {
                let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
                write_text(sheet, r, 0, &p.sku, &styles.text)?;
                write_text(
                    sheet,
                    r,
                    1,
                    p.barcode.as_deref().unwrap_or(""),
                    &styles.text,
                )?;
                write_text(sheet, r, 2, &p.name, &styles.text)?;
                write_text(sheet, r, 3, &p.category_name, &styles.text)?;
                write_text(sheet, r, 4, &p.unit, &styles.text)?;
                write_text(
                    sheet,
                    r,
                    5,
                    if p.allow_fractional { "Oui" } else { "Non" },
                    &styles.text,
                )?;
                write_text(
                    sheet,
                    r,
                    6,
                    if p.is_perishable { "Oui" } else { "Non" },
                    &styles.text,
                )?;
                write_fcfa_centimes(sheet, r, 7, p.avg_purchase_price_centimes, &styles.fcfa)?;
                write_fcfa_centimes(sheet, r, 8, p.sale_price_centimes, &styles.fcfa)?;
                write_bps_ratio(sheet, r, 9, i64::from(p.vat_rate_bps), &styles.percent)?;
                write_millis(sheet, r, 10, p.min_stock_threshold_millis, &styles.quantity)?;
                write_millis(sheet, r, 11, p.total_quantity_millis, &styles.quantity)?;
                write_fcfa_centimes(sheet, r, 12, p.stock_value_centimes, &styles.fcfa)?;
                write_text(
                    sheet,
                    r,
                    13,
                    if p.is_archived { "Oui" } else { "Non" },
                    &styles.text,
                )?;
                write_text(sheet, r, 14, &fmt_dakar_iso(p.created_at), &styles.text)?;
            }
            finalize_autofilter(
                sheet,
                u32::try_from(model.rows.len()).unwrap_or(1),
                cols.len(),
            )?;
            add_metadata_sheet(workbook, &model.company, &model.metadata, &[], styles)
        })
    }

    /// Rend le journal des mouvements de stock en `.xlsx`.
    pub fn render_stock_movements(
        &self,
        model: &StockMovementsExportModel,
    ) -> Result<Vec<u8>, AppError> {
        Self::run_with_workbook(|workbook, styles| {
            let cols = [
                ("Date (Dakar)", 20.0),
                ("Type", 18.0),
                ("Code dépôt", 14.0),
                ("Dépôt", 26.0),
                ("SKU", 16.0),
                ("Produit", 34.0),
                ("Lot", 18.0),
                ("Quantité signée", 16.0),
                ("Solde après", 14.0),
                ("Coût CUMP (FCFA)", 18.0),
                ("Prix vente (FCFA)", 18.0),
                ("Motif", 28.0),
                ("Référence", 16.0),
                ("Acteur", 24.0),
            ];
            let sheet = init_data_sheet(workbook, "Mouvements stock", &cols, styles)?;
            for (idx, m) in model.rows.iter().enumerate() {
                let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
                write_text(sheet, r, 0, &fmt_dakar_iso(m.occurred_at), &styles.text)?;
                write_text(sheet, r, 1, &m.movement_type, &styles.text)?;
                write_text(sheet, r, 2, &m.warehouse_code, &styles.text)?;
                write_text(sheet, r, 3, &m.warehouse_name, &styles.text)?;
                write_text(sheet, r, 4, &m.sku, &styles.text)?;
                write_text(sheet, r, 5, &m.product_name, &styles.text)?;
                write_text(
                    sheet,
                    r,
                    6,
                    m.batch_number.as_deref().unwrap_or(""),
                    &styles.text,
                )?;
                write_millis(sheet, r, 7, m.signed_quantity_millis, &styles.quantity)?;
                write_millis(sheet, r, 8, m.balance_after_millis, &styles.quantity)?;
                write_fcfa_centimes(sheet, r, 9, m.unit_cost_centimes, &styles.fcfa)?;
                if let Some(price_c) = m.unit_price_centimes {
                    write_fcfa_centimes(sheet, r, 10, price_c, &styles.fcfa)?;
                }
                write_text(
                    sheet,
                    r,
                    11,
                    m.reason.as_deref().unwrap_or(""),
                    &styles.text,
                )?;
                write_text(
                    sheet,
                    r,
                    12,
                    m.reference_type.as_deref().unwrap_or(""),
                    &styles.text,
                )?;
                write_text(sheet, r, 13, &m.actor_email, &styles.text)?;
            }
            finalize_autofilter(
                sheet,
                u32::try_from(model.rows.len()).unwrap_or(1),
                cols.len(),
            )?;
            let extras = [("Période", format!("{} au {}", model.from, model.to))];
            add_metadata_sheet(workbook, &model.company, &model.metadata, &extras, styles)
        })
    }

    /// Rend le suivi des bons de commande en `.xlsx`.
    pub fn render_purchase_orders(
        &self,
        model: &PurchaseOrdersExportModel,
    ) -> Result<Vec<u8>, AppError> {
        Self::run_with_workbook(|workbook, styles| {
            let cols = [
                ("Numéro BC", 16.0),
                ("Statut", 18.0),
                ("Code fournisseur", 16.0),
                ("Fournisseur", 28.0),
                ("Code dépôt", 14.0),
                ("Dépôt", 26.0),
                ("Nb lignes", 11.0),
                ("Sous-total HT (FCFA)", 20.0),
                ("TVA (FCFA)", 16.0),
                ("Total TTC (FCFA)", 20.0),
                ("Créé par", 22.0),
                ("Créé le (Dakar)", 20.0),
                ("Validé le (Dakar)", 20.0),
                ("Reçu le (Dakar)", 20.0),
                ("Soldé le (Dakar)", 20.0),
                ("Annulé le (Dakar)", 20.0),
            ];
            let sheet = init_data_sheet(workbook, "Bons de commande", &cols, styles)?;
            for (idx, po) in model.rows.iter().enumerate() {
                let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
                write_text(sheet, r, 0, &po.order_number, &styles.text)?;
                write_text(sheet, r, 1, format_po_status_fr(po.status), &styles.text)?;
                write_text(sheet, r, 2, &po.supplier_code, &styles.text)?;
                write_text(sheet, r, 3, &po.supplier_name, &styles.text)?;
                write_text(sheet, r, 4, &po.warehouse_code, &styles.text)?;
                write_text(sheet, r, 5, &po.warehouse_name, &styles.text)?;
                write_int(sheet, r, 6, po.line_count, &styles.integer)?;
                write_fcfa_centimes(sheet, r, 7, po.subtotal_centimes, &styles.fcfa)?;
                write_fcfa_centimes(sheet, r, 8, po.vat_centimes, &styles.fcfa)?;
                write_fcfa_centimes(sheet, r, 9, po.total_centimes, &styles.fcfa)?;
                write_text(sheet, r, 10, &po.created_by_name, &styles.text)?;
                write_text(sheet, r, 11, &fmt_dakar_iso(po.created_at), &styles.text)?;
                write_opt_ts(sheet, r, 12, po.validated_at, &styles.text)?;
                write_opt_ts(sheet, r, 13, po.received_at, &styles.text)?;
                write_opt_ts(sheet, r, 14, po.settled_at, &styles.text)?;
                write_opt_ts(sheet, r, 15, po.cancelled_at, &styles.text)?;
            }
            finalize_autofilter(
                sheet,
                u32::try_from(model.rows.len()).unwrap_or(1),
                cols.len(),
            )?;
            add_metadata_sheet(workbook, &model.company, &model.metadata, &[], styles)
        })
    }

    /// Rend le classeur analytique multi-onglets P11/P12 (`analytics.xlsx`).
    pub fn render_analytics(&self, model: &AnalyticsExportModel) -> Result<Vec<u8>, AppError> {
        Self::run_with_workbook(|workbook, styles| {
            write_analytics_kpi_sheet(workbook, model, styles)?;
            write_analytics_sales_sheet(workbook, model, styles)?;
            write_analytics_margin_sheet(workbook, model, styles)?;
            write_analytics_top_products_sheet(workbook, model, styles)?;
            write_analytics_trends_sheet(workbook, model, styles)?;
            write_analytics_dormant_sheet(workbook, model, styles)?;
            write_analytics_reorder_sheet(workbook, model, styles)?;
            let extras = [
                (
                    "Période analytique",
                    format!("{} au {}", model.from, model.to),
                ),
                (
                    "Stock physique total (centimes)",
                    model
                        .stock_value
                        .total_physical_stock_value_centimes
                        .to_string(),
                ),
            ];
            add_metadata_sheet(workbook, &model.company, &model.metadata, &extras, styles)
        })
    }
}

fn write_opt_ts(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    ts: Option<DateTime<Utc>>,
    fmt: &Format,
) -> Result<(), AppError> {
    if let Some(val) = ts {
        write_text(sheet, row, col, &fmt_dakar_iso(val), fmt)?;
    }
    Ok(())
}

fn write_inventory_detail_sheet(
    workbook: &mut Workbook,
    model: &InventoryReportModel,
    styles: &WorkbookStyles,
) -> Result<(), AppError> {
    let cols = [
        ("Code dépôt", 14.0),
        ("Dépôt", 26.0),
        ("Catégorie", 22.0),
        ("SKU", 16.0),
        ("Désignation", 38.0),
        ("Lot", 16.0),
        ("Péremption", 13.0),
        ("Statut lot", 12.0),
        ("Quantité", 13.0),
        ("Unité", 10.0),
        ("CUMP (FCFA)", 16.0),
        ("Valeur CUMP (FCFA)", 20.0),
        ("Valeur exacte (centimes)", 22.0),
    ];
    let sheet = init_data_sheet(workbook, "Inventaire", &cols, styles)?;
    let mut row_idx: u32 = 1;
    for line in model.iter_flat_lines() {
        write_text(sheet, row_idx, 0, &line.warehouse_code, &styles.text)?;
        write_text(sheet, row_idx, 1, &line.warehouse_name, &styles.text)?;
        write_text(sheet, row_idx, 2, &line.category_name, &styles.text)?;
        write_text(sheet, row_idx, 3, &line.sku, &styles.text)?;
        write_text(sheet, row_idx, 4, &line.product_name, &styles.text)?;
        write_text(
            sheet,
            row_idx,
            5,
            line.batch_number.as_deref().unwrap_or("-"),
            &styles.text,
        )?;
        let exp_str = line.expiry_date.map_or_default(fmt_date_iso);
        write_text(sheet, row_idx, 6, &exp_str, &styles.text)?;
        write_text(
            sheet,
            row_idx,
            7,
            if line.is_expired {
                "Périmé"
            } else {
                "Vendable"
            },
            &styles.text,
        )?;
        write_millis(sheet, row_idx, 8, line.quantity_millis, &styles.quantity)?;
        write_text(sheet, row_idx, 9, &line.unit, &styles.text)?;
        write_fcfa_centimes(
            sheet,
            row_idx,
            10,
            line.avg_purchase_price_centimes,
            &styles.fcfa,
        )?;
        write_fcfa_centimes(sheet, row_idx, 11, line.stock_value_centimes, &styles.fcfa)?;
        write_int(
            sheet,
            row_idx,
            12,
            line.stock_value_centimes,
            &styles.integer,
        )?;
        row_idx += 1;
    }

    write_text(sheet, row_idx, 0, "TOTAL GÉNÉRAL", &styles.total_label)?;
    write_millis(
        sheet,
        row_idx,
        8,
        model.total_physical_quantity_millis,
        &styles.quantity,
    )?;
    write_fcfa_centimes(
        sheet,
        row_idx,
        11,
        model.total_physical_value_centimes,
        &styles.total_fcfa,
    )?;
    write_int(
        sheet,
        row_idx,
        12,
        model.total_physical_value_centimes,
        &styles.integer,
    )?;
    finalize_autofilter(sheet, row_idx.saturating_sub(1).max(1), cols.len())?;
    Ok(())
}

fn write_inventory_summary_sheet(
    workbook: &mut Workbook,
    model: &InventoryReportModel,
    styles: &WorkbookStyles,
) -> Result<(), AppError> {
    let cols = [
        ("Code dépôt", 14.0),
        ("Dépôt", 28.0),
        ("Catégorie", 26.0),
        ("Qté physique", 15.0),
        ("Stock vendable (FCFA)", 22.0),
        ("Stock périmé (FCFA)", 22.0),
        ("Total physique (FCFA)", 22.0),
    ];
    let sheet = init_data_sheet(workbook, "Synthèse dépôts", &cols, styles)?;
    let mut row_idx: u32 = 1;
    for wh in &model.warehouses {
        for cat in &wh.categories {
            write_text(sheet, row_idx, 0, &wh.warehouse_code, &styles.text)?;
            write_text(sheet, row_idx, 1, &wh.warehouse_name, &styles.text)?;
            write_text(sheet, row_idx, 2, &cat.category_name, &styles.text)?;
            write_millis(
                sheet,
                row_idx,
                3,
                cat.total_physical_quantity_millis,
                &styles.quantity,
            )?;
            write_fcfa_centimes(sheet, row_idx, 4, cat.sellable_value_centimes, &styles.fcfa)?;
            write_fcfa_centimes(sheet, row_idx, 5, cat.expired_value_centimes, &styles.fcfa)?;
            write_fcfa_centimes(
                sheet,
                row_idx,
                6,
                cat.total_physical_value_centimes,
                &styles.fcfa,
            )?;
            row_idx += 1;
        }
    }
    finalize_autofilter(sheet, row_idx.saturating_sub(1).max(1), cols.len())?;
    Ok(())
}

fn write_analytics_kpi_sheet(
    workbook: &mut Workbook,
    model: &AnalyticsExportModel,
    styles: &WorkbookStyles,
) -> Result<(), AppError> {
    let sheet = init_data_sheet(
        workbook,
        "Synthèse KPI",
        &[
            ("Indicateur", 42.0),
            ("Valeur (FCFA / Quantité)", 24.0),
            ("Centimes exacts / Détail", 24.0),
        ],
        styles,
    )?;
    let sv = &model.stock_value;
    let sum = &model.summary;
    let kpis = [
        ("CA TTC période", sum.period_revenue_ttc_centimes, true),
        (
            "CA HT période",
            sum.period_revenue_ht_centimes
                .unwrap_or(model.margin.total_revenue_ht_centimes),
            true,
        ),
        (
            "Marge brute HT période",
            sum.period_margin_ht_centimes
                .unwrap_or(model.margin.total_margin_ht_centimes),
            true,
        ),
        (
            "Retours déduits TTC",
            sum.period_returns_deducted_ttc_centimes,
            true,
        ),
        (
            "Stock vendable au CUMP",
            sv.sellable_stock_value_centimes,
            true,
        ),
        (
            "Stock périmé au CUMP",
            sv.expired_stock_value_centimes,
            true,
        ),
        (
            "Stock physique total au CUMP",
            sv.total_physical_stock_value_centimes,
            true,
        ),
        ("Nombre de ventes période", sum.period_sale_count, false),
        ("Nombre de retours période", sum.period_return_count, false),
        ("Produits en rupture", sv.out_of_stock_products_count, false),
        ("Produits en stock bas", sv.low_stock_products_count, false),
    ];
    for (idx, (label, val, is_money)) in kpis.iter().enumerate() {
        let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        write_text(sheet, r, 0, label, &styles.text)?;
        if *is_money {
            write_fcfa_centimes(sheet, r, 1, *val, &styles.fcfa)?;
            write_int(sheet, r, 2, *val, &styles.integer)?;
        } else {
            write_int(sheet, r, 1, *val, &styles.integer)?;
        }
    }
    finalize_autofilter(sheet, u32::try_from(kpis.len()).unwrap_or(1), 3)?;
    Ok(())
}

fn write_analytics_sales_sheet(
    workbook: &mut Workbook,
    model: &AnalyticsExportModel,
    styles: &WorkbookStyles,
) -> Result<(), AppError> {
    let cols = [
        ("Date", 14.0),
        ("Ventes brutes TTC (FCFA)", 22.0),
        ("Retours déduits TTC (FCFA)", 22.0),
        ("CA net TTC (FCFA)", 20.0),
        ("CA net HT (FCFA)", 20.0),
        ("TVA (FCFA)", 16.0),
        ("Nb ventes", 12.0),
        ("Nb retours", 12.0),
    ];
    let sheet = init_data_sheet(workbook, "CA & Séries", &cols, styles)?;
    for (idx, pt) in model.sales.series.iter().enumerate() {
        let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        write_text(sheet, r, 0, &pt.label, &styles.text)?;
        write_fcfa_centimes(sheet, r, 1, pt.gross_sales_ttc_centimes, &styles.fcfa)?;
        write_fcfa_centimes(sheet, r, 2, pt.returns_deducted_ttc_centimes, &styles.fcfa)?;
        write_fcfa_centimes(sheet, r, 3, pt.revenue_ttc_centimes, &styles.fcfa)?;
        write_fcfa_centimes(sheet, r, 4, pt.revenue_ht_centimes, &styles.fcfa)?;
        write_fcfa_centimes(sheet, r, 5, pt.vat_centimes, &styles.fcfa)?;
        write_int(sheet, r, 6, pt.sale_count, &styles.integer)?;
        write_int(sheet, r, 7, pt.return_count, &styles.integer)?;
    }
    finalize_autofilter(
        sheet,
        u32::try_from(model.sales.series.len()).unwrap_or(1),
        cols.len(),
    )?;
    Ok(())
}

fn write_analytics_margin_sheet(
    workbook: &mut Workbook,
    model: &AnalyticsExportModel,
    styles: &WorkbookStyles,
) -> Result<(), AppError> {
    let cols = [
        ("Date", 14.0),
        ("CA HT (FCFA)", 18.0),
        ("COGS HT (FCFA)", 18.0),
        ("Marge brute HT (FCFA)", 22.0),
        ("Taux marge (%)", 15.0),
    ];
    let sheet = init_data_sheet(workbook, "Marge HT", &cols, styles)?;
    for (idx, pt) in model.margin.series.iter().enumerate() {
        let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        write_text(sheet, r, 0, &pt.label, &styles.text)?;
        write_fcfa_centimes(sheet, r, 1, pt.revenue_ht_centimes, &styles.fcfa)?;
        write_fcfa_centimes(sheet, r, 2, pt.cogs_ht_centimes, &styles.fcfa)?;
        // Les marges négatives restent strictement numériques (jamais neutralisées en texte)
        write_fcfa_centimes(sheet, r, 3, pt.margin_ht_centimes, &styles.fcfa)?;
        if let Some(rate) = pt.margin_rate_bps {
            write_bps_ratio(sheet, r, 4, rate, &styles.percent)?;
        }
    }
    finalize_autofilter(
        sheet,
        u32::try_from(model.margin.series.len()).unwrap_or(1),
        cols.len(),
    )?;
    Ok(())
}

fn write_analytics_top_products_sheet(
    workbook: &mut Workbook,
    model: &AnalyticsExportModel,
    styles: &WorkbookStyles,
) -> Result<(), AppError> {
    let cols = [
        ("Rang", 8.0),
        ("SKU", 16.0),
        ("Produit", 34.0),
        ("Catégorie", 22.0),
        ("Qté nette", 13.0),
        ("CA net TTC (FCFA)", 20.0),
        ("Marge HT (FCFA)", 18.0),
    ];
    let sheet = init_data_sheet(workbook, "Top Produits", &cols, styles)?;
    for (idx, item) in model.top_products.items.iter().enumerate() {
        let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        write_int(
            sheet,
            r,
            0,
            i64::try_from(item.rank).unwrap_or(0),
            &styles.integer,
        )?;
        write_text(sheet, r, 1, &item.sku, &styles.text)?;
        write_text(sheet, r, 2, &item.product_name, &styles.text)?;
        write_text(sheet, r, 3, &item.category_name, &styles.text)?;
        write_millis(sheet, r, 4, item.net_quantity_millis, &styles.quantity)?;
        write_fcfa_centimes(sheet, r, 5, item.net_revenue_ttc_centimes, &styles.fcfa)?;
        write_fcfa_centimes(sheet, r, 6, item.margin_ht_centimes, &styles.fcfa)?;
    }
    finalize_autofilter(
        sheet,
        u32::try_from(model.top_products.items.len()).unwrap_or(1),
        cols.len(),
    )?;
    Ok(())
}

fn write_analytics_trends_sheet(
    workbook: &mut Workbook,
    model: &AnalyticsExportModel,
    styles: &WorkbookStyles,
) -> Result<(), AppError> {
    let cols = [
        ("Date", 14.0),
        ("CA TTC (FCFA)", 18.0),
        ("MA7 TTC (FCFA)", 18.0),
        ("MA30 TTC (FCFA)", 18.0),
        ("Nb ventes", 12.0),
    ];
    let sheet = init_data_sheet(workbook, "Tendances MA7 MA30", &cols, styles)?;
    for (idx, pt) in model.trends.series.iter().enumerate() {
        let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        write_text(sheet, r, 0, &fmt_date_iso(pt.date), &styles.text)?;
        write_fcfa_centimes(sheet, r, 1, pt.revenue_ttc_centimes, &styles.fcfa)?;
        if let Some(ma7) = pt.ma7_ttc_centimes {
            write_fcfa_centimes(sheet, r, 2, ma7, &styles.fcfa)?;
        }
        if let Some(ma30) = pt.ma30_ttc_centimes {
            write_fcfa_centimes(sheet, r, 3, ma30, &styles.fcfa)?;
        }
        write_int(sheet, r, 4, pt.sale_count, &styles.integer)?;
    }
    finalize_autofilter(
        sheet,
        u32::try_from(model.trends.series.len()).unwrap_or(1),
        cols.len(),
    )?;
    Ok(())
}

fn write_analytics_dormant_sheet(
    workbook: &mut Workbook,
    model: &AnalyticsExportModel,
    styles: &WorkbookStyles,
) -> Result<(), AppError> {
    let cols = [
        ("SKU", 16.0),
        ("Produit", 34.0),
        ("Catégorie", 22.0),
        ("Stock physique", 15.0),
        ("Valeur CUMP (FCFA)", 20.0),
        ("Jours sans vente", 16.0),
    ];
    let sheet = init_data_sheet(workbook, "Produits Dormants", &cols, styles)?;
    for (idx, item) in model.dormant_products.items.iter().enumerate() {
        let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        write_text(sheet, r, 0, &item.sku, &styles.text)?;
        write_text(sheet, r, 1, &item.product_name, &styles.text)?;
        write_text(sheet, r, 2, &item.category_name, &styles.text)?;
        write_millis(sheet, r, 3, item.stock_quantity_millis, &styles.quantity)?;
        write_fcfa_centimes(sheet, r, 4, item.stock_value_centimes, &styles.fcfa)?;
        if let Some(days) = item.days_since_last_sale {
            write_int(sheet, r, 5, days, &styles.integer)?;
        }
    }
    finalize_autofilter(
        sheet,
        u32::try_from(model.dormant_products.items.len()).unwrap_or(1),
        cols.len(),
    )?;
    Ok(())
}

fn write_analytics_reorder_sheet(
    workbook: &mut Workbook,
    model: &AnalyticsExportModel,
    styles: &WorkbookStyles,
) -> Result<(), AppError> {
    let cols = [
        ("SKU", 16.0),
        ("Produit", 34.0),
        ("Priorité", 12.0),
        ("Stock actuel", 14.0),
        ("En commande", 14.0),
        ("CMD / jour", 13.0),
        ("Couverture (j)", 14.0),
        ("Qté suggérée", 15.0),
        ("Délai (j)", 10.0),
        ("Source délai", 18.0),
    ];
    let sheet = init_data_sheet(workbook, "Réapprovisionnement", &cols, styles)?;
    for (idx, item) in model.reorder_forecast.items.iter().enumerate() {
        let r = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        write_text(sheet, r, 0, &item.sku, &styles.text)?;
        write_text(sheet, r, 1, &item.product_name, &styles.text)?;
        write_text(sheet, r, 2, &item.priority, &styles.text)?;
        write_millis(sheet, r, 3, item.current_stock_millis, &styles.quantity)?;
        write_millis(sheet, r, 4, item.in_order_quantity_millis, &styles.quantity)?;
        write_millis(
            sheet,
            r,
            5,
            item.avg_daily_consumption_millis,
            &styles.quantity,
        )?;
        if let Some(cov) = item.days_of_stock_remaining {
            write_int(sheet, r, 6, cov, &styles.integer)?;
        }
        write_millis(
            sheet,
            r,
            7,
            item.suggested_order_quantity_millis,
            &styles.quantity,
        )?;
        write_int(sheet, r, 8, i64::from(item.lead_time_days), &styles.integer)?;
        write_text(sheet, r, 9, &item.lead_time_source, &styles.text)?;
    }
    finalize_autofilter(
        sheet,
        u32::try_from(model.reorder_forecast.items.len()).unwrap_or(1),
        cols.len(),
    )?;
    Ok(())
}

// =============================================================================
// Tests unitaires infrastructure (calamine, nombres négatifs, injection, TempDirGuard)
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::{Data, Reader, Xlsx};
    use std::io::Cursor;
    use sunustock_domain::{ProductExportRow, Role};
    use sunustock_shared::{
        AnalyticsSummaryResponse, DormantProductsResponse, MarginAnalyticsResponse,
        MarginSeriesPointDto, ReorderForecastResponse, SalesAnalyticsResponse, SalesTrendsResponse,
        StockValueResponse, TopProductsResponse,
    };

    fn meta(title: &str, rows: usize) -> ReportMetadata {
        ReportMetadata {
            title: title.to_owned(),
            subtitle: None,
            generated_by_name: "admin@sunustock.sn".to_owned(),
            generated_by_email: "admin@sunustock.sn".to_owned(),
            generated_by_role: Role::Admin,
            generated_at_utc: Utc::now(),
            filters_summary: "test".to_owned(),
            row_count: rows,
            valuation_note: None,
            rounding_note: None,
        }
    }

    #[test]
    fn temp_dir_guard_deletes_dir_and_file_even_on_render_error() -> Result<(), AppError> {
        let leaked_path: PathBuf;
        {
            let guard = TempDirGuard::create("sunustock-test-fail")?;
            leaked_path = guard.dir().to_path_buf();
            std::fs::write(guard.output_path(), b"partial-xlsx")
                .map_err(|e| AppError::Internal(e.to_string()))?;
            assert!(leaked_path.exists());
            assert!(guard.output_path().exists());
            // Simule une erreur anticipée avant retour (le guard est drop ici)
        }
        assert!(
            !leaked_path.exists(),
            "le répertoire temporaire doit être supprimé au Drop même en cas d'erreur"
        );
        Ok(())
    }

    #[test]
    fn formula_injection_neutralizes_text_cells_in_calamine() -> Result<(), AppError> {
        let model = ProductsExportModel {
            company: CompanyProfile::placeholder_default(),
            metadata: meta("Catalogue", 1),
            rows: vec![ProductExportRow {
                sku: "SKU-01".to_owned(),
                barcode: None,
                name: "=CMD|' /C calc'!A0".to_owned(),
                category_name: "+Malveillant".to_owned(),
                unit: "unit".to_owned(),
                allow_fractional: false,
                is_perishable: false,
                avg_purchase_price_centimes: 100_000,
                sale_price_centimes: 150_000,
                vat_rate_bps: 1800,
                min_stock_threshold_millis: 5_000,
                total_quantity_millis: 20_000,
                stock_value_centimes: 2_000_000,
                is_archived: false,
                created_at: Utc::now(),
            }],
        };

        let bytes = XlsxRenderer::new().render_products(&model)?;
        let mut wb: Xlsx<_> = calamine::open_workbook_from_rs(Cursor::new(&bytes))
            .map_err(|e| AppError::Internal(format!("calamine: {e}")))?;
        let range = wb
            .worksheet_range("Produits")
            .map_err(|e| AppError::Internal(format!("sheet Produits: {e}")))?;
        assert_eq!(
            range.get((1, 2)),
            Some(&Data::String("'=CMD|' /C calc'!A0".to_owned()))
        );
        assert_eq!(
            range.get((1, 3)),
            Some(&Data::String("'+Malveillant".to_owned()))
        );
        Ok(())
    }

    #[test]
    fn negative_numeric_values_remain_numeric_in_analytics_xlsx() -> Result<(), AppError> {
        let d = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap_or_default();
        let analytics = sample_negative_margin_analytics(d);

        let abytes = XlsxRenderer::new().render_analytics(&analytics)?;
        let mut awb: Xlsx<_> = calamine::open_workbook_from_rs(Cursor::new(&abytes))
            .map_err(|e| AppError::Internal(format!("calamine analytics: {e}")))?;
        let margin_sheet = awb
            .worksheet_range("Marge HT")
            .map_err(|e| AppError::Internal(format!("sheet Marge HT: {e}")))?;
        let cell = margin_sheet.get((1, 3));
        assert!(
            matches!(cell, Some(Data::Float(v)) if (*v + 2500.0).abs() < f64::EPSILON)
                || matches!(cell, Some(Data::Int(-2500))),
            "la valeur négative doit rester purement numérique (-2500), obtenu {cell:?}"
        );
        Ok(())
    }

    #[test]
    fn constant_memory_preserves_freeze_panes_and_autofilter_xml() -> Result<(), AppError> {
        let model = ProductsExportModel {
            company: CompanyProfile::placeholder_default(),
            metadata: meta("Catalogue", 1),
            rows: vec![ProductExportRow {
                sku: "SKU-FREEZE-01".to_owned(),
                barcode: None,
                name: "Riz brisé parfumé 50kg".to_owned(),
                category_name: "Céréales".to_owned(),
                unit: "sac".to_owned(),
                allow_fractional: false,
                is_perishable: false,
                avg_purchase_price_centimes: 1_850_000,
                sale_price_centimes: 2_100_000,
                vat_rate_bps: 1800,
                min_stock_threshold_millis: 10_000,
                total_quantity_millis: 50_000,
                stock_value_centimes: 92_500_000,
                is_archived: false,
                created_at: Utc::now(),
            }],
        };

        let bytes = XlsxRenderer::new().render_products(&model)?;
        let guard = TempDirGuard::create("sunustock-xml-check")?;
        std::fs::write(guard.output_path(), &bytes)
            .map_err(|e| AppError::Internal(format!("ecriture xlsx test: {e}")))?;

        let output = std::process::Command::new("unzip")
            .arg("-p")
            .arg(guard.output_path())
            .arg("xl/worksheets/sheet1.xml")
            .output()
            .map_err(|e| AppError::Internal(format!("unzip test: {e}")))?;
        assert!(
            output.status.success(),
            "unzip doit extraire xl/worksheets/sheet1.xml"
        );
        let xml = String::from_utf8(output.stdout)
            .map_err(|e| AppError::Internal(format!("utf8 xml: {e}")))?;
        assert!(
            xml.contains("ySplit=\"1\""),
            "constant_memory doit conserver freeze_panes (ySplit=\"1\") dans sheet1.xml: {xml}"
        );
        assert!(
            xml.contains("<autoFilter"),
            "constant_memory doit conserver <autoFilter dans sheet1.xml: {xml}"
        );
        Ok(())
    }

    fn sample_negative_margin_analytics(d: NaiveDate) -> AnalyticsExportModel {
        let mut model = sample_empty_analytics_base(d);
        model.summary.period_margin_ht_centimes = Some(-250_000);
        model.margin.total_cogs_ht_centimes = 250_000;
        model.margin.total_margin_ht_centimes = -250_000;
        model.margin.series = vec![MarginSeriesPointDto {
            period_date: d,
            label: "2026-12-07".to_owned(),
            revenue_ttc_centimes: 0,
            revenue_ht_centimes: 0,
            vat_centimes: 0,
            cogs_ht_centimes: 250_000,
            margin_ht_centimes: -250_000,
            margin_rate_bps: None,
            lines_without_cost_snapshot: 0,
        }];
        model
    }

    fn sample_empty_analytics_base(d: NaiveDate) -> AnalyticsExportModel {
        AnalyticsExportModel {
            company: CompanyProfile::placeholder_default(),
            metadata: meta("Analytique", 1),
            from: d,
            to: d,
            warehouse_id: None,
            stock_value: sample_empty_stock_value(d),
            summary: sample_empty_summary(d),
            sales: SalesAnalyticsResponse {
                scope: "organization".to_owned(),
                from: d,
                to: d,
                granularity: "daily".to_owned(),
                warehouse_id: None,
                gross_sales_ttc_centimes: 0,
                returns_deducted_ttc_centimes: 0,
                total_revenue_ttc_centimes: 0,
                total_revenue_ht_centimes: 0,
                total_vat_centimes: 0,
                sale_count: 0,
                return_count: 0,
                mean_bucket_revenue_ttc_centimes: 0,
                median_bucket_revenue_ttc_centimes: 0,
                max_bucket_revenue_ttc_centimes: 0,
                min_bucket_revenue_ttc_centimes: 0,
                active_buckets: 0,
                total_buckets: 0,
                series: Vec::new(),
            },
            margin: MarginAnalyticsResponse {
                from: d,
                to: d,
                granularity: "daily".to_owned(),
                warehouse_id: None,
                total_revenue_ttc_centimes: 0,
                total_revenue_ht_centimes: 0,
                total_vat_centimes: 0,
                total_cogs_ht_centimes: 0,
                total_margin_ht_centimes: 0,
                margin_rate_bps: None,
                lines_without_cost_snapshot: 0,
                series: Vec::new(),
                by_category: Vec::new(),
            },
            top_products: TopProductsResponse {
                from: d,
                to: d,
                previous_from: d,
                previous_to: d,
                warehouse_id: None,
                sort_by: "revenue".to_owned(),
                limit: 10,
                items: Vec::new(),
            },
            trends: SalesTrendsResponse {
                from: d,
                to: d,
                warehouse_id: None,
                total_revenue_ttc_centimes: 0,
                total_revenue_ht_centimes: 0,
                latest_ma7_ttc_centimes: None,
                latest_ma30_ttc_centimes: None,
                series: Vec::new(),
            },
            dormant_products: DormantProductsResponse {
                as_of_dakar_date: d,
                threshold_days: 30,
                warehouse_id: None,
                total_dormant_products: 0,
                total_dormant_quantity_millis: 0,
                total_dormant_value_centimes: 0,
                items: Vec::new(),
            },
            reorder_forecast: ReorderForecastResponse {
                as_of_dakar_date: d,
                window_days: 30,
                safety_days: 7,
                warehouse_id: None,
                only_needed: false,
                total_items: 0,
                critical_count: 0,
                high_count: 0,
                medium_count: 0,
                items: Vec::new(),
            },
        }
    }

    fn sample_empty_stock_value(d: NaiveDate) -> StockValueResponse {
        StockValueResponse {
            as_of_dakar_date: d,
            warehouse_id: None,
            sellable_stock_value_centimes: 0,
            expired_stock_value_centimes: 0,
            total_physical_stock_value_centimes: 0,
            sellable_quantity_millis: 0,
            expired_quantity_millis: 0,
            total_physical_quantity_millis: 0,
            low_stock_products_count: 0,
            out_of_stock_products_count: 0,
            by_warehouse: Vec::new(),
            by_category: Vec::new(),
        }
    }

    fn sample_empty_summary(d: NaiveDate) -> AnalyticsSummaryResponse {
        AnalyticsSummaryResponse {
            scope: "organization".to_owned(),
            as_of_dakar_date: d,
            from: d,
            to: d,
            warehouse_id: None,
            today_revenue_ttc_centimes: 0,
            today_sale_count: 0,
            period_revenue_ttc_centimes: 0,
            period_sale_count: 0,
            period_return_count: 0,
            period_returns_deducted_ttc_centimes: 0,
            previous_period_revenue_ttc_centimes: 0,
            revenue_variation_bps: None,
            today_revenue_ht_centimes: Some(0),
            period_revenue_ht_centimes: Some(0),
            period_margin_ht_centimes: Some(0),
            period_margin_rate_bps: None,
            sellable_stock_value_centimes: Some(0),
            expired_stock_value_centimes: Some(0),
            total_physical_stock_value_centimes: Some(0),
            low_stock_products_count: Some(0),
            out_of_stock_products_count: Some(0),
            open_alerts_count: Some(0),
            dormant_products_count: Some(0),
            reorder_alerts_count: Some(0),
            pending_purchase_orders_count: Some(0),
        }
    }
}
