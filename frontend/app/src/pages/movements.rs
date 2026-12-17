//! Écran P16D — Stock, Mouvements, Ajustements & Transferts inter-dépôts (`/movements`).
//!
//! Respecte strictement `docs/permissions-matrix.md` :
//! - `Admin` & `StockManager` : 3 onglets (`Niveaux & lots`, `Mouvements`, `Transferts`),
//!   colonne `Valeur CUMP`, ajustements manuels, casse/vol (`Idempotency-Key`), transferts et XLSX.
//! - `Seller` : consultation des niveaux & lots cloisonnée aux dépôts affectés uniquement
//!   (aucune colonne CUMP, aucun onglet Mouvements/Transferts, 0 écriture, 0 appel HTTP 403).

use crate::api::client::{StockLevelsFilters, StockMovementsFilters, trigger_browser_download};
use crate::api::error::ApiClientError;
use crate::api::idempotency::generate_idempotency_key;
use crate::api::time::{dakar_today_ymd, format_iso_utc_dakar, format_ymd, parse_ymd, shift_ymd};
use crate::pages::dashboard::{
    AbortSlot, abort_and_replace_controller, compute_movement_amount_centimes,
    filter_warehouse_param, movement_type_presentation,
};
use crate::pages::pos::unit_label_fr;
use crate::pages::products::{flatten_categories, parse_qty_to_millis};
use crate::routes::UserRole;
use crate::session::SessionManager;
use crate::spawn_client_task;
use leptos::prelude::*;
use serde::Serialize;
use sunustock_shared::money::{NARROW_NO_BREAK_SPACE, format_quantity_millis_fr};
use sunustock_shared::{
    CancelTransferRequest, CreateTransferRequest, ReceiveTransferRequest, RecordStockOutputRequest,
    StockBatchLevelDto, StockLevelDto, StockMovementDto, TransferDto, TransferLineInput,
    WarehouseDto,
};
use sunustock_ui::{
    Button, ButtonVariant, ColumnAlign, ConfirmDialog, CursorPagination, DataTable, Dialog,
    DialogSize, Drawer, DrawerPlacement, EmptyIllustration, EmptyState, Icon, IconKind,
    MoneyDisplay, Size, StatusPill, SurfacePanel, TabItem, TabPanel, TableColumn, TableDensity,
    TableState, Tabs, TabsStyle, ToastContext, Tone, use_toast,
};
use uuid::Uuid;

const PREV_PAGE_SENTINEL: &str = "__SUNUSTOCK_PREV_PAGE__";
const MOVEMENTS_PAGE_LIMIT: u32 = 25;
const TABS_PREFIX: &str = "stock-mov";

/// Indique si le rôle accède aux mouvements, coûts CUMP, ajustements, casse/vol et transferts.
#[must_use]
pub const fn stock_can_manage(role: UserRole) -> bool {
    matches!(role, UserRole::Admin | UserRole::StockManager)
}

/// Libellé français et ton sémantique d'un statut canonique de stock (`ok`, `low`, `out_of_stock`).
#[must_use]
pub fn stock_level_status_presentation(status: &str) -> (&'static str, Tone) {
    match status {
        "ok" => ("En stock", Tone::Success),
        "low" => ("Stock bas", Tone::Warning),
        "out_of_stock" => ("Rupture", Tone::Danger),
        _ => ("Inconnu", Tone::Neutral),
    }
}

/// Libellé français et ton sémantique d'un statut de transfert (`in_transit`, `received`, `cancelled`).
#[must_use]
pub fn transfer_status_presentation(status: &str) -> (&'static str, Tone) {
    match status {
        "in_transit" => ("En transit", Tone::Warning),
        "received" => ("Réceptionné", Tone::Success),
        "cancelled" => ("Annulé", Tone::Danger),
        _ => ("Inconnu", Tone::Neutral),
    }
}

/// Valide une date calendrier `AAAA-MM-JJ` sans dépendre de `chrono` dans le bundle WASM.
#[must_use]
pub fn is_valid_ymd(raw: &str) -> bool {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let Ok(year) = trimmed[..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = trimmed[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = trimmed[8..10].parse::<u32>() else {
        return false;
    };
    if !(1900..=2100).contains(&year) || !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let max_day = match month {
        2 => {
            if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    day <= max_day
}

#[must_use]
fn format_qty_with_unit(millis: i64, unit: &str) -> String {
    format!(
        "{} {}",
        format_quantity_millis_fr(millis, NARROW_NO_BREAK_SPACE),
        unit_label_fr(unit)
    )
}

#[must_use]
fn format_signed_qty(millis: i64) -> String {
    if millis > 0 {
        format!(
            "+{}",
            format_quantity_millis_fr(millis, NARROW_NO_BREAK_SPACE)
        )
    } else {
        format_quantity_millis_fr(millis, NARROW_NO_BREAK_SPACE)
    }
}

#[must_use]
fn format_expiry_text<T: std::fmt::Display>(expiry: Option<T>) -> String {
    expiry.map_or_else(|| String::from("—"), |d| d.to_string())
}

/// Charge utile JSON exacte attendue par `POST /api/v1/stock/adjustments` sans importer `chrono`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StockAdjustmentPayload {
    pub product_id: Uuid,
    pub warehouse_id: Uuid,
    pub batch_id: Option<Uuid>,
    pub batch_number: Option<String>,
    pub expiry_date: Option<String>,
    pub quantity_delta_millis: i64,
    pub reason: String,
}

/// Champs du formulaire d'ajustement manuel de stock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdjustmentFormState {
    pub product_id: String,
    pub warehouse_id: String,
    pub batch_id: String,
    pub direction: String,
    pub quantity: String,
    pub batch_number: String,
    pub expiry_date: String,
    pub reason: String,
    pub error: Option<String>,
    pub submitting: bool,
}

impl AdjustmentFormState {
    #[must_use]
    pub fn new(product_id: String, warehouse_id: String) -> Self {
        Self {
            product_id,
            warehouse_id,
            batch_id: String::new(),
            direction: String::from("increase"),
            quantity: String::from("1"),
            batch_number: String::new(),
            expiry_date: String::new(),
            reason: String::new(),
            error: None,
            submitting: false,
        }
    }
}

/// Champs du formulaire de sortie exceptionnelle (casse ou vol).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputFormState {
    pub product_id: String,
    pub warehouse_id: String,
    pub batch_id: String,
    pub output_type: String,
    pub quantity: String,
    pub reason: String,
    pub comment: String,
    pub error: Option<String>,
    pub submitting: bool,
}

impl OutputFormState {
    #[must_use]
    pub fn new(product_id: String, warehouse_id: String) -> Self {
        Self {
            product_id,
            warehouse_id,
            batch_id: String::new(),
            output_type: String::from("breakage"),
            quantity: String::from("1"),
            reason: String::from("casse_manutention"),
            comment: String::new(),
            error: None,
            submitting: false,
        }
    }
}

/// Ligne de saisie pour un nouveau transfert inter-dépôts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferLineDraft {
    pub product_id: String,
    pub batch_id: String,
    pub quantity: String,
}

/// Champs du formulaire de création de transfert inter-dépôts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferFormState {
    pub source_warehouse_id: String,
    pub destination_warehouse_id: String,
    pub notes: String,
    pub lines: Vec<TransferLineDraft>,
    pub error: Option<String>,
    pub submitting: bool,
}

impl TransferFormState {
    #[must_use]
    pub fn new(
        source_warehouse_id: String,
        destination_warehouse_id: String,
        default_product_id: String,
    ) -> Self {
        Self {
            source_warehouse_id,
            destination_warehouse_id,
            notes: String::new(),
            lines: vec![TransferLineDraft {
                product_id: default_product_id,
                batch_id: String::new(),
                quantity: String::from("1"),
            }],
            error: None,
            submitting: false,
        }
    }
}

/// Champs du formulaire d'annulation d'un transfert en transit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelTransferFormState {
    pub transfer_id: String,
    pub reference: String,
    pub reason: String,
    pub error: Option<String>,
    pub submitting: bool,
}

/// Modale active sur l'écran Stock & Mouvements (un seul `<Dialog>` monté).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StockModal {
    Adjustment(AdjustmentFormState),
    Output(OutputFormState),
    NewTransfer(TransferFormState),
    CancelTransfer(CancelTransferFormState),
}

impl StockModal {
    const fn is_submitting(&self) -> bool {
        match self {
            Self::Adjustment(f) => f.submitting,
            Self::Output(f) => f.submitting,
            Self::NewTransfer(f) => f.submitting,
            Self::CancelTransfer(f) => f.submitting,
        }
    }

    fn set_submitting(&mut self, submitting: bool, error: Option<String>) {
        match self {
            Self::Adjustment(f) => {
                f.submitting = submitting;
                f.error = error;
            }
            Self::Output(f) => {
                f.submitting = submitting;
                f.error = error;
            }
            Self::NewTransfer(f) => {
                f.submitting = submitting;
                f.error = error;
            }
            Self::CancelTransfer(f) => {
                f.submitting = submitting;
                f.error = error;
            }
        }
    }

    fn title(&self) -> String {
        match self {
            Self::Adjustment(_) => String::from("Ajustement manuel de stock"),
            Self::Output(_) => String::from("Déclarer une casse ou un vol"),
            Self::NewTransfer(_) => String::from("Nouveau transfert inter-dépôts"),
            Self::CancelTransfer(f) => format!("Annuler le transfert {}", f.reference),
        }
    }
}

/// Valide et construit la requête d'ajustement manuel (`RG-17`).
///
/// # Errors
/// Retourne un message français explicite si les identifiants, quantités, dates ou motifs sont invalides.
pub fn build_adjustment_payload(
    form: &AdjustmentFormState,
    is_perishable: bool,
) -> Result<StockAdjustmentPayload, String> {
    let product_id =
        Uuid::parse_str(form.product_id.trim()).map_err(|_| String::from("Article requis."))?;
    let warehouse_id =
        Uuid::parse_str(form.warehouse_id.trim()).map_err(|_| String::from("Dépôt requis."))?;
    let qty_millis = parse_qty_to_millis(&form.quantity).map_err(str::to_owned)?;
    if qty_millis <= 0 {
        return Err(String::from(
            "La quantité d'ajustement doit être supérieure à 0.",
        ));
    }
    let quantity_delta_millis = if form.direction == "decrease" {
        -qty_millis
    } else {
        qty_millis
    };
    let batch_id = (!form.batch_id.trim().is_empty())
        .then(|| {
            Uuid::parse_str(form.batch_id.trim())
                .map_err(|_| String::from("Identifiant de lot invalide."))
        })
        .transpose()?;

    let batch_number_trim = form.batch_number.trim();
    let expiry_trim = form.expiry_date.trim();
    let (batch_number, expiry_date) =
        if batch_id.is_none() && quantity_delta_millis > 0 && is_perishable {
            if batch_number_trim.is_empty() {
                return Err(String::from(
                    "Numéro de lot requis pour un ajout sur un produit périssable.",
                ));
            }
            if !is_valid_ymd(expiry_trim) {
                return Err(String::from(
                    "Date de péremption invalide (format attendu : AAAA-MM-JJ).",
                ));
            }
            (
                Some(batch_number_trim.to_owned()),
                Some(expiry_trim.to_owned()),
            )
        } else {
            let bn = (!batch_number_trim.is_empty()).then(|| batch_number_trim.to_owned());
            let exp = if expiry_trim.is_empty() {
                None
            } else if is_valid_ymd(expiry_trim) {
                Some(expiry_trim.to_owned())
            } else {
                return Err(String::from("Date de péremption invalide (AAAA-MM-JJ)."));
            };
            (bn, exp)
        };

    let reason = form.reason.trim().to_owned();
    if reason.chars().count() < 5 {
        return Err(String::from(
            "Le motif justificatif doit comporter au moins 5 caractères (RG-17).",
        ));
    }

    Ok(StockAdjustmentPayload {
        product_id,
        warehouse_id,
        batch_id,
        batch_number,
        expiry_date,
        quantity_delta_millis,
        reason,
    })
}

