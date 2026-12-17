//! Tableau de bord décisionnel (`/`) — Lot **P16A**.
//!
//! Hiérarchie Variante A (`KpiCard` Hero dominant + secondaires, rail « À traiter maintenant »
//! prioritaire sur mobile pour le Gestionnaire uniquement, courbe `LineAreaChart` 7 j vs N-1,
//! 5 derniers mouvements `DataTable` avec onglets pour Admin/Gestionnaire).
//! Toutes les données proviennent exclusivement de l'API REST sans valeur mockée.

use crate::api::client::trigger_browser_download;
use crate::api::error::ApiClientError;
use crate::api::time::{
    current_dakar_timestamp, dakar_last_7_days_ranges, dakar_today_ymd, format_iso_utc_dakar,
    format_short_fr_date,
};
use crate::routes::{UserRole, should_prioritize_urgencies_on_mobile};
use crate::session::SessionManager;
use crate::spawn_client_task;
use leptos::prelude::*;
use std::collections::HashMap;
use sunustock_shared::{
    AlertDto, AnalyticsSummaryResponse, PurchaseOrderSummaryDto, SalesAnalyticsResponse,
    StockMovementDto, UserDto, WarehouseDto,
    money::{NARROW_NO_BREAK_SPACE, format_quantity_millis_fr},
};
use sunustock_ui::{
    AlertBanner, Button, ButtonVariant, ChartPoint, ChartSeries, ColumnAlign, DataTable,
    DeltaTrend, Dialog, DialogSize, EmptyIllustration, KpiCard, KpiDelta, KpiHierarchy, KpiValue,
    LineAreaChart, MoneyDisplay, Size, Skeleton, SkeletonKind, StatusPill, SurfacePanel, TabItem,
    TableColumn, TableDensity, TableState, Tabs, TabsStyle, Tone, UrgencyEmptyLine,
    format_fcfa_readable, use_toast,
};

#[derive(Debug, Clone, Default)]
struct DashboardLoadState {
    loading: bool,
    error: Option<String>,
}

#[derive(Clone, Copy)]
struct DashboardSignals {
    summary: RwSignal<Option<AnalyticsSummaryResponse>>,
    summary_state: RwSignal<DashboardLoadState>,
    current_sales: RwSignal<Option<SalesAnalyticsResponse>>,
    previous_sales: RwSignal<Option<SalesAnalyticsResponse>>,
    chart_state: RwSignal<DashboardLoadState>,
    alerts: RwSignal<Vec<AlertDto>>,
    pending_pos: RwSignal<Vec<PurchaseOrderSummaryDto>>,
    urgencies_state: RwSignal<DashboardLoadState>,
    movements: RwSignal<Vec<StockMovementDto>>,
    movements_state: RwSignal<DashboardLoadState>,
    acknowledging_id: RwSignal<Option<String>>,
    exporting_format: RwSignal<Option<&'static str>>,
}

impl DashboardSignals {
    fn new() -> Self {
        Self {
            summary: RwSignal::new(None),
            summary_state: RwSignal::new(DashboardLoadState::default()),
            current_sales: RwSignal::new(None),
            previous_sales: RwSignal::new(None),
            chart_state: RwSignal::new(DashboardLoadState::default()),
            alerts: RwSignal::new(Vec::new()),
            pending_pos: RwSignal::new(Vec::new()),
            urgencies_state: RwSignal::new(DashboardLoadState::default()),
            movements: RwSignal::new(Vec::new()),
            movements_state: RwSignal::new(DashboardLoadState::default()),
            acknowledging_id: RwSignal::new(None),
            exporting_format: RwSignal::new(None),
        }
    }
}

/// Indique si le rôle accède aux sections Gestionnaire/Admin (coûts, BC, mouvements, exports).
#[must_use]
pub const fn dashboard_fetches_manager_sections(role: UserRole) -> bool {
    matches!(role, UserRole::Admin | UserRole::StockManager)
}

/// Convertit la sélection `active_warehouse` en paramètre query (`None` pour `"all"`).
#[must_use]
pub fn filter_warehouse_param(active_warehouse: &str) -> Option<&str> {
    let trimmed = active_warehouse.trim();
    if trimmed.is_empty() || trimmed == "all" {
        None
    } else {
        Some(trimmed)
    }
}

/// Calcule le montant ligne en centimes pour l'affichage du journal (`i128` sans flottant).
#[must_use]
pub fn compute_movement_amount_centimes(movement: &StockMovementDto) -> Option<i64> {
    let unit = movement
        .unit_price_centimes
        .or(movement.unit_cost_centimes)?;
    let qty_abs = i128::from(movement.signed_quantity_millis.unsigned_abs());
    let prod = i128::from(unit) * qty_abs;
    let rounded = (prod + 500) / 1_000;
    i64::try_from(rounded).ok()
}

/// Libellé et tonalité d'un type de mouvement de stock.
#[must_use]
pub fn movement_type_presentation(raw: &str) -> (&'static str, Tone) {
    match raw {
        "sale" => ("Vente", Tone::Primary),
        "reception" => ("Réception", Tone::Success),
        "adjustment" => ("Ajustement", Tone::Info),
        "customer_return" => ("Retour client", Tone::Warning),
        "breakage" => ("Casse", Tone::Danger),
        "theft" => ("Vol", Tone::Danger),
        "transfer_in" => ("Transfert +", Tone::Info),
        "transfer_out" => ("Transfert -", Tone::Neutral),
        _ => ("Autre", Tone::Neutral),
    }
}

