//! Écran Caisse comptoir (`/pos`) — Lot **P16B**.
//!
//! Recherche produit / scan EAN-13, tuiles articles sans vignette photo, panier avec
//! steppers tactiles (>= 48 px) et remise plafonnée par rôle (`RG-11`), feuille
//! d'encaissement (`Espèces`, `Wave`, `Orange Money` enregistrés sans passerelle — Option a)
//! et création de vente idempotente (`POST /api/v1/stock/sales` + `Idempotency-Key`).

use crate::api::client::ProductsListFilters;
use crate::api::error::ApiClientError;
use crate::api::idempotency::generate_idempotency_key;
use crate::api::time::{dakar_today_ymd, days_between_ymd};
use crate::routes::UserRole;
use crate::session::SessionManager;
use crate::spawn_client_task;
use leptos::prelude::*;
#[cfg(test)]
use sunustock_shared::money::format_fcfa;
use sunustock_shared::{
    AlertDto, CreateSaleRequest, ProductDto, SaleDto, SaleLineInput, WarehouseDto,
    money::{NARROW_NO_BREAK_SPACE, format_fcfa_amount, format_quantity_millis_fr},
};
use sunustock_ui::{
    AlertBanner, Button, ButtonVariant, Dialog, DialogSize, EmptyIllustration, EmptyState, Icon,
    IconKind, Size, Skeleton, SkeletonKind, StatusPill, SurfacePanel, Tone, format_fcfa_readable,
    round_centimes_to_fcfa, use_mobile_dock, use_toast,
};

fn readable_amount(centimes: i64) -> String {
    format_fcfa_amount(centimes).replace(NARROW_NO_BREAK_SPACE, "\u{00A0}")
}
use uuid::Uuid;

/// Moyens de règlement enregistrés en caisse (`Option (a)` validée, jamais `Carte` ni `#client-phone`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PosPaymentMethod {
    #[default]
    Cash,
    Wave,
    OrangeMoney,
}

impl PosPaymentMethod {
    /// Ordre canonique d'affichage en caisse.
    pub const ALL: [Self; 3] = [Self::Cash, Self::Wave, Self::OrangeMoney];

    /// Valeur API attendue par `CreateSaleRequest.payment_method`.
    #[must_use]
    pub const fn as_api_str(self) -> &'static str {
        match self {
            Self::Cash => "cash",
            Self::Wave => "wave",
            Self::OrangeMoney => "orange_money",
        }
    }

    /// Libellé français affiché sur les boutons et le reçu.
    #[must_use]
    pub const fn label_fr(self) -> &'static str {
        match self {
            Self::Cash => "Espèces",
            Self::Wave => "Wave",
            Self::OrangeMoney => "Orange Money",
        }
    }

    /// Titre strict de confirmation (`Vente enregistrée · <Mode>`, jamais « paiement confirmé »).
    #[must_use]
    pub const fn confirmation_title(self) -> &'static str {
        match self {
            Self::Cash => "Vente enregistrée · Espèces",
            Self::Wave => "Vente enregistrée · Wave",
            Self::OrangeMoney => "Vente enregistrée · Orange Money",
        }
    }

    /// Indique si la note d'avertissement « mode enregistré sans passerelle » doit être affichée.
    #[must_use]
    pub const fn requires_recorded_note(self) -> bool {
        matches!(self, Self::Wave | Self::OrangeMoney)
    }

    /// Parse depuis `SaleDto.payment_method`.
    #[must_use]
    pub fn from_api_str(raw: &str) -> Self {
        match raw.trim() {
            "wave" => Self::Wave,
            "orange_money" => Self::OrangeMoney,
            _ => Self::Cash,
        }
    }
}

/// Onglet mobile actif sur `< 768 px`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PosMobileTab {
    Catalog,
    Cart,
}

/// Ligne active du ticket en cours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PosCartLine {
    pub product_id: Uuid,
    pub name: String,
    pub unit: String,
    pub unit_price_centimes: i64,
    pub allow_fractional: bool,
    pub available_stock_millis: i64,
    pub quantity_millis: i64,
    pub discount_bps: i16,
}

impl PosCartLine {
    #[must_use]
    pub const fn step_millis(&self) -> i64 {
        if self.allow_fractional { 500 } else { 1_000 }
    }
}

/// Montants calculés d'une ligne en centimes exacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PosLineAmounts {
    pub gross_centimes: i64,
    pub discount_centimes: i64,
    pub net_centimes: i64,
}

/// Totaux agrégés du panier courant en centimes exacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PosCartTotals {
    pub line_count: usize,
    pub gross_centimes: i64,
    pub discount_centimes: i64,
    pub net_centimes: i64,
}

const fn div_round_half_up_u128(num: u128, den: u128) -> u128 {
    (num + (den / 2)) / den
}

/// Calcule les montants d'une ligne de vente à l'identique de `crates/domain/src/stock.rs::compute_sale_line`.
#[must_use]
pub fn compute_line_amounts(
    unit_price_centimes: i64,
    quantity_millis: i64,
    discount_bps: i16,
) -> PosLineAmounts {
    let price_u = u128::try_from(unit_price_centimes.max(0)).unwrap_or(0);
    let qty_u = u128::try_from(quantity_millis.max(0)).unwrap_or(0);
    let disc_u = u128::try_from(discount_bps.clamp(0, 10_000)).unwrap_or(0);

    let gross_u = div_round_half_up_u128(qty_u.saturating_mul(price_u), 1_000);
    let disc_amt_u = div_round_half_up_u128(gross_u.saturating_mul(disc_u), 10_000);
    let net_u = gross_u.saturating_sub(disc_amt_u);

    PosLineAmounts {
        gross_centimes: i64::try_from(gross_u).unwrap_or(i64::MAX),
        discount_centimes: i64::try_from(disc_amt_u).unwrap_or(i64::MAX),
        net_centimes: i64::try_from(net_u).unwrap_or(i64::MAX),
    }
}

/// Agrège le ticket en centimes exacts sans flottants.
#[must_use]
pub fn compute_cart_totals(lines: &[PosCartLine]) -> PosCartTotals {
    let mut totals = PosCartTotals {
        line_count: lines.len(),
        gross_centimes: 0,
        discount_centimes: 0,
        net_centimes: 0,
    };
    for line in lines {
        let amt = compute_line_amounts(
            line.unit_price_centimes,
            line.quantity_millis,
            line.discount_bps,
        );
        totals.gross_centimes = totals.gross_centimes.saturating_add(amt.gross_centimes);
        totals.discount_centimes = totals
            .discount_centimes
            .saturating_add(amt.discount_centimes);
        totals.net_centimes = totals.net_centimes.saturating_add(amt.net_centimes);
    }
    totals
}

/// Plafond de remise autorisé selon le rôle (`RG-11` : `10 %` pour Vendeur).
#[must_use]
pub const fn max_discount_bps_for_role(role: UserRole) -> i16 {
    match role {
        UserRole::Seller => 1_000,
        UserRole::Admin | UserRole::StockManager => 10_000,
    }
}

/// Préréglages de remise affichés par ligne de panier, strictement plafonnés pour le Vendeur.
#[must_use]
pub const fn discount_presets_for_role(role: UserRole) -> &'static [(i16, &'static str)] {
    match role {
        UserRole::Seller => &[(0, "0 %"), (500, "-5 %"), (1_000, "-10 %")],
        UserRole::Admin | UserRole::StockManager => &[
            (0, "0 %"),
            (500, "-5 %"),
            (1_000, "-10 %"),
            (1_500, "-15 %"),
        ],
    }
}

/// Suggère 2 billets/paliers ronds supérieurs en FCFA (`5 000`, `10 000`...) sans doublon.
#[must_use]
pub fn suggest_cash_presets_fcfa(total_fcfa: i64) -> Vec<i64> {
    if total_fcfa <= 0 {
        return Vec::new();
    }
    let step_5k = ((total_fcfa.saturating_add(5_000)) / 5_000).saturating_mul(5_000);
    let step_10k = ((total_fcfa.saturating_add(10_000)) / 10_000).saturating_mul(10_000);
    let second = if step_10k > step_5k {
        step_10k
    } else {
        step_5k.saturating_add(5_000)
    };
    vec![step_5k, second]
}

