//! Écran Catalogue produits (`/products`) — Lot **P16C**.
//!
//! Recherche plein texte débouclée, filtres catégorie/statut/archivage, tableau
//! `DataTable` triable et paginé par curseur côté API, tiroir fiche produit avec
//! photo authentifiée (`Blob` URL), création/édition/archivage et restauration
//! strictement réservés à l'Administrateur et au Gestionnaire de stock (`RG-23`).

#[cfg(target_arch = "wasm32")]
use crate::api::client::UploadFile;
use crate::api::client::{ProductsListFilters, create_blob_object_url, revoke_blob_object_url};
use crate::api::error::ApiClientError;
use crate::pages::dashboard::filter_warehouse_param;
use crate::pages::pos::unit_label_fr;
use crate::routes::UserRole;
use crate::session::SessionManager;
use crate::spawn_client_task;
use leptos::prelude::*;
use sunustock_shared::{
    CategoryTreeNodeDto, CreateProductRequest, ProductDto, UpdateProductRequest, WarehouseDto,
    money::{NARROW_NO_BREAK_SPACE, format_quantity_millis_fr},
};
use sunustock_ui::{
    AlertBanner, Button, ButtonVariant, Checkbox, ColumnAlign, ConfirmDialog, CursorPagination,
    DataTable, Dialog, DialogSize, Drawer, DrawerPlacement, EmptyIllustration, Icon, IconKind,
    MoneyDisplay, Size, SortDirection, SortState, StatusPill, SurfacePanel, TableColumn,
    TableDensity, TableState, Tone, round_centimes_to_fcfa, use_toast,
};
use uuid::Uuid;

const PREV_PAGE_SENTINEL: &str = "__SUNUSTOCK_PREV_PAGE__";
#[cfg(target_arch = "wasm32")]
const MAX_PHOTO_CLIENT_BYTES_F64: f64 = 2_097_152.0;
const PRODUCT_UNITS: &[(&str, &str)] = &[
    ("unit", "Unité (u)"),
    ("bag", "Sac"),
    ("kg", "Kilogramme (kg)"),
    ("g", "Gramme (g)"),
    ("m", "Mètre (m)"),
    ("l", "Litre (L)"),
    ("box", "Boîte"),
    ("pack", "Lot / Palette"),
];

/// Indique si le rôle dispose des permissions d'écriture Catalogue (`Admin`, `StockManager`).
#[must_use]
pub const fn catalog_can_write(role: UserRole) -> bool {
    matches!(role, UserRole::Admin | UserRole::StockManager)
}

/// Aplatit l'arbre des catégories (Famille + Sous-famille sur 2 niveaux).
#[must_use]
pub fn flatten_categories(items: &[CategoryTreeNodeDto]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for fam in items {
        out.push((fam.id.to_string(), fam.name.clone()));
        for child in &fam.children {
            out.push((child.id.to_string(), format!("— {}", child.name)));
        }
    }
    out
}

/// Valide un code-barres EAN-13 (13 chiffres ASCII + clé de contrôle mod 10).
#[must_use]
pub fn is_valid_ean13(raw: &str) -> bool {
    let bytes = raw.trim().as_bytes();
    if bytes.len() != 13 || !bytes.iter().all(u8::is_ascii_digit) {
        return false;
    }
    let mut sum: u32 = 0;
    for (idx, b) in bytes[..12].iter().enumerate() {
        let digit = u32::from(b - b'0');
        sum += if idx % 2 == 0 { digit } else { digit * 3 };
    }
    let expected = (10 - (sum % 10)) % 10;
    expected == u32::from(bytes[12] - b'0')
}

/// Convertit un montant entier en FCFA vers les centimes exacts sans flottant.
pub fn parse_fcfa_to_centimes(raw: &str) -> Result<i64, &'static str> {
    let clean: String = raw
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != NARROW_NO_BREAK_SPACE && *ch != '\u{00A0}')
        .collect();
    if clean.is_empty() || !clean.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Montant FCFA entier positif attendu.");
    }
    let fcfa = clean
        .parse::<i64>()
        .map_err(|_| "Montant FCFA hors limites.")?;
    fcfa.checked_mul(100)
        .ok_or("Montant FCFA hors limites (dépassement centimes).")
}

/// Convertit une quantité saisie (`"10"` ou `"2,5"` / `"2.5"`) en millièmes entiers sans flottant.
pub fn parse_qty_to_millis(raw: &str) -> Result<i64, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Quantité requise.");
    }
    let normalized = trimmed.replace(',', ".");
    let mut parts = normalized.split('.');
    let whole_str = parts.next().unwrap_or("");
    let frac_str = parts.next();
    if parts.next().is_some()
        || whole_str.is_empty()
        || !whole_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("Format de quantité invalide (ex. 10 ou 2,5).");
    }
    let whole = whole_str
        .parse::<i64>()
        .map_err(|_| "Quantité trop élevée.")?;
    let frac_millis = if let Some(frac) = frac_str {
        if frac.is_empty() || frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Au plus 3 décimales autorisées sur une quantité.");
        }
        let mut padded = frac.to_owned();
        while padded.len() < 3 {
            padded.push('0');
        }
        padded.parse::<i64>().map_err(|_| "Décimale invalide.")?
    } else {
        0
    };
    whole
        .checked_mul(1_000)
        .and_then(|v| v.checked_add(frac_millis))
        .ok_or("Quantité hors limites.")
}

fn format_millis_for_input(millis: i64) -> String {
    let whole = millis / 1_000;
    let rem = (millis % 1_000).abs();
    if rem == 0 {
        return whole.to_string();
    }
    let mut frac = format!("{rem:03}");
    while frac.ends_with('0') {
        frac.pop();
    }
    format!("{whole}.{frac}")
}

/// Statut lisible + tonalité d'une fiche produit.
#[must_use]
pub fn product_status_presentation(product: &ProductDto) -> (&'static str, Tone) {
    if product.is_archived {
        ("Archivé", Tone::Neutral)
    } else if product.stock_status == "out_of_stock" || product.stock_quantity_millis <= 0 {
        ("Rupture", Tone::Danger)
    } else if product.stock_status == "low" {
        ("Stock bas", Tone::Warning)
    } else {
        ("En stock", Tone::Success)
    }
}

/// Champs optionnels initialement renseignés avant édition (détection des suppressions).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InitialOptionalFields {
    pub barcode: bool,
    pub description: bool,
}

/// État saisi dans la modale Création / Édition produit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductFormState {
    pub editing_id: Option<String>,
    pub initial_optionals: InitialOptionalFields,
    pub sku: String,
    pub barcode: String,
    pub name: String,
    pub description: String,
    pub category_id: String,
    pub unit: String,
    pub sale_price_fcfa: String,
    pub cump_fcfa: String,
    pub vat_rate_bps: String,
    pub min_threshold: String,
    pub allow_fractional: bool,
    pub is_perishable: bool,
    pub submitting: bool,
    pub error: Option<String>,
}