/// Libellé et tonalité d'un type d'alerte.
#[must_use]
pub fn alert_type_presentation(raw: &str) -> (&'static str, Tone) {
    match raw {
        "out_of_stock" => ("Rupture", Tone::Danger),
        "expired" => ("Lot expiré", Tone::Danger),
        "expiry_j7" => ("Péremption J-7", Tone::Warning),
        "low_stock" => ("Stock bas", Tone::Warning),
        "expiry_j30" => ("Péremption J-30", Tone::Info),
        _ => ("Alerte", Tone::Neutral),
    }
}

/// Transforme la réponse `/analytics/sales` en série `ChartSeries` pour `LineAreaChart`.
#[must_use]
pub fn sales_response_to_chart_series(name: &str, resp: &SalesAnalyticsResponse) -> ChartSeries {
    let points = resp
        .series
        .iter()
        .map(|pt| {
            let short = format_short_fr_date(&pt.label);
            let a11y_label = format!("{} ({} vente(s))", short, pt.sale_count);
            ChartPoint::new(short, a11y_label, pt.revenue_ttc_centimes)
        })
        .collect();
    ChartSeries::new(name, points)
}

fn bps_to_delta(bps: Option<i64>, comparison: &str) -> Option<KpiDelta> {
    let raw = bps?;
    let clamped = i32::try_from(raw.clamp(i64::from(i32::MIN), i64::from(i32::MAX))).unwrap_or(0);
    let trend = match clamped.cmp(&0) {
        std::cmp::Ordering::Greater => DeltaTrend::Up,
        std::cmp::Ordering::Less => DeltaTrend::Down,
        std::cmp::Ordering::Equal => DeltaTrend::Flat,
    };
    Some(KpiDelta::new(
        clamped,
        comparison,
        trend,
        Some(clamped >= 0),
    ))
}