/// Valide et construit la requête de sortie casse / vol (`RG-17`).
///
/// # Errors
/// Retourne un message français explicite en cas de champ manquant ou invalide.
pub fn build_output_request(form: &OutputFormState) -> Result<RecordStockOutputRequest, String> {
    let product_id =
        Uuid::parse_str(form.product_id.trim()).map_err(|_| String::from("Article requis."))?;
    let warehouse_id =
        Uuid::parse_str(form.warehouse_id.trim()).map_err(|_| String::from("Dépôt requis."))?;
    let batch_id = (!form.batch_id.trim().is_empty())
        .then(|| {
            Uuid::parse_str(form.batch_id.trim())
                .map_err(|_| String::from("Identifiant de lot invalide."))
        })
        .transpose()?;
    if form.output_type != "breakage" && form.output_type != "theft" {
        return Err(String::from("Type de sortie invalide (casse ou vol)."));
    }
    let quantity_millis = parse_qty_to_millis(&form.quantity).map_err(str::to_owned)?;
    if quantity_millis <= 0 {
        return Err(String::from(
            "La quantité déclarée doit être supérieure à 0.",
        ));
    }
    let reason = form.reason.trim().to_owned();
    if reason.chars().count() < 2 {
        return Err(String::from("Motif court requis (au moins 2 caractères)."));
    }
    let comment = form.comment.trim().to_owned();
    if comment.chars().count() < 5 {
        return Err(String::from(
            "Le commentaire détaillé doit comporter au moins 5 caractères (RG-17).",
        ));
    }

    Ok(RecordStockOutputRequest {
        product_id,
        warehouse_id,
        batch_id,
        output_type: form.output_type.clone(),
        quantity_millis,
        reason,
        comment,
    })
}

/// Valide et construit la requête de création de transfert inter-dépôts.
///
/// # Errors
/// Retourne un message français explicite si les dépôts sont identiques ou les lignes invalides.
pub fn build_transfer_request(form: &TransferFormState) -> Result<CreateTransferRequest, String> {
    let source_warehouse_id = Uuid::parse_str(form.source_warehouse_id.trim())
        .map_err(|_| String::from("Dépôt source requis."))?;
    let destination_warehouse_id = Uuid::parse_str(form.destination_warehouse_id.trim())
        .map_err(|_| String::from("Dépôt destination requis."))?;
    if source_warehouse_id == destination_warehouse_id {
        return Err(String::from(
            "Les dépôts source et destination doivent être distincts.",
        ));
    }
    if form.lines.is_empty() {
        return Err(String::from("Ajoutez au moins un article à transférer."));
    }
    let mut lines = Vec::with_capacity(form.lines.len());
    for (idx, row) in form.lines.iter().enumerate() {
        let product_id = Uuid::parse_str(row.product_id.trim())
            .map_err(|_| format!("Article requis sur la ligne {}.", idx + 1))?;
        let batch_id = (!row.batch_id.trim().is_empty())
            .then(|| {
                Uuid::parse_str(row.batch_id.trim())
                    .map_err(|_| format!("Lot invalide sur la ligne {}.", idx + 1))
            })
            .transpose()?;
        let quantity_millis = parse_qty_to_millis(&row.quantity)
            .map_err(|msg| format!("Ligne {} : {msg}", idx + 1))?;
        if quantity_millis <= 0 {
            return Err(format!(
                "La quantité de la ligne {} doit dépasser 0.",
                idx + 1
            ));
        }
        lines.push(TransferLineInput {
            product_id,
            batch_id,
            quantity_millis,
        });
    }
    let notes = (!form.notes.trim().is_empty()).then(|| form.notes.trim().to_owned());
    Ok(CreateTransferRequest {
        source_warehouse_id,
        destination_warehouse_id,
        notes,
        lines,
    })
}

#[derive(Debug, Clone, Default)]
struct LevelsState {
    items: Vec<StockLevelDto>,
    loading: bool,
    error: Option<String>,
    status_filter: String,
    category_filter: String,
    search: String,
    drawer: Option<StockLevelDto>,
}

#[derive(Debug, Clone, Default)]
struct LedgerState {
    items: Vec<StockMovementDto>,
    loading: bool,
    error: Option<String>,
    movement_type: String,
    current_cursor: Option<String>,
    next_cursor: Option<String>,
    history: Vec<Option<String>>,
    has_more: bool,
    exporting: bool,
}

#[derive(Debug, Clone, Default)]
struct TransfersState {
    items: Vec<TransferDto>,
    loading: bool,
    error: Option<String>,
    status_filter: String,
    receive_confirm: Option<TransferDto>,
    receiving: bool,
}

#[derive(Clone, Copy)]
struct StockSignals {
    active_tab: RwSignal<String>,
    levels: RwSignal<LevelsState>,
    ledger: RwSignal<LedgerState>,
    transfers: RwSignal<TransfersState>,
    categories: RwSignal<Vec<(String, String)>>,
    modal: RwSignal<Option<StockModal>>,
    levels_abort: AbortSlot,
    ledger_abort: AbortSlot,
    transfers_abort: AbortSlot,
}

impl StockSignals {
    fn new() -> Self {
        Self {
            active_tab: RwSignal::new(String::from("levels")),
            levels: RwSignal::new(LevelsState {
                loading: true,
                ..LevelsState::default()
            }),
            ledger: RwSignal::new(LedgerState::default()),
            transfers: RwSignal::new(TransfersState::default()),
            categories: RwSignal::new(Vec::new()),
            modal: RwSignal::new(None),
            levels_abort: AbortSlot::new_local(None),
            ledger_abort: AbortSlot::new_local(None),
            transfers_abort: AbortSlot::new_local(None),
        }
    }
}

fn load_categories_once(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
) {
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        if let Ok(tree) = client.list_categories(None).await {
            let flat = flatten_categories(&tree.items);
            let _ = signals.categories.try_update(|c| *c = flat);
        }
    });
}

fn load_stock_levels(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Option<String>,
) {
    let signal = abort_and_replace_controller(signals.levels_abort);
    let snap = signals.levels.get_untracked();
    let _ = signals.levels.try_update(|s| {
        s.loading = true;
        s.error = None;
    });
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        let filters = StockLevelsFilters {
            warehouse_id: wh_param.as_deref(),
            category_id: (!snap.category_filter.is_empty())
                .then_some(snap.category_filter.as_str()),
            status: (!snap.status_filter.is_empty()).then_some(snap.status_filter.as_str()),
        };
        match client.list_stock_levels(&filters, signal).await {
            Ok(resp) => {
                let _ = signals.levels.try_update(|s| {
                    s.loading = false;
                    s.error = None;
                    s.items = resp.items;
                });
            }
            Err(err) => {
                if !matches!(err, ApiClientError::Aborted) {
                    let _ = signals.levels.try_update(|s| {
                        s.loading = false;
                        s.error = Some(err.user_message());
                    });
                }
            }
        }
    });
}

fn load_movements_ledger(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Option<String>,
) {
    let signal = abort_and_replace_controller(signals.ledger_abort);
    let snap = signals.ledger.get_untracked();
    let _ = signals.ledger.try_update(|s| {
        s.loading = true;
        s.error = None;
    });
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        let filters = StockMovementsFilters {
            movement_type: (!snap.movement_type.is_empty()).then_some(snap.movement_type.as_str()),
            warehouse_id: wh_param.as_deref(),
            product_id: None,
            limit: MOVEMENTS_PAGE_LIMIT,
            cursor: snap.current_cursor.as_deref(),
        };
        match client.list_stock_movements_page(&filters, signal).await {
            Ok(resp) => {
                let _ = signals.ledger.try_update(|s| {
                    s.loading = false;
                    s.error = None;
                    s.items = resp.items;
                    s.next_cursor = resp.next_cursor;
                    s.has_more = resp.has_more;
                });
            }
            Err(err) => {
                if !matches!(err, ApiClientError::Aborted) {
                    let _ = signals.ledger.try_update(|s| {
                        s.loading = false;
                        s.error = Some(err.user_message());
                    });
                }
            }
        }
    });
}

fn load_transfers(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Option<String>,
) {
    let signal = abort_and_replace_controller(signals.transfers_abort);
    let snap = signals.transfers.get_untracked();
    let _ = signals.transfers.try_update(|s| {
        s.loading = true;
        s.error = None;
    });
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        let st = (!snap.status_filter.is_empty()).then_some(snap.status_filter.as_str());
        match client.list_transfers(st, wh_param.as_deref(), signal).await {
            Ok(resp) => {
                let _ = signals.transfers.try_update(|s| {
                    s.loading = false;
                    s.error = None;
                    s.items = resp.items;
                });
            }
            Err(err) => {
                if !matches!(err, ApiClientError::Aborted) {
                    let _ = signals.transfers.try_update(|s| {
                        s.loading = false;
                        s.error = Some(err.user_message());
                    });
                }
            }
        }
    });
}

fn reload_active_tab(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Option<String>,
    can_manage: bool,
) {
    let tab = signals.active_tab.get_untracked();
    if !can_manage || tab == "levels" {
        load_stock_levels(session_sv, signals, wh_param);
    } else if tab == "movements" {
        load_movements_ledger(session_sv, signals, wh_param);
    } else if tab == "transfers" {
        load_transfers(session_sv, signals, wh_param);
    }
}

fn default_product_and_warehouse(
    signals: StockSignals,
    warehouses: &[WarehouseDto],
    active_warehouse: &str,
) -> (String, String) {
    let default_wh = filter_warehouse_param(active_warehouse)
        .map(str::to_owned)
        .or_else(|| warehouses.first().map(|w| w.id.to_string()))
        .unwrap_or_default();
    let default_prod = signals
        .levels
        .get_untracked()
        .items
        .into_iter()
        .find(|lvl| default_wh.is_empty() || lvl.warehouse_id.to_string() == default_wh)
        .or_else(|| signals.levels.get_untracked().items.into_iter().next())
        .map_or_default(|lvl| lvl.product_id.to_string());
    (default_prod, default_wh)
}