impl ProductFormState {
    fn new_create(default_cat_id: String) -> Self {
        Self {
            editing_id: None,
            initial_optionals: InitialOptionalFields::default(),
            sku: String::new(),
            barcode: String::new(),
            name: String::new(),
            description: String::new(),
            category_id: default_cat_id,
            unit: String::from("unit"),
            sale_price_fcfa: String::new(),
            cump_fcfa: String::from("0"),
            vat_rate_bps: String::from("1800"),
            min_threshold: String::from("0"),
            allow_fractional: false,
            is_perishable: false,
            submitting: false,
            error: None,
        }
    }

    fn from_product(p: &ProductDto) -> Self {
        Self {
            editing_id: Some(p.id.to_string()),
            initial_optionals: InitialOptionalFields {
                barcode: p.barcode.is_some(),
                description: p.description.is_some(),
            },
            sku: p.sku.clone(),
            barcode: p.barcode.clone().unwrap_or_default(),
            name: p.name.clone(),
            description: p.description.clone().unwrap_or_default(),
            category_id: p.category_id.to_string(),
            unit: p.unit.clone(),
            sale_price_fcfa: round_centimes_to_fcfa(p.sale_price_centimes).to_string(),
            cump_fcfa: round_centimes_to_fcfa(p.avg_purchase_price_centimes.unwrap_or(0))
                .to_string(),
            vat_rate_bps: p.vat_rate_bps.to_string(),
            min_threshold: format_millis_for_input(p.min_stock_threshold_millis),
            allow_fractional: p.allow_fractional,
            is_perishable: p.is_perishable,
            submitting: false,
            error: None,
        }
    }
}

/// Construit et valide `CreateProductRequest` depuis l'état du formulaire.
pub fn build_create_product_request(
    form: &ProductFormState,
) -> Result<CreateProductRequest, &'static str> {
    let sku = form.sku.trim();
    if sku.len() < 2 {
        return Err("Le SKU doit comporter au moins 2 caractères.");
    }
    let name = form.name.trim();
    if name.len() < 2 {
        return Err("La désignation doit comporter au moins 2 caractères.");
    }
    let cat_id = Uuid::parse_str(form.category_id.trim()).map_err(|_| "Catégorie requise.")?;
    let barcode_trimmed = form.barcode.trim();
    if !barcode_trimmed.is_empty() && !is_valid_ean13(barcode_trimmed) {
        return Err("Code-barres EAN-13 invalide (13 chiffres avec clé de contrôle).");
    }
    let sale_price_centimes = parse_fcfa_to_centimes(&form.sale_price_fcfa)?;
    let avg_purchase_price_centimes = parse_fcfa_to_centimes(&form.cump_fcfa)?;
    let vat_rate_bps = form
        .vat_rate_bps
        .trim()
        .parse::<i16>()
        .map_err(|_| "Taux de TVA invalide.")?;
    let min_stock_threshold_millis = parse_qty_to_millis(&form.min_threshold)?;
    let description = (!form.description.trim().is_empty()).then(|| form.description.trim().into());

    Ok(CreateProductRequest {
        sku: sku.to_owned(),
        barcode: (!barcode_trimmed.is_empty()).then(|| barcode_trimmed.to_owned()),
        name: name.to_owned(),
        description,
        category_id: cat_id,
        unit: form.unit.clone(),
        allow_fractional: form.allow_fractional,
        purchase_pack_label: None,
        purchase_pack_factor_millis: None,
        avg_purchase_price_centimes,
        sale_price_centimes,
        vat_rate_bps,
        min_stock_threshold_millis,
        is_perishable: form.is_perishable,
    })
}

/// Construit et valide `UpdateProductRequest` depuis l'état du formulaire.
pub fn build_update_product_request(
    form: &ProductFormState,
) -> Result<UpdateProductRequest, &'static str> {
    let created = build_create_product_request(form)?;
    Ok(UpdateProductRequest {
        sku: Some(created.sku),
        barcode: created.barcode.clone(),
        clear_barcode: form.initial_optionals.barcode && created.barcode.is_none(),
        name: Some(created.name),
        description: created.description.clone(),
        clear_description: form.initial_optionals.description && created.description.is_none(),
        category_id: Some(created.category_id),
        unit: Some(created.unit),
        allow_fractional: Some(created.allow_fractional),
        avg_purchase_price_centimes: Some(created.avg_purchase_price_centimes),
        sale_price_centimes: Some(created.sale_price_centimes),
        vat_rate_bps: Some(created.vat_rate_bps),
        min_stock_threshold_millis: Some(created.min_stock_threshold_millis),
        is_perishable: Some(created.is_perishable),
        ..UpdateProductRequest::default()
    })
}

#[cfg(target_arch = "wasm32")]
type AbortSlot = StoredValue<Option<web_sys::AbortController>, LocalStorage>;
#[cfg(not(target_arch = "wasm32"))]
type AbortSlot = StoredValue<Option<()>, LocalStorage>;

#[derive(Clone, Copy)]
struct ProductsAbortHandles {
    list: AbortSlot,
    photo: AbortSlot,
}