fn format_stock_subtitle(summary: &AnalyticsSummaryResponse) -> String {
    let out_cnt = summary.out_of_stock_products_count.unwrap_or(0);
    let low_cnt = summary.low_stock_products_count.unwrap_or(0);
    let expired_val = summary.expired_stock_value_centimes.unwrap_or(0);
    if expired_val > 0 {
        format!(
            "Hors {expired} périmé(s) · {out_cnt} rupture(s), {low_cnt} bas",
            expired = format_fcfa_readable(expired_val)
        )
    } else {
        format!("Hors lots périmés (AN6) · {out_cnt} rupture(s), {low_cnt} bas")
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) type AbortSlot = StoredValue<Option<web_sys::AbortController>, LocalStorage>;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type AbortSlot = StoredValue<Option<()>, LocalStorage>;

#[cfg(target_arch = "wasm32")]
pub(crate) fn abort_and_replace_controller(
    slot: AbortSlot,
) -> Option<crate::api::client::CancelSignal> {
    if let Some(prev) = slot.try_with_value(Clone::clone).flatten() {
        prev.abort();
    }
    if let Ok(ctrl) = web_sys::AbortController::new() {
        let signal = ctrl.signal();
        slot.set_value(Some(ctrl));
        return Some(signal);
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn abort_and_replace_controller(
    _slot: AbortSlot,
) -> Option<crate::api::client::CancelSignal> {
    None
}

fn spawn_dashboard_loads(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: DashboardSignals,
    role: UserRole,
    warehouse_param: Option<String>,
    movement_tab: &str,
    signal: Option<crate::api::client::CancelSignal>,
    on_alerts_count_change: Callback<u32>,
) {
    let client = session_sv.with_value(SessionManager::api_client);
    let show_manager = dashboard_fetches_manager_sections(role);

    load_summary_block(
        client.clone(),
        signals,
        warehouse_param.clone(),
        signal.clone(),
    );
    load_chart_block(
        client.clone(),
        signals,
        warehouse_param.clone(),
        signal.clone(),
    );
    load_urgencies_block(
        client.clone(),
        signals,
        show_manager,
        warehouse_param.clone(),
        signal.clone(),
        on_alerts_count_change,
    );
    if show_manager {
        load_movements_block(
            client,
            signals,
            movement_tab.to_owned(),
            warehouse_param,
            signal,
        );
    } else {
        signals.movements.set(Vec::new());
        signals.movements_state.set(DashboardLoadState::default());
    }
}

fn load_summary_block(
    client: crate::api::client::ApiClient,
    signals: DashboardSignals,
    wh: Option<String>,
    sig: Option<crate::api::client::CancelSignal>,
) {
    signals.summary_state.set(DashboardLoadState {
        loading: true,
        error: None,
    });
    spawn_client_task(async move {
        match client.analytics_summary(wh.as_deref(), sig).await {
            Ok(data) => {
                let _ = signals.summary.try_update(|s| *s = Some(data));
                let _ = signals
                    .summary_state
                    .try_update(|s| *s = DashboardLoadState::default());
            }
            Err(ApiClientError::Aborted) => {}
            Err(err) => {
                let _ = signals.summary_state.try_update(|s| {
                    *s = DashboardLoadState {
                        loading: false,
                        error: Some(err.user_message()),
                    };
                });
            }
        }
    });
}

fn load_chart_block(
    client: crate::api::client::ApiClient,
    signals: DashboardSignals,
    wh: Option<String>,
    sig: Option<crate::api::client::CancelSignal>,
) {
    let today = dakar_today_ymd();
    let Some(ranges) = dakar_last_7_days_ranges(&today) else {
        return;
    };
    signals.chart_state.set(DashboardLoadState {
        loading: true,
        error: None,
    });
    spawn_client_task(async move {
        let cur_fut = client.analytics_sales(
            &ranges.current_from,
            &ranges.current_to,
            "daily",
            wh.as_deref(),
            sig.clone(),
        );
        let prev_fut = client.analytics_sales(
            &ranges.previous_from,
            &ranges.previous_to,
            "daily",
            wh.as_deref(),
            sig,
        );
        let (cur_res, prev_res) = futures_channel_join(cur_fut, prev_fut).await;
        match cur_res {
            Ok(cur) => {
                let _ = signals.current_sales.try_update(|s| *s = Some(cur));
                let _ = signals.previous_sales.try_update(|s| *s = prev_res.ok());
                let _ = signals
                    .chart_state
                    .try_update(|s| *s = DashboardLoadState::default());
            }
            Err(ApiClientError::Aborted) => {}
            Err(err) => {
                let _ = signals.chart_state.try_update(|s| {
                    *s = DashboardLoadState {
                        loading: false,
                        error: Some(err.user_message()),
                    };
                });
            }
        }
    });
}

async fn futures_channel_join<A, B, FA, FB>(fut_a: FA, fut_b: FB) -> (A, B)
where
    FA: std::future::Future<Output = A>,
    FB: std::future::Future<Output = B>,
{
    let a = fut_a.await;
    let b = fut_b.await;
    (a, b)
}

fn load_urgencies_block(
    client: crate::api::client::ApiClient,
    signals: DashboardSignals,
    show_manager: bool,
    wh: Option<String>,
    sig: Option<crate::api::client::CancelSignal>,
    on_alerts_count_change: Callback<u32>,
) {
    signals.urgencies_state.set(DashboardLoadState {
        loading: true,
        error: None,
    });
    spawn_client_task(async move {
        let alerts_res = client
            .list_alerts(Some("open"), None, wh.as_deref(), 10, sig.clone())
            .await;
        let po_res = if show_manager {
            Some(client.list_purchase_orders(Some("validated"), 5, sig).await)
        } else {
            None
        };

        match alerts_res {
            Ok(resp) => {
                let count = u32::try_from(resp.items.len()).unwrap_or(u32::MAX);
                if signals.alerts.try_update(|a| *a = resp.items).is_some() {
                    let _ = on_alerts_count_change.try_run(count);
                }
                if let Some(Ok(pos)) = po_res {
                    let filtered = match wh.as_deref() {
                        Some(target) => pos
                            .items
                            .into_iter()
                            .filter(|po| po.warehouse_id.to_string() == target)
                            .collect(),
                        None => pos.items,
                    };
                    let _ = signals.pending_pos.try_update(|p| *p = filtered);
                } else {
                    let _ = signals.pending_pos.try_update(Vec::clear);
                }
                let _ = signals
                    .urgencies_state
                    .try_update(|s| *s = DashboardLoadState::default());
            }
            Err(ApiClientError::Aborted) => {}
            Err(err) => {
                let _ = signals.urgencies_state.try_update(|s| {
                    *s = DashboardLoadState {
                        loading: false,
                        error: Some(err.user_message()),
                    };
                });
            }
        }
    });
}

fn load_movements_block(
    client: crate::api::client::ApiClient,
    signals: DashboardSignals,
    tab: String,
    wh: Option<String>,
    sig: Option<crate::api::client::CancelSignal>,
) {
    let mtype = if tab == "all" { None } else { Some(tab) };
    signals.movements_state.set(DashboardLoadState {
        loading: true,
        error: None,
    });
    spawn_client_task(async move {
        match client
            .list_stock_movements(mtype.as_deref(), wh.as_deref(), 5, sig)
            .await
        {
            Ok(resp) => {
                let _ = signals.movements.try_update(|m| *m = resp.items);
                let _ = signals
                    .movements_state
                    .try_update(|s| *s = DashboardLoadState::default());
            }
            Err(ApiClientError::Aborted) => {}
            Err(err) => {
                let _ = signals.movements_state.try_update(|s| {
                    *s = DashboardLoadState {
                        loading: false,
                        error: Some(err.user_message()),
                    };
                });
            }
        }
    });
}

/// Page Tableau de bord complète (`P16A`) pour `/`.
#[component]
pub fn DashboardPage(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    user: UserDto,
    role: UserRole,
    #[prop(into)] warehouses: Signal<Vec<WarehouseDto>>,
    #[prop(into)] warehouses_loading: Signal<bool>,
    #[prop(into)] warehouses_error: Signal<Option<String>>,
    #[prop(into)] active_warehouse: Signal<String>,
    on_refresh_warehouses: Callback<()>,
    on_alerts_count_change: Callback<u32>,
    on_navigate: Callback<String>,
) -> impl IntoView {
    let dakar_now = current_dakar_timestamp();
    let signals = DashboardSignals::new();
    let (movement_tab, set_movement_tab) = signal(String::from("all"));
    let (refresh_nonce, set_refresh_nonce) = signal(0_u32);
    let (export_open, set_export_open) = signal(false);

    install_dashboard_loader(
        session_sv,
        signals,
        role,
        warehouses,
        warehouses_loading,
        active_warehouse,
        movement_tab,
        refresh_nonce,
        on_alerts_count_change,
    );

    let on_refresh_all = Callback::new(move |()| {
        on_refresh_warehouses.run(());
        set_refresh_nonce.update(|n| *n = n.wrapping_add(1));
    });
    let on_retry_dashboard = Callback::new(move |()| {
        set_refresh_nonce.update(|n| *n = n.wrapping_add(1));
    });
    let on_acknowledge_alert = build_acknowledge_callback(session_sv, signals, set_refresh_nonce);

    let show_manager = dashboard_fetches_manager_sections(role);
    let priority_mobile = if should_prioritize_urgencies_on_mobile(role) {
        "true"
    } else {
        "false"
    };

    view! {
        <div class="workspace-stack" data-testid="workspace-dashboard">
            <DashboardHeader
                user_name=user.full_name
                role_label=role.label_fr()
                dakar_now=dakar_now
                show_export=show_manager
                loading=warehouses_loading
                on_refresh=on_refresh_all
                on_open_export=Callback::new(move |()| set_export_open.set(true))
                on_open_pos=Callback::new(move |()| on_navigate.run(String::from("/pos")))
            />

            {move || warehouses_error.get().map(|err| view! {
                <AlertBanner
                    tone=Tone::Danger
                    title="Impossible de rafraîchir les dépôts"
                    message=Signal::stored(err)
                />
            })}

            <div
                class="ui-dashboard-hero-grid"
                data-priority-urgencies-mobile=priority_mobile
            >
                <DashboardKpiColumn
                    role=role
                    summary=signals.summary.read_only()
                    summary_state=signals.summary_state.read_only()
                    on_retry=on_retry_dashboard
                />
                <DashboardUrgenciesRail
                    show_manager=show_manager
                    alerts=signals.alerts.read_only()
                    pending_pos=signals.pending_pos.read_only()
                    state=signals.urgencies_state.read_only()
                    acknowledging_id=signals.acknowledging_id.read_only()
                    on_acknowledge=on_acknowledge_alert
                    on_retry=on_retry_dashboard
                    on_navigate=on_navigate
                />
            </div>

            <DashboardChartSection
                is_seller=!show_manager
                current_sales=signals.current_sales.read_only()
                previous_sales=signals.previous_sales.read_only()
                state=signals.chart_state.read_only()
                on_retry=on_retry_dashboard
            />

            <DashboardBottomSection
                show_manager=show_manager
                warehouses=warehouses
                signals=signals
                movement_tab=movement_tab
                set_movement_tab=set_movement_tab
                on_retry=on_retry_dashboard
                on_navigate=on_navigate
            />

            {show_manager.then(|| view! {
                <InventoryExportDialog
                    open=export_open.into()
                    on_close=Callback::new(move |()| set_export_open.set(false))
                    session_sv=session_sv
                    active_warehouse=active_warehouse
                    exporting_format=signals.exporting_format
                />
            })}
        </div>
    }
}

#[allow(clippy::too_many_arguments)]
fn install_dashboard_loader(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: DashboardSignals,
    role: UserRole,
    warehouses: Signal<Vec<WarehouseDto>>,
    warehouses_loading: Signal<bool>,
    active_warehouse: Signal<String>,
    movement_tab: ReadSignal<String>,
    refresh_nonce: ReadSignal<u32>,
    on_alerts_count_change: Callback<u32>,
) {
    #[cfg(target_arch = "wasm32")]
    let abort_sv: StoredValue<Option<web_sys::AbortController>, LocalStorage> =
        StoredValue::new_local(None);
    #[cfg(not(target_arch = "wasm32"))]
    let abort_sv: StoredValue<Option<()>, LocalStorage> = StoredValue::new_local(None);

    #[cfg(target_arch = "wasm32")]
    on_cleanup(move || {
        if let Some(prev) = abort_sv.try_with_value(Clone::clone).flatten() {
            prev.abort();
        }
    });

    Effect::new(move |_| {
        let wh_list = warehouses.get();
        let wh_loading = warehouses_loading.get();
        let selected_wh = active_warehouse.get();
        let tab = movement_tab.get();
        let _nonce = refresh_nonce.get();

        if !wh_loading && wh_list.is_empty() && role != UserRole::Admin {
            return;
        }
        let sig = abort_and_replace_controller(abort_sv);
        let wh_param = filter_warehouse_param(&selected_wh).map(str::to_owned);
        spawn_dashboard_loads(
            session_sv,
            signals,
            role,
            wh_param,
            &tab,
            sig,
            on_alerts_count_change,
        );
    });
}

fn build_acknowledge_callback(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: DashboardSignals,
    set_refresh_nonce: WriteSignal<u32>,
) -> Callback<String> {
    let toast = use_toast();
    Callback::new(move |alert_id: String| {
        let client = session_sv.with_value(SessionManager::api_client);
        signals.acknowledging_id.set(Some(alert_id.clone()));
        spawn_client_task(async move {
            match client.acknowledge_alert(&alert_id, None).await {
                Ok(_) => {
                    if let Some(t) = toast {
                        t.success("Alerte acquittée.");
                    }
                    let _ = set_refresh_nonce.try_update(|n| *n = n.wrapping_add(1));
                }
                Err(err) => {
                    if let Some(t) = toast {
                        t.error("Impossible d'acquitter", err.user_message());
                    }
                }
            }
            let _ = signals.acknowledging_id.try_update(|id| *id = None);
        });
    })
}

#[component]
fn DashboardBottomSection(
    show_manager: bool,
    #[prop(into)] warehouses: Signal<Vec<WarehouseDto>>,
    signals: DashboardSignals,
    movement_tab: ReadSignal<String>,
    set_movement_tab: WriteSignal<String>,
    on_retry: Callback<()>,
    on_navigate: Callback<String>,
) -> impl IntoView {
    if show_manager {
        view! {
            <DashboardMovementsSection
                warehouses=warehouses
                movements=signals.movements.read_only()
                state=signals.movements_state.read_only()
                active_tab=movement_tab.into()
                on_tab_change=Callback::new(move |t| set_movement_tab.set(t))
                on_see_all=Callback::new(move |()| on_navigate.run(String::from("/movements")))
                on_retry=on_retry
            />
        }
        .into_any()
    } else {
        view! {
            <SellerQuickActions on_navigate=on_navigate />
        }
        .into_any()
    }
}

#[component]
fn DashboardHeader(
    user_name: String,
    role_label: &'static str,
    dakar_now: String,
    show_export: bool,
    #[prop(into)] loading: Signal<bool>,
    on_refresh: Callback<()>,
    on_open_export: Callback<()>,
    on_open_pos: Callback<()>,
) -> impl IntoView {
    view! {
        <header class="workspace-header">
            <div>
                <h1 class="workspace-title">"Activité du jour"</h1>
                <p class="workspace-subtitle tnum">
                    {format!("{user_name} ({role_label}) — Mis à jour {dakar_now} UTC")}
                </p>
            </div>
            <div class="workspace-actions">
                <Button
                    variant=ButtonVariant::Secondary
                    size=Size::Sm
                    loading=loading
                    test_id="btn-refresh-warehouses"
                    on_click=Callback::new(move |_| on_refresh.run(()))
                >
                    "Actualiser"
                </Button>
                {show_export.then(|| view! {
                    <Button
                        variant=ButtonVariant::Secondary
                        size=Size::Sm
                        test_id="btn-export-inventory"
                        on_click=Callback::new(move |_| on_open_export.run(()))
                    >
                        "Exporter inventaire"
                    </Button>
                })}
                <Button
                    variant=ButtonVariant::Accent
                    size=Size::Sm
                    test_id="btn-open-pos"
                    on_click=Callback::new(move |_| on_open_pos.run(()))
                >
                    "Ouvrir la caisse"
                </Button>
            </div>
        </header>
    }
}

#[component]
fn DashboardKpiColumn(
    role: UserRole,
    summary: ReadSignal<Option<AnalyticsSummaryResponse>>,
    summary_state: ReadSignal<DashboardLoadState>,
    on_retry: Callback<()>,
) -> impl IntoView {
    let show_manager = dashboard_fetches_manager_sections(role);
    let hero_title = if show_manager {
        "Ventes du jour"
    } else {
        "Mes ventes du jour"
    };

    let loading = Signal::derive(move || summary_state.get().loading);
    let hero_value = Signal::derive(move || {
        KpiValue::Money(summary.get().map(|s| s.today_revenue_ttc_centimes))
    });
    let hero_delta = Signal::derive(move || {
        summary
            .get()
            .and_then(|s| bps_to_delta(s.revenue_variation_bps, "période (30 j)"))
    });
    let hero_subtitle = Signal::derive(move || {
        summary.get().map(|s| {
            format!(
                "{} encaissement(s) aujourd'hui · {} sur la période",
                s.today_sale_count, s.period_sale_count
            )
        })
    });

    let stock_val = Signal::derive(move || {
        KpiValue::Money(summary.get().and_then(|s| s.sellable_stock_value_centimes))
    });
    let stock_sub = Signal::derive(move || summary.get().map(|s| format_stock_subtitle(&s)));

    let margin_val = Signal::derive(move || {
        KpiValue::Money(summary.get().and_then(|s| s.period_margin_ht_centimes))
    });
    let margin_sub = Signal::derive(move || {
        summary.get().and_then(|s| {
            s.period_margin_rate_bps.map(|bps| {
                let abs = bps.unsigned_abs();
                let whole = abs / 100;
                let tenth = (abs % 100) / 10;
                let sign = if bps < 0 { "-" } else { "" };
                format!("Taux estimé : {sign}{whole},{tenth} % HT")
            })
        })
    });

    view! {
        <div class="dashboard-kpi-col" data-testid="dashboard-kpi-block">
            {move || summary_state.get().error.map(|err| view! {
                <AlertBanner
                    tone=Tone::Danger
                    title="Indicateurs indisponibles"
                    message=Signal::stored(err)
                />
                <div class="dashboard-retry-row">
                    <Button variant=ButtonVariant::Secondary size=Size::Sm on_click=Callback::new(move |_| on_retry.run(()))>
                        "Réessayer"
                    </Button>
                </div>
            })}

            <KpiCard
                label=hero_title
                hierarchy=KpiHierarchy::Hero
                value=hero_value
                delta=hero_delta
                subtitle=hero_subtitle
                loading=loading
            />

            {show_manager.then(|| view! {
                <div class="dashboard-kpi-secondary">
                    <KpiCard
                        label="Stock vendable"
                        hierarchy=KpiHierarchy::Standard
                        value=stock_val
                        subtitle=stock_sub
                        loading=loading
                    />
                    <KpiCard
                        label="Marge estimée (30 j, HT)"
                        hierarchy=KpiHierarchy::Standard
                        value=margin_val
                        subtitle=margin_sub
                        loading=loading
                    />
                </div>
            })}
        </div>
    }
}

#[component]
fn DashboardUrgenciesRail(
    show_manager: bool,
    alerts: ReadSignal<Vec<AlertDto>>,
    pending_pos: ReadSignal<Vec<PurchaseOrderSummaryDto>>,
    state: ReadSignal<DashboardLoadState>,
    acknowledging_id: ReadSignal<Option<String>>,
    on_acknowledge: Callback<String>,
    on_retry: Callback<()>,
    on_navigate: Callback<String>,
) -> impl IntoView {
    view! {
        <div class="ui-dashboard-urgencies-col" data-testid="dashboard-urgencies-block">
            <SurfacePanel aria_label="À traiter maintenant">
                <div class="workspace-panel-head">
                    <h2 class="workspace-panel-title">"À traiter maintenant"</h2>
                    <Button
                        variant=ButtonVariant::Ghost
                        size=Size::Sm
                        on_click=Callback::new(move |_| on_navigate.run(String::from("/alerts")))
                    >
                        "Tout voir"
                    </Button>
                </div>

                {move || {
                    let st = state.get();
                    if st.loading {
                        return view! {
                            <Skeleton kind=SkeletonKind::TableRows(3) aria_label="Chargement des urgences" />
                        }.into_any();
                    }
                    if let Some(err) = st.error {
                        return view! {
                            <AlertBanner tone=Tone::Danger message=Signal::stored(err) />
                            <div class="dashboard-retry-row">
                                <Button variant=ButtonVariant::Secondary size=Size::Sm on_click=Callback::new(move |_| on_retry.run(()))>
                                    "Réessayer"
                                </Button>
                            </div>
                        }.into_any();
                    }

                    let alert_list = alerts.get();
                    let po_list = pending_pos.get();
                    if alert_list.is_empty() && po_list.is_empty() {
                        return view! {
                            <div data-testid="urgencies-empty">
                                <UrgencyEmptyLine />
                            </div>
                        }.into_any();
                    }

                    view! {
                        <ul class="dashboard-urgencies-list">
                            {alert_list.into_iter().take(5).map(|al| {
                                let (badge_lbl, badge_tone) = alert_type_presentation(&al.alert_type);
                                let alert_id = al.id.to_string();
                                let alert_id_ack = alert_id.clone();
                                let is_busy = Signal::derive(move || acknowledging_id.get().as_deref() == Some(alert_id.as_str()));
                                view! {
                                    <li class="dashboard-urgency-row">
                                        <div class="dashboard-urgency-main">
                                            <StatusPill tone=badge_tone label=badge_lbl dot=true />
                                            <strong>{al.product_name}</strong>
                                            <span class="workspace-meta">
                                                {al.warehouse_name}
                                                {al.batch_number.map(|b| format!(" · Lot {b}"))}
                                            </span>
                                        </div>
                                        {show_manager.then(|| view! {
                                            <Button
                                                variant=ButtonVariant::Ghost
                                                size=Size::Sm
                                                loading=is_busy
                                                test_id="btn-ack-alert"
                                                on_click=Callback::new(move |_| on_acknowledge.run(alert_id_ack.clone()))
                                            >
                                                "Acquitter"
                                            </Button>
                                        })}
                                    </li>
                                }
                            }).collect_view()}

                            {po_list.into_iter().take(3).map(|po| {
                                view! {
                                    <li class="dashboard-urgency-row">
                                        <div class="dashboard-urgency-main">
                                            <StatusPill tone=Tone::Info label="BC à recevoir" dot=true />
                                            <strong class="tnum">{po.order_number}</strong>
                                            <span class="workspace-meta">
                                                {format!("{} · {}", po.supplier_name, format_fcfa_readable(po.total_centimes))}
                                            </span>
                                        </div>
                                        <Button
                                            variant=ButtonVariant::Ghost
                                            size=Size::Sm
                                            on_click=Callback::new(move |_| on_navigate.run(String::from("/purchase-orders")))
                                        >
                                            "Ouvrir"
                                        </Button>
                                    </li>
                                }
                            }).collect_view()}
                        </ul>
                    }.into_any()
                }}
            </SurfacePanel>
        </div>
    }
}

#[component]
fn DashboardChartSection(
    is_seller: bool,
    current_sales: ReadSignal<Option<SalesAnalyticsResponse>>,
    previous_sales: ReadSignal<Option<SalesAnalyticsResponse>>,
    state: ReadSignal<DashboardLoadState>,
    on_retry: Callback<()>,
) -> impl IntoView {
    let title = if is_seller {
        "Mes ventes sur 7 jours"
    } else {
        "Chiffre d'affaires sur 7 jours"
    };
    let loading = Signal::derive(move || state.get().loading);
    let primary = Signal::derive(move || {
        current_sales.get().map_or_else(
            || ChartSeries::new("7 derniers jours", Vec::new()),
            |s| sales_response_to_chart_series("Cette semaine", &s),
        )
    });
    let comparison = Signal::derive(move || {
        previous_sales
            .get()
            .map(|s| sales_response_to_chart_series("Semaine préc.", &s))
    });

    view! {
        <div data-testid="dashboard-chart-block">
            <SurfacePanel aria_label=title>
                {move || state.get().error.map(|err| view! {
                    <AlertBanner tone=Tone::Danger message=Signal::stored(err) />
                    <div class="dashboard-retry-row">
                        <Button variant=ButtonVariant::Secondary size=Size::Sm on_click=Callback::new(move |_| on_retry.run(()))>
                            "Réessayer"
                        </Button>
                    </div>
                })}
                <LineAreaChart
                    title=title
                    primary=primary
                    comparison=comparison
                    loading=loading
                />
            </SurfacePanel>
        </div>
    }
}

#[component]
fn DashboardMovementsSection(
    #[prop(into)] warehouses: Signal<Vec<WarehouseDto>>,
    movements: ReadSignal<Vec<StockMovementDto>>,
    state: ReadSignal<DashboardLoadState>,
    active_tab: Signal<String>,
    on_tab_change: Callback<String>,
    on_see_all: Callback<()>,
    on_retry: Callback<()>,
) -> impl IntoView {
    let columns = vec![
        TableColumn::new("date", "Date Dakar"),
        TableColumn::new("product", "Article"),
        TableColumn::new("warehouse", "Dépôt"),
        TableColumn::new("type", "Type"),
        TableColumn::new("qty", "Quantité").with_align(ColumnAlign::Right),
        TableColumn::new("amount", "Montant").with_align(ColumnAlign::Right),
    ];

    let tab_items = Signal::stored(vec![
        TabItem::new("all", "Tout"),
        TabItem::new("sale", "Ventes"),
        TabItem::new("reception", "Réceptions"),
        TabItem::new("adjustment", "Ajustements"),
    ]);

    let warehouse_map = Memo::new(move |_| {
        warehouses
            .get()
            .into_iter()
            .map(|w| (w.code, w.name))
            .collect::<HashMap<String, String>>()
    });

    let table_state = Signal::derive(move || {
        let st = state.get();
        if st.loading {
            return TableState::Loading { expected_rows: 5 };
        }
        if let Some(err) = st.error {
            return TableState::Error {
                title: String::from("Mouvements indisponibles"),
                message: err,
                on_retry: Some(on_retry),
            };
        }
        let rows = movements.get();
        if rows.is_empty() {
            return TableState::Empty {
                title: String::from("Aucun mouvement récent"),
                description: String::from("Aucune opération trouvée pour ce filtre."),
                illustration: EmptyIllustration::SearchEmpty,
            };
        }
        TableState::Ready(rows)
    });

    view! {
        <div data-testid="dashboard-movements-block">
            <SurfacePanel aria_label="Derniers mouvements">
                <div class="dashboard-movements-head">
                    <div>
                        <h2 class="workspace-panel-title">"Derniers mouvements"</h2>
                        <span class="workspace-meta">"5 opérations les plus récentes"</span>
                    </div>
                    <Button
                        variant=ButtonVariant::Ghost
                        size=Size::Sm
                        test_id="btn-movements-see-all"
                        on_click=Callback::new(move |_| on_see_all.run(()))
                    >
                        "Voir tout"
                    </Button>
                </div>

                <Tabs
                    items=tab_items
                    active=active_tab
                    on_change=on_tab_change
                    variant=TabsStyle::Segmented
                    aria_label="Filtrer les derniers mouvements"
                    id_prefix="dashboard-mov-tabs"
                />

                <DataTable
                    caption="5 derniers mouvements de stock"
                    columns=columns
                    state=table_state
                    key_fn=|m: &StockMovementDto| m.id.to_string()
                    density=TableDensity::Compact
                    row_cells=move |m: &StockMovementDto| {
                        let date_txt = format_iso_utc_dakar(&m.occurred_at.to_rfc3339());
                        let (type_lbl, type_tone) = movement_type_presentation(&m.movement_type);
                        let qty_txt = format_quantity_millis_fr(m.signed_quantity_millis, NARROW_NO_BREAK_SPACE);
                        let wh_name = warehouse_map
                            .get()
                            .get(&m.warehouse_code)
                            .cloned()
                            .unwrap_or_else(|| m.warehouse_code.clone());
                        let amt = compute_movement_amount_centimes(m);
                        vec![
                            view! { <span class="tnum">{date_txt}</span> }.into_any(),
                            view! {
                                <div class="dashboard-cell-product">
                                    <span>{m.product_name.clone()}</span>
                                    <span class="workspace-meta tnum">{m.product_sku.clone()}</span>
                                </div>
                            }.into_any(),
                            view! { <span>{wh_name}</span> }.into_any(),
                            view! { <StatusPill tone=type_tone label=type_lbl dot=true /> }.into_any(),
                            view! { <span class="tnum">{qty_txt}</span> }.into_any(),
                            view! { <MoneyDisplay centimes=Signal::stored(amt) /> }.into_any(),
                        ]
                    }
                />
            </SurfacePanel>
        </div>
    }
}

#[component]
fn SellerQuickActions(on_navigate: Callback<String>) -> impl IntoView {
    view! {
        <SurfacePanel aria_label="Accès rapides caisse">
            <div class="dashboard-seller-quick">
                <div>
                    <h2 class="workspace-panel-title">"Raccourcis vendeur"</h2>
                    <p class="workspace-meta">
                        "Encaissez rapidement au comptoir ou consultez la disponibilité sur vos dépôts."
                    </p>
                </div>
                <div class="workspace-actions">
                    <Button
                        variant=ButtonVariant::Secondary
                        size=Size::Sm
                        on_click=Callback::new(move |_| on_navigate.run(String::from("/products")))
                    >
                        "Catalogue & prix"
                    </Button>
                    <Button
                        variant=ButtonVariant::Accent
                        size=Size::Sm
                        on_click=Callback::new(move |_| on_navigate.run(String::from("/pos")))
                    >
                        "Nouvelle vente"
                    </Button>
                </div>
            </div>
        </SurfacePanel>
    }
}

#[component]
fn InventoryExportDialog(
    open: Signal<bool>,
    on_close: Callback<()>,
    session_sv: StoredValue<SessionManager, LocalStorage>,
    #[prop(into)] active_warehouse: Signal<String>,
    exporting_format: RwSignal<Option<&'static str>>,
) -> impl IntoView {
    let toast = use_toast();
    let launch_export = move |fmt: &'static str| {
        if exporting_format.get_untracked().is_some() {
            return;
        }
        let client = session_sv.with_value(SessionManager::api_client);
        let wh = filter_warehouse_param(&active_warehouse.get_untracked()).map(str::to_owned);
        exporting_format.set(Some(fmt));
        spawn_client_task(async move {
            match client
                .download_inventory_report(fmt, wh.as_deref(), None)
                .await
            {
                Ok(file) => match trigger_browser_download(&file) {
                    Ok(()) => {
                        if let Some(t) = toast {
                            t.success(format!("Export prêt : {}", file.filename));
                        }
                        let _ = on_close.try_run(());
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
            let _ = exporting_format.try_update(|f| *f = None);
        });
    };

    let pdf_busy = Signal::derive(move || exporting_format.get() == Some("pdf"));
    let xlsx_busy = Signal::derive(move || exporting_format.get() == Some("xlsx"));
    let any_busy = Signal::derive(move || exporting_format.get().is_some());

    view! {
        <Dialog
            open=open
            on_close=on_close
            title="Exporter l'inventaire valorisé"
            description=Some("Génération serveur valorisée au CUMP courant, filtrée selon le dépôt actif.".to_owned())
            size=DialogSize::Sm
            close_on_backdrop=Signal::derive(move || !any_busy.get())
            close_on_escape=Signal::derive(move || !any_busy.get())
        >
            <div class="dashboard-export-grid">
                <Button
                    variant=ButtonVariant::Primary
                    loading=pdf_busy
                    disabled=any_busy
                    test_id="btn-export-pdf"
                    on_click=Callback::new(move |_| launch_export("pdf"))
                >
                    "Télécharger PDF"
                </Button>
                <Button
                    variant=ButtonVariant::Secondary
                    loading=xlsx_busy
                    disabled=any_busy
                    test_id="btn-export-xlsx"
                    on_click=Callback::new(move |_| launch_export("xlsx"))
                >
                    "Télécharger Excel (.xlsx)"
                </Button>
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunustock_shared::money::round_centimes_to_fcfa_i128;

    #[test]
    fn guards_manager_sections_strictly_by_role() {
        assert!(dashboard_fetches_manager_sections(UserRole::Admin));
        assert!(dashboard_fetches_manager_sections(UserRole::StockManager));
        assert!(!dashboard_fetches_manager_sections(UserRole::Seller));
        assert_eq!(filter_warehouse_param("all"), None);
        assert_eq!(filter_warehouse_param(" "), None);
        assert_eq!(filter_warehouse_param("abc"), Some("abc"));
    }

    #[test]
    fn computes_movement_amount_and_maps_sales_series_without_floats() {
        let mov: StockMovementDto = serde_json::from_str(
            r#"{
                "id": "00000000-0000-0000-0000-000000000001",
                "movement_type": "sale",
                "signed_quantity_millis": -2500,
                "balance_after_millis": 10000,
                "unit_cost_centimes": 300000,
                "unit_price_centimes": 465001,
                "product_id": "00000000-0000-0000-0000-000000000002",
                "product_sku": "CIM-50",
                "product_name": "Ciment",
                "warehouse_id": "00000000-0000-0000-0000-000000000003",
                "warehouse_code": "BOU",
                "user_id": "00000000-0000-0000-0000-000000000004",
                "occurred_at": "2026-12-14T10:00:00Z"
            }"#,
        )
        .unwrap_or_else(|e| unreachable!("fixture StockMovementDto valide attendue: {e}"));

        assert_eq!(compute_movement_amount_centimes(&mov), Some(1_162_503));
        assert_eq!(round_centimes_to_fcfa_i128(1_162_503), 11_625);

        let resp: SalesAnalyticsResponse = serde_json::from_str(
            r#"{
                "scope": "global",
                "from": "2026-12-08",
                "to": "2026-12-14",
                "granularity": "daily",
                "gross_sales_ttc_centimes": 500000,
                "returns_deducted_ttc_centimes": 0,
                "total_revenue_ttc_centimes": 500000,
                "total_revenue_ht_centimes": 423729,
                "total_vat_centimes": 76271,
                "sale_count": 2,
                "return_count": 0,
                "mean_bucket_revenue_ttc_centimes": 500000,
                "median_bucket_revenue_ttc_centimes": 500000,
                "max_bucket_revenue_ttc_centimes": 500000,
                "min_bucket_revenue_ttc_centimes": 500000,
                "active_buckets": 1,
                "total_buckets": 1,
                "series": [{
                    "period_date": "2026-12-14",
                    "label": "2026-12-14",
                    "gross_sales_ttc_centimes": 500000,
                    "returns_deducted_ttc_centimes": 0,
                    "revenue_ttc_centimes": 500000,
                    "revenue_ht_centimes": 423729,
                    "vat_centimes": 76271,
                    "sale_count": 2,
                    "return_count": 0
                }]
            }"#,
        )
        .unwrap_or_else(|e| unreachable!("fixture SalesAnalyticsResponse valide attendue: {e}"));

        let series = sales_response_to_chart_series("Semaine", &resp);
        assert_eq!(series.points.len(), 1);
        assert_eq!(series.points[0].label, "14 déc.");
        assert_eq!(series.points[0].value_centimes, 500_000);
    }
}