fn level_table_columns(can_manage: bool) -> Vec<TableColumn> {
    let mut cols = vec![
        TableColumn::new("product", "Article").mobile_priority(),
        TableColumn::new("warehouse", "Dépôt"),
        TableColumn::new("available", "Vendable").with_align(ColumnAlign::Right),
        TableColumn::new("total", "Stock total").with_align(ColumnAlign::Right),
        TableColumn::new("status", "Statut").mobile_priority(),
    ];
    if can_manage {
        cols.push(TableColumn::new("cump", "Valeur CUMP").with_align(ColumnAlign::Right));
    }
    cols.push(TableColumn::new("batches", "Lots"));
    cols
}

fn render_level_row_cells(lvl: &StockLevelDto, can_manage: bool) -> Vec<AnyView> {
    let (st_label, st_tone) = stock_level_status_presentation(&lvl.stock_status);
    let avail_txt = format_qty_with_unit(lvl.available_valid_quantity_millis, &lvl.unit);
    let total_txt = format_qty_with_unit(lvl.total_quantity_millis, &lvl.unit);
    let threshold_txt = format!(
        "Seuil {}",
        format_qty_with_unit(lvl.min_stock_threshold_millis, &lvl.unit)
    );
    let batches_count = lvl.batches.len();
    let expired_badge = (lvl.expired_quantity_millis > 0).then(|| {
        format!(
            "dont {} périmé",
            format_qty_with_unit(lvl.expired_quantity_millis, &lvl.unit)
        )
    });

    let mut cells = vec![
        view! {
            <div class="products-cell-main">
                <span class="products-cell-title">{lvl.product_name.clone()}</span>
                <span class="products-cell-sub tnum">{lvl.product_sku.clone()}</span>
            </div>
        }
        .into_any(),
        view! {
            <div class="products-cell-main">
                <span class="products-cell-title">{lvl.warehouse_code.clone()}</span>
                <span class="products-cell-sub">{lvl.warehouse_name.clone()}</span>
            </div>
        }
        .into_any(),
        view! { <span class="tnum">{avail_txt}</span> }.into_any(),
        view! {
            <div class="products-cell-main stock-align-end">
                <span class="tnum">{total_txt}</span>
                {expired_badge.map(|msg| view! { <span class="stock-warn-sub">{msg}</span> })}
            </div>
        }
        .into_any(),
        view! {
            <div class="products-cell-main">
                <StatusPill tone=st_tone label=st_label />
                <span class="products-cell-sub tnum">{threshold_txt}</span>
            </div>
        }
        .into_any(),
    ];

    if can_manage {
        cells.push(
            view! { <MoneyDisplay centimes=Signal::stored(lvl.stock_value_centimes) /> }.into_any(),
        );
    }

    let batch_txt = match batches_count {
        0 => String::from("Aucun lot"),
        1 => String::from("1 lot"),
        n => format!("{n} lots"),
    };
    cells.push(view! { <span class="products-cell-sub tnum">{batch_txt}</span> }.into_any());
    cells
}

fn ledger_table_columns() -> Vec<TableColumn> {
    vec![
        TableColumn::new("occurred_at", "Date (Dakar)").mobile_priority(),
        TableColumn::new("type", "Type").mobile_priority(),
        TableColumn::new("product", "Article"),
        TableColumn::new("warehouse", "Dépôt"),
        TableColumn::new("delta", "Variation").with_align(ColumnAlign::Right),
        TableColumn::new("balance", "Solde").with_align(ColumnAlign::Right),
        TableColumn::new("amount", "Montant").with_align(ColumnAlign::Right),
        TableColumn::new("reason", "Lot / Motif"),
    ]
}

fn render_ledger_row_cells(mov: &StockMovementDto) -> Vec<AnyView> {
    let (mt_label, mt_tone) = movement_type_presentation(&mov.movement_type);
    let dt_txt = format_iso_utc_dakar(&mov.occurred_at.to_rfc3339());
    let delta_txt = format_signed_qty(mov.signed_quantity_millis);
    let bal_txt = format_quantity_millis_fr(mov.balance_after_millis, NARROW_NO_BREAK_SPACE);
    let amt_centimes = compute_movement_amount_centimes(mov);
    let meta_txt = match (&mov.batch_number, &mov.reason) {
        (Some(bn), Some(rs)) => format!("{bn} · {rs}"),
        (Some(bn), None) => bn.clone(),
        (None, Some(rs)) => rs.clone(),
        (None, None) => String::from("—"),
    };
    let delta_cls = if mov.signed_quantity_millis < 0 {
        "tnum stock-delta--neg"
    } else {
        "tnum stock-delta--pos"
    };

    vec![
        view! { <span class="tnum">{dt_txt}</span> }.into_any(),
        view! { <StatusPill tone=mt_tone label=mt_label /> }.into_any(),
        view! {
            <div class="products-cell-main">
                <span class="products-cell-title">{mov.product_name.clone()}</span>
                <span class="products-cell-sub tnum">{mov.product_sku.clone()}</span>
            </div>
        }
        .into_any(),
        view! { <span class="tnum">{mov.warehouse_code.clone()}</span> }.into_any(),
        view! { <span class=delta_cls>{delta_txt}</span> }.into_any(),
        view! { <span class="tnum">{bal_txt}</span> }.into_any(),
        view! { <MoneyDisplay centimes=Signal::stored(amt_centimes) /> }.into_any(),
        view! { <span class="products-cell-sub">{meta_txt}</span> }.into_any(),
    ]
}

fn transfer_table_columns() -> Vec<TableColumn> {
    vec![
        TableColumn::new("reference", "Référence").mobile_priority(),
        TableColumn::new("route", "Trajet"),
        TableColumn::new("status", "Statut").mobile_priority(),
        TableColumn::new("lines", "Articles"),
        TableColumn::new("shipped_at", "Expédié le"),
        TableColumn::new("actions", "Actions").with_align(ColumnAlign::Right),
    ]
}

fn render_transfer_row_cells(tr: &TransferDto, signals: StockSignals) -> Vec<AnyView> {
    let (st_label, st_tone) = transfer_status_presentation(&tr.status);
    let route_txt = format!(
        "{} → {}",
        tr.source_warehouse_code, tr.destination_warehouse_code
    );
    let first_line = tr.lines.first().map_or_else(
        || String::from("0 article"),
        |l| {
            format!(
                "{} × {}",
                format_quantity_millis_fr(l.quantity_millis, NARROW_NO_BREAK_SPACE),
                l.product_name
            )
        },
    );
    let extra = tr.lines.len().saturating_sub(1);
    let lines_summary = if extra > 0 {
        format!("{first_line} (+{extra})")
    } else {
        first_line
    };
    let shipped_txt = format_iso_utc_dakar(&tr.shipped_at.to_rfc3339());
    let can_act = tr.status == "in_transit";
    let tr_recv = tr.clone();
    let tr_cancel_id = tr.id.to_string();
    let tr_cancel_ref = tr.reference.clone();
    let tr_ref_attr = tr.reference.clone();
    let cancel_reason = tr.cancellation_reason.clone();

    vec![
        view! { <span class="tnum products-cell-title">{tr.reference.clone()}</span> }.into_any(),
        view! { <span class="tnum">{route_txt}</span> }.into_any(),
        view! { <StatusPill tone=st_tone label=st_label /> }.into_any(),
        view! { <span class="products-cell-sub">{lines_summary}</span> }.into_any(),
        view! { <span class="tnum">{shipped_txt}</span> }.into_any(),
        view! {
            <div class="stock-row-actions" data-transfer-ref=tr_ref_attr>
                {if can_act {
                    view! {
                        <Button
                            variant=ButtonVariant::Secondary
                            size=Size::Sm
                            test_id="btn-receive-transfer"
                            on_click=Callback::new(move |_| {
                                signals.transfers.update(|s| s.receive_confirm = Some(tr_recv.clone()));
                            })
                        >
                            "Réceptionner"
                        </Button>
                        <Button
                            variant=ButtonVariant::Ghost
                            size=Size::Sm
                            test_id="btn-cancel-transfer"
                            on_click=Callback::new(move |_| {
                                signals.modal.set(Some(StockModal::CancelTransfer(
                                    CancelTransferFormState {
                                        transfer_id: tr_cancel_id.clone(),
                                        reference: tr_cancel_ref.clone(),
                                        reason: String::new(),
                                        error: None,
                                        submitting: false,
                                    },
                                )));
                            })
                        >
                            "Annuler"
                        </Button>
                    }.into_any()
                } else if let Some(reason) = cancel_reason {
                    view! { <span class="products-cell-sub">{reason}</span> }.into_any()
                } else {
                    view! { <span class="products-cell-sub">"Clôturé"</span> }.into_any()
                }}
            </div>
        }
        .into_any(),
    ]
}

fn render_levels_toolbar(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Signal<Option<String>>,
) -> AnyView {
    view! {
        <div class="stock-toolbar">
            <div class="products-filters">
                <input
                    type="search"
                    class="ui-input products-filter-search"
                    aria-label="Rechercher un article par nom ou SKU"
                    placeholder="Rechercher SKU ou article…"
                    data-testid="stock-levels-search"
                    prop:value=move || signals.levels.get().search
                    on:input=move |ev| {
                        let val = event_target_value(&ev);
                        signals.levels.update(|s| s.search = val);
                    }
                />
                <select
                    class="ui-select products-filter-select"
                    aria-label="Filtrer par catégorie"
                    data-testid="stock-levels-category"
                    prop:value=move || signals.levels.get().category_filter
                    on:change=move |ev| {
                        let val = event_target_value(&ev);
                        signals.levels.update(|s| s.category_filter = val);
                        load_stock_levels(session_sv, signals, wh_param.get_untracked());
                    }
                >
                    <option value="">"Toutes catégories"</option>
                    {move || {
                        signals.categories.get().into_iter().map(|(id, name)| {
                            view! { <option value=id>{name}</option> }
                        }).collect_view()
                    }}
                </select>
                <select
                    class="ui-select products-filter-select"
                    aria-label="Filtrer par statut de stock"
                    data-testid="stock-levels-status"
                    prop:value=move || signals.levels.get().status_filter
                    on:change=move |ev| {
                        let val = event_target_value(&ev);
                        signals.levels.update(|s| s.status_filter = val);
                        load_stock_levels(session_sv, signals, wh_param.get_untracked());
                    }
                >
                    <option value="">"Tous les statuts"</option>
                    <option value="ok">"En stock"</option>
                    <option value="low">"Stock bas"</option>
                    <option value="out_of_stock">"Rupture"</option>
                </select>
            </div>
        </div>
    }
    .into_any()
}