impl ProductsAbortHandles {
    fn new() -> Self {
        Self {
            list: StoredValue::new_local(None),
            photo: StoredValue::new_local(None),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn abort_all(self) {
        for slot in [self.list, self.photo] {
            if let Some(ctrl) = slot.try_with_value(Clone::clone).flatten() {
                ctrl.abort();
            }
            let _ = slot.try_set_value(None);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn abort_all(self) {
        for slot in [self.list, self.photo] {
            let _ = slot.try_set_value(None);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn next_abort_signal(slot: AbortSlot) -> Option<crate::api::client::CancelSignal> {
    if let Some(prev) = slot.try_with_value(Clone::clone).flatten() {
        prev.abort();
    }
    let ctrl = web_sys::AbortController::new().ok();
    let sig = ctrl.as_ref().map(web_sys::AbortController::signal);
    let _ = slot.try_set_value(ctrl);
    sig
}

#[cfg(not(target_arch = "wasm32"))]
fn next_abort_signal(_slot: AbortSlot) -> Option<crate::api::client::CancelSignal> {
    None
}

#[derive(Debug, Clone)]
struct ProductsListState {
    search: String,
    category_id: String,
    stock_status: String,
    archived: String,
    sort: SortState,
    history: Vec<Option<String>>,
    current_cursor: Option<String>,
    next_cursor: Option<String>,
    has_more: bool,
    items: Vec<ProductDto>,
    loading: bool,
    error: Option<String>,
}

impl Default for ProductsListState {
    fn default() -> Self {
        Self {
            search: String::new(),
            category_id: String::new(),
            stock_status: String::new(),
            archived: String::from("false"),
            sort: SortState::new("name", SortDirection::Asc),
            history: Vec::new(),
            current_cursor: None,
            next_cursor: None,
            has_more: false,
            items: Vec::new(),
            loading: false,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DrawerBusy {
    #[default]
    Idle,
    PhotoLoading,
    PhotoMutating,
    Archiving,
}

#[derive(Debug, Clone, Default)]
struct ProductDrawerState {
    selected: Option<ProductDto>,
    photo_blob_url: Option<String>,
    busy: DrawerBusy,
    archive_confirm_open: bool,
}

/// 5 signaux compacts pour maîtriser la taille WASM de `/products`.
#[derive(Clone, Copy)]
struct ProductsSignals {
    categories: RwSignal<Vec<(String, String)>>,
    list: RwSignal<ProductsListState>,
    drawer: RwSignal<ProductDrawerState>,
    form: RwSignal<Option<ProductFormState>>,
    search_seq: RwSignal<u32>,
}

impl ProductsSignals {
    fn new() -> Self {
        Self {
            categories: RwSignal::new(Vec::new()),
            list: RwSignal::new(ProductsListState::default()),
            drawer: RwSignal::new(ProductDrawerState::default()),
            form: RwSignal::new(None),
            search_seq: RwSignal::new(0),
        }
    }

    fn revoke_drawer_photo(self) {
        let _ = self.drawer.try_update(|d| {
            if let Some(url) = d.photo_blob_url.take() {
                revoke_blob_object_url(&url);
            }
        });
    }
}

fn load_categories(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
) {
    let client = session_sv.get_value().api_client();
    spawn_client_task(async move {
        if let Ok(tree) = client.list_categories(None).await {
            let flat = flatten_categories(&tree.items);
            let _ = signals.categories.try_update(|c| *c = flat);
        }
    });
}

fn load_products(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    warehouse_param: Option<String>,
    can_write: bool,
) {
    let sig = next_abort_signal(aborts.list);
    let snap = signals.list.get_untracked();
    let _ = signals.list.try_update(|s| {
        s.loading = true;
        s.error = None;
    });
    let client = session_sv.get_value().api_client();

    spawn_client_task(async move {
        let order_str = match snap.sort.direction {
            SortDirection::Asc => "asc",
            SortDirection::Desc => "desc",
        };
        let archived_val = if can_write {
            snap.archived.as_str()
        } else {
            "false"
        };
        let filters = ProductsListFilters {
            query: (!snap.search.trim().is_empty()).then_some(snap.search.as_str()),
            category_id: (!snap.category_id.is_empty()).then_some(snap.category_id.as_str()),
            warehouse_id: warehouse_param.as_deref(),
            stock_status: (!snap.stock_status.is_empty()).then_some(snap.stock_status.as_str()),
            archived: Some(archived_val),
            sort: Some(snap.sort.column_key.as_str()),
            order: Some(order_str),
            limit: 20,
            cursor: snap.current_cursor.as_deref(),
        };
        let res = client.list_products(&filters, sig).await;
        let _ = signals.list.try_update(|s| {
            s.loading = false;
            match res {
                Ok(page) => {
                    s.items = page.items;
                    s.next_cursor = page.next_cursor;
                    s.has_more = page.has_more;
                }
                Err(ApiClientError::Aborted) => {}
                Err(err) => s.error = Some(err.user_message()),
            }
        });
    });
}

fn fetch_drawer_photo(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    product_id: String,
) {
    let sig = next_abort_signal(aborts.photo);
    let client = session_sv.get_value().api_client();
    let _ = signals
        .drawer
        .try_update(|d| d.busy = DrawerBusy::PhotoLoading);
    spawn_client_task(async move {
        if let Ok(file) = client.download_product_photo(&product_id, sig).await {
            let url_opt = create_blob_object_url(&file);
            let _ = signals.drawer.try_update(|d| {
                if let Some(old) = d.photo_blob_url.take() {
                    revoke_blob_object_url(&old);
                }
                d.photo_blob_url = url_opt;
            });
        }
        let _ = signals.drawer.try_update(|d| {
            if d.busy == DrawerBusy::PhotoLoading {
                d.busy = DrawerBusy::Idle;
            }
        });
    });
}

fn open_product_drawer(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    product: ProductDto,
) {
    signals.revoke_drawer_photo();
    let has_photo = product.photo_url.is_some();
    let prod_id = product.id.to_string();
    let _ = signals.drawer.try_update(|d| {
        d.selected = Some(product);
        d.busy = DrawerBusy::Idle;
        d.archive_confirm_open = false;
    });
    if has_photo {
        fetch_drawer_photo(session_sv, signals, aborts, prod_id);
    }
}

fn submit_product_form(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    warehouse_param: Option<String>,
    can_write: bool,
) {
    let Some(form_now) = signals.form.get_untracked() else {
        return;
    };
    if form_now.submitting {
        return;
    }
    let _ = signals.form.try_update(|f| {
        if let Some(slot) = f {
            slot.submitting = true;
            slot.error = None;
        }
    });
    let client = session_sv.get_value().api_client();
    let toast = use_toast();

    spawn_client_task(async move {
        let res = if let Some(ref edit_id) = form_now.editing_id {
            match build_update_product_request(&form_now) {
                Ok(req) => client.update_product(edit_id, &req, None).await,
                Err(msg) => {
                    let _ = signals.form.try_update(|f| {
                        if let Some(slot) = f {
                            slot.submitting = false;
                            slot.error = Some(msg.to_owned());
                        }
                    });
                    return;
                }
            }
        } else {
            match build_create_product_request(&form_now) {
                Ok(req) => client.create_product(&req, None).await,
                Err(msg) => {
                    let _ = signals.form.try_update(|f| {
                        if let Some(slot) = f {
                            slot.submitting = false;
                            slot.error = Some(msg.to_owned());
                        }
                    });
                    return;
                }
            }
        };

        match res {
            Ok(saved) => {
                let was_edit = form_now.editing_id.is_some();
                let _ = signals.form.try_update(|f| *f = None);
                let _ = signals.drawer.try_update(|d| {
                    if d.selected.as_ref().is_some_and(|p| p.id == saved.id) {
                        d.selected = Some(saved);
                    }
                });
                if let Some(t) = toast {
                    t.success(if was_edit {
                        "Fiche produit mise à jour."
                    } else {
                        "Article créé dans le catalogue."
                    });
                }
                load_products(session_sv, signals, aborts, warehouse_param, can_write);
            }
            Err(err) => {
                let _ = signals.form.try_update(|f| {
                    if let Some(slot) = f {
                        slot.submitting = false;
                        slot.error = Some(err.user_message());
                    }
                });
            }
        }
    });
}

fn trigger_archive_toggle(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    warehouse_param: Option<String>,
    can_write: bool,
) {
    let Some(prod) = signals.drawer.get_untracked().selected else {
        return;
    };
    let prod_id = prod.id.to_string();
    let is_archived = prod.is_archived;
    let client = session_sv.get_value().api_client();
    let toast = use_toast();

    let _ = signals
        .drawer
        .try_update(|d| d.busy = DrawerBusy::Archiving);
    spawn_client_task(async move {
        let res = if is_archived {
            client.restore_product(&prod_id, None).await
        } else {
            client.archive_product(&prod_id, None).await
        };
        match res {
            Ok(updated) => {
                let _ = signals.drawer.try_update(|d| {
                    d.busy = DrawerBusy::Idle;
                    d.archive_confirm_open = false;
                    d.selected = Some(updated);
                });
                if let Some(t) = toast {
                    t.success(if is_archived {
                        "Article restauré."
                    } else {
                        "Article archivé."
                    });
                }
                load_products(session_sv, signals, aborts, warehouse_param, can_write);
            }
            Err(err) => {
                let _ = signals.drawer.try_update(|d| {
                    d.busy = DrawerBusy::Idle;
                    d.archive_confirm_open = false;
                });
                if let Some(t) = toast {
                    t.error("Action impossible", err.user_message());
                }
            }
        }
    });
}

#[cfg(target_arch = "wasm32")]
fn trigger_photo_upload(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    product_id: String,
    file: UploadFile,
    warehouse_param: Option<String>,
    can_write: bool,
) {
    let client = session_sv.get_value().api_client();
    let toast = use_toast();
    let _ = signals
        .drawer
        .try_update(|d| d.busy = DrawerBusy::PhotoMutating);

    spawn_client_task(async move {
        match client.upload_product_photo(&product_id, &file).await {
            Ok(meta) => {
                let _ = signals.drawer.try_update(|d| {
                    if let Some(ref mut prod) = d.selected {
                        prod.photo_url = Some(meta.photo_url);
                    }
                    d.busy = DrawerBusy::Idle;
                });
                if let Some(t) = toast {
                    t.success("Photo produit enregistrée.");
                }
                fetch_drawer_photo(session_sv, signals, aborts, product_id);
                load_products(session_sv, signals, aborts, warehouse_param, can_write);
            }
            Err(err) => {
                let _ = signals.drawer.try_update(|d| d.busy = DrawerBusy::Idle);
                if let Some(t) = toast {
                    t.error("Action impossible", err.user_message());
                }
            }
        }
    });
}

fn trigger_photo_delete(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    product_id: String,
    warehouse_param: Option<String>,
    can_write: bool,
) {
    let client = session_sv.get_value().api_client();
    let toast = use_toast();
    let _ = signals
        .drawer
        .try_update(|d| d.busy = DrawerBusy::PhotoMutating);

    spawn_client_task(async move {
        match client.delete_product_photo(&product_id, None).await {
            Ok(()) => {
                signals.revoke_drawer_photo();
                let _ = signals.drawer.try_update(|d| {
                    if let Some(ref mut prod) = d.selected {
                        prod.photo_url = None;
                    }
                    d.busy = DrawerBusy::Idle;
                });
                if let Some(t) = toast {
                    t.info("Photo supprimée.");
                }
                load_products(session_sv, signals, aborts, warehouse_param, can_write);
            }
            Err(err) => {
                let _ = signals.drawer.try_update(|d| d.busy = DrawerBusy::Idle);
                if let Some(t) = toast {
                    t.error("Action impossible", err.user_message());
                }
            }
        }
    });
}

fn product_table_columns(can_write: bool) -> Vec<TableColumn> {
    let mut cols = vec![
        TableColumn::new("name", "Article")
            .sortable()
            .mobile_priority(),
        TableColumn::new("category", "Catégorie"),
        TableColumn::new("price", "Prix TTC")
            .with_align(ColumnAlign::Right)
            .sortable(),
    ];
    if can_write {
        cols.push(TableColumn::new("cump", "CUMP").with_align(ColumnAlign::Right));
    }
    cols.push(TableColumn::new("stock", "Stock"));
    cols.push(TableColumn::new("actions", "Fiche").with_align(ColumnAlign::Right));
    cols
}

fn render_product_row_cells(
    prod: &ProductDto,
    can_write: bool,
    on_open: Callback<ProductDto>,
) -> Vec<AnyView> {
    let (status_label, status_tone) = product_status_presentation(prod);
    let qty_txt = format!(
        "{} {}",
        format_quantity_millis_fr(prod.stock_quantity_millis, NARROW_NO_BREAK_SPACE),
        unit_label_fr(&prod.unit)
    );
    let prod_btn = prod.clone();

    let mut cells = vec![
        view! {
            <div class="products-cell-main">
                <strong>{prod.name.clone()}</strong>
                <span class="products-cell-sub tnum">
                    {if let Some(ref ean) = prod.barcode {
                        format!("{} · {}", prod.sku, ean)
                    } else {
                        prod.sku.clone()
                    }}
                    {if prod.is_perishable { " · FEFO" } else { "" }}
                </span>
            </div>
        }
        .into_any(),
        view! { <span>{prod.category_name.clone()}</span> }.into_any(),
        view! { <MoneyDisplay centimes=Signal::stored(Some(prod.sale_price_centimes)) /> }
            .into_any(),
    ];
    if can_write {
        cells.push(
            view! { <MoneyDisplay centimes=Signal::stored(prod.avg_purchase_price_centimes) /> }
                .into_any(),
        );
    }
    cells.push(
        view! {
            <div class="products-cell-stock">
                <StatusPill tone=status_tone label=status_label />
                <span class="products-cell-sub tnum">{qty_txt}</span>
            </div>
        }
        .into_any(),
    );
    cells.push(
        view! {
            <Button
                variant=ButtonVariant::Ghost
                size=Size::Sm
                test_id="btn-open-product"
                on_click=Callback::new(move |ev: leptos::ev::MouseEvent| {
                    ev.stop_propagation();
                    on_open.run(prod_btn.clone());
                })
            >
                "Ouvrir"
            </Button>
        }
        .into_any(),
    );
    cells
}

#[component]
fn ProductsFilterBar(
    signals: ProductsSignals,
    can_write: bool,
    on_reload: Callback<()>,
    on_search_input: Callback<String>,
) -> impl IntoView {
    view! {
        <div class="products-filters">
            <div class="products-search-wrap">
                <span class="products-search-icon" aria-hidden="true">
                    <Icon kind=IconKind::Search size=Size::Sm />
                </span>
                <input
                    id="products-search"
                    data-testid="products-search"
                    class="ui-input products-search-input"
                    type="search"
                    autocomplete="off"
                    placeholder="Rechercher nom, SKU ou code-barres..."
                    aria-label="Rechercher un article par nom, SKU ou code-barres"
                    prop:value=move || signals.list.get().search
                    on:input=move |ev| on_search_input.run(event_target_value(&ev))
                />
            </div>

            <select
                class="ui-select products-filter-select"
                aria-label="Filtrer par catégorie"
                data-testid="products-filter-category"
                prop:value=move || signals.list.get().category_id
                on:change=move |ev| {
                    let v = event_target_value(&ev);
                    signals.list.update(|s| {
                        s.category_id = v;
                        s.current_cursor = None;
                        s.history.clear();
                    });
                    on_reload.run(());
                }
            >
                <option value="">"Toutes catégories"</option>
                {move || signals.categories.get().into_iter().map(|(id, name)| {
                    view! { <option value=id>{name}</option> }
                }).collect_view()}
            </select>

            <select
                class="ui-select products-filter-select"
                aria-label="Filtrer par statut de stock"
                data-testid="products-filter-status"
                prop:value=move || signals.list.get().stock_status
                on:change=move |ev| {
                    let v = event_target_value(&ev);
                    signals.list.update(|s| {
                        s.stock_status = v;
                        s.current_cursor = None;
                        s.history.clear();
                    });
                    on_reload.run(());
                }
            >
                <option value="">"Tous statuts"</option>
                <option value="ok">"En stock"</option>
                <option value="low">"Stock bas"</option>
                <option value="out_of_stock">"Rupture"</option>
            </select>

            {can_write.then(|| view! {
                <select
                    class="ui-select products-filter-select"
                    aria-label="Filtrer les articles archivés"
                    data-testid="products-filter-archived"
                    prop:value=move || signals.list.get().archived
                    on:change=move |ev| {
                        let v = event_target_value(&ev);
                        signals.list.update(|s| {
                            s.archived = v;
                            s.current_cursor = None;
                            s.history.clear();
                        });
                        on_reload.run(());
                    }
                >
                    <option value="false">"Actifs"</option>
                    <option value="true">"Archivés"</option>
                    <option value="all">"Tous"</option>
                </select>
            })}
        </div>
    }
}

fn render_drawer_photo_actions(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    prod_id: &str,
    has_photo: bool,
    busy: bool,
    warehouse_param: Signal<Option<String>>,
) -> AnyView {
    let file_input_ref: NodeRef<leptos::html::Input> = NodeRef::new();
    let toast = use_toast();
    let prod_id_up = prod_id.to_owned();
    let prod_id_del = prod_id.to_owned();

    let on_pick_change = move |_ev: leptos::ev::Event| {
        #[cfg(target_arch = "wasm32")]
        {
            let Some(el) = file_input_ref.get_untracked() else {
                return;
            };
            let input: &web_sys::HtmlInputElement = el.as_ref();
            let Some(file) = input.files().and_then(|f| f.get(0)) else {
                return;
            };
            if file.size() > MAX_PHOTO_CLIENT_BYTES_F64 {
                if let Some(t) = toast {
                    t.warning("Image trop lourde (maximum 2 Mo).");
                }
                input.set_value("");
                return;
            }
            trigger_photo_upload(
                session_sv,
                signals,
                aborts,
                prod_id_up.clone(),
                file,
                warehouse_param.get_untracked(),
                true,
            );
            input.set_value("");
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (&file_input_ref, &toast, &prod_id_up, &warehouse_param);
        }
    };

    view! {
        <div class="products-photo-actions">
            <label class="ui-btn ui-btn--secondary ui-btn--sm products-upload-label">
                <span>{if has_photo { "Remplacer la photo" } else { "Ajouter une photo" }}</span>
                <input
                    node_ref=file_input_ref
                    type="file"
                    accept="image/jpeg,image/png,image/webp"
                    class="ui-sr-only"
                    data-testid="product-photo-input"
                    disabled=busy
                    on:change=on_pick_change
                />
            </label>
            {has_photo.then(|| {
                let del_id = prod_id_del.clone();
                view! {
                    <Button
                        variant=ButtonVariant::Ghost
                        size=Size::Sm
                        disabled=Signal::stored(busy)
                        test_id="btn-delete-photo"
                        on_click=Callback::new(move |_| {
                            trigger_photo_delete(
                                session_sv,
                                signals,
                                aborts,
                                del_id.clone(),
                                warehouse_param.get_untracked(),
                                true,
                            );
                        })
                    >
                        "Supprimer"
                    </Button>
                }
            })}
        </div>
    }
    .into_any()
}

fn render_drawer_photo_block(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    prod: &ProductDto,
    dr: &ProductDrawerState,
    can_write: bool,
    warehouse_param: Signal<Option<String>>,
) -> AnyView {
    let prod_id = prod.id.to_string();
    let has_photo = prod.photo_url.is_some();
    let busy = dr.busy != DrawerBusy::Idle;

    view! {
        <div class="products-photo-card">
            {if let Some(ref url) = dr.photo_blob_url {
                view! {
                    <img
                        class="products-photo-img"
                        src=url.clone()
                        alt=format!("Photo de {}", prod.name)
                        data-testid="product-photo-img"
                    />
                }
                .into_any()
            } else {
                view! {
                    <div class="products-photo-placeholder" data-testid="product-photo-empty">
                        <Icon kind=IconKind::Package size=Size::Lg />
                        <span>
                            {if dr.busy == DrawerBusy::PhotoLoading {
                                "Chargement photo..."
                            } else {
                                "Aucune photo"
                            }}
                        </span>
                    </div>
                }
                .into_any()
            }}

            {can_write.then(|| render_drawer_photo_actions(
                session_sv,
                signals,
                aborts,
                &prod_id,
                has_photo,
                busy,
                warehouse_param,
            ))}
        </div>
    }
    .into_any()
}

fn render_drawer_content(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    can_write: bool,
    warehouse_param: Signal<Option<String>>,
) -> AnyView {
    let dr = signals.drawer.get();
    let Some(ref prod) = dr.selected else {
        return view! { <div></div> }.into_any();
    };
    let (status_label, status_tone) = product_status_presentation(prod);
    let prod_for_edit = prod.clone();
    let vat_label = format!("{:.0} %", f64::from(prod.vat_rate_bps) / 100.0);
    let qty_txt = format!(
        "{} {}",
        format_quantity_millis_fr(prod.stock_quantity_millis, NARROW_NO_BREAK_SPACE),
        unit_label_fr(&prod.unit)
    );
    let min_txt = format!(
        "{} {}",
        format_quantity_millis_fr(prod.min_stock_threshold_millis, NARROW_NO_BREAK_SPACE),
        unit_label_fr(&prod.unit)
    );

    view! {
        <div class="products-drawer-body" data-testid="product-detail-drawer">
            {render_drawer_photo_block(session_sv, signals, aborts, prod, &dr, can_write, warehouse_param)}

            <div class="products-detail-head">
                <StatusPill tone=status_tone label=status_label />
                <span class="products-cell-sub tnum">{prod.sku.clone()}</span>
                {prod.is_perishable.then(|| view! { <StatusPill tone=Tone::Info label="FEFO périssable" /> })}
            </div>

            <dl class="products-dl tnum">
                <div class="products-dl-row">
                    <dt>"Catégorie"</dt>
                    <dd>{prod.category_name.clone()}</dd>
                </div>
                <div class="products-dl-row">
                    <dt>"Prix de vente TTC"</dt>
                    <dd><MoneyDisplay centimes=Signal::stored(Some(prod.sale_price_centimes)) /></dd>
                </div>
                {can_write.then(|| view! {
                    <div class="products-dl-row">
                        <dt>"CUMP actuel"</dt>
                        <dd data-testid="drawer-cump">
                            <MoneyDisplay centimes=Signal::stored(prod.avg_purchase_price_centimes) />
                        </dd>
                    </div>
                })}
                <div class="products-dl-row">
                    <dt>"TVA"</dt>
                    <dd>{vat_label}</dd>
                </div>
                <div class="products-dl-row">
                    <dt>"Stock disponible"</dt>
                    <dd>{qty_txt}</dd>
                </div>
                <div class="products-dl-row">
                    <dt>"Seuil d'alerte"</dt>
                    <dd>{min_txt}</dd>
                </div>
                <div class="products-dl-row">
                    <dt>"Code-barres EAN-13"</dt>
                    <dd>{prod.barcode.clone().unwrap_or_else(|| String::from("—"))}</dd>
                </div>
                <div class="products-dl-row">
                    <dt>"Quantités fractionnaires"</dt>
                    <dd>{if prod.allow_fractional { "Autorisées" } else { "Entières" }}</dd>
                </div>
            </dl>

            {prod.description.clone().map(|desc| view! {
                <p class="products-detail-desc">{desc}</p>
            })}

            {can_write.then(|| {
                let archive_lbl = if prod.is_archived { "Restaurer l'article" } else { "Archiver l'article" };
                let archive_variant = if prod.is_archived { ButtonVariant::Secondary } else { ButtonVariant::Danger };
                view! {
                    <div class="products-drawer-actions">
                        <Button
                            variant=ButtonVariant::Primary
                            size=Size::Md
                            test_id="btn-edit-product"
                            on_click=Callback::new(move |_| {
                                signals.form.set(Some(ProductFormState::from_product(&prod_for_edit)));
                            })
                        >
                            "Modifier la fiche"
                        </Button>
                        <Button
                            variant=archive_variant
                            size=Size::Md
                            test_id="btn-archive-product"
                            on_click=Callback::new(move |_| {
                                signals.drawer.update(|d| d.archive_confirm_open = true);
                            })
                        >
                            {archive_lbl}
                        </Button>
                    </div>
                }
            })}
        </div>
    }
    .into_any()
}

fn render_product_form_identity(signals: ProductsSignals, form: &ProductFormState) -> AnyView {
    view! {
        <>
            <div class="products-form-row">
                <label class="products-field">
                    <span class="ui-label">"Désignation *"</span>
                    <input
                        class="ui-input"
                        data-testid="product-form-name"
                        type="text"
                        required=true
                        prop:value=form.name.clone()
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            signals.form.update(|f| if let Some(s) = f { s.name = v; });
                        }
                    />
                </label>
                <label class="products-field">
                    <span class="ui-label">"Référence SKU *"</span>
                    <input
                        class="ui-input"
                        data-testid="product-form-sku"
                        type="text"
                        required=true
                        prop:value=form.sku.clone()
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            signals.form.update(|f| if let Some(s) = f { s.sku = v; });
                        }
                    />
                </label>
            </div>

            <div class="products-form-row">
                <label class="products-field">
                    <span class="ui-label">"Catégorie *"</span>
                    <select
                        class="ui-select"
                        data-testid="product-form-category"
                        prop:value=form.category_id.clone()
                        on:change=move |ev| {
                            let v = event_target_value(&ev);
                            signals.form.update(|f| if let Some(s) = f { s.category_id = v; });
                        }
                    >
                        {move || signals.categories.get().into_iter().map(|(id, name)| {
                            view! { <option value=id>{name}</option> }
                        }).collect_view()}
                    </select>
                </label>
                <label class="products-field">
                    <span class="ui-label">"Code-barres EAN-13"</span>
                    <input
                        class="ui-input tnum"
                        data-testid="product-form-barcode"
                        type="text"
                        placeholder="Optionnel (13 chiffres)"
                        prop:value=form.barcode.clone()
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            signals.form.update(|f| if let Some(s) = f { s.barcode = v; });
                        }
                    />
                </label>
            </div>
        </>
    }
    .into_any()
}

fn render_product_form_pricing_and_stock(
    signals: ProductsSignals,
    form: &ProductFormState,
) -> AnyView {
    view! {
        <>
            <div class="products-form-row">
                <label class="products-field">
                    <span class="ui-label">"Prix de vente TTC (FCFA) *"</span>
                    <input
                        class="ui-input tnum"
                        data-testid="product-form-price"
                        type="number"
                        min="0"
                        required=true
                        prop:value=form.sale_price_fcfa.clone()
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            signals.form.update(|f| if let Some(s) = f { s.sale_price_fcfa = v; });
                        }
                    />
                </label>
                <label class="products-field">
                    <span class="ui-label">"CUMP (FCFA)"</span>
                    <input
                        class="ui-input tnum"
                        data-testid="product-form-cump"
                        type="number"
                        min="0"
                        prop:value=form.cump_fcfa.clone()
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            signals.form.update(|f| if let Some(s) = f { s.cump_fcfa = v; });
                        }
                    />
                </label>
            </div>

            <div class="products-form-row products-form-row--3">
                <label class="products-field">
                    <span class="ui-label">"Unité"</span>
                    <select
                        class="ui-select"
                        data-testid="product-form-unit"
                        prop:value=form.unit.clone()
                        on:change=move |ev| {
                            let v = event_target_value(&ev);
                            signals.form.update(|f| if let Some(s) = f { s.unit = v; });
                        }
                    >
                        {PRODUCT_UNITS.iter().map(|(k, lbl)| {
                            view! { <option value=*k>{*lbl}</option> }
                        }).collect_view()}
                    </select>
                </label>
                <label class="products-field">
                    <span class="ui-label">"TVA"</span>
                    <select
                        class="ui-select"
                        data-testid="product-form-vat"
                        prop:value=form.vat_rate_bps.clone()
                        on:change=move |ev| {
                            let v = event_target_value(&ev);
                            signals.form.update(|f| if let Some(s) = f { s.vat_rate_bps = v; });
                        }
                    >
                        <option value="1800">"18 % (standard)"</option>
                        <option value="0">"0 % (exonéré)"</option>
                    </select>
                </label>
                <label class="products-field">
                    <span class="ui-label">"Seuil d'alerte"</span>
                    <input
                        class="ui-input tnum"
                        data-testid="product-form-threshold"
                        type="text"
                        prop:value=form.min_threshold.clone()
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            signals.form.update(|f| if let Some(s) = f { s.min_threshold = v; });
                        }
                    />
                </label>
            </div>
        </>
    }
    .into_any()
}

fn render_product_form_fields(
    signals: ProductsSignals,
    form: &ProductFormState,
    on_submit_form: Callback<()>,
) -> AnyView {
    let is_edit = form.editing_id.is_some();
    let allow_fractional = form.allow_fractional;
    let is_perishable = form.is_perishable;
    let submitting = form.submitting;
    let description = form.description.clone();
    let error = form.error.clone();

    view! {
        <form
            class="products-form-grid"
            on:submit=move |ev: leptos::ev::SubmitEvent| {
                ev.prevent_default();
                on_submit_form.run(());
            }
        >
            {error.map(|err| view! { <AlertBanner tone=Tone::Danger message=err /> })}
            {render_product_form_identity(signals, form)}
            {render_product_form_pricing_and_stock(signals, form)}

            <div class="products-form-checks">
                <Checkbox
                    label="Quantités fractionnaires autorisées (ex. 0,5 kg)"
                    checked=Signal::stored(allow_fractional)
                    on_change=Callback::new(move |val| {
                        signals.form.update(|f| if let Some(s) = f { s.allow_fractional = val; });
                    })
                />
                <Checkbox
                    label="Produit périssable (suivi par lot & FEFO)"
                    checked=Signal::stored(is_perishable)
                    on_change=Callback::new(move |val| {
                        signals.form.update(|f| if let Some(s) = f { s.is_perishable = val; });
                    })
                />
            </div>

            <label class="products-field">
                <span class="ui-label">"Description"</span>
                <textarea
                    class="ui-input products-textarea"
                    rows="2"
                    data-testid="product-form-desc"
                    prop:value=description
                    on:input=move |ev| {
                        let v = event_target_value(&ev);
                        signals.form.update(|f| if let Some(s) = f { s.description = v; });
                    }
                ></textarea>
            </label>

            <div class="ui-dialog-footer">
                <Button
                    variant=ButtonVariant::Secondary
                    disabled=Signal::stored(submitting)
                    on_click=Callback::new(move |_| signals.form.set(None))
                >
                    "Annuler"
                </Button>
                <Button
                    variant=ButtonVariant::Primary
                    button_type="submit"
                    loading=Signal::stored(submitting)
                    test_id="btn-save-product"
                >
                    {if is_edit { "Enregistrer les modifications" } else { "Créer l'article" }}
                </Button>
            </div>
        </form>
    }
    .into_any()
}

fn setup_products_effects(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    warehouse_param: Signal<Option<String>>,
    can_write: bool,
) {
    load_categories(session_sv, signals);

    Effect::new(move || {
        let wh = warehouse_param.get();
        signals.list.update(|s| {
            s.current_cursor = None;
            s.history.clear();
        });
        load_products(session_sv, signals, aborts, wh, can_write);
    });

    on_cleanup(move || {
        aborts.abort_all();
        signals.revoke_drawer_photo();
    });
}

#[component]
fn ProductsOverlays(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: ProductsSignals,
    aborts: ProductsAbortHandles,
    can_write: bool,
    warehouse_param: Signal<Option<String>>,
) -> impl IntoView {
    let form_title = Signal::derive(move || {
        if signals
            .form
            .get()
            .as_ref()
            .is_some_and(|f| f.editing_id.is_some())
        {
            String::from("Modifier l'article")
        } else {
            String::from("Nouvel article")
        }
    });
    let drawer_title = Signal::derive(move || {
        signals
            .drawer
            .get()
            .selected
            .map_or_else(|| String::from("Fiche produit"), |p| p.name)
    });
    let confirm_title = Signal::derive(move || {
        if signals.drawer.get().selected.is_some_and(|p| p.is_archived) {
            String::from("Restaurer cet article ?")
        } else {
            String::from("Archiver cet article ?")
        }
    });
    let confirm_message = Signal::derive(move || {
        signals.drawer.get().selected.map_or_else(String::new, |p| {
            if p.is_archived {
                format!(
                    "« {} » redeviendra actif dans le catalogue et la caisse.",
                    p.name
                )
            } else {
                format!(
                    "« {} » sera masqué des ventes tout en conservant son historique.",
                    p.name
                )
            }
        })
    });

    let on_submit_form = Callback::new(move |()| {
        submit_product_form(
            session_sv,
            signals,
            aborts,
            warehouse_param.get_untracked(),
            can_write,
        );
    });

    view! {
        <div>
            <Drawer
                open=Signal::derive(move || signals.drawer.get().selected.is_some())
                title=drawer_title
                placement=DrawerPlacement::BottomSheetMobile
                on_close=Callback::new(move |()| {
                    signals.revoke_drawer_photo();
                    signals.drawer.update(|d| {
                        d.selected = None;
                        d.archive_confirm_open = false;
                    });
                })
            >
                {move || render_drawer_content(session_sv, signals, aborts, can_write, warehouse_param)}
            </Drawer>

            <Dialog
                open=Signal::derive(move || signals.form.get().is_some())
                title=form_title
                size=DialogSize::Md
                on_close=Callback::new(move |()| {
                    if !signals.form.get_untracked().is_some_and(|f| f.submitting) {
                        signals.form.set(None);
                    }
                })
            >
                {move || signals.form.get().map(|form_state| {
                    render_product_form_fields(signals, &form_state, on_submit_form)
                })}
            </Dialog>

            <ConfirmDialog
                open=Signal::derive(move || signals.drawer.get().archive_confirm_open)
                title=confirm_title
                message=confirm_message
                confirm_label="Confirmer"
                confirm_variant=ButtonVariant::Danger
                submitting=Signal::derive(move || signals.drawer.get().busy == DrawerBusy::Archiving)
                on_cancel=Callback::new(move |()| {
                    signals.drawer.update(|d| d.archive_confirm_open = false);
                })
                on_confirm=Callback::new(move |()| {
                    trigger_archive_toggle(
                        session_sv,
                        signals,
                        aborts,
                        warehouse_param.get_untracked(),
                        can_write,
                    );
                })
            />
        </div>
    }
}

fn derive_table_state(st: ProductsListState, on_reload: Callback<()>) -> TableState<ProductDto> {
    if let Some(err) = st.error {
        return TableState::Error {
            title: String::from("Catalogue indisponible"),
            message: err,
            on_retry: Some(on_reload),
        };
    }
    if st.loading {
        return TableState::Loading { expected_rows: 6 };
    }
    if st.items.is_empty() {
        return TableState::Empty {
            illustration: EmptyIllustration::Catalogue,
            title: String::from("Aucun article trouvé"),
            description: String::from("Ajustez vos filtres ou ajoutez un nouvel article."),
        };
    }
    TableState::Ready(st.items)
}

fn derive_pagination(st: &ProductsListState) -> Option<CursorPagination> {
    if st.history.is_empty() && !st.has_more {
        return None;
    }
    Some(CursorPagination {
        has_prev: !st.history.is_empty(),
        has_next: st.has_more && st.next_cursor.is_some(),
        prev_cursor: (!st.history.is_empty()).then(|| String::from(PREV_PAGE_SENTINEL)),
        next_cursor: st.next_cursor.clone(),
        page_summary: Some(format!("Page {}", st.history.len() + 1)),
    })
}

fn render_products_header(
    wh_label: Signal<String>,
    can_write: bool,
    signals: ProductsSignals,
) -> AnyView {
    view! {
        <header class="workspace-header">
            <div>
                <h1 class="workspace-title">"Catalogue produits"</h1>
                <p class="workspace-subtitle">
                    {move || format!("Périmètre actif : {}", wh_label.get())}
                </p>
            </div>
            {can_write.then(|| view! {
                <Button
                    variant=ButtonVariant::Primary
                    size=Size::Md
                    test_id="btn-new-product"
                    on_click=Callback::new(move |_| {
                        let default_cat = signals
                            .categories
                            .get_untracked()
                            .into_iter()
                            .next()
                            .map_or_default(|(id, _)| id);
                        signals.form.set(Some(ProductFormState::new_create(default_cat)));
                    })
                >
                    "+ Nouvel article"
                </Button>
            })}
        </header>
    }
    .into_any()
}

/// Écran Catalogue produits (`/products`).
#[component]
pub fn ProductsPage(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    role: UserRole,
    #[prop(into)] warehouses: Signal<Vec<WarehouseDto>>,
    #[prop(into)] active_warehouse: Signal<String>,
) -> impl IntoView {
    let can_write = catalog_can_write(role);
    let signals = ProductsSignals::new();
    let aborts = ProductsAbortHandles::new();
    let warehouse_param =
        Signal::derive(move || filter_warehouse_param(&active_warehouse.get()).map(str::to_owned));

    setup_products_effects(session_sv, signals, aborts, warehouse_param, can_write);

    let on_reload = Callback::new(move |()| {
        load_products(
            session_sv,
            signals,
            aborts,
            warehouse_param.get_untracked(),
            can_write,
        );
    });

    let on_search_input = Callback::new(move |val: String| {
        signals.list.update(|s| {
            s.search = val;
            s.current_cursor = None;
            s.history.clear();
        });
        let next_seq = signals.search_seq.get_untracked().wrapping_add(1);
        signals.search_seq.set(next_seq);
        let wh = warehouse_param.get_untracked();
        spawn_client_task(async move {
            #[cfg(target_arch = "wasm32")]
            gloo_timers::future::TimeoutFuture::new(220).await;
            if signals.search_seq.try_get_untracked() == Some(next_seq) {
                load_products(session_sv, signals, aborts, wh, can_write);
            }
        });
    });

    let table_state = Signal::derive(move || derive_table_state(signals.list.get(), on_reload));
    let pagination = Signal::derive(move || derive_pagination(&signals.list.get()));
    let on_open_product = Callback::new(move |prod: ProductDto| {
        open_product_drawer(session_sv, signals, aborts, prod);
    });

    let wh_label = Signal::derive(move || {
        let sel = active_warehouse.get();
        warehouses
            .get()
            .into_iter()
            .find(|w| w.id.to_string() == sel)
            .map_or_else(|| String::from("Tous les dépôts"), |wh| wh.name)
    });

    view! {
        <div class="workspace-stack" data-testid="products-page">
            {render_products_header(wh_label, can_write, signals)}

            <SurfacePanel aria_label="Filtres et liste catalogue">
                <ProductsFilterBar
                    signals=signals
                    can_write=can_write
                    on_reload=on_reload
                    on_search_input=on_search_input
                />

                <DataTable
                    caption="Catalogue des articles SunuStock"
                    columns=product_table_columns(can_write)
                    state=table_state
                    key_fn=|p: &ProductDto| p.id.to_string()
                    row_cells=move |p: &ProductDto| render_product_row_cells(p, can_write, on_open_product)
                    sort=Signal::derive(move || Some(signals.list.get().sort))
                    on_sort=Callback::new(move |next_sort: SortState| {
                        signals.list.update(|s| {
                            s.sort = next_sort;
                            s.current_cursor = None;
                            s.history.clear();
                        });
                        on_reload.run(());
                    })
                    pagination=pagination
                    on_page=Callback::new(move |cursor: String| {
                        signals.list.update(|s| {
                            if cursor == PREV_PAGE_SENTINEL {
                                s.current_cursor = s.history.pop().flatten();
                            } else {
                                s.history.push(s.current_cursor.take());
                                s.current_cursor = Some(cursor);
                            }
                        });
                        on_reload.run(());
                    })
                    sticky_header=true
                    density=TableDensity::Comfortable
                    row_action=on_open_product
                />
            </SurfacePanel>

            <ProductsOverlays
                session_sv=session_sv
                signals=signals
                aborts=aborts
                can_write=can_write
                warehouse_param=warehouse_param
            />
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cat(
        id: Uuid,
        code: &str,
        name: &str,
        children: Vec<(Uuid, &str)>,
    ) -> Result<CategoryTreeNodeDto, String> {
        let mut children_json = Vec::new();
        for (cid, cname) in children {
            children_json.push(format!(
                r#"{{"id":"{cid}","code":"SUB","name":"{cname}","parent_id":"{id}","created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}}"#
            ));
        }
        let raw = format!(
            r#"{{"id":"{id}","code":"{code}","name":"{name}","parent_id":null,"children":[{}],"created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}}"#,
            children_json.join(",")
        );
        serde_json::from_str(&raw).map_err(|e| format!("fixture invalide: {e}"))
    }

    #[test]
    fn validates_ean13_prices_quantities_and_permissions() {
        assert!(catalog_can_write(UserRole::Admin));
        assert!(catalog_can_write(UserRole::StockManager));
        assert!(!catalog_can_write(UserRole::Seller));

        assert!(is_valid_ean13("4006381333931"));
        assert!(!is_valid_ean13("4006381333932"));
        assert!(!is_valid_ean13("1234"));

        assert_eq!(parse_fcfa_to_centimes("4 650"), Ok(465_000));
        assert!(parse_fcfa_to_centimes("-10").is_err());

        assert_eq!(parse_qty_to_millis("10"), Ok(10_000));
        assert_eq!(parse_qty_to_millis("2,5"), Ok(2_500));
        assert_eq!(parse_qty_to_millis("1.125"), Ok(1_125));
        assert!(parse_qty_to_millis("1.1234").is_err());
    }

    #[test]
    fn flattens_categories_and_builds_create_update_payloads() -> Result<(), String> {
        let fam_id = Uuid::from_u128(1);
        let child_id = Uuid::from_u128(2);
        let tree = vec![sample_cat(
            fam_id,
            "GROS",
            "Gros Œuvre",
            vec![(child_id, "Ciments")],
        )?];
        let flat = flatten_categories(&tree);
        assert_eq!(flat.len(), 2);
        assert_eq!(flat[1].1, "— Ciments");

        let mut form = ProductFormState::new_create(child_id.to_string());
        form.sku = String::from("SKU-TEST-01");
        form.name = String::from("Ciment Test");
        form.sale_price_fcfa = String::from("4 500");
        form.cump_fcfa = String::from("4000");
        form.min_threshold = String::from("12.5");
        form.barcode = String::from("4006381333931");

        let created = build_create_product_request(&form);
        assert!(created.is_ok());

        form.initial_optionals.barcode = true;
        form.barcode.clear();
        let updated = build_update_product_request(&form);
        assert!(updated.is_ok_and(|u| u.clear_barcode && u.barcode.is_none()));
        Ok(())
    }
}