/// Calcule la monnaie à rendre en FCFA entiers (jamais négative).
#[must_use]
pub fn compute_change_due_fcfa(total_centimes: i64, tendered_fcfa: i64) -> i64 {
    let total_fcfa = round_centimes_to_fcfa(total_centimes);
    tendered_fcfa.saturating_sub(total_fcfa).max(0)
}

/// Détermine si la saisie ressemble à un scan code-barres EAN (`8..=14` chiffres).
#[must_use]
pub fn looks_like_barcode_query(raw: &str) -> bool {
    let trimmed = raw.trim();
    (8..=14).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_digit())
}

/// Résout le dépôt concret utilisé par la caisse (`"all"` -> `main_store` ou premier actif).
#[must_use]
pub fn resolve_pos_warehouse(
    active_warehouse: &str,
    warehouses: &[WarehouseDto],
) -> Option<WarehouseDto> {
    let trimmed = active_warehouse.trim();
    if !trimmed.is_empty()
        && trimmed != "all"
        && let Some(found) = warehouses.iter().find(|w| w.id.to_string() == trimmed)
    {
        return Some(found.clone());
    }
    warehouses
        .iter()
        .find(|w| w.is_active && w.warehouse_type == "main_store")
        .or_else(|| warehouses.iter().find(|w| w.is_active))
        .or_else(|| warehouses.first())
        .cloned()
}

/// Libellé français court de l'unité de mesure.
#[must_use]
pub fn unit_label_fr(unit: &str) -> &'static str {
    match unit.trim() {
        "bag" => "sac",
        "kg" => "kg",
        "g" => "g",
        "m" => "m",
        "l" => "L",
        "box" => "boîte",
        "pack" => "lot",
        _ => "u",
    }
}

/// Formate le badge de péremption `expiry_j7` sur une tuile caisse.
#[must_use]
pub fn format_expiry_badge(alert: &AlertDto, today_ymd: &str) -> String {
    let Some(exp) = alert.expiry_date else {
        return String::from("Péremption <= 7 j");
    };
    match days_between_ymd(today_ymd, &exp.to_string()) {
        Some(days) if days <= 0 => String::from("Expire aujourd'hui"),
        Some(days) => format!("Expire dans {days} j"),
        None => String::from("Péremption <= 7 j"),
    }
}

fn format_stock_badge_label(product: &ProductDto) -> String {
    if product.stock_status == "out_of_stock" || product.stock_quantity_millis <= 0 {
        return String::from("Rupture");
    }
    let qty_txt = format_quantity_millis_fr(product.stock_quantity_millis, NARROW_NO_BREAK_SPACE);
    if product.stock_status == "low" {
        format!("{qty_txt} restant(s)")
    } else {
        format!("{qty_txt} {}", unit_label_fr(&product.unit))
    }
}

fn format_cart_summary_count(lines: &[PosCartLine]) -> String {
    let count = lines.len();
    if count <= 1 {
        format!("{count} article")
    } else {
        format!("{count} articles")
    }
}

#[cfg(target_arch = "wasm32")]
type AbortSlot = StoredValue<Option<web_sys::AbortController>, LocalStorage>;
#[cfg(not(target_arch = "wasm32"))]
type AbortSlot = StoredValue<Option<()>, LocalStorage>;

#[derive(Clone, Copy)]
struct PosAbortHandles {
    catalog: AbortSlot,
    alerts: AbortSlot,
    barcode: AbortSlot,
}