fn render_levels_tab_content(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Signal<Option<String>>,
    can_manage: bool,
) -> AnyView {
    let table_state = Signal::derive(move || {
        let s = signals.levels.get();
        if s.loading {
            return TableState::Loading { expected_rows: 6 };
        }
        if let Some(err) = s.error {
            return TableState::Error {
                title: String::from("Impossible de charger les niveaux de stock"),
                message: err,
                on_retry: Some(Callback::new(move |()| {
                    load_stock_levels(session_sv, signals, wh_param.get_untracked());
                })),
            };
        }
        let query = s.search.trim().to_lowercase();
        let filtered: Vec<StockLevelDto> = s
            .items
            .into_iter()
            .filter(|lvl| {
                query.is_empty()
                    || lvl.product_name.to_lowercase().contains(&query)
                    || lvl.product_sku.to_lowercase().contains(&query)
            })
            .collect();
        if filtered.is_empty() {
            return TableState::Empty {
                title: String::from("Aucun article trouvé en stock"),
                description: String::from(
                    "Ajustez les filtres de statut, de catégorie ou de recherche.",
                ),
                illustration: EmptyIllustration::SearchEmpty,
            };
        }
        TableState::Ready(filtered)
    });

    view! {
        <SurfacePanel aria_label="Niveaux de stock par produit et dépôt">
            {render_levels_toolbar(session_sv, signals, wh_param)}

            <DataTable
                caption="Niveaux de stock par produit et dépôt"
                columns=level_table_columns(can_manage)
                state=table_state
                key_fn=|lvl: &StockLevelDto| format!("{}-{}", lvl.product_id, lvl.warehouse_id)
                row_cells=move |lvl: &StockLevelDto| render_level_row_cells(lvl, can_manage)
                sticky_header=true
                density=TableDensity::Comfortable
                row_action=Callback::new(move |lvl: StockLevelDto| {
                    signals.levels.update(|s| s.drawer = Some(lvl));
                })
            />
        </SurfacePanel>
    }
    .into_any()
}

fn default_movements_export_range() -> (String, String) {
    let to = dakar_today_ymd();
    let from = parse_ymd(&to).map_or_else(
        || to.clone(),
        |(y, m, d)| {
            let (sy, sm, sd) = shift_ymd(y, m, d, -90);
            format_ymd(sy, sm, sd)
        },
    );
    (from, to)
}

fn render_ledger_toolbar(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Signal<Option<String>>,
    toast: Option<ToastContext>,
) -> AnyView {
    view! {
        <div class="stock-toolbar">
            <div class="products-filters stock-filters--compact">
                <select
                    class="ui-select products-filter-select"
                    aria-label="Filtrer par type de mouvement"
                    data-testid="stock-movements-type"
                    prop:value=move || signals.ledger.get().movement_type
                    on:change=move |ev| {
                        let val = event_target_value(&ev);
                        signals.ledger.update(|s| {
                            s.movement_type = val;
                            s.current_cursor = None;
                            s.history.clear();
                        });
                        load_movements_ledger(session_sv, signals, wh_param.get_untracked());
                    }
                >
                    <option value="">"Tous les mouvements"</option>
                    <option value="sale">"Ventes"</option>
                    <option value="reception">"Réceptions"</option>
                    <option value="adjustment">"Ajustements"</option>
                    <option value="breakage">"Casses"</option>
                    <option value="theft">"Vols"</option>
                    <option value="transfer_out">"Transferts sortants"</option>
                    <option value="transfer_in">"Transferts entrants"</option>
                    <option value="customer_return">"Retours clients"</option>
                </select>
            </div>
            <div class="stock-toolbar-actions">
                <Button
                    variant=ButtonVariant::Secondary
                    size=Size::Sm
                    loading=Signal::derive(move || signals.ledger.get().exporting)
                    test_id="btn-export-movements-xlsx"
                    on_click=Callback::new(move |_| {
                        if signals.ledger.get_untracked().exporting {
                            return;
                        }
                        let client = session_sv.with_value(SessionManager::api_client);
                        let wh = wh_param.get_untracked();
                        let mt = signals.ledger.get_untracked().movement_type;
                        signals.ledger.update(|s| s.exporting = true);
                        spawn_client_task(async move {
                            let (from_ymd, to_ymd) = default_movements_export_range();
                            let mt_opt = (!mt.is_empty()).then_some(mt.as_str());
                            match client
                                .download_stock_movements_xlsx(&from_ymd, &to_ymd, wh.as_deref(), mt_opt)
                                .await
                            {
                                Ok(file) => match trigger_browser_download(&file) {
                                    Ok(()) => {
                                        if let Some(t) = toast {
                                            t.success("Export Excel téléchargé");
                                        }
                                    }
                                    Err(msg) => {
                                        if let Some(t) = toast {
                                            t.error("Téléchargement bloqué", msg);
                                        }
                                    }
                                },
                                Err(err) => {
                                    if let Some(t) = toast {
                                        t.error("Export impossible", err.user_message());
                                    }
                                }
                            }
                            let _ = signals.ledger.try_update(|s| s.exporting = false);
                        });
                    })
                >
                    <Icon kind=IconKind::FileText size=Size::Sm />
                    <span>"Exporter XLSX"</span>
                </Button>
            </div>
        </div>
    }
    .into_any()
}

fn render_ledger_tab_content(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Signal<Option<String>>,
) -> AnyView {
    let toast = use_toast();
    let table_state = Signal::derive(move || {
        let s = signals.ledger.get();
        if s.loading {
            return TableState::Loading { expected_rows: 8 };
        }
        if let Some(err) = s.error {
            return TableState::Error {
                title: String::from("Impossible de charger le journal des mouvements"),
                message: err,
                on_retry: Some(Callback::new(move |()| {
                    load_movements_ledger(session_sv, signals, wh_param.get_untracked());
                })),
            };
        }
        if s.items.is_empty() {
            return TableState::Empty {
                title: String::from("Aucun mouvement pour ces critères"),
                description: String::from(
                    "Les ventes, réceptions, ajustements et transferts apparaissent ici.",
                ),
                illustration: EmptyIllustration::SearchEmpty,
            };
        }
        TableState::Ready(s.items)
    });

    let pagination = Signal::derive(move || {
        let s = signals.ledger.get();
        if s.items.is_empty() && s.history.is_empty() {
            return None;
        }
        Some(CursorPagination {
            has_prev: !s.history.is_empty(),
            has_next: s.has_more && s.next_cursor.is_some(),
            prev_cursor: Some(String::from(PREV_PAGE_SENTINEL)),
            next_cursor: s.next_cursor,
            page_summary: Some(format!("Page {}", s.history.len() + 1)),
        })
    });

    view! {
        <SurfacePanel aria_label="Grand livre des mouvements de stock">
            {render_ledger_toolbar(session_sv, signals, wh_param, toast)}

            <DataTable
                caption="Historique immuable des mouvements de stock"
                columns=ledger_table_columns()
                state=table_state
                key_fn=|m: &StockMovementDto| m.id.to_string()
                row_cells=|m: &StockMovementDto| render_ledger_row_cells(m)
                pagination=pagination
                on_page=Callback::new(move |cursor: String| {
                    signals.ledger.update(|s| {
                        if cursor == PREV_PAGE_SENTINEL {
                            s.current_cursor = s.history.pop().flatten();
                        } else {
                            s.history.push(s.current_cursor.take());
                            s.current_cursor = Some(cursor);
                        }
                    });
                    load_movements_ledger(session_sv, signals, wh_param.get_untracked());
                })
                sticky_header=true
                density=TableDensity::Comfortable
            />
        </SurfacePanel>
    }
    .into_any()
}

fn render_transfers_tab_content(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
    active_warehouse: Signal<String>,
    wh_param: Signal<Option<String>>,
) -> AnyView {
    let table_state = Signal::derive(move || {
        let s = signals.transfers.get();
        if s.loading {
            return TableState::Loading { expected_rows: 5 };
        }
        if let Some(err) = s.error {
            return TableState::Error {
                title: String::from("Impossible de charger les transferts"),
                message: err,
                on_retry: Some(Callback::new(move |()| {
                    load_transfers(session_sv, signals, wh_param.get_untracked());
                })),
            };
        }
        if s.items.is_empty() {
            return TableState::Empty {
                title: String::from("Aucun transfert inter-dépôts"),
                description: String::from(
                    "Créez un transfert pour déplacer du stock vers un autre dépôt.",
                ),
                illustration: EmptyIllustration::Catalogue,
            };
        }
        TableState::Ready(s.items)
    });

    view! {
        <SurfacePanel aria_label="Transferts inter-dépôts">
            <div class="stock-toolbar">
                <div class="products-filters stock-filters--compact">
                    <select
                        class="ui-select products-filter-select"
                        aria-label="Filtrer les transferts par statut"
                        data-testid="stock-transfers-status"
                        prop:value=move || signals.transfers.get().status_filter
                        on:change=move |ev| {
                            let val = event_target_value(&ev);
                            signals.transfers.update(|s| s.status_filter = val);
                            load_transfers(session_sv, signals, wh_param.get_untracked());
                        }
                    >
                        <option value="">"Tous les statuts"</option>
                        <option value="in_transit">"En transit"</option>
                        <option value="received">"Réceptionné"</option>
                        <option value="cancelled">"Annulé"</option>
                    </select>
                </div>
                <div class="stock-toolbar-actions">
                    <Button
                        variant=ButtonVariant::Primary
                        size=Size::Sm
                        test_id="btn-new-transfer"
                        on_click=Callback::new(move |_| {
                            let wh_list = warehouses.get_untracked();
                            let active_wh = active_warehouse.get_untracked();
                            let (prod_id, src_id) =
                                default_product_and_warehouse(signals, &wh_list, &active_wh);
                            let dst_id = wh_list
                                .iter()
                                .find(|w| w.id.to_string() != src_id)
                                .map_or_default(|w| w.id.to_string());
                            signals.modal.set(Some(StockModal::NewTransfer(TransferFormState::new(
                                src_id, dst_id, prod_id,
                            ))));
                        })
                    >
                        "+ Nouveau transfert"
                    </Button>
                </div>
            </div>

            <DataTable
                caption="Transferts de stock entre dépôts"
                columns=transfer_table_columns()
                state=table_state
                key_fn=|t: &TransferDto| t.id.to_string()
                row_cells=move |t: &TransferDto| render_transfer_row_cells(t, signals)
                sticky_header=true
                density=TableDensity::Comfortable
            />
        </SurfacePanel>
    }
    .into_any()
}

fn render_batch_row(batch: &StockBatchLevelDto, unit: &str) -> AnyView {
    let tone = if batch.is_expired {
        Tone::Danger
    } else {
        Tone::Success
    };
    let status_lbl = if batch.is_expired {
        "Périmé"
    } else {
        "Valide"
    };
    let exp_txt = format_expiry_text(batch.expiry_date);
    let qty_txt = format_qty_with_unit(batch.quantity_millis, unit);

    view! {
        <div class="stock-batch-item" data-testid=format!("stock-batch-{}", batch.batch_number)>
            <div class="products-cell-main">
                <span class="products-cell-title tnum">{batch.batch_number.clone()}</span>
                <span class="products-cell-sub tnum">{format!("Péremption : {exp_txt}")}</span>
            </div>
            <div class="stock-batch-right">
                <StatusPill tone=tone label=status_lbl />
                <span class="tnum products-cell-title">{qty_txt}</span>
            </div>
        </div>
    }
    .into_any()
}

fn render_batches_drawer_content(signals: StockSignals, can_manage: bool) -> AnyView {
    let Some(lvl) = signals.levels.get().drawer else {
        return ().into_any();
    };
    let (st_label, st_tone) = stock_level_status_presentation(&lvl.stock_status);
    let avail_txt = format_qty_with_unit(lvl.available_valid_quantity_millis, &lvl.unit);
    let total_txt = format_qty_with_unit(lvl.total_quantity_millis, &lvl.unit);
    let expired_txt = format_qty_with_unit(lvl.expired_quantity_millis, &lvl.unit);
    let threshold_txt = format_qty_with_unit(lvl.min_stock_threshold_millis, &lvl.unit);
    let prod_id_adj = lvl.product_id.to_string();
    let wh_id_adj = lvl.warehouse_id.to_string();
    let prod_id_out = prod_id_adj.clone();
    let wh_id_out = wh_id_adj.clone();
    let unit = lvl.unit.clone();

    view! {
        <div class="products-drawer-body" data-testid="stock-batches-drawer">
            <div class="products-detail-head">
                <StatusPill tone=st_tone label=st_label />
                <span class="products-cell-sub tnum">{lvl.product_sku.clone()}</span>
                <span class="products-cell-sub">"·"</span>
                <span class="products-cell-sub">{lvl.warehouse_name.clone()}</span>
            </div>

            <dl class="products-dl tnum">
                <div class="products-dl-row">
                    <dt>"Stock vendable"</dt>
                    <dd>{avail_txt}</dd>
                </div>
                <div class="products-dl-row">
                    <dt>"Stock total"</dt>
                    <dd>{total_txt}</dd>
                </div>
                <div class="products-dl-row">
                    <dt>"Lots périmés"</dt>
                    <dd>{expired_txt}</dd>
                </div>
                <div class="products-dl-row">
                    <dt>"Seuil d'alerte"</dt>
                    <dd>{threshold_txt}</dd>
                </div>
                {can_manage.then(|| view! {
                    <div class="products-dl-row">
                        <dt>"Valeur au CUMP"</dt>
                        <dd><MoneyDisplay centimes=Signal::stored(lvl.stock_value_centimes) /></dd>
                    </div>
                })}
            </dl>

            <div class="stock-batches-section">
                <h3 class="stock-drawer-subtitle">"Lots en stock (ordre FEFO)"</h3>
                {if lvl.batches.is_empty() {
                    view! {
                        <p class="products-detail-desc">
                            "Aucun lot actif enregistré pour cet article dans ce dépôt."
                        </p>
                    }
                    .into_any()
                } else {
                    view! {
                        <div class="stock-batches-list">
                            {lvl.batches.iter().map(|b| render_batch_row(b, &unit)).collect_view()}
                        </div>
                    }
                    .into_any()
                }}
            </div>

            {can_manage.then(|| view! {
                <div class="products-drawer-actions">
                    <Button
                        variant=ButtonVariant::Primary
                        size=Size::Sm
                        test_id="btn-drawer-adjust"
                        on_click=Callback::new(move |_| {
                            signals.levels.update(|s| s.drawer = None);
                            signals.modal.set(Some(StockModal::Adjustment(
                                AdjustmentFormState::new(prod_id_adj.clone(), wh_id_adj.clone()),
                            )));
                        })
                    >
                        "Ajuster ce stock"
                    </Button>
                    <Button
                        variant=ButtonVariant::Danger
                        size=Size::Sm
                        test_id="btn-drawer-output"
                        on_click=Callback::new(move |_| {
                            signals.levels.update(|s| s.drawer = None);
                            signals.modal.set(Some(StockModal::Output(
                                OutputFormState::new(prod_id_out.clone(), wh_id_out.clone()),
                            )));
                        })
                    >
                        "Déclarer casse / vol"
                    </Button>
                </div>
            })}
        </div>
    }
    .into_any()
}

fn product_options_from_levels(items: &[StockLevelDto]) -> Vec<(String, String, bool)> {
    let mut seen = Vec::<(String, String, bool)>::new();
    for lvl in items {
        let id = lvl.product_id.to_string();
        if !seen.iter().any(|(existing, _, _)| existing == &id) {
            seen.push((
                id,
                format!("{} ({})", lvl.product_name, lvl.product_sku),
                lvl.is_perishable,
            ));
        }
    }
    seen
}

fn batches_for_selection(
    items: &[StockLevelDto],
    prod_id: &str,
    wh_id: &str,
) -> Vec<StockBatchLevelDto> {
    items
        .iter()
        .find(|lvl| lvl.product_id.to_string() == prod_id && lvl.warehouse_id.to_string() == wh_id)
        .map_or_else(Vec::new, |lvl| lvl.batches.clone())
}

fn render_adj_new_batch_row(
    batch_num_val: String,
    expiry_val: String,
    signals: StockSignals,
) -> AnyView {
    view! {
        <div class="products-form-row">
            <div class="products-field">
                <label class="ui-label" for="adj-bn">"Numéro de lot *"</label>
                <input
                    id="adj-bn"
                    type="text"
                    class="ui-input"
                    placeholder="LOT-2026-01"
                    data-testid="adj-batch-number"
                    prop:value=batch_num_val
                    on:input=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::Adjustment(f)) = m {
                                f.batch_number = val;
                            }
                        });
                    }
                />
            </div>
            <div class="products-field">
                <label class="ui-label" for="adj-exp">"Péremption (AAAA-MM-JJ) *"</label>
                <input
                    id="adj-exp"
                    type="text"
                    class="ui-input tnum"
                    placeholder="2027-06-30"
                    data-testid="adj-expiry"
                    prop:value=expiry_val
                    on:input=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::Adjustment(f)) = m {
                                f.expiry_date = val;
                            }
                        });
                    }
                />
            </div>
        </div>
    }
    .into_any()
}

fn render_adj_batch_fields(
    form: &AdjustmentFormState,
    batches: Vec<StockBatchLevelDto>,
    show_new_batch: bool,
    signals: StockSignals,
) -> AnyView {
    let batch_id_val = form.batch_id.clone();
    let batch_num_val = form.batch_number.clone();
    let expiry_val = form.expiry_date.clone();
    let reason_val = form.reason.clone();

    view! {
        <div class="products-form-grid">
            {(!batches.is_empty()).then(|| view! {
                <div class="products-field">
                    <label class="ui-label" for="adj-batch">"Lot ciblé (optionnel)"</label>
                    <select
                        id="adj-batch"
                        class="ui-select"
                        data-testid="adj-batch"
                        prop:value=batch_id_val
                        on:change=move |ev| {
                            let val = event_target_value(&ev);
                            signals.modal.update(|m| {
                                if let Some(StockModal::Adjustment(f)) = m {
                                    f.batch_id = val;
                                }
                            });
                        }
                    >
                        <option value="">"Automatique / Nouveau lot"</option>
                        {batches.into_iter().map(|b| {
                            let id = b.batch_id.to_string();
                            let lbl = format!(
                                "{} (exp. {})",
                                b.batch_number,
                                format_expiry_text(b.expiry_date)
                            );
                            view! { <option value=id>{lbl}</option> }
                        }).collect_view()}
                    </select>
                </div>
            })}

            {show_new_batch.then(|| render_adj_new_batch_row(batch_num_val, expiry_val, signals))}

            <div class="products-field">
                <label class="ui-label" for="adj-reason">
                    "Motif justificatif (min. 5 caractères, RG-17) *"
                </label>
                <input
                    id="adj-reason"
                    type="text"
                    class="ui-input"
                    placeholder="Correction suite contrôle physique"
                    data-testid="adj-reason"
                    prop:value=reason_val
                    on:input=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::Adjustment(f)) = m {
                                f.reason = val;
                            }
                        });
                    }
                />
            </div>
        </div>
    }
    .into_any()
}

fn render_adj_target_row(
    wh_id: String,
    prod_id: String,
    products: Vec<(String, String, bool)>,
    warehouses: Signal<Vec<WarehouseDto>>,
    signals: StockSignals,
) -> AnyView {
    view! {
        <div class="products-form-row">
            <div class="products-field">
                <label class="ui-label" for="adj-wh">"Dépôt *"</label>
                <select
                    id="adj-wh"
                    class="ui-select"
                    data-testid="adj-warehouse"
                    prop:value=wh_id
                    on:change=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::Adjustment(f)) = m {
                                f.warehouse_id = val;
                                f.batch_id.clear();
                            }
                        });
                    }
                >
                    {move || warehouses.get().into_iter().map(|w| {
                        let id = w.id.to_string();
                        view! { <option value=id>{format!("{} — {}", w.code, w.name)}</option> }
                    }).collect_view()}
                </select>
            </div>
            <div class="products-field">
                <label class="ui-label" for="adj-prod">"Article *"</label>
                <select
                    id="adj-prod"
                    class="ui-select"
                    data-testid="adj-product"
                    prop:value=prod_id
                    on:change=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::Adjustment(f)) = m {
                                f.product_id = val;
                                f.batch_id.clear();
                            }
                        });
                    }
                >
                    {products.into_iter().map(|(id, label, _)| {
                        view! { <option value=id>{label}</option> }
                    }).collect_view()}
                </select>
            </div>
        </div>
    }
    .into_any()
}