impl PosAbortHandles {
    fn new() -> Self {
        Self {
            catalog: StoredValue::new_local(None),
            alerts: StoredValue::new_local(None),
            barcode: StoredValue::new_local(None),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn abort_all(self) {
        for slot in [self.catalog, self.alerts, self.barcode] {
            if let Some(ctrl) = slot.try_with_value(Clone::clone).flatten() {
                ctrl.abort();
            }
            let _ = slot.try_set_value(None);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn abort_all(self) {
        for slot in [self.catalog, self.alerts, self.barcode] {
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

#[derive(Debug, Clone, Default)]
struct PosCatalogState {
    selected_category_id: Option<String>,
    products: Vec<ProductDto>,
    next_cursor: Option<String>,
    has_more: bool,
    loading: bool,
    loading_more: bool,
    error: Option<String>,
    search_query: String,
    feedback: Option<String>,
    expiry_badges: Vec<(Uuid, String)>,
}

#[derive(Debug, Clone, Default)]
struct PosCheckoutState {
    payment_method: PosPaymentMethod,
    cash_exact: bool,
    cash_tendered_input: String,
    busy: bool,
    error: Option<String>,
    idempotency_key: Option<String>,
    confirmed_sale: Option<SaleDto>,
    confirmed_change_fcfa: Option<i64>,
    local_warehouse_override: Option<String>,
}

/// Signaux compacts (`7` signaux au total) pour limiter les monomorphisations WASM.
#[derive(Clone, Copy)]
struct PosSignals {
    categories: RwSignal<Vec<(String, String)>>,
    catalog: RwSignal<PosCatalogState>,
    cart: RwSignal<Vec<PosCartLine>>,
    mobile_tab: RwSignal<PosMobileTab>,
    checkout_open: RwSignal<bool>,
    checkout: RwSignal<PosCheckoutState>,
    search_seq: RwSignal<u32>,
}

impl PosSignals {
    fn new() -> Self {
        Self {
            categories: RwSignal::new(Vec::new()),
            catalog: RwSignal::new(PosCatalogState::default()),
            cart: RwSignal::new(Vec::new()),
            mobile_tab: RwSignal::new(PosMobileTab::Catalog),
            checkout_open: RwSignal::new(false),
            checkout: RwSignal::new(PosCheckoutState::default()),
            search_seq: RwSignal::new(0),
        }
    }

    fn invalidate_idempotency(self) {
        let _ = self.checkout.try_update(|c| c.idempotency_key = None);
    }

    fn set_feedback(self, msg: Option<String>) {
        let _ = self.catalog.try_update(|c| c.feedback = msg);
    }
}

fn load_categories_once(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: PosSignals,
) {
    let client = session_sv.get_value().api_client();
    spawn_client_task(async move {
        if let Ok(tree) = client.list_categories(None).await {
            let flat = tree
                .items
                .into_iter()
                .map(|c| (c.id.to_string(), c.name))
                .collect();
            let _ = signals.categories.try_update(|c| *c = flat);
        }
    });
}

fn load_expiry_alerts(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: PosSignals,
    aborts: PosAbortHandles,
    warehouse_id: String,
    on_alerts_count_change: Callback<u32>,
) {
    let sig = next_abort_signal(aborts.alerts);
    let client = session_sv.get_value().api_client();
    let today = dakar_today_ymd();
    spawn_client_task(async move {
        if let Ok(resp) = client
            .list_alerts(
                Some("open"),
                Some("expiry_j7"),
                Some(warehouse_id.as_str()),
                50,
                sig,
            )
            .await
        {
            let mut list: Vec<(Uuid, String)> = Vec::new();
            for alert in &resp.items {
                if !list.iter().any(|(id, _)| *id == alert.product_id) {
                    list.push((alert.product_id, format_expiry_badge(alert, &today)));
                }
            }
            let _ = signals.catalog.try_update(|c| c.expiry_badges = list);
        }
        if let Ok(open_all) = client
            .list_alerts(Some("open"), None, Some(warehouse_id.as_str()), 25, None)
            .await
        {
            let cnt = u32::try_from(open_all.items.len()).unwrap_or(u32::MAX);
            let _ = on_alerts_count_change.try_run(cnt);
        }
    });
}

fn load_products_page(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: PosSignals,
    aborts: PosAbortHandles,
    warehouse_id: String,
    append: bool,
) {
    let sig = next_abort_signal(aborts.catalog);
    let client = session_sv.get_value().api_client();
    let snap = signals.catalog.get_untracked();
    let cursor = if append { snap.next_cursor } else { None };

    let _ = signals.catalog.try_update(|c| {
        if append {
            c.loading_more = true;
        } else {
            c.loading = true;
            c.error = None;
        }
    });

    spawn_client_task(async move {
        let q_opt = (!snap.search_query.trim().is_empty()).then_some(snap.search_query.as_str());
        let filters = ProductsListFilters {
            query: q_opt,
            category_id: snap.selected_category_id.as_deref(),
            warehouse_id: Some(warehouse_id.as_str()),
            limit: 24,
            cursor: cursor.as_deref(),
            ..ProductsListFilters::default()
        };
        let res = client.list_products(&filters, sig).await;

        let _ = signals.catalog.try_update(|c| {
            c.loading = false;
            c.loading_more = false;
            match res {
                Ok(page) => {
                    if append {
                        c.products.extend(page.items);
                    } else {
                        c.products = page.items;
                    }
                    c.next_cursor = page.next_cursor;
                    c.has_more = page.has_more;
                }
                Err(ApiClientError::Aborted) => {}
                Err(err) => c.error = Some(err.user_message()),
            }
        });
    });
}

fn add_product_to_cart(
    signals: PosSignals,
    role: UserRole,
    product: &ProductDto,
    source_label: &str,
) {
    if product.stock_status == "out_of_stock" || product.stock_quantity_millis <= 0 {
        signals.set_feedback(Some(format!("{} est en rupture de stock.", product.name)));
        return;
    }

    let max_disc = max_discount_bps_for_role(role);
    let mut reached_cap = false;
    let mut next_qty_millis = 0i64;
    let unit_fr = unit_label_fr(&product.unit);

    let _ = signals.cart.try_update(|lines| {
        if let Some(existing) = lines.iter_mut().find(|l| l.product_id == product.id) {
            existing.available_stock_millis = product.stock_quantity_millis;
            let candidate = existing
                .quantity_millis
                .saturating_add(existing.step_millis());
            if candidate > product.stock_quantity_millis {
                reached_cap = true;
                next_qty_millis = existing.quantity_millis;
            } else {
                existing.quantity_millis = candidate;
                next_qty_millis = candidate;
            }
            existing.discount_bps = existing.discount_bps.min(max_disc);
        } else {
            let initial_qty = if product.allow_fractional && product.stock_quantity_millis < 1_000 {
                product.stock_quantity_millis.min(500)
            } else {
                1_000
            };
            if initial_qty > product.stock_quantity_millis {
                reached_cap = true;
            } else {
                next_qty_millis = initial_qty;
                lines.push(PosCartLine {
                    product_id: product.id,
                    name: product.name.clone(),
                    unit: product.unit.clone(),
                    unit_price_centimes: product.sale_price_centimes,
                    allow_fractional: product.allow_fractional,
                    available_stock_millis: product.stock_quantity_millis,
                    quantity_millis: initial_qty,
                    discount_bps: 0,
                });
            }
        }
    });

    signals.invalidate_idempotency();
    let msg = if reached_cap {
        format!(
            "Stock disponible atteint pour {} ({} {}).",
            product.name,
            format_quantity_millis_fr(product.stock_quantity_millis, NARROW_NO_BREAK_SPACE),
            unit_fr
        )
    } else {
        format!(
            "{source_label} : {} (× {})",
            product.name,
            format_quantity_millis_fr(next_qty_millis, NARROW_NO_BREAK_SPACE)
        )
    };
    signals.set_feedback(Some(msg));
}

fn step_cart_line(signals: PosSignals, product_id: Uuid, delta_sign: i64) {
    let mut cap_hit = false;
    let _ = signals.cart.try_update(|lines| {
        if let Some(pos) = lines.iter().position(|l| l.product_id == product_id) {
            let step = lines[pos].step_millis();
            let next = lines[pos].quantity_millis + delta_sign * step;
            if next <= 0 {
                lines.remove(pos);
            } else if next > lines[pos].available_stock_millis {
                cap_hit = true;
            } else {
                lines[pos].quantity_millis = next;
            }
        }
    });
    signals.invalidate_idempotency();
    if cap_hit {
        signals.set_feedback(Some(String::from("Stock maximum disponible atteint.")));
    }
}

fn initialize_checkout_modal(signals: PosSignals) {
    let totals = compute_cart_totals(&signals.cart.get_untracked());
    let total_fcfa = round_centimes_to_fcfa(totals.net_centimes);
    let default_tender = suggest_cash_presets_fcfa(total_fcfa)
        .into_iter()
        .next()
        .unwrap_or(total_fcfa);

    let _ = signals.checkout.try_update(|ck| {
        ck.confirmed_sale = None;
        ck.confirmed_change_fcfa = None;
        ck.error = None;
        ck.payment_method = PosPaymentMethod::Cash;
        ck.cash_exact = false;
        ck.cash_tendered_input = default_tender.to_string();
        if ck.idempotency_key.is_none() {
            ck.idempotency_key = Some(generate_idempotency_key());
        }
    });
    let _ = signals.checkout_open.try_update(|o| *o = true);
}

fn resolve_tendered_fcfa(ck: &PosCheckoutState, total_fcfa: i64) -> i64 {
    if ck.cash_exact {
        total_fcfa
    } else {
        ck.cash_tendered_input.trim().parse::<i64>().unwrap_or(0)
    }
}

fn submit_sale(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: PosSignals,
    aborts: PosAbortHandles,
    role: UserRole,
    warehouse_id: String,
    on_alerts_count_change: Callback<u32>,
) {
    let ck_now = signals.checkout.get_untracked();
    if ck_now.busy {
        return;
    }
    let Ok(wh_uuid) = Uuid::parse_str(warehouse_id.trim()) else {
        let _ = signals
            .checkout
            .try_update(|ck| ck.error = Some(String::from("Aucun dépôt valide sélectionné.")));
        return;
    };
    let lines_now = signals.cart.get_untracked();
    if lines_now.is_empty() {
        return;
    }
    let max_disc = max_discount_bps_for_role(role);
    let totals = compute_cart_totals(&lines_now);
    let total_fcfa = round_centimes_to_fcfa(totals.net_centimes);

    let change_opt = if ck_now.payment_method == PosPaymentMethod::Cash {
        let tendered = resolve_tendered_fcfa(&ck_now, total_fcfa);
        if tendered < total_fcfa {
            let _ = signals.checkout.try_update(|ck| {
                ck.error = Some(String::from(
                    "La somme remise est inférieure au total à encaisser.",
                ));
            });
            return;
        }
        Some(compute_change_due_fcfa(totals.net_centimes, tendered))
    } else {
        None
    };

    let idem_key = ck_now
        .idempotency_key
        .unwrap_or_else(generate_idempotency_key);
    let req = CreateSaleRequest {
        warehouse_id: wh_uuid,
        payment_method: ck_now.payment_method.as_api_str().to_owned(),
        lines: lines_now
            .iter()
            .map(|l| SaleLineInput {
                product_id: l.product_id,
                quantity_millis: l.quantity_millis,
                discount_bps: l.discount_bps.clamp(0, max_disc),
            })
            .collect(),
    };

    let _ = signals.checkout.try_update(|ck| {
        ck.busy = true;
        ck.error = None;
        ck.idempotency_key = Some(idem_key.clone());
    });
    let client = session_sv.get_value().api_client();

    spawn_client_task(async move {
        match client.create_sale(&req, &idem_key, None).await {
            Ok(sale) => {
                let _ = signals.checkout.try_update(|ck| {
                    ck.busy = false;
                    ck.confirmed_change_fcfa = change_opt;
                    ck.confirmed_sale = Some(sale);
                });
                load_products_page(session_sv, signals, aborts, warehouse_id.clone(), false);
                load_expiry_alerts(
                    session_sv,
                    signals,
                    aborts,
                    warehouse_id,
                    on_alerts_count_change,
                );
            }
            Err(err) => {
                let _ = signals.checkout.try_update(|ck| {
                    ck.busy = false;
                    ck.error = Some(err.user_message());
                });
            }
        }
    });
}

fn handle_barcode_lookup(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: PosSignals,
    aborts: PosAbortHandles,
    role: UserRole,
    warehouse_id: String,
    code: String,
) {
    let sig = next_abort_signal(aborts.barcode);
    let client = session_sv.get_value().api_client();
    spawn_client_task(async move {
        match client
            .get_product_by_barcode(&code, Some(warehouse_id.as_str()), sig)
            .await
        {
            Ok(product) => {
                add_product_to_cart(signals, role, &product, "Ajouté par scan");
                let _ = signals.catalog.try_update(|c| c.search_query.clear());
                load_products_page(session_sv, signals, aborts, warehouse_id, false);
            }
            Err(ApiClientError::Aborted) => {}
            Err(err) => signals.set_feedback(Some(err.user_message())),
        }
    });
}

#[component]
fn PosWarehouseBanner(
    resolved: WarehouseDto,
    all_warehouses: Signal<Vec<WarehouseDto>>,
    active_warehouse: Signal<String>,
    signals: PosSignals,
) -> impl IntoView {
    let show_local =
        move || active_warehouse.get().trim() == "all" && all_warehouses.get().len() > 1;
    let current_id = resolved.id.to_string();

    view! {
        <div class="pos-warehouse-bar" data-testid="pos-warehouse-bar">
            <div class="pos-warehouse-label">
                <Icon kind=IconKind::Warehouse size=Size::Sm />
                <span>"Point de vente : "<strong>{resolved.name}</strong></span>
            </div>
            {move || show_local().then(|| {
                let list = all_warehouses.get();
                let selected_id = current_id.clone();
                view! {
                    <select
                        class="ui-select pos-warehouse-select"
                        aria-label="Choisir le point de vente de la caisse"
                        prop:value=selected_id
                        on:change=move |ev| {
                            let val = event_target_value(&ev);
                            signals.checkout.update(|ck| {
                                ck.local_warehouse_override = Some(val);
                                ck.idempotency_key = None;
                            });
                            signals.cart.set(Vec::new());
                            signals.set_feedback(Some(String::from("Dépôt changé — ticket réinitialisé.")));
                        }
                    >
                        {list.into_iter().map(|wh| {
                            let id = wh.id.to_string();
                            view! { <option value=id>{wh.name}</option> }
                        }).collect_view()}
                    </select>
                }
            })}
        </div>
    }
}

#[component]
fn PosCategoryStrip(
    signals: PosSignals,
    on_select_category: Callback<Option<String>>,
) -> impl IntoView {
    view! {
        <div class="pos-cat-strip-wrap">
            <div class="pos-cat-strip" role="group" aria-label="Catégories produits">
                <button
                    type="button"
                    data-testid="pos-cat-all"
                    class=move || if signals.catalog.get().selected_category_id.is_none() {
                        "pos-cat-btn is-active"
                    } else {
                        "pos-cat-btn"
                    }
                    on:click=move |_| on_select_category.run(None)
                >
                    "Tous"
                </button>
                {move || signals.categories.get().into_iter().map(|(cat_id, name)| {
                    let cmp_id = cat_id.clone();
                    view! {
                        <button
                            type="button"
                            class=move || if signals.catalog.get().selected_category_id.as_deref() == Some(cmp_id.as_str()) {
                                "pos-cat-btn is-active"
                            } else {
                                "pos-cat-btn"
                            }
                            on:click=move |_| on_select_category.run(Some(cat_id.clone()))
                        >
                            {name}
                        </button>
                    }
                }).collect_view()}
            </div>
        </div>
    }
}

fn render_product_tile(
    product: ProductDto,
    qty_in_cart: Option<i64>,
    expiry_badge: Option<String>,
    signals: PosSignals,
    role: UserRole,
) -> AnyView {
    let prod_id = product.id;
    let is_oos = product.stock_status == "out_of_stock" || product.stock_quantity_millis <= 0;
    let stock_label = format_stock_badge_label(&product);
    let price_txt = readable_amount(product.sale_price_centimes);
    let is_low = product.stock_status == "low";
    let prod_for_click = product.clone();
    let cls = if qty_in_cart.is_some() {
        "pos-sku-tile is-in-cart"
    } else {
        "pos-sku-tile"
    };

    let badge_view = if is_oos {
        view! { <StatusPill tone=Tone::Danger label="Rupture" /> }.into_any()
    } else if let Some(exp) = expiry_badge {
        view! { <StatusPill tone=Tone::Warning label=exp /> }.into_any()
    } else if is_low {
        view! { <StatusPill tone=Tone::Warning label=stock_label /> }.into_any()
    } else {
        view! { <span class="pos-sku-stock tnum">{stock_label}</span> }.into_any()
    };

    view! {
        <button
            type="button"
            class=cls
            disabled=is_oos
            data-testid="pos-sku-tile"
            data-product-id=prod_id.to_string()
            data-barcode=product.barcode.unwrap_or_default()
            on:click=move |_| add_product_to_cart(signals, role, &prod_for_click, "Ajouté")
        >
            <div class="pos-sku-head">
                <span class="pos-sku-name">{product.name}</span>
                {qty_in_cart.map(|qty| view! {
                    <span class="pos-sku-qty-pill tnum" data-testid="pos-sku-qty-pill">
                        {format!("× {}", format_quantity_millis_fr(qty, NARROW_NO_BREAK_SPACE))}
                    </span>
                })}
            </div>
            <div class="pos-sku-foot">
                <span class="ui-ledger-amount pos-sku-price">
                    <span>{price_txt}</span>
                    <span class="ui-currency-unit">"FCFA"</span>
                </span>
                {badge_view}
            </div>
        </button>
    }
    .into_any()
}

fn render_cart_line_row(line: &PosCartLine, role: UserRole, signals: PosSignals) -> AnyView {
    let prod_id = line.product_id;
    let amounts = compute_line_amounts(
        line.unit_price_centimes,
        line.quantity_millis,
        line.discount_bps,
    );
    let unit_fr = unit_label_fr(&line.unit);
    let presets = discount_presets_for_role(role);
    let max_disc = max_discount_bps_for_role(role);
    let at_cap =
        line.quantity_millis.saturating_add(line.step_millis()) > line.available_stock_millis;

    view! {
        <li class="pos-cart-line" data-testid="pos-cart-line">
            <div class="pos-cart-line-top">
                <div class="pos-cart-line-meta">
                    <span class="pos-cart-line-name">{line.name.clone()}</span>
                    <span class="pos-cart-line-unit tnum">
                        {format!("{} / {unit_fr}", format_fcfa_readable(line.unit_price_centimes))}
                    </span>
                </div>
                <strong class="pos-cart-line-total tnum">{format_fcfa_readable(amounts.net_centimes)}</strong>
            </div>

            <div class="pos-cart-line-controls">
                <div class="pos-stepper" role="group" aria-label=format!("Quantité {}", line.name)>
                    <button
                        type="button"
                        class="pos-stepper-btn"
                        data-testid="pos-qty-dec"
                        aria-label=format!("Diminuer {}", line.name)
                        on:click=move |_| step_cart_line(signals, prod_id, -1)
                    >
                        "−"
                    </button>
                    <span class="pos-stepper-qty tnum" data-testid="pos-line-qty">
                        {format_quantity_millis_fr(line.quantity_millis, NARROW_NO_BREAK_SPACE)}
                    </span>
                    <button
                        type="button"
                        class="pos-stepper-btn"
                        data-testid="pos-qty-inc"
                        aria-label=format!("Augmenter {}", line.name)
                        disabled=at_cap
                        on:click=move |_| step_cart_line(signals, prod_id, 1)
                    >
                        "+"
                    </button>
                </div>

                <div class="pos-cart-line-right">
                    <select
                        class="ui-select pos-discount-select"
                        aria-label=format!("Remise sur {}", line.name)
                        data-testid="pos-line-discount"
                        prop:value=line.discount_bps.to_string()
                        on:change=move |ev| {
                            let bps = event_target_value(&ev)
                                .parse::<i16>()
                                .unwrap_or(0)
                                .clamp(0, max_disc);
                            let _ = signals.cart.try_update(|lines| {
                                if let Some(item) = lines.iter_mut().find(|l| l.product_id == prod_id) {
                                    item.discount_bps = bps;
                                }
                            });
                            signals.invalidate_idempotency();
                        }
                    >
                        {presets.iter().map(|(bps, label)| {
                            view! { <option value=bps.to_string()>{*label}</option> }
                        }).collect_view()}
                    </select>

                    <button
                        type="button"
                        class="pos-cart-remove-btn"
                        data-testid="pos-line-remove"
                        aria-label=format!("Retirer {}", line.name)
                        on:click=move |_| {
                            let _ = signals.cart.try_update(|lines| lines.retain(|l| l.product_id != prod_id));
                            signals.invalidate_idempotency();
                        }
                    >
                        <Icon kind=IconKind::Close size=Size::Sm />
                    </button>
                </div>
            </div>
        </li>
    }
    .into_any()
}

#[component]
fn PosCartPanel(signals: PosSignals, role: UserRole) -> impl IntoView {
    view! {
        <section
            id="panel-cart"
            data-testid="pos-cart-panel"
            class=move || if signals.mobile_tab.get() == PosMobileTab::Cart {
                "pos-cart-col is-shown-mobile"
            } else {
                "pos-cart-col"
            }
            aria-label="Ticket en cours"
        >
            <SurfacePanel aria_label="Ticket en cours">
                <div class="pos-cart-head">
                    <h2 class="pos-cart-title">"Ticket en cours"</h2>
                    <Button
                        variant=ButtonVariant::Ghost
                        size=Size::Sm
                        test_id="pos-clear-cart"
                        disabled=Signal::derive(move || signals.cart.get().is_empty())
                        on_click=Callback::new(move |_| {
                            signals.cart.set(Vec::new());
                            signals.invalidate_idempotency();
                            signals.set_feedback(Some(String::from("Ticket vidé.")));
                        })
                    >
                        "Vider"
                    </Button>
                </div>

                {move || {
                    let lines = signals.cart.get();
                    if lines.is_empty() {
                        return view! {
                            <div class="pos-cart-empty" data-testid="pos-cart-empty">
                                "Ticket vide — touchez un article ou scannez un code-barres."
                            </div>
                        }
                        .into_any();
                    }
                    let totals = compute_cart_totals(&lines);
                    let total_label = format!("Encaisser {}", format_fcfa_readable(totals.net_centimes));
                    view! {
                        <div>
                            <ul class="pos-cart-items" id="cart-items">
                                {lines.into_iter().map(|line| render_cart_line_row(&line, role, signals)).collect_view()}
                            </ul>
                            <div class="pos-cart-foot">
                                {(totals.discount_centimes > 0).then(|| view! {
                                    <div class="pos-cart-discount-row tnum" data-testid="pos-cart-discount">
                                        <span>"Remises appliquées"</span>
                                        <span>{format!("-{}", format_fcfa_readable(totals.discount_centimes))}</span>
                                    </div>
                                })}
                                <div class="pos-cart-total-row">
                                    <span class="pos-cart-total-label">"Total à encaisser"</span>
                                    <div class="ui-ledger-amount pos-cart-total-value" data-testid="pos-cart-total">
                                        <span class="ui-ledger-number">{readable_amount(totals.net_centimes)}</span>
                                        <span class="ui-currency-unit">"FCFA"</span>
                                    </div>
                                </div>
                                <Button
                                    variant=ButtonVariant::Accent
                                    size=Size::Lg
                                    block=true
                                    test_id="pos-open-checkout"
                                    on_click=Callback::new(move |_| initialize_checkout_modal(signals))
                                >
                                    {total_label}
                                </Button>
                            </div>
                        </div>
                    }
                    .into_any()
                }}
            </SurfacePanel>
        </section>
    }
}

fn render_checkout_confirm(
    sale: &SaleDto,
    signals: PosSignals,
    role: UserRole,
    wh_display: &str,
    change: Option<i64>,
) -> AnyView {
    let pay = PosPaymentMethod::from_api_str(&sale.payment_method);
    let show_cump_warn = matches!(role, UserRole::Admin | UserRole::StockManager)
        && sale
            .lines
            .iter()
            .any(|l| l.below_cump_warning == Some(true));
    let total_str = readable_amount(sale.total_centimes);
    let receipt_line = format!("{wh_display} · {}", sale.receipt_number);

    view! {
        <div class="pos-confirm-box" data-testid="pos-confirm-box">
            <div class="pos-confirm-icon" aria-hidden="true">
                <Icon kind=IconKind::Check size=Size::Lg />
            </div>
            <div>
                <h3 class="pos-confirm-title" data-testid="pos-confirm-title">
                    {pay.confirmation_title()}
                </h3>
                <div class="ui-ledger-amount pos-sheet-amount-value" data-testid="pos-confirm-total">
                    <span class="ui-ledger-number">{total_str}</span>
                    <span class="ui-currency-unit">"FCFA"</span>
                </div>
            </div>
            <div class="pos-confirm-details tnum">
                <div class="pos-confirm-line">
                    <span>"Mode enregistré"</span>
                    <strong data-testid="pos-confirm-method">{pay.label_fr()}</strong>
                </div>
                {change.filter(|c| *c > 0).map(|ch| view! {
                    <div class="pos-confirm-line">
                        <span>"Monnaie rendue"</span>
                        <strong data-testid="pos-confirm-change">{format_fcfa_readable(ch.saturating_mul(100))}</strong>
                    </div>
                })}
                <div class="pos-confirm-line">
                    <span>"Ticket"</span>
                    <strong data-testid="pos-confirm-receipt">{receipt_line}</strong>
                </div>
            </div>
            {show_cump_warn.then(|| view! {
                <AlertBanner
                    tone=Tone::Warning
                    message="Vente enregistrée sous le CUMP sur au moins une ligne."
                />
            })}
            <Button
                variant=ButtonVariant::Primary
                size=Size::Lg
                block=true
                test_id="pos-new-sale"
                on_click=Callback::new(move |_| {
                    signals.cart.set(Vec::new());
                    signals.checkout.update(|ck| {
                        ck.confirmed_sale = None;
                        ck.idempotency_key = None;
                    });
                    signals.set_feedback(None);
                    signals.checkout_open.set(false);
                })
            >
                "Nouvelle vente"
            </Button>
        </div>
    }
    .into_any()
}

fn render_cash_tender_box(
    ck: &PosCheckoutState,
    total_fcfa: i64,
    change_now: i64,
    cash_insufficient: bool,
    signals: PosSignals,
) -> AnyView {
    let exact_sel = ck.cash_exact;
    let tendered_str = ck.cash_tendered_input.clone();
    let presets = suggest_cash_presets_fcfa(total_fcfa);
    view! {
        <div class="pos-tender-box" id="cash-box" data-testid="pos-cash-box">
            <span class="ui-label">"Somme remise par le client"</span>
            <div class="pos-tender-presets">
                <button
                    type="button"
                    class=if exact_sel { "pos-tender-chip is-selected tnum" } else { "pos-tender-chip tnum" }
                    on:click=move |_| {
                        signals.checkout.update(|s| {
                            s.cash_exact = true;
                            s.cash_tendered_input = total_fcfa.to_string();
                        });
                    }
                >
                    "Exact"
                </button>
                {presets.into_iter().map(|amt| {
                    let is_sel = !exact_sel && tendered_str.trim().parse::<i64>().ok() == Some(amt);
                    view! {
                        <button
                            type="button"
                            class=if is_sel { "pos-tender-chip is-selected tnum" } else { "pos-tender-chip tnum" }
                            on:click=move |_| {
                                signals.checkout.update(|s| {
                                    s.cash_exact = false;
                                    s.cash_tendered_input = amt.to_string();
                                });
                            }
                        >
                            {readable_amount(amt.saturating_mul(100))}
                        </button>
                    }
                }).collect_view()}
            </div>
            <input
                type="number"
                min="0"
                step="50"
                class="ui-input tnum"
                data-testid="pos-cash-input"
                aria-label="Somme remise en FCFA"
                prop:value=tendered_str
                on:input=move |ev| {
                    let v = event_target_value(&ev);
                    signals.checkout.update(|s| {
                        s.cash_exact = false;
                        s.cash_tendered_input = v;
                    });
                }
            />
            <div class="pos-change-row tnum">
                <span>"Monnaie à rendre"</span>
                <strong data-testid="pos-change-due">
                    {if cash_insufficient {
                        String::from("Montant insuffisant")
                    } else {
                        format_fcfa_readable(change_now.saturating_mul(100))
                    }}
                </strong>
            </div>
        </div>
    }
    .into_any()
}

fn render_checkout_form(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: PosSignals,
    aborts: PosAbortHandles,
    role: UserRole,
    effective_warehouse: Signal<Option<WarehouseDto>>,
    on_alerts_count_change: Callback<u32>,
) -> AnyView {
    let ck = signals.checkout.get();
    let totals = compute_cart_totals(&signals.cart.get());
    let total_fcfa = round_centimes_to_fcfa(totals.net_centimes);
    let tendered_now = resolve_tendered_fcfa(&ck, total_fcfa);
    let change_now = compute_change_due_fcfa(totals.net_centimes, tendered_now);
    let cash_insufficient =
        ck.payment_method == PosPaymentMethod::Cash && tendered_now < total_fcfa;
    let cash_box = (ck.payment_method == PosPaymentMethod::Cash)
        .then(|| render_cash_tender_box(&ck, total_fcfa, change_now, cash_insufficient, signals));

    view! {
        <div class="pos-checkout-body" data-testid="pos-checkout-step">
            <div class="pos-sheet-amount-box">
                <div class="pos-sheet-amount-label">"Montant à régler"</div>
                <div class="ui-ledger-amount pos-sheet-amount-value" data-testid="pos-sheet-total">
                    <span class="ui-ledger-number">{readable_amount(totals.net_centimes)}</span>
                    <span class="ui-currency-unit">"FCFA"</span>
                </div>
            </div>

            <div class="pos-sheet-section">
                <span class="ui-label">"Moyen de paiement"</span>
                <div class="pos-pay-grid" role="group" aria-label="Choisir le moyen de paiement">
                    {PosPaymentMethod::ALL.into_iter().map(|pm| {
                        let sel = ck.payment_method == pm;
                        view! {
                            <button
                                type="button"
                                class=if sel { "pos-pay-option is-selected" } else { "pos-pay-option" }
                                aria-pressed=if sel { "true" } else { "false" }
                                data-pay=pm.as_api_str()
                                on:click=move |_| {
                                    signals.checkout.update(|s| {
                                        s.payment_method = pm;
                                        s.error = None;
                                    });
                                }
                            >
                                {pm.label_fr()}
                            </button>
                        }
                    }).collect_view()}
                </div>
            </div>

            {cash_box}

            {ck.payment_method.requires_recorded_note().then(|| view! {
                <div class="pos-recorded-note" id="recorded-pay-note" data-testid="pos-recorded-pay-note">
                    "Mode enregistré en caisse uniquement : vérifiez la réception sur le téléphone boutique avant de valider (aucun appel passerelle)."
                </div>
            })}

            {ck.error.map(|err| view! {
                <AlertBanner tone=Tone::Danger message=err />
            })}

            <Button
                variant=ButtonVariant::Accent
                size=Size::Lg
                block=true
                loading=Signal::derive(move || signals.checkout.get().busy)
                disabled=Signal::stored(cash_insufficient)
                test_id="pos-confirm-pay"
                on_click=Callback::new(move |_| {
                    if let Some(wh) = effective_warehouse.get_untracked() {
                        submit_sale(
                            session_sv,
                            signals,
                            aborts,
                            role,
                            wh.id.to_string(),
                            on_alerts_count_change,
                        );
                    }
                })
            >
                {format!("Enregistrer {}", format_fcfa_readable(totals.net_centimes))}
            </Button>
        </div>
    }
    .into_any()
}

#[component]
fn PosCheckoutDialog(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: PosSignals,
    aborts: PosAbortHandles,
    role: UserRole,
    effective_warehouse: Signal<Option<WarehouseDto>>,
    on_alerts_count_change: Callback<u32>,
) -> impl IntoView {
    let title = Signal::derive(move || {
        if signals.checkout.get().confirmed_sale.is_some() {
            String::from("Confirmation de vente")
        } else {
            String::from("Encaissement")
        }
    });

    view! {
        <Dialog
            open=signals.checkout_open.read_only()
            title=title
            size=DialogSize::Sm
            on_close=Callback::new(move |()| {
                let ck = signals.checkout.get_untracked();
                if !ck.busy {
                    if ck.confirmed_sale.is_some() {
                        signals.cart.set(Vec::new());
                        signals.checkout.update(|s| s.confirmed_sale = None);
                    }
                    signals.checkout_open.set(false);
                }
            })
        >
            {move || {
                let ck = signals.checkout.get();
                if let Some(ref sale) = ck.confirmed_sale {
                    let wh_name = effective_warehouse
                        .get()
                        .map_or_else(|| String::from("Dépôt"), |w| w.name);
                    render_checkout_confirm(
                        sale,
                        signals,
                        role,
                        &wh_name,
                        ck.confirmed_change_fcfa,
                    )
                } else {
                    render_checkout_form(
                        session_sv,
                        signals,
                        aborts,
                        role,
                        effective_warehouse,
                        on_alerts_count_change,
                    )
                }
            }}
        </Dialog>
    }
}

#[component]
fn PosMobileTabs(signals: PosSignals) -> impl IntoView {
    view! {
        <div class="pos-tabs-mobile" role="tablist" aria-label="Basculer entre articles et ticket">
            <button
                type="button"
                role="tab"
                data-testid="pos-mobile-tab-catalog"
                class=move || if signals.mobile_tab.get() == PosMobileTab::Catalog {
                    "pos-tab-btn is-active"
                } else {
                    "pos-tab-btn"
                }
                aria-selected=move || if signals.mobile_tab.get() == PosMobileTab::Catalog { "true" } else { "false" }
                on:click=move |_| signals.mobile_tab.set(PosMobileTab::Catalog)
            >
                "Articles"
            </button>
            <button
                type="button"
                role="tab"
                data-testid="pos-mobile-tab-cart"
                class=move || if signals.mobile_tab.get() == PosMobileTab::Cart {
                    "pos-tab-btn is-active tnum"
                } else {
                    "pos-tab-btn tnum"
                }
                aria-selected=move || if signals.mobile_tab.get() == PosMobileTab::Cart { "true" } else { "false" }
                on:click=move |_| signals.mobile_tab.set(PosMobileTab::Cart)
            >
                {move || {
                    let lines = signals.cart.get();
                    let tot = compute_cart_totals(&lines);
                    format!("Ticket ({}) · {}", lines.len(), readable_amount(tot.net_centimes))
                }}
            </button>
        </div>
    }
}

#[component]
fn PosCatalogPanel(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: PosSignals,
    aborts: PosAbortHandles,
    role: UserRole,
    effective_warehouse: Signal<Option<WarehouseDto>>,
    on_select_category: Callback<Option<String>>,
    on_search_input: Callback<String>,
    on_search_submit: Callback<leptos::ev::SubmitEvent>,
) -> impl IntoView {
    view! {
        <section
            id="panel-cat"
            class=move || if signals.mobile_tab.get() == PosMobileTab::Cart {
                "pos-catalog-col is-hidden-mobile"
            } else {
                "pos-catalog-col"
            }
            aria-label="Rayons et recherche produits"
        >
            <form class="pos-search-bar" role="search" on:submit=move |ev| on_search_submit.run(ev)>
                <span class="pos-search-icon" aria-hidden="true">
                    <Icon kind=IconKind::Search size=Size::Md />
                </span>
                <input
                    id="pos-search"
                    data-testid="pos-search"
                    class="ui-input pos-search-input"
                    type="search"
                    autocomplete="off"
                    placeholder="Chercher un article ou scanner un code-barres (Entrée)..."
                    aria-label="Chercher un article ou scanner un code-barres"
                    prop:value=move || signals.catalog.get().search_query
                    on:input=move |ev| on_search_input.run(event_target_value(&ev))
                />
            </form>

            <PosCategoryStrip
                signals=signals
                on_select_category=on_select_category
            />

            {move || signals.catalog.get().feedback.map(|msg| view! {
                <div
                    id="pos-feedback"
                    class="pos-feedback-toast"
                    role="status"
                    aria-live="polite"
                    data-testid="pos-feedback"
                >
                    {msg}
                </div>
            })}

            {move || {
                let cat = signals.catalog.get();
                if let Some(err) = cat.error {
                    return view! {
                        <div class="pos-error-box">
                            <AlertBanner tone=Tone::Danger message=err />
                            <Button
                                variant=ButtonVariant::Secondary
                                size=Size::Sm
                                on_click=Callback::new(move |_| {
                                    if let Some(wh) = effective_warehouse.get_untracked() {
                                        load_products_page(session_sv, signals, aborts, wh.id.to_string(), false);
                                    }
                                })
                            >
                                "Réessayer"
                            </Button>
                        </div>
                    }
                    .into_any();
                }
                if cat.loading {
                    return view! { <Skeleton kind=SkeletonKind::Card /> }.into_any();
                }
                if cat.products.is_empty() {
                    return view! {
                        <SurfacePanel aria_label="Aucun produit">
                            <EmptyState
                                illustration=EmptyIllustration::SearchEmpty
                                title="Aucun article correspondant"
                                description="Modifiez votre recherche ou sélectionnez la catégorie « Tous »."
                                compact=true
                            />
                        </SurfacePanel>
                    }
                    .into_any();
                }
                let cart_lines = signals.cart.get();
                let badges = cat.expiry_badges;
                view! {
                    <div class="pos-catalog-body">
                        <div class="pos-catalog-grid" id="catalog-grid">
                            {cat.products.into_iter().map(|prod| {
                                let qty = cart_lines.iter().find(|l| l.product_id == prod.id).map(|l| l.quantity_millis);
                                let exp = badges.iter().find(|(id, _)| *id == prod.id).map(|(_, msg)| msg.clone());
                                render_product_tile(prod, qty, exp, signals, role)
                            }).collect_view()}
                        </div>
                        {cat.has_more.then(|| view! {
                            <div class="pos-load-more">
                                <Button
                                    variant=ButtonVariant::Secondary
                                    size=Size::Md
                                    loading=Signal::derive(move || signals.catalog.get().loading_more)
                                    on_click=Callback::new(move |_| {
                                        if let Some(wh) = effective_warehouse.get_untracked() {
                                            load_products_page(session_sv, signals, aborts, wh.id.to_string(), true);
                                        }
                                    })
                                >
                                    "Charger plus d'articles"
                                </Button>
                            </div>
                        })}
                    </div>
                }
                .into_any()
            }}
        </section>
    }
}

#[component]
fn PosMobileDock(signals: PosSignals) -> impl IntoView {
    view! {
        {move || {
            let lines = signals.cart.get();
            let show_dock = signals.mobile_tab.get() == PosMobileTab::Catalog
                && !lines.is_empty()
                && !signals.checkout_open.get();
            show_dock.then(|| {
                let totals = compute_cart_totals(&lines);
                view! {
                    <div class="pos-mobile-dock" id="mobile-dock" data-testid="pos-mobile-dock">
                        <div class="pos-dock-summary">
                            <span class="pos-dock-count tnum">{format_cart_summary_count(&lines)}</span>
                            <div class="ui-ledger-amount pos-dock-amount">
                                <span class="ui-ledger-number">{readable_amount(totals.net_centimes)}</span>
                                <span class="ui-currency-unit">"FCFA"</span>
                            </div>
                        </div>
                        <Button
                            variant=ButtonVariant::Accent
                            size=Size::Md
                            test_id="pos-dock-checkout-btn"
                            on_click=Callback::new(move |_| initialize_checkout_modal(signals))
                        >
                            "Encaisser"
                        </Button>
                    </div>
                }
            })
        }}
    }
}

fn setup_pos_effects(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: PosSignals,
    aborts: PosAbortHandles,
    effective_warehouse: Signal<Option<WarehouseDto>>,
    on_alerts_count_change: Callback<u32>,
) {
    let dock_ctx = use_mobile_dock();
    let loaded_warehouse: RwSignal<Option<String>> = RwSignal::new(None);

    Effect::new(move || {
        let Some(wh_id) = effective_warehouse.get().map(|w| w.id.to_string()) else {
            return;
        };
        if loaded_warehouse
            .get_untracked()
            .as_deref()
            .is_some_and(|p| p != wh_id.as_str())
        {
            signals.cart.set(Vec::new());
            signals.invalidate_idempotency();
        }
        loaded_warehouse.set(Some(wh_id.clone()));
        signals.catalog.update(|c| {
            c.search_query.clear();
            c.selected_category_id = None;
        });
        load_products_page(session_sv, signals, aborts, wh_id.clone(), false);
        load_expiry_alerts(session_sv, signals, aborts, wh_id, on_alerts_count_change);
    });

    Effect::new(move || {
        let hide_app_bottom =
            signals.mobile_tab.get() == PosMobileTab::Cart || signals.checkout_open.get();
        if let Some(ctx) = dock_ctx {
            ctx.set_hidden(hide_app_bottom);
        }
    });

    on_cleanup(move || {
        aborts.abort_all();
        if let Some(ctx) = dock_ctx {
            ctx.set_hidden(false);
        }
    });
}

struct PosSearchCallbacks {
    select_category: Callback<Option<String>>,
    search_input: Callback<String>,
    search_submit: Callback<leptos::ev::SubmitEvent>,
}

fn build_pos_callbacks(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: PosSignals,
    aborts: PosAbortHandles,
    role: UserRole,
    effective_warehouse: Signal<Option<WarehouseDto>>,
) -> PosSearchCallbacks {
    let toast = use_toast();

    let select_category = Callback::new(move |cat_id: Option<String>| {
        signals.catalog.update(|c| c.selected_category_id = cat_id);
        if let Some(wh) = effective_warehouse.get_untracked() {
            load_products_page(session_sv, signals, aborts, wh.id.to_string(), false);
        }
    });

    let search_input = Callback::new(move |val: String| {
        signals.catalog.update(|c| c.search_query = val);
        let next_seq = signals.search_seq.get_untracked().wrapping_add(1);
        signals.search_seq.set(next_seq);
        let Some(wh) = effective_warehouse.get_untracked() else {
            return;
        };
        let wh_id = wh.id.to_string();
        spawn_client_task(async move {
            #[cfg(target_arch = "wasm32")]
            gloo_timers::future::TimeoutFuture::new(220).await;
            if signals.search_seq.try_get_untracked() == Some(next_seq) {
                load_products_page(session_sv, signals, aborts, wh_id, false);
            }
        });
    });

    let search_submit = Callback::new(move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let trimmed = signals
            .catalog
            .get_untracked()
            .search_query
            .trim()
            .to_owned();
        let Some(wh) = effective_warehouse.get_untracked() else {
            if let Some(t) = toast {
                t.warning("Aucun dépôt affecté.");
            }
            return;
        };
        let wh_id = wh.id.to_string();
        let next_seq = signals.search_seq.get_untracked().wrapping_add(1);
        signals.search_seq.set(next_seq);
        if looks_like_barcode_query(&trimmed) {
            handle_barcode_lookup(session_sv, signals, aborts, role, wh_id, trimmed);
        } else {
            load_products_page(session_sv, signals, aborts, wh_id, false);
        }
    });

    PosSearchCallbacks {
        select_category,
        search_input,
        search_submit,
    }
}

/// Écran principal Caisse comptoir (`/pos`).
#[component]
pub fn PosPage(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    role: UserRole,
    #[prop(into)] warehouses: Signal<Vec<WarehouseDto>>,
    #[prop(into)] warehouses_loading: Signal<bool>,
    #[prop(into)] active_warehouse: Signal<String>,
    on_alerts_count_change: Callback<u32>,
) -> impl IntoView {
    let signals = PosSignals::new();
    let aborts = PosAbortHandles::new();

    load_categories_once(session_sv, signals);

    let effective_warehouse = Signal::derive(move || {
        let whs = warehouses.get();
        let top = active_warehouse.get();
        let preferred = if top.trim() == "all" {
            signals
                .checkout
                .get()
                .local_warehouse_override
                .unwrap_or_else(|| String::from("all"))
        } else {
            top
        };
        resolve_pos_warehouse(&preferred, &whs)
    });

    setup_pos_effects(
        session_sv,
        signals,
        aborts,
        effective_warehouse,
        on_alerts_count_change,
    );
    let cbs = build_pos_callbacks(session_sv, signals, aborts, role, effective_warehouse);

    view! {
        <div class="pos-page-root" data-testid="pos-page">
            <h1 class="ui-sr-only">
                {move || {
                    let wh_name = effective_warehouse.get().map_or_else(|| String::from("Dépôt"), |w| w.name);
                    format!("Caisse comptoir · {wh_name}")
                }}
            </h1>

            {move || {
                if warehouses_loading.get() && effective_warehouse.get().is_none() {
                    return view! { <Skeleton kind=SkeletonKind::Card /> }.into_any();
                }
                let Some(resolved) = effective_warehouse.get() else {
                    return view! {
                        <SurfacePanel aria_label="Caisse comptoir indisponible">
                            <EmptyState
                                illustration=EmptyIllustration::Forbidden
                                title="Aucun dépôt affecté à votre compte"
                                description="Contactez un administrateur pour rattacher votre compte à un dépôt avant d'encaisser."
                            />
                        </SurfacePanel>
                    }
                    .into_any();
                };

                view! {
                    <div class="pos-page-stack">
                        <PosWarehouseBanner
                            resolved=resolved
                            all_warehouses=warehouses
                            active_warehouse=active_warehouse
                            signals=signals
                        />
                        <PosMobileTabs signals=signals />
                        <div class="pos-workspace">
                            <PosCatalogPanel
                                session_sv=session_sv
                                signals=signals
                                aborts=aborts
                                role=role
                                effective_warehouse=effective_warehouse
                                on_select_category=cbs.select_category
                                on_search_input=cbs.search_input
                                on_search_submit=cbs.search_submit
                            />
                            <PosCartPanel signals=signals role=role />
                        </div>
                        <PosMobileDock signals=signals />
                        <PosCheckoutDialog
                            session_sv=session_sv
                            signals=signals
                            aborts=aborts
                            role=role
                            effective_warehouse=effective_warehouse
                            on_alerts_count_change=on_alerts_count_change
                        />
                    </div>
                }
                .into_any()
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_warehouse(id: Uuid, code: &str, name: &str, wh_type: &str) -> WarehouseDto {
        WarehouseDto {
            id,
            code: code.to_owned(),
            name: name.to_owned(),
            warehouse_type: wh_type.to_owned(),
            address: None,
            is_active: true,
        }
    }

    #[test]
    fn computes_sale_line_and_cart_totals_matching_domain_rg01_without_floats() {
        let s = NARROW_NO_BREAK_SPACE;
        let line1 = compute_line_amounts(465_000, 2_000, 0);
        assert_eq!(line1.gross_centimes, 930_000);
        assert_eq!(line1.discount_centimes, 0);
        assert_eq!(line1.net_centimes, 930_000);

        let line2 = compute_line_amounts(527_500, 1_000, 500);
        assert_eq!(line2.gross_centimes, 527_500);
        assert_eq!(line2.discount_centimes, 26_375);
        assert_eq!(line2.net_centimes, 501_125);

        let cart = vec![
            PosCartLine {
                product_id: Uuid::nil(),
                name: String::from("Ciment"),
                unit: String::from("bag"),
                unit_price_centimes: 465_000,
                allow_fractional: false,
                available_stock_millis: 20_000,
                quantity_millis: 2_000,
                discount_bps: 0,
            },
            PosCartLine {
                product_id: Uuid::nil(),
                name: String::from("Fer"),
                unit: String::from("unit"),
                unit_price_centimes: 527_500,
                allow_fractional: false,
                available_stock_millis: 10_000,
                quantity_millis: 1_000,
                discount_bps: 500,
            },
        ];
        let totals = compute_cart_totals(&cart);
        assert_eq!(totals.net_centimes, 1_431_125);
        assert_eq!(format_fcfa(totals.net_centimes), format!("14{s}311{s}FCFA"));
        assert_eq!(compute_change_due_fcfa(totals.net_centimes, 15_000), 689);
        assert_eq!(compute_change_due_fcfa(totals.net_centimes, 10_000), 0);
    }

    #[test]
    fn enforces_option_a_payment_labels_and_seller_discount_limit() {
        assert_eq!(PosPaymentMethod::ALL.len(), 3);
        assert_eq!(
            PosPaymentMethod::Wave.confirmation_title(),
            "Vente enregistrée · Wave"
        );
        assert!(!PosPaymentMethod::Cash.requires_recorded_note());
        assert!(PosPaymentMethod::Wave.requires_recorded_note());
        assert!(PosPaymentMethod::OrangeMoney.requires_recorded_note());

        assert_eq!(max_discount_bps_for_role(UserRole::Seller), 1_000);
        assert!(
            discount_presets_for_role(UserRole::Seller)
                .iter()
                .all(|(bps, _)| *bps <= 1_000)
        );
        assert!(
            discount_presets_for_role(UserRole::Admin)
                .iter()
                .any(|(bps, _)| *bps > 1_000)
        );
    }

    #[test]
    fn detects_barcodes_suggests_presets_and_resolves_warehouse_fail_closed() {
        assert!(looks_like_barcode_query("4006381333931"));
        assert!(looks_like_barcode_query(" 12345678 "));
        assert!(!looks_like_barcode_query("ciment"));
        assert!(!looks_like_barcode_query("12345"));

        assert_eq!(suggest_cash_presets_fcfa(14_311), vec![15_000, 20_000]);
        assert_eq!(suggest_cash_presets_fcfa(10_000), vec![15_000, 20_000]);

        let id1 = Uuid::from_u128(1);
        let id2 = Uuid::from_u128(2);
        let whs = vec![
            sample_warehouse(id1, "DEP-1", "Dépôt Annexe", "warehouse"),
            sample_warehouse(id2, "BTQ-1", "Boutique Centre", "main_store"),
        ];
        assert_eq!(resolve_pos_warehouse("all", &whs).map(|w| w.id), Some(id2));
        assert_eq!(
            resolve_pos_warehouse(&id1.to_string(), &whs).map(|w| w.id),
            Some(id1)
        );
        assert_eq!(resolve_pos_warehouse("all", &[]), None);
    }
}