fn render_adjustment_modal(
    form: AdjustmentFormState,
    signals: StockSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
    on_submit: Callback<()>,
) -> AnyView {
    let levels = signals.levels.get().items;
    let products = product_options_from_levels(&levels);
    let is_perishable = products
        .iter()
        .find(|(id, _, _)| id == &form.product_id)
        .is_some_and(|(_, _, p)| *p);
    let batches = batches_for_selection(&levels, &form.product_id, &form.warehouse_id);
    let show_new_batch = is_perishable && form.direction == "increase" && form.batch_id.is_empty();
    let batch_fields = render_adj_batch_fields(&form, batches, show_new_batch, signals);
    let target_row = render_adj_target_row(
        form.warehouse_id,
        form.product_id,
        products,
        warehouses,
        signals,
    );
    let submitting = form.submitting;
    let error = form.error;

    view! {
        <form
            class="products-form-grid"
            on:submit=move |ev: leptos::ev::SubmitEvent| {
                ev.prevent_default();
                on_submit.run(());
            }
        >
            {target_row}

            <div class="products-form-row">
                <div class="products-field">
                    <label class="ui-label" for="adj-dir">"Sens *"</label>
                    <select
                        id="adj-dir"
                        class="ui-select"
                        data-testid="adj-direction"
                        prop:value=form.direction
                        on:change=move |ev| {
                            let val = event_target_value(&ev);
                            signals.modal.update(|m| {
                                if let Some(StockModal::Adjustment(f)) = m {
                                    f.direction = val;
                                }
                            });
                        }
                    >
                        <option value="increase">"Entrée (+)"</option>
                        <option value="decrease">"Sortie (−)"</option>
                    </select>
                </div>
                <div class="products-field">
                    <label class="ui-label" for="adj-qty">"Quantité *"</label>
                    <input
                        id="adj-qty"
                        type="text"
                        inputmode="decimal"
                        class="ui-input tnum"
                        data-testid="adj-quantity"
                        prop:value=form.quantity
                        on:input=move |ev| {
                            let val = event_target_value(&ev);
                            signals.modal.update(|m| {
                                if let Some(StockModal::Adjustment(f)) = m {
                                    f.quantity = val;
                                }
                            });
                        }
                    />
                </div>
            </div>

            {batch_fields}

            {error.map(|msg| view! { <p class="ui-field-error" role="alert">{msg}</p> })}

            <footer class="ui-dialog-footer">
                <Button
                    variant=ButtonVariant::Secondary
                    disabled=submitting
                    on_click=Callback::new(move |_| signals.modal.set(None))
                >
                    "Annuler"
                </Button>
                <Button
                    variant=ButtonVariant::Primary
                    button_type="submit"
                    loading=submitting
                    test_id="btn-submit-adjustment"
                >
                    "Enregistrer l'ajustement"
                </Button>
            </footer>
        </form>
    }
    .into_any()
}

fn render_output_details_fields(
    form: &OutputFormState,
    batches: Vec<StockBatchLevelDto>,
    signals: StockSignals,
) -> AnyView {
    let batch_val = form.batch_id.clone();
    let reason_val = form.reason.clone();
    let comment_val = form.comment.clone();

    view! {
        <div class="products-form-grid">
            {(!batches.is_empty()).then(|| view! {
                <div class="products-field">
                    <label class="ui-label" for="out-batch">"Lot ciblé (FEFO si vide)"</label>
                    <select
                        id="out-batch"
                        class="ui-select"
                        data-testid="out-batch"
                        prop:value=batch_val
                        on:change=move |ev| {
                            let val = event_target_value(&ev);
                            signals.modal.update(|m| {
                                if let Some(StockModal::Output(f)) = m {
                                    f.batch_id = val;
                                }
                            });
                        }
                    >
                        <option value="">"Allocation FEFO automatique"</option>
                        {batches.into_iter().map(|b| {
                            let id = b.batch_id.to_string();
                            let lbl = format!(
                                "{} (exp. {})",
                                b.batch_number,
                                format_expiry_text(b.expiry_date)
                            );
                            view! { <option value=id>{lbl}</option> }
                        }).collect_view()}
                    </select>
                </div>
            })}

            <div class="products-field">
                <label class="ui-label" for="out-reason">"Catégorie de motif *"</label>
                <input
                    id="out-reason"
                    type="text"
                    class="ui-input"
                    data-testid="out-reason"
                    prop:value=reason_val
                    on:input=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::Output(f)) = m {
                                f.reason = val;
                            }
                        });
                    }
                />
            </div>

            <div class="products-field">
                <label class="ui-label" for="out-comment">
                    "Commentaire détaillé (min. 5 caractères, RG-17) *"
                </label>
                <textarea
                    id="out-comment"
                    class="ui-input products-textarea"
                    placeholder="Ex. 1 sac éventré lors de la manutention au quai"
                    data-testid="out-comment"
                    prop:value=comment_val
                    on:input=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::Output(f)) = m {
                                f.comment = val;
                            }
                        });
                    }
                />
            </div>
        </div>
    }
    .into_any()
}

fn render_output_target_row(
    wh_id: String,
    prod_id: String,
    products: Vec<(String, String, bool)>,
    warehouses: Signal<Vec<WarehouseDto>>,
    signals: StockSignals,
) -> AnyView {
    view! {
        <div class="products-form-row">
            <div class="products-field">
                <label class="ui-label" for="out-wh">"Dépôt *"</label>
                <select
                    id="out-wh"
                    class="ui-select"
                    data-testid="out-warehouse"
                    prop:value=wh_id
                    on:change=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::Output(f)) = m {
                                f.warehouse_id = val;
                                f.batch_id.clear();
                            }
                        });
                    }
                >
                    {move || warehouses.get().into_iter().map(|w| {
                        let id = w.id.to_string();
                        view! { <option value=id>{format!("{} — {}", w.code, w.name)}</option> }
                    }).collect_view()}
                </select>
            </div>
            <div class="products-field">
                <label class="ui-label" for="out-prod">"Article *"</label>
                <select
                    id="out-prod"
                    class="ui-select"
                    data-testid="out-product"
                    prop:value=prod_id
                    on:change=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::Output(f)) = m {
                                f.product_id = val;
                                f.batch_id.clear();
                            }
                        });
                    }
                >
                    {products.into_iter().map(|(id, label, _)| {
                        view! { <option value=id>{label}</option> }
                    }).collect_view()}
                </select>
            </div>
        </div>
    }
    .into_any()
}

fn render_output_modal(
    form: OutputFormState,
    signals: StockSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
    on_submit: Callback<()>,
) -> AnyView {
    let levels = signals.levels.get().items;
    let products = product_options_from_levels(&levels);
    let batches = batches_for_selection(&levels, &form.product_id, &form.warehouse_id);
    let details = render_output_details_fields(&form, batches, signals);
    let target_row = render_output_target_row(
        form.warehouse_id,
        form.product_id,
        products,
        warehouses,
        signals,
    );
    let submitting = form.submitting;
    let error = form.error;

    view! {
        <form
            class="products-form-grid"
            on:submit=move |ev: leptos::ev::SubmitEvent| {
                ev.prevent_default();
                on_submit.run(());
            }
        >
            {target_row}

            <div class="products-form-row">
                <div class="products-field">
                    <label class="ui-label" for="out-type">"Nature de la perte *"</label>
                    <select
                        id="out-type"
                        class="ui-select"
                        data-testid="out-type"
                        prop:value=form.output_type
                        on:change=move |ev| {
                            let val = event_target_value(&ev);
                            signals.modal.update(|m| {
                                if let Some(StockModal::Output(f)) = m {
                                    f.output_type = val;
                                }
                            });
                        }
                    >
                        <option value="breakage">"Casse"</option>
                        <option value="theft">"Vol / Écart"</option>
                    </select>
                </div>
                <div class="products-field">
                    <label class="ui-label" for="out-qty">"Quantité perdue *"</label>
                    <input
                        id="out-qty"
                        type="text"
                        inputmode="decimal"
                        class="ui-input tnum"
                        data-testid="out-quantity"
                        prop:value=form.quantity
                        on:input=move |ev| {
                            let val = event_target_value(&ev);
                            signals.modal.update(|m| {
                                if let Some(StockModal::Output(f)) = m {
                                    f.quantity = val;
                                }
                            });
                        }
                    />
                </div>
            </div>

            {details}

            {error.map(|msg| view! { <p class="ui-field-error" role="alert">{msg}</p> })}

            <footer class="ui-dialog-footer">
                <Button
                    variant=ButtonVariant::Secondary
                    disabled=submitting
                    on_click=Callback::new(move |_| signals.modal.set(None))
                >
                    "Annuler"
                </Button>
                <Button
                    variant=ButtonVariant::Danger
                    button_type="submit"
                    loading=submitting
                    test_id="btn-submit-output"
                >
                    "Confirmer la sortie"
                </Button>
            </footer>
        </form>
    }
    .into_any()
}

fn render_transfer_line_row(
    idx: usize,
    row: TransferLineDraft,
    products: Vec<(String, String, bool)>,
    total_lines: usize,
    signals: StockSignals,
) -> AnyView {
    view! {
        <div class="stock-transfer-line">
            <select
                class="ui-select"
                aria-label=format!("Article ligne {}", idx + 1)
                data-testid=format!("tr-line-product-{idx}")
                prop:value=row.product_id
                on:change=move |ev| {
                    let val = event_target_value(&ev);
                    signals.modal.update(|m| {
                        if let Some(StockModal::NewTransfer(f)) = m
                            && let Some(line) = f.lines.get_mut(idx)
                        {
                            line.product_id = val;
                        }
                    });
                }
            >
                {products.into_iter().map(|(id, lbl, _)| view! { <option value=id>{lbl}</option> }).collect_view()}
            </select>
            <input
                type="text"
                inputmode="decimal"
                class="ui-input tnum stock-transfer-qty"
                aria-label=format!("Quantité ligne {}", idx + 1)
                data-testid=format!("tr-line-qty-{idx}")
                prop:value=row.quantity
                on:input=move |ev| {
                    let val = event_target_value(&ev);
                    signals.modal.update(|m| {
                        if let Some(StockModal::NewTransfer(f)) = m
                            && let Some(line) = f.lines.get_mut(idx)
                        {
                            line.quantity = val;
                        }
                    });
                }
            />
            {(total_lines > 1).then(|| view! {
                <Button
                    variant=ButtonVariant::Ghost
                    size=Size::Sm
                    on_click=Callback::new(move |_| {
                        signals.modal.update(|m| {
                            if let Some(StockModal::NewTransfer(f)) = m && f.lines.len() > 1 {
                                f.lines.remove(idx);
                            }
                        });
                    })
                >
                    "Retirer"
                </Button>
            })}
        </div>
    }
    .into_any()
}

fn render_transfer_warehouses_row(
    src_wh: String,
    dst_wh: String,
    warehouses: Signal<Vec<WarehouseDto>>,
    signals: StockSignals,
) -> AnyView {
    view! {
        <div class="products-form-row">
            <div class="products-field">
                <label class="ui-label" for="tr-src">"Dépôt source *"</label>
                <select
                    id="tr-src"
                    class="ui-select"
                    data-testid="tr-source-wh"
                    prop:value=src_wh
                    on:change=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::NewTransfer(f)) = m {
                                f.source_warehouse_id = val;
                            }
                        });
                    }
                >
                    {move || warehouses.get().into_iter().map(|w| {
                        let id = w.id.to_string();
                        view! { <option value=id>{format!("{} — {}", w.code, w.name)}</option> }
                    }).collect_view()}
                </select>
            </div>
            <div class="products-field">
                <label class="ui-label" for="tr-dst">"Dépôt destination *"</label>
                <select
                    id="tr-dst"
                    class="ui-select"
                    data-testid="tr-dest-wh"
                    prop:value=dst_wh
                    on:change=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::NewTransfer(f)) = m {
                                f.destination_warehouse_id = val;
                            }
                        });
                    }
                >
                    <option value="">"Choisir la destination…"</option>
                    {move || warehouses.get().into_iter().map(|w| {
                        let id = w.id.to_string();
                        view! { <option value=id>{format!("{} — {}", w.code, w.name)}</option> }
                    }).collect_view()}
                </select>
            </div>
        </div>
    }
    .into_any()
}

fn render_new_transfer_modal(
    form: TransferFormState,
    signals: StockSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
    on_submit: Callback<()>,
) -> AnyView {
    let levels = signals.levels.get().items;
    let products = product_options_from_levels(&levels);
    let default_prod = products.first().map_or_default(|(id, _, _)| id.clone());
    let total_lines = form.lines.len();
    let submitting = form.submitting;
    let error = form.error;
    let warehouses_row = render_transfer_warehouses_row(
        form.source_warehouse_id,
        form.destination_warehouse_id,
        warehouses,
        signals,
    );

    view! {
        <form
            class="products-form-grid"
            on:submit=move |ev: leptos::ev::SubmitEvent| {
                ev.prevent_default();
                on_submit.run(());
            }
        >
            {warehouses_row}

            <div class="stock-transfer-lines-box">
                <div class="stock-lines-head">
                    <span class="ui-label">"Articles à expédier *"</span>
                    <Button
                        variant=ButtonVariant::Secondary
                        size=Size::Sm
                        test_id="btn-add-transfer-line"
                        on_click=Callback::new(move |_| {
                            let pid = default_prod.clone();
                            signals.modal.update(|m| {
                                if let Some(StockModal::NewTransfer(f)) = m {
                                    f.lines.push(TransferLineDraft {
                                        product_id: pid,
                                        batch_id: String::new(),
                                        quantity: String::from("1"),
                                    });
                                }
                            });
                        })
                    >
                        "+ Ajouter une ligne"
                    </Button>
                </div>
                {form.lines.into_iter().enumerate().map(|(idx, row)| {
                    render_transfer_line_row(idx, row, products.clone(), total_lines, signals)
                }).collect_view()}
            </div>

            <div class="products-field">
                <label class="ui-label" for="tr-notes">"Notes logistiques (optionnel)"</label>
                <input
                    id="tr-notes"
                    type="text"
                    class="ui-input"
                    placeholder="Réapprovisionnement rayon Boucotte"
                    data-testid="tr-notes"
                    prop:value=form.notes
                    on:input=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::NewTransfer(f)) = m {
                                f.notes = val;
                            }
                        });
                    }
                />
            </div>

            {error.map(|msg| view! { <p class="ui-field-error" role="alert">{msg}</p> })}

            <footer class="ui-dialog-footer">
                <Button
                    variant=ButtonVariant::Secondary
                    disabled=submitting
                    on_click=Callback::new(move |_| signals.modal.set(None))
                >
                    "Annuler"
                </Button>
                <Button
                    variant=ButtonVariant::Primary
                    button_type="submit"
                    loading=submitting
                    test_id="btn-submit-transfer"
                >
                    "Expédier le transfert"
                </Button>
            </footer>
        </form>
    }
    .into_any()
}

fn render_cancel_transfer_modal(
    form: CancelTransferFormState,
    signals: StockSignals,
    on_submit: Callback<()>,
) -> AnyView {
    let submitting = form.submitting;
    let error = form.error;

    view! {
        <form
            class="products-form-grid"
            on:submit=move |ev: leptos::ev::SubmitEvent| {
                ev.prevent_default();
                on_submit.run(());
            }
        >
            <p class="products-detail-desc">
                {format!("Le stock réservé sur {} sera immédiatement restitué au dépôt source.", form.reference)}
            </p>
            <div class="products-field">
                <label class="ui-label" for="tr-cancel-reason">
                    "Motif d'annulation (min. 5 caractères) *"
                </label>
                <input
                    id="tr-cancel-reason"
                    type="text"
                    class="ui-input"
                    placeholder="Erreur de sélection de dépôt"
                    data-testid="tr-cancel-reason"
                    prop:value=form.reason
                    on:input=move |ev| {
                        let val = event_target_value(&ev);
                        signals.modal.update(|m| {
                            if let Some(StockModal::CancelTransfer(f)) = m {
                                f.reason = val;
                            }
                        });
                    }
                />
            </div>
            {error.map(|msg| view! { <p class="ui-field-error" role="alert">{msg}</p> })}
            <footer class="ui-dialog-footer">
                <Button
                    variant=ButtonVariant::Secondary
                    disabled=submitting
                    on_click=Callback::new(move |_| signals.modal.set(None))
                >
                    "Fermer"
                </Button>
                <Button
                    variant=ButtonVariant::Danger
                    button_type="submit"
                    loading=submitting
                    test_id="btn-submit-cancel-transfer"
                >
                    "Confirmer l'annulation"
                </Button>
            </footer>
        </form>
    }
    .into_any()
}

fn set_modal_error(signals: StockSignals, msg: String) {
    let _ = signals.modal.try_update(|m| {
        if let Some(inner) = m {
            inner.set_submitting(false, Some(msg));
        }
    });
}

fn submit_adjustment(
    form: &AdjustmentFormState,
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Signal<Option<String>>,
    can_manage: bool,
    toast: Option<ToastContext>,
) {
    let is_perishable = signals
        .levels
        .get_untracked()
        .items
        .iter()
        .any(|lvl| lvl.product_id.to_string() == form.product_id && lvl.is_perishable);
    let payload = match build_adjustment_payload(form, is_perishable) {
        Ok(p) => p,
        Err(msg) => return set_modal_error(signals, msg),
    };
    signals.modal.update(|m| {
        if let Some(inner) = m {
            inner.set_submitting(true, None);
        }
    });
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        match client.record_stock_adjustment(&payload).await {
            Ok(_) => {
                signals.modal.set(None);
                if let Some(t) = toast {
                    t.success("Ajustement de stock enregistré");
                }
                reload_active_tab(session_sv, signals, wh_param.get_untracked(), can_manage);
            }
            Err(err) => set_modal_error(signals, err.user_message()),
        }
    });
}

fn submit_output(
    form: &OutputFormState,
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Signal<Option<String>>,
    can_manage: bool,
    toast: Option<ToastContext>,
) {
    let payload = match build_output_request(form) {
        Ok(p) => p,
        Err(msg) => return set_modal_error(signals, msg),
    };
    signals.modal.update(|m| {
        if let Some(inner) = m {
            inner.set_submitting(true, None);
        }
    });
    let client = session_sv.with_value(SessionManager::api_client);
    let idem = generate_idempotency_key();
    spawn_client_task(async move {
        match client.record_stock_output(&payload, &idem).await {
            Ok(_) => {
                signals.modal.set(None);
                if let Some(t) = toast {
                    t.success("Sortie casse / vol enregistrée");
                }
                reload_active_tab(session_sv, signals, wh_param.get_untracked(), can_manage);
            }
            Err(err) => set_modal_error(signals, err.user_message()),
        }
    });
}

fn submit_new_transfer(
    form: &TransferFormState,
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Signal<Option<String>>,
    toast: Option<ToastContext>,
) {
    let payload = match build_transfer_request(form) {
        Ok(p) => p,
        Err(msg) => return set_modal_error(signals, msg),
    };
    signals.modal.update(|m| {
        if let Some(inner) = m {
            inner.set_submitting(true, None);
        }
    });
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        match client.create_transfer(&payload).await {
            Ok(tr) => {
                signals.modal.set(None);
                if let Some(t) = toast {
                    t.success(format!("Transfert {} expédié", tr.reference));
                }
                load_transfers(session_sv, signals, wh_param.get_untracked());
            }
            Err(err) => set_modal_error(signals, err.user_message()),
        }
    });
}

fn submit_cancel_transfer(
    form: CancelTransferFormState,
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Signal<Option<String>>,
    toast: Option<ToastContext>,
) {
    let reason = form.reason.trim().to_owned();
    if reason.chars().count() < 5 {
        set_modal_error(
            signals,
            String::from("Motif d'annulation requis (min. 5 caractères)."),
        );
        return;
    }
    signals.modal.update(|m| {
        if let Some(inner) = m {
            inner.set_submitting(true, None);
        }
    });
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        let req = CancelTransferRequest { reason };
        match client.cancel_transfer(&form.transfer_id, &req).await {
            Ok(tr) => {
                signals.modal.set(None);
                if let Some(t) = toast {
                    t.success(format!("Transfert {} annulé", tr.reference));
                }
                load_transfers(session_sv, signals, wh_param.get_untracked());
            }
            Err(err) => set_modal_error(signals, err.user_message()),
        }
    });
}

fn spawn_modal_submit(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Signal<Option<String>>,
    can_manage: bool,
    toast: Option<ToastContext>,
) {
    let Some(modal_snap) = signals.modal.get_untracked() else {
        return;
    };
    if modal_snap.is_submitting() {
        return;
    }
    match modal_snap {
        StockModal::Adjustment(f) => {
            submit_adjustment(&f, session_sv, signals, wh_param, can_manage, toast);
        }
        StockModal::Output(f) => {
            submit_output(&f, session_sv, signals, wh_param, can_manage, toast);
        }
        StockModal::NewTransfer(f) => {
            submit_new_transfer(&f, session_sv, signals, wh_param, toast);
        }
        StockModal::CancelTransfer(f) => {
            submit_cancel_transfer(f, session_sv, signals, wh_param, toast);
        }
    }
}

fn render_movements_header(
    wh_label: Signal<String>,
    can_manage: bool,
    signals: StockSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
    active_warehouse: Signal<String>,
) -> AnyView {
    view! {
        <header class="workspace-header">
            <div>
                <h1 class="workspace-title">
                    {if can_manage { "Stock & Mouvements" } else { "Niveaux de stock & lots" }}
                </h1>
                <p class="workspace-subtitle">
                    {move || format!("Périmètre actif : {}", wh_label.get())}
                </p>
            </div>
            {can_manage.then(|| view! {
                <div class="stock-toolbar-actions">
                    <Button
                        variant=ButtonVariant::Secondary
                        size=Size::Md
                        test_id="btn-open-adjustment"
                        on_click=Callback::new(move |_| {
                            let (prod, wh) = default_product_and_warehouse(
                                signals,
                                &warehouses.get_untracked(),
                                &active_warehouse.get_untracked(),
                            );
                            signals.modal.set(Some(StockModal::Adjustment(
                                AdjustmentFormState::new(prod, wh),
                            )));
                        })
                    >
                        "Ajustement"
                    </Button>
                    <Button
                        variant=ButtonVariant::Danger
                        size=Size::Md
                        test_id="btn-open-output"
                        on_click=Callback::new(move |_| {
                            let (prod, wh) = default_product_and_warehouse(
                                signals,
                                &warehouses.get_untracked(),
                                &active_warehouse.get_untracked(),
                            );
                            signals.modal.set(Some(StockModal::Output(
                                OutputFormState::new(prod, wh),
                            )));
                        })
                    >
                        "Casse / Vol"
                    </Button>
                </div>
            })}
        </header>
    }
    .into_any()
}

fn render_receive_transfer_confirm(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    wh_param: Signal<Option<String>>,
    can_manage: bool,
    toast: Option<ToastContext>,
) -> AnyView {
    view! {
        <ConfirmDialog
            open=Signal::derive(move || can_manage && signals.transfers.get().receive_confirm.is_some())
            title="Réceptionner le transfert"
            message=Signal::derive(move || {
                signals.transfers.get().receive_confirm.map_or_default(|t| {
                    format!(
                        "Confirmer l'entrée des articles de {} dans {} ?",
                        t.reference, t.destination_warehouse_code
                    )
                })
            })
            confirm_label="Confirmer la réception"
            confirm_variant=ButtonVariant::Primary
            submitting=Signal::derive(move || signals.transfers.get().receiving)
            on_cancel=Callback::new(move |()| {
                if !signals.transfers.get_untracked().receiving {
                    signals.transfers.update(|s| s.receive_confirm = None);
                }
            })
            on_confirm=Callback::new(move |()| {
                let Some(tr) = signals.transfers.get_untracked().receive_confirm else {
                    return;
                };
                if signals.transfers.get_untracked().receiving {
                    return;
                }
                signals.transfers.update(|s| s.receiving = true);
                let client = session_sv.with_value(SessionManager::api_client);
                spawn_client_task(async move {
                    let req = ReceiveTransferRequest { notes: None };
                    match client.receive_transfer(&tr.id.to_string(), &req).await {
                        Ok(done) => {
                            let _ = signals.transfers.try_update(|s| {
                                s.receiving = false;
                                s.receive_confirm = None;
                            });
                            if let Some(t) = toast {
                                t.success(format!("Transfert {} réceptionné", done.reference));
                            }
                            load_transfers(session_sv, signals, wh_param.get_untracked());
                        }
                        Err(err) => {
                            let _ = signals.transfers.try_update(|s| s.receiving = false);
                            if let Some(t) = toast {
                                t.error("Réception impossible", err.user_message());
                            }
                        }
                    }
                });
            })
        />
    }
    .into_any()
}

fn render_movements_overlays(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: StockSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
    wh_param: Signal<Option<String>>,
    can_manage: bool,
    toast: Option<ToastContext>,
) -> AnyView {
    let on_submit_modal = Callback::new(move |()| {
        spawn_modal_submit(session_sv, signals, wh_param, can_manage, toast);
    });

    view! {
        <>
            <Drawer
                open=Signal::derive(move || signals.levels.get().drawer.is_some())
                title=Signal::derive(move || {
                    signals
                        .levels
                        .get()
                        .drawer
                        .map_or_else(|| String::from("Détail des lots"), |d| d.product_name)
                })
                placement=DrawerPlacement::BottomSheetMobile
                on_close=Callback::new(move |()| {
                    signals.levels.update(|s| s.drawer = None);
                })
            >
                {move || render_batches_drawer_content(signals, can_manage)}
            </Drawer>

            <Dialog
                open=Signal::derive(move || can_manage && signals.modal.get().is_some())
                title=Signal::derive(move || {
                    signals.modal.get().map_or_default(|m| m.title())
                })
                size=DialogSize::Md
                on_close=Callback::new(move |()| {
                    if !signals.modal.get_untracked().is_some_and(|m| m.is_submitting()) {
                        signals.modal.set(None);
                    }
                })
            >
                {move || match signals.modal.get() {
                    Some(StockModal::Adjustment(f)) => {
                        render_adjustment_modal(f, signals, warehouses, on_submit_modal)
                    }
                    Some(StockModal::Output(f)) => {
                        render_output_modal(f, signals, warehouses, on_submit_modal)
                    }
                    Some(StockModal::NewTransfer(f)) => {
                        render_new_transfer_modal(f, signals, warehouses, on_submit_modal)
                    }
                    Some(StockModal::CancelTransfer(f)) => {
                        render_cancel_transfer_modal(f, signals, on_submit_modal)
                    }
                    None => ().into_any(),
                }}
            </Dialog>

            {render_receive_transfer_confirm(session_sv, signals, wh_param, can_manage, toast)}
        </>
    }
    .into_any()
}

/// Page Stock, Mouvements, Ajustements et Transferts inter-dépôts (`/movements`).
#[allow(clippy::too_many_arguments)]
#[component]
pub fn MovementsPage(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    role: UserRole,
    #[prop(into)] warehouses: Signal<Vec<WarehouseDto>>,
    #[prop(into)] warehouses_loading: Signal<bool>,
    #[prop(into)] active_warehouse: Signal<String>,
) -> impl IntoView {
    let can_manage = stock_can_manage(role);
    let signals = StockSignals::new();
    let toast = use_toast();
    let wh_param =
        Signal::derive(move || filter_warehouse_param(&active_warehouse.get()).map(str::to_owned));

    Effect::new(move |_| {
        let wh_loading = warehouses_loading.get();
        let wh_list = warehouses.get();
        let active_wh = active_warehouse.get();
        let tab = signals.active_tab.get();

        if wh_loading {
            return;
        }
        if wh_list.is_empty() && role != UserRole::Admin {
            signals.levels.update(|s| s.loading = false);
            return;
        }
        if signals.categories.get_untracked().is_empty() {
            load_categories_once(session_sv, signals);
        }
        let wh = filter_warehouse_param(&active_wh).map(str::to_owned);
        if !can_manage || tab == "levels" {
            load_stock_levels(session_sv, signals, wh);
        } else if tab == "movements" {
            load_movements_ledger(session_sv, signals, wh);
        } else if tab == "transfers" {
            load_transfers(session_sv, signals, wh);
        }
    });

    let no_warehouse_access = Signal::derive(move || {
        !warehouses_loading.get() && warehouses.get().is_empty() && role != UserRole::Admin
    });

    let wh_label = Signal::derive(move || {
        let cur = active_warehouse.get();
        if cur == "all" || cur.is_empty() {
            return String::from("Tous les dépôts");
        }
        warehouses
            .get()
            .into_iter()
            .find(|w| w.id.to_string() == cur)
            .map_or_else(
                || String::from("Dépôt sélectionné"),
                |w| format!("{} — {}", w.code, w.name),
            )
    });

    let tab_items = Signal::stored(vec![
        TabItem::new("levels", "Niveaux & lots"),
        TabItem::new("movements", "Mouvements"),
        TabItem::new("transfers", "Transferts"),
    ]);

    view! {
        <div class="workspace-stack" data-testid="movements-page">
            {render_movements_header(wh_label, can_manage, signals, warehouses, active_warehouse)}

            {move || {
                if no_warehouse_access.get() {
                    return view! {
                        <SurfacePanel aria_label="Accès dépôts">
                            <EmptyState
                                title="Aucun dépôt affecté"
                                description="Votre compte ne dispose d'aucun dépôt assigné (RG-23). Contactez un administrateur."
                                illustration=EmptyIllustration::Forbidden
                            />
                        </SurfacePanel>
                    }.into_any();
                }

                if !can_manage {
                    return render_levels_tab_content(session_sv, signals, wh_param, false);
                }

                view! {
                    <div class="stock-tabs-wrap">
                        <Tabs
                            items=tab_items
                            active=Signal::derive(move || signals.active_tab.get())
                            variant=TabsStyle::Underline
                            aria_label="Vues du module stock"
                            id_prefix=TABS_PREFIX
                            on_change=Callback::new(move |next_tab: String| {
                                signals.active_tab.set(next_tab);
                            })
                        />
                        <TabPanel id_prefix=TABS_PREFIX active=Signal::derive(move || signals.active_tab.get())>
                            {move || match signals.active_tab.get().as_str() {
                                "movements" => render_ledger_tab_content(session_sv, signals, wh_param),
                                "transfers" => render_transfers_tab_content(
                                    session_sv,
                                    signals,
                                    warehouses,
                                    active_warehouse,
                                    wh_param,
                                ),
                                _ => render_levels_tab_content(session_sv, signals, wh_param, true),
                            }}
                        </TabPanel>
                    </div>
                }.into_any()
            }}

            {render_movements_overlays(session_sv, signals, warehouses, wh_param, can_manage, toast)}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_stock_can_manage_by_role() {
        assert!(stock_can_manage(UserRole::Admin));
        assert!(stock_can_manage(UserRole::StockManager));
        assert!(!stock_can_manage(UserRole::Seller));
    }

    #[test]
    fn validates_calendar_dates_and_transfer_status_labels() {
        assert!(is_valid_ymd("2027-06-30"));
        assert!(is_valid_ymd("2024-02-29"));
        assert!(!is_valid_ymd("2025-02-29"));
        assert!(!is_valid_ymd("2027-13-01"));
        assert!(!is_valid_ymd("30-06-2027"));
        assert_eq!(
            transfer_status_presentation("in_transit"),
            ("En transit", Tone::Warning)
        );
        assert_eq!(
            transfer_status_presentation("received"),
            ("Réceptionné", Tone::Success)
        );
        assert_eq!(
            transfer_status_presentation("cancelled"),
            ("Annulé", Tone::Danger)
        );
    }

    #[test]
    fn builds_and_validates_adjustment_output_and_transfer_payloads() -> Result<(), String> {
        let pid = Uuid::from_u128(10);
        let wh1 = Uuid::from_u128(20);
        let wh2 = Uuid::from_u128(21);

        let mut adj = AdjustmentFormState::new(pid.to_string(), wh1.to_string());
        adj.direction = String::from("decrease");
        adj.quantity = String::from("2,5");
        adj.reason = String::from("Contrôle inventaire étagère A");
        let built_adj = build_adjustment_payload(&adj, false)?;
        assert_eq!(built_adj.quantity_delta_millis, -2_500);

        adj.direction = String::from("increase");
        assert!(build_adjustment_payload(&adj, true).is_err());
        adj.batch_number = String::from("LOT-2027-A");
        adj.expiry_date = String::from("2027-12-31");
        let built_perishable = build_adjustment_payload(&adj, true)?;
        assert_eq!(built_perishable.quantity_delta_millis, 2_500);
        assert_eq!(built_perishable.expiry_date.as_deref(), Some("2027-12-31"));

        let mut out = OutputFormState::new(pid.to_string(), wh1.to_string());
        out.quantity = String::from("1");
        out.comment = String::from("Sac éventré au déchargement");
        let built_out = build_output_request(&out)?;
        assert_eq!(built_out.output_type, "breakage");
        assert_eq!(built_out.quantity_millis, 1_000);

        let mut tr = TransferFormState::new(wh1.to_string(), wh1.to_string(), pid.to_string());
        assert!(build_transfer_request(&tr).is_err());
        tr.destination_warehouse_id = wh2.to_string();
        let built_tr = build_transfer_request(&tr)?;
        assert_eq!(built_tr.lines.len(), 1);
        assert_eq!(built_tr.lines[0].quantity_millis, 1_000);
        Ok(())
    }
}
