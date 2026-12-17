//! Écran P16E — Alertes, Règles de seuils & File de notifications (`/alerts`).
//!
//! Respecte strictement les 3 niveaux RBAC de `docs/permissions-matrix.md` :
//! - `Admin` (`AlertBannerRead + AlertManage + NotificationsManage`) : 3 onglets (`Alertes`,
//!   `Règles d'alerte`, `File d'envoi`), acquittement, CRUD règles et relance `failed -> pending`.
//! - `StockManager` (`AlertBannerRead + AlertManage`) : 2 onglets (`Alertes`, `Règles d'alerte`),
//!   aucun onglet ni appel vers `/api/v1/notifications`.
//! - `Seller` (`AlertBannerRead`, amendement `AL6`) : liste et tiroir lecture seule minimal
//!   cloisonnés aux dépôts affectés (`RG-23`, fail-closed), 0 bouton acquitter/règles/relance,
//!   0 appel vers `/alert-rules`, `/notifications` ou `/acknowledge`.

use crate::api::client::{AlertsListFilters, NotificationsListFilters, ProductsListFilters};
use crate::api::error::ApiClientError;
use crate::api::time::format_iso_utc_dakar;
use crate::pages::dashboard::{AbortSlot, abort_and_replace_controller, filter_warehouse_param};
use crate::pages::products::{flatten_categories, parse_qty_to_millis};
use crate::routes::UserRole;
use crate::session::SessionManager;
use crate::spawn_client_task;
use leptos::prelude::*;
use sunustock_shared::money::{NARROW_NO_BREAK_SPACE, format_quantity_millis_fr};
use sunustock_shared::{
    AlertDto, AlertRuleDto, CreateAlertRuleRequest, NotificationOutboxDto, UpdateAlertRuleRequest,
    WarehouseDto,
};
use sunustock_ui::{
    AlertBanner, Button, ButtonVariant, Checkbox, ColumnAlign, ConfirmDialog, CursorPagination,
    DataTable, Dialog, DialogSize, Drawer, DrawerPlacement, EmptyIllustration, EmptyState, Size,
    StatusPill, SurfacePanel, TabItem, TabPanel, TableColumn, TableDensity, TableState, Tabs,
    TabsStyle, ToastContext, Tone, use_toast,
};
use uuid::Uuid;

const PREV_PAGE_SENTINEL: &str = "__SUNUSTOCK_PREV_PAGE__";
const PAGE_LIMIT: u32 = 25;
const TABS_PREFIX: &str = "alerts";

/// Indique si le rôle peut acquitter les alertes et gérer les règles (`Admin` / `StockManager`).
#[must_use]
pub const fn alerts_can_manage(role: UserRole) -> bool {
    matches!(role, UserRole::Admin | UserRole::StockManager)
}

/// Indique si le rôle accède à la supervision/relance de `notification_outbox` (`Admin` uniquement).
#[must_use]
pub const fn alerts_can_view_notifications(role: UserRole) -> bool {
    matches!(role, UserRole::Admin)
}

/// Libellé français et ton sémantique d'un type d'alerte canonique.
#[must_use]
pub fn alert_type_presentation(alert_type: &str) -> (&'static str, Tone) {
    match alert_type {
        "out_of_stock" => ("Rupture", Tone::Danger),
        "low_stock" => ("Stock bas", Tone::Warning),
        "expired" => ("Lot périmé", Tone::Danger),
        "expiry_j7" => ("Péremption J-7", Tone::Danger),
        "expiry_j30" => ("Péremption J-30", Tone::Warning),
        _ => ("Alerte", Tone::Neutral),
    }
}

/// Libellé français et ton sémantique d'un statut d'alerte (`open`, `acknowledged`, `resolved`).
#[must_use]
pub fn alert_status_presentation(status: &str) -> (&'static str, Tone) {
    match status {
        "open" => ("Ouverte", Tone::Danger),
        "acknowledged" => ("Acquittée", Tone::Warning),
        "resolved" => ("Résolue", Tone::Success),
        _ => ("Inconnu", Tone::Neutral),
    }
}

/// Libellé français et ton sémantique d'une sévérité d'alerte.
#[must_use]
pub fn alert_severity_presentation(severity: &str) -> (&'static str, Tone) {
    match severity {
        "critical" | "danger" | "high" => ("Critique", Tone::Danger),
        "warning" | "medium" => ("Attention", Tone::Warning),
        "info" | "low" => ("Information", Tone::Info),
        _ => ("Standard", Tone::Neutral),
    }
}

/// Libellé français et ton sémantique d'un statut d'envoi dans `notification_outbox`.
#[must_use]
pub fn notification_status_presentation(status: &str) -> (&'static str, Tone) {
    match status {
        "pending" => ("En attente", Tone::Info),
        "processing" => ("En cours", Tone::Warning),
        "sent" => ("Envoyée", Tone::Success),
        "failed" => ("Échec", Tone::Danger),
        _ => ("Inconnu", Tone::Neutral),
    }
}

/// Libellé français d'un canal de notification.
#[must_use]
pub fn channel_label_fr(channel: &str) -> &'static str {
    match channel {
        "in_app" => "Dans l'app",
        "email" => "E-mail",
        "sms" => "SMS",
        _ => "Autre",
    }
}

#[must_use]
fn format_opt_date<T: std::fmt::Display>(val: Option<T>) -> String {
    val.map_or_else(|| String::from("—"), |d| d.to_string())
}

fn toggle_string_item(list: &mut Vec<String>, item: &str, checked: bool) {
    if checked {
        if !list.iter().any(|existing| existing == item) {
            list.push(item.to_owned());
        }
    } else {
        list.retain(|existing| existing != item);
    }
}

fn has_item(list: &[String], item: &str) -> bool {
    list.iter().any(|existing| existing == item)
}

/// Champs du formulaire de création / édition d'une règle d'alerte (`<= 3` booléens).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertRuleFormState {
    pub edit_id: Option<String>,
    pub rule_type: String,
    pub scope: String,
    pub product_id: String,
    pub category_id: String,
    pub warehouse_id: String,
    pub min_threshold: String,
    pub expiry_warning_days: String,
    pub expiry_critical_days: String,
    pub channels: Vec<String>,
    pub recipient_roles: Vec<String>,
    pub recipient_user_ids: Vec<Uuid>,
    pub is_active: bool,
    pub submitting: bool,
    pub error: Option<String>,
}

impl AlertRuleFormState {
    #[must_use]
    pub fn new_create(default_wh: String) -> Self {
        Self {
            edit_id: None,
            rule_type: String::from("low_stock"),
            scope: String::from("global"),
            product_id: String::new(),
            category_id: String::new(),
            warehouse_id: default_wh,
            min_threshold: String::from("5"),
            expiry_warning_days: String::from("30"),
            expiry_critical_days: String::from("7"),
            channels: vec![String::from("in_app"), String::from("email")],
            recipient_roles: vec![String::from("admin"), String::from("stock_manager")],
            recipient_user_ids: Vec::new(),
            is_active: true,
            submitting: false,
            error: None,
        }
    }

    #[must_use]
    pub fn from_existing(rule: &AlertRuleDto) -> Self {
        let scope = if rule.product_id.is_some() {
            String::from("product")
        } else if rule.category_id.is_some() {
            String::from("category")
        } else {
            String::from("global")
        };
        let min_threshold = rule.min_threshold_millis.map_or_else(
            || String::from("5"),
            |m| format_quantity_millis_fr(m, ' ').replace(' ', ""),
        );
        Self {
            edit_id: Some(rule.id.to_string()),
            rule_type: rule.rule_type.clone(),
            scope,
            product_id: rule.product_id.map_or_default(|id| id.to_string()),
            category_id: rule.category_id.map_or_default(|id| id.to_string()),
            warehouse_id: rule.warehouse_id.map_or_default(|id| id.to_string()),
            min_threshold,
            expiry_warning_days: rule.expiry_warning_days.unwrap_or(30).to_string(),
            expiry_critical_days: rule.expiry_critical_days.unwrap_or(7).to_string(),
            channels: rule.channels.clone(),
            recipient_roles: rule.recipient_roles.clone(),
            recipient_user_ids: rule.recipient_user_ids.clone(),
            is_active: rule.is_active,
            submitting: false,
            error: None,
        }
    }

    #[must_use]
    pub fn shows_zero_threshold_warning(&self) -> bool {
        self.rule_type == "low_stock" && parse_qty_to_millis(&self.min_threshold) == Ok(0)
    }
}

fn validate_channels_and_roles(form: &AlertRuleFormState) -> Result<(), String> {
    if form.channels.is_empty() {
        return Err(String::from(
            "Sélectionnez au moins un canal (Dans l'app, E-mail ou SMS).",
        ));
    }
    for ch in &form.channels {
        if !matches!(ch.as_str(), "in_app" | "email" | "sms") {
            return Err(format!("Canal inconnu : {ch}."));
        }
    }
    if form.recipient_roles.is_empty() && form.recipient_user_ids.is_empty() {
        return Err(String::from(
            "Sélectionnez au moins un rôle destinataire (Administrateur ou Gestionnaire).",
        ));
    }
    for r in &form.recipient_roles {
        if !matches!(r.as_str(), "admin" | "stock_manager") {
            return Err(String::from(
                "Seuls Administrateur et Gestionnaire de stock peuvent recevoir ces alertes.",
            ));
        }
    }
    Ok(())
}

struct ParsedRuleThresholds {
    min_threshold_millis: Option<i64>,
    expiry_warning_days: Option<u16>,
    expiry_critical_days: Option<u16>,
}

fn parse_rule_thresholds(form: &AlertRuleFormState) -> Result<ParsedRuleThresholds, String> {
    match form.rule_type.as_str() {
        "low_stock" => {
            let millis = parse_qty_to_millis(&form.min_threshold).map_err(str::to_owned)?;
            if millis < 0 {
                return Err(String::from("Le seuil minimal doit être positif ou nul."));
            }
            Ok(ParsedRuleThresholds {
                min_threshold_millis: Some(millis),
                expiry_warning_days: None,
                expiry_critical_days: None,
            })
        }
        "expiry" => {
            let warn = form
                .expiry_warning_days
                .trim()
                .parse::<u16>()
                .map_err(|_| String::from("Délai J-avertissement invalide (entier positif)."))?;
            let crit = form
                .expiry_critical_days
                .trim()
                .parse::<u16>()
                .map_err(|_| String::from("Délai J-critique invalide (entier positif)."))?;
            if crit == 0 || warn <= crit {
                return Err(String::from(
                    "Le délai d'avertissement doit être strictement supérieur au délai critique (> 0).",
                ));
            }
            Ok(ParsedRuleThresholds {
                min_threshold_millis: None,
                expiry_warning_days: Some(warn),
                expiry_critical_days: Some(crit),
            })
        }
        _ => Err(String::from(
            "Type de règle invalide (`low_stock` ou `expiry`).",
        )),
    }
}

/// Valide et construit `CreateAlertRuleRequest` selon le contrat `AL1/AL3/AL5`.
///
/// # Errors
/// Retourne un message français explicite en cas de cible ambiguë, seuil invalide ou canal manquant.
pub fn build_create_rule_request(
    form: &AlertRuleFormState,
) -> Result<CreateAlertRuleRequest, String> {
    let (product_id, category_id) = match form.scope.as_str() {
        "product" => {
            let pid = Uuid::parse_str(form.product_id.trim())
                .map_err(|_| String::from("Sélectionnez un article cible."))?;
            (Some(pid), None)
        }
        "category" => {
            let cid = Uuid::parse_str(form.category_id.trim())
                .map_err(|_| String::from("Sélectionnez une catégorie cible."))?;
            (None, Some(cid))
        }
        _ => (None, None),
    };
    let warehouse_id = (!form.warehouse_id.trim().is_empty())
        .then(|| {
            Uuid::parse_str(form.warehouse_id.trim())
                .map_err(|_| String::from("Identifiant de dépôt invalide."))
        })
        .transpose()?;
    let thresholds = parse_rule_thresholds(form)?;
    validate_channels_and_roles(form)?;

    Ok(CreateAlertRuleRequest {
        rule_type: form.rule_type.clone(),
        product_id,
        category_id,
        warehouse_id,
        min_threshold_millis: thresholds.min_threshold_millis,
        expiry_warning_days: thresholds.expiry_warning_days,
        expiry_critical_days: thresholds.expiry_critical_days,
        channels: form.channels.clone(),
        recipient_roles: form.recipient_roles.clone(),
        recipient_user_ids: form.recipient_user_ids.clone(),
        is_active: form.is_active,
    })
}

/// Valide et construit `UpdateAlertRuleRequest` (`PATCH /api/v1/alert-rules/{id}`).
///
/// # Errors
/// Retourne un message français explicite si les seuils, canaux ou destinataires sont invalides.
pub fn build_update_rule_request(
    form: &AlertRuleFormState,
) -> Result<UpdateAlertRuleRequest, String> {
    let thresholds = parse_rule_thresholds(form)?;
    validate_channels_and_roles(form)?;

    Ok(UpdateAlertRuleRequest {
        min_threshold_millis: thresholds.min_threshold_millis,
        expiry_warning_days: thresholds.expiry_warning_days,
        expiry_critical_days: thresholds.expiry_critical_days,
        channels: Some(form.channels.clone()),
        recipient_roles: Some(form.recipient_roles.clone()),
        recipient_user_ids: Some(form.recipient_user_ids.clone()),
        is_active: Some(form.is_active),
    })
}

#[derive(Debug, Clone, Default)]
struct AlertsTabState {
    items: Vec<AlertDto>,
    loading: bool,
    error: Option<String>,
    status_filter: String,
    type_filter: String,
    current_cursor: Option<String>,
    next_cursor: Option<String>,
    history: Vec<Option<String>>,
    has_more: bool,
    selected: Option<AlertDto>,
    acknowledging: bool,
}

#[derive(Debug, Clone, Default)]
struct RulesTabState {
    items: Vec<AlertRuleDto>,
    loading: bool,
    error: Option<String>,
    form: Option<AlertRuleFormState>,
    delete_confirm: Option<AlertRuleDto>,
    deleting: bool,
}

#[derive(Debug, Clone, Default)]
struct NotificationsTabState {
    items: Vec<NotificationOutboxDto>,
    loading: bool,
    error: Option<String>,
    status_filter: String,
    channel_filter: String,
    current_cursor: Option<String>,
    next_cursor: Option<String>,
    history: Vec<Option<String>>,
    has_more: bool,
    retrying_id: Option<String>,
}

#[derive(Clone, Copy)]
struct AlertsSignals {
    active_tab: RwSignal<String>,
    alerts: RwSignal<AlertsTabState>,
    rules: RwSignal<RulesTabState>,
    notifications: RwSignal<NotificationsTabState>,
    categories: RwSignal<Vec<(String, String)>>,
    products: RwSignal<Vec<(String, String)>>,
    alerts_abort: AbortSlot,
    rules_abort: AbortSlot,
    notif_abort: AbortSlot,
}

impl AlertsSignals {
    fn new() -> Self {
        Self {
            active_tab: RwSignal::new(String::from("alerts")),
            alerts: RwSignal::new(AlertsTabState {
                loading: true,
                ..AlertsTabState::default()
            }),
            rules: RwSignal::new(RulesTabState::default()),
            notifications: RwSignal::new(NotificationsTabState::default()),
            categories: RwSignal::new(Vec::new()),
            products: RwSignal::new(Vec::new()),
            alerts_abort: AbortSlot::new_local(None),
            rules_abort: AbortSlot::new_local(None),
            notif_abort: AbortSlot::new_local(None),
        }
    }
}

fn load_rule_lookups_once(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
) {
    let client = session_sv.with_value(SessionManager::api_client);
    if signals.categories.get_untracked().is_empty() {
        let c = client.clone();
        spawn_client_task(async move {
            if let Ok(tree) = c.list_categories(None).await {
                let flat = flatten_categories(&tree.items);
                let _ = signals.categories.try_update(|v| *v = flat);
            }
        });
    }
    if signals.products.get_untracked().is_empty() {
        spawn_client_task(async move {
            let filters = ProductsListFilters {
                limit: 100,
                ..ProductsListFilters::default()
            };
            if let Ok(resp) = client.list_products(&filters, None).await {
                let mapped: Vec<(String, String)> = resp
                    .items
                    .into_iter()
                    .map(|p| (p.id.to_string(), format!("{} ({})", p.name, p.sku)))
                    .collect();
                let _ = signals.products.try_update(|v| *v = mapped);
            }
        });
    }
}

fn sync_open_alerts_badge(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    wh_param: Option<String>,
    on_alerts_count_change: Callback<u32>,
) {
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        if let Ok(resp) = client
            .list_alerts(Some("open"), None, wh_param.as_deref(), 50, None)
            .await
        {
            let count = u32::try_from(resp.items.len()).unwrap_or(u32::MAX);
            let _ = on_alerts_count_change.try_run(count);
        }
    });
}

fn load_alerts_list(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
    wh_param: Option<String>,
    on_alerts_count_change: Callback<u32>,
) {
    let signal = abort_and_replace_controller(signals.alerts_abort);
    let snap = signals.alerts.get_untracked();
    let _ = signals.alerts.try_update(|s| {
        s.loading = true;
        s.error = None;
    });
    let client = session_sv.with_value(SessionManager::api_client);
    let wh_badge = wh_param.clone();
    spawn_client_task(async move {
        let filters = AlertsListFilters {
            status: (!snap.status_filter.is_empty()).then_some(snap.status_filter.as_str()),
            alert_type: (!snap.type_filter.is_empty()).then_some(snap.type_filter.as_str()),
            warehouse_id: wh_param.as_deref(),
            limit: PAGE_LIMIT,
            cursor: snap.current_cursor.as_deref(),
        };
        match client.list_alerts_page(&filters, signal).await {
            Ok(resp) => {
                let _ = signals.alerts.try_update(|s| {
                    s.loading = false;
                    s.error = None;
                    s.items = resp.items;
                    s.next_cursor = resp.next_cursor;
                    s.has_more = resp.has_more;
                });
                sync_open_alerts_badge(session_sv, wh_badge, on_alerts_count_change);
            }
            Err(err) => {
                if !matches!(err, ApiClientError::Aborted) {
                    let _ = signals.alerts.try_update(|s| {
                        s.loading = false;
                        s.error = Some(err.user_message());
                    });
                }
            }
        }
    });
}

fn load_alert_rules(session_sv: StoredValue<SessionManager, LocalStorage>, signals: AlertsSignals) {
    let signal = abort_and_replace_controller(signals.rules_abort);
    let _ = signals.rules.try_update(|s| {
        s.loading = true;
        s.error = None;
    });
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        match client.list_alert_rules(signal).await {
            Ok(resp) => {
                let _ = signals.rules.try_update(|s| {
                    s.loading = false;
                    s.error = None;
                    s.items = resp.items;
                });
            }
            Err(err) => {
                if !matches!(err, ApiClientError::Aborted) {
                    let _ = signals.rules.try_update(|s| {
                        s.loading = false;
                        s.error = Some(err.user_message());
                    });
                }
            }
        }
    });
}

fn load_notifications_list(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
) {
    let signal = abort_and_replace_controller(signals.notif_abort);
    let snap = signals.notifications.get_untracked();
    let _ = signals.notifications.try_update(|s| {
        s.loading = true;
        s.error = None;
    });
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        let filters = NotificationsListFilters {
            status: (!snap.status_filter.is_empty()).then_some(snap.status_filter.as_str()),
            channel: (!snap.channel_filter.is_empty()).then_some(snap.channel_filter.as_str()),
            limit: PAGE_LIMIT,
            cursor: snap.current_cursor.as_deref(),
        };
        match client.list_notifications(&filters, signal).await {
            Ok(resp) => {
                let _ = signals.notifications.try_update(|s| {
                    s.loading = false;
                    s.error = None;
                    s.items = resp.items;
                    s.next_cursor = resp.next_cursor;
                    s.has_more = resp.has_more;
                });
            }
            Err(err) => {
                if !matches!(err, ApiClientError::Aborted) {
                    let _ = signals.notifications.try_update(|s| {
                        s.loading = false;
                        s.error = Some(err.user_message());
                    });
                }
            }
        }
    });
}

fn acknowledge_single_alert(
    alert_id: String,
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
    wh_param: Signal<Option<String>>,
    on_alerts_count_change: Callback<u32>,
    toast: Option<ToastContext>,
) {
    if signals.alerts.get_untracked().acknowledging {
        return;
    }
    signals.alerts.update(|s| s.acknowledging = true);
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        match client.acknowledge_alert(&alert_id, None).await {
            Ok(updated) => {
                let _ = signals.alerts.try_update(|s| {
                    s.acknowledging = false;
                    if let Some(sel) = &s.selected
                        && sel.id == updated.id
                    {
                        s.selected = Some(updated.clone());
                    }
                    if let Some(item) = s.items.iter_mut().find(|a| a.id == updated.id) {
                        *item = updated;
                    }
                });
                if let Some(t) = toast {
                    t.success("Alerte acquittée");
                }
                load_alerts_list(
                    session_sv,
                    signals,
                    wh_param.get_untracked(),
                    on_alerts_count_change,
                );
            }
            Err(err) => {
                let _ = signals.alerts.try_update(|s| s.acknowledging = false);
                if let Some(t) = toast {
                    t.error("Acquittement impossible", err.user_message());
                }
            }
        }
    });
}

fn alert_table_columns(can_manage: bool) -> Vec<TableColumn> {
    let mut cols = vec![
        TableColumn::new("type", "Type").mobile_priority(),
        TableColumn::new("product", "Article").mobile_priority(),
        TableColumn::new("warehouse", "Dépôt"),
        TableColumn::new("status", "Statut"),
        TableColumn::new("created_at", "Détectée le"),
    ];
    if can_manage {
        cols.push(TableColumn::new("actions", "Action").with_align(ColumnAlign::Right));
    }
    cols
}

fn render_alert_row_cells(
    alert: &AlertDto,
    can_manage: bool,
    on_ack: Callback<String>,
) -> Vec<AnyView> {
    let (type_lbl, type_tone) = alert_type_presentation(&alert.alert_type);
    let (st_lbl, st_tone) = alert_status_presentation(&alert.status);
    let created_txt = format_iso_utc_dakar(&alert.created_at.to_rfc3339());
    let sku_sub = alert.product_sku.clone().unwrap_or_default();
    let wh_sub = alert.warehouse_code.clone().unwrap_or_default();
    let can_ack = can_manage && alert.status == "open";
    let aid_btn = alert.id.to_string();

    let mut cells = vec![
        view! { <StatusPill tone=type_tone label=type_lbl /> }.into_any(),
        view! {
            <div class="products-cell-main">
                <span class="products-cell-title">{alert.product_name.clone()}</span>
                {(!sku_sub.is_empty()).then(|| view! { <span class="products-cell-sub tnum">{sku_sub}</span> })}
            </div>
        }
        .into_any(),
        view! {
            <div class="products-cell-main">
                <span class="products-cell-title">{alert.warehouse_name.clone()}</span>
                {(!wh_sub.is_empty()).then(|| view! { <span class="products-cell-sub tnum">{wh_sub}</span> })}
            </div>
        }
        .into_any(),
        view! { <StatusPill tone=st_tone label=st_lbl /> }.into_any(),
        view! { <span class="tnum">{created_txt}</span> }.into_any(),
    ];

    if can_manage {
        let aid_attr = alert.id.to_string();
        cells.push(
            view! {
                <div class="stock-row-actions" data-alert-id=aid_attr>
                    {if can_ack {
                        view! {
                            <Button
                                variant=ButtonVariant::Secondary
                                size=Size::Sm
                                test_id="btn-ack-alert"
                                on_click=Callback::new(move |_| on_ack.run(aid_btn.clone()))
                            >
                                "Acquitter"
                            </Button>
                        }
                        .into_any()
                    } else {
                        view! { <span class="products-cell-sub">{st_lbl}</span> }.into_any()
                    }}
                </div>
            }
            .into_any(),
        );
    }
    cells
}

pub(crate) fn build_cursor_pagination(
    empty_items: bool,
    history_len: usize,
    has_more: bool,
    next_cursor: Option<String>,
) -> Option<CursorPagination> {
    if empty_items && history_len == 0 {
        return None;
    }
    Some(CursorPagination {
        has_prev: history_len > 0,
        has_next: has_more && next_cursor.is_some(),
        prev_cursor: Some(String::from(PREV_PAGE_SENTINEL)),
        next_cursor,
        page_summary: Some(format!("Page {}", history_len + 1)),
    })
}

pub(crate) fn render_filter_select(
    aria_label: &'static str,
    test_id: &'static str,
    value_sig: Signal<String>,
    options: &'static [(&'static str, &'static str)],
    on_change: Callback<String>,
) -> AnyView {
    view! {
        <select
            class="ui-select products-filter-select"
            aria-label=aria_label
            data-testid=test_id
            prop:value=move || value_sig.get()
            on:change=move |ev| on_change.run(event_target_value(&ev))
        >
            {options
                .iter()
                .map(|&(val, label)| view! { <option value=val>{label}</option> })
                .collect_view()}
        </select>
    }
    .into_any()
}

pub(crate) fn render_dyn_filter_select(
    aria_label: &'static str,
    test_id: &'static str,
    value_sig: Signal<String>,
    empty_label: &'static str,
    options: Signal<Vec<(String, String)>>,
    on_change: Callback<String>,
) -> AnyView {
    view! {
        <select
            class="ui-select products-filter-select"
            aria-label=aria_label
            data-testid=test_id
            prop:value=move || value_sig.get()
            on:change=move |ev| on_change.run(event_target_value(&ev))
        >
            <option value="">{empty_label}</option>
            {move || {
                options
                    .get()
                    .into_iter()
                    .map(|(id, name)| view! { <option value=id>{name}</option> })
                    .collect_view()
            }}
        </select>
    }
    .into_any()
}

#[derive(Clone, Copy)]
pub(crate) struct LabeledDynSelectProps {
    pub id: &'static str,
    pub label: &'static str,
    pub test_id: &'static str,
    pub empty_option: Option<&'static str>,
    pub value: Signal<String>,
    pub options: Signal<Vec<(String, String)>>,
    pub on_change: Callback<String>,
}

pub(crate) fn render_labeled_dyn_select(props: LabeledDynSelectProps) -> AnyView {
    let LabeledDynSelectProps {
        id,
        label,
        test_id,
        empty_option,
        value,
        options,
        on_change,
    } = props;
    view! {
        <div class="products-field">
            <label class="ui-label" for=id>{label}</label>
            <select
                id=id
                class="ui-select"
                data-testid=test_id
                prop:value=move || value.get()
                on:change=move |ev| on_change.run(event_target_value(&ev))
            >
                {empty_option.map(|lbl| view! { <option value="">{lbl}</option> })}
                {move || {
                    options
                        .get()
                        .into_iter()
                        .map(|(opt_id, opt_label)| view! { <option value=opt_id>{opt_label}</option> })
                        .collect_view()
                }}
            </select>
        </div>
    }
    .into_any()
}

pub(crate) fn render_labeled_static_select(
    id: &'static str,
    label: &'static str,
    test_id: &'static str,
    value: String,
    options: &'static [(&'static str, &'static str)],
    on_change: Callback<String>,
) -> AnyView {
    view! {
        <div class="products-field">
            <label class="ui-label" for=id>{label}</label>
            <select
                id=id
                class="ui-select"
                data-testid=test_id
                prop:value=value
                on:change=move |ev| on_change.run(event_target_value(&ev))
            >
                {options
                    .iter()
                    .map(|&(val, opt_label)| view! { <option value=val>{opt_label}</option> })
                    .collect_view()}
            </select>
        </div>
    }
    .into_any()
}

#[derive(Clone, Copy)]
pub(crate) struct LabeledInputProps {
    pub id: &'static str,
    pub label: &'static str,
    pub test_id: &'static str,
    pub inputmode: Option<&'static str>,
    pub placeholder: Option<&'static str>,
    pub numeric_class: bool,
    pub value: Signal<String>,
    pub on_input: Callback<String>,
}

pub(crate) fn render_labeled_text_input(props: LabeledInputProps) -> AnyView {
    let LabeledInputProps {
        id,
        label,
        test_id,
        inputmode,
        placeholder,
        numeric_class,
        value,
        on_input,
    } = props;
    let cls = if numeric_class {
        "ui-input tnum"
    } else {
        "ui-input"
    };
    view! {
        <div class="products-field">
            <label class="ui-label" for=id>{label}</label>
            <input
                id=id
                type="text"
                inputmode=inputmode
                class=cls
                placeholder=placeholder
                data-testid=test_id
                prop:value=move || value.get()
                on:input=move |ev| on_input.run(event_target_value(&ev))
            />
        </div>
    }
    .into_any()
}

pub(crate) fn render_modal_form_footer(
    submitting: bool,
    cancel_label: &'static str,
    submit_label: &'static str,
    submit_variant: ButtonVariant,
    submit_test_id: &'static str,
    on_cancel: Callback<()>,
) -> AnyView {
    view! {
        <footer class="ui-dialog-footer">
            <Button
                variant=ButtonVariant::Secondary
                disabled=submitting
                on_click=Callback::new(move |_| on_cancel.run(()))
            >
                {cancel_label}
            </Button>
            <Button
                variant=submit_variant
                button_type="submit"
                loading=submitting
                test_id=submit_test_id
            >
                {submit_label}
            </Button>
        </footer>
    }
    .into_any()
}

fn render_alerts_toolbar(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
    wh_param: Signal<Option<String>>,
    on_alerts_count_change: Callback<u32>,
) -> AnyView {
    const STATUS_OPTS: &[(&str, &str)] = &[
        ("", "Tous les statuts"),
        ("open", "Ouvertes"),
        ("acknowledged", "Acquittées"),
        ("resolved", "Résolues"),
    ];
    const TYPE_OPTS: &[(&str, &str)] = &[
        ("", "Tous les types"),
        ("out_of_stock", "Rupture"),
        ("low_stock", "Stock bas"),
        ("expired", "Lot périmé"),
        ("expiry_j7", "Péremption J-7"),
        ("expiry_j30", "Péremption J-30"),
    ];
    view! {
        <div class="stock-toolbar">
            <div class="products-filters alerts-filters">
                {render_filter_select(
                    "Filtrer par statut d'alerte",
                    "alerts-filter-status",
                    Signal::derive(move || signals.alerts.get().status_filter),
                    STATUS_OPTS,
                    Callback::new(move |val| {
                        signals.alerts.update(|s| {
                            s.status_filter = val;
                            s.current_cursor = None;
                            s.history.clear();
                        });
                        load_alerts_list(session_sv, signals, wh_param.get_untracked(), on_alerts_count_change);
                    }),
                )}
                {render_filter_select(
                    "Filtrer par type d'alerte",
                    "alerts-filter-type",
                    Signal::derive(move || signals.alerts.get().type_filter),
                    TYPE_OPTS,
                    Callback::new(move |val| {
                        signals.alerts.update(|s| {
                            s.type_filter = val;
                            s.current_cursor = None;
                            s.history.clear();
                        });
                        load_alerts_list(session_sv, signals, wh_param.get_untracked(), on_alerts_count_change);
                    }),
                )}
            </div>
        </div>
    }
    .into_any()
}

fn render_alerts_tab_content(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
    wh_param: Signal<Option<String>>,
    can_manage: bool,
    on_alerts_count_change: Callback<u32>,
) -> AnyView {
    let toast = use_toast();
    let table_state = Signal::derive(move || {
        let s = signals.alerts.get();
        if s.loading {
            return TableState::Loading { expected_rows: 6 };
        }
        if let Some(err) = s.error {
            return TableState::Error {
                title: String::from("Impossible de charger les alertes"),
                message: err,
                on_retry: Some(Callback::new(move |()| {
                    load_alerts_list(
                        session_sv,
                        signals,
                        wh_param.get_untracked(),
                        on_alerts_count_change,
                    );
                })),
            };
        }
        if s.items.is_empty() {
            return TableState::Empty {
                title: String::from("Aucune alerte pour ces critères"),
                description: String::from(
                    "Aucune rupture, seuil bas ou péremption active ne correspond au filtre.",
                ),
                illustration: EmptyIllustration::SearchEmpty,
            };
        }
        TableState::Ready(s.items)
    });

    let pagination = Signal::derive(move || {
        let s = signals.alerts.get();
        build_cursor_pagination(
            s.items.is_empty(),
            s.history.len(),
            s.has_more,
            s.next_cursor,
        )
    });

    let on_ack = Callback::new(move |id: String| {
        acknowledge_single_alert(
            id,
            session_sv,
            signals,
            wh_param,
            on_alerts_count_change,
            toast,
        );
    });

    view! {
        <SurfacePanel aria_label="Liste des alertes de stock et péremption">
            {render_alerts_toolbar(session_sv, signals, wh_param, on_alerts_count_change)}
            <DataTable
                caption="Alertes de seuils et de péremption"
                columns=alert_table_columns(can_manage)
                state=table_state
                key_fn=|a: &AlertDto| a.id.to_string()
                row_cells=move |a: &AlertDto| render_alert_row_cells(a, can_manage, on_ack)
                pagination=pagination
                on_page=Callback::new(move |cursor: String| {
                    signals.alerts.update(|s| {
                        if cursor == PREV_PAGE_SENTINEL {
                            s.current_cursor = s.history.pop().flatten();
                        } else {
                            s.history.push(s.current_cursor.take());
                            s.current_cursor = Some(cursor);
                        }
                    });
                    load_alerts_list(
                        session_sv,
                        signals,
                        wh_param.get_untracked(),
                        on_alerts_count_change,
                    );
                })
                sticky_header=true
                density=TableDensity::Comfortable
                row_action=Callback::new(move |alert: AlertDto| {
                    signals.alerts.update(|s| s.selected = Some(alert));
                })
            />
        </SurfacePanel>
    }
    .into_any()
}

fn rule_table_columns() -> Vec<TableColumn> {
    vec![
        TableColumn::new("rule_type", "Type").mobile_priority(),
        TableColumn::new("scope", "Périmètre").mobile_priority(),
        TableColumn::new("warehouse", "Dépôt"),
        TableColumn::new("threshold", "Seuil / Délai"),
        TableColumn::new("channels", "Canaux"),
        TableColumn::new("status", "État"),
        TableColumn::new("actions", "Actions").with_align(ColumnAlign::Right),
    ]
}

fn resolve_rule_scope_label(
    rule: &AlertRuleDto,
    products: &[(String, String)],
    categories: &[(String, String)],
) -> String {
    if let Some(pid) = rule.product_id {
        let key = pid.to_string();
        return products
            .iter()
            .find(|(id, _)| id == &key)
            .map_or_else(|| format!("Article {}", &key[..8]), |(_, lbl)| lbl.clone());
    }
    if let Some(cid) = rule.category_id {
        let key = cid.to_string();
        return categories.iter().find(|(id, _)| id == &key).map_or_else(
            || format!("Catégorie {}", &key[..8]),
            |(_, lbl)| lbl.clone(),
        );
    }
    String::from("Global (tous articles)")
}

fn resolve_rule_warehouse_label(rule: &AlertRuleDto, warehouses: &[WarehouseDto]) -> String {
    let Some(wid) = rule.warehouse_id else {
        return String::from("Tous les dépôts");
    };
    warehouses
        .iter()
        .find(|w| w.id == wid)
        .map_or_else(|| wid.to_string(), |w| format!("{} — {}", w.code, w.name))
}

fn render_rule_row_cells(
    rule: &AlertRuleDto,
    signals: AlertsSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
) -> Vec<AnyView> {
    let type_lbl = if rule.rule_type == "expiry" {
        "Péremption"
    } else {
        "Stock bas"
    };
    let type_tone = if rule.rule_type == "expiry" {
        Tone::Warning
    } else {
        Tone::Info
    };
    let products = signals.products.get_untracked();
    let categories = signals.categories.get_untracked();
    let wh_list = warehouses.get_untracked();
    let scope_lbl = resolve_rule_scope_label(rule, &products, &categories);
    let wh_lbl = resolve_rule_warehouse_label(rule, &wh_list);
    let threshold_lbl = if rule.rule_type == "expiry" {
        format!(
            "J-{} / J-{}",
            rule.expiry_warning_days.unwrap_or(30),
            rule.expiry_critical_days.unwrap_or(7)
        )
    } else {
        let millis = rule.min_threshold_millis.unwrap_or(0);
        if millis == 0 {
            String::from("0 (désactivé)")
        } else {
            format_quantity_millis_fr(millis, NARROW_NO_BREAK_SPACE)
        }
    };
    let channels_lbl = rule
        .channels
        .iter()
        .map(|c| channel_label_fr(c))
        .collect::<Vec<_>>()
        .join(" · ");
    let active_lbl = if rule.is_active { "Active" } else { "Inactive" };
    let active_tone = if rule.is_active {
        Tone::Success
    } else {
        Tone::Neutral
    };
    let r_edit = rule.clone();
    let r_del = rule.clone();
    let rid_attr = rule.id.to_string();

    vec![
        view! { <StatusPill tone=type_tone label=type_lbl /> }.into_any(),
        view! { <span class="products-cell-title">{scope_lbl}</span> }.into_any(),
        view! { <span class="products-cell-sub">{wh_lbl}</span> }.into_any(),
        view! { <span class="tnum">{threshold_lbl}</span> }.into_any(),
        view! { <span class="products-cell-sub">{channels_lbl}</span> }.into_any(),
        view! { <StatusPill tone=active_tone label=active_lbl /> }.into_any(),
        view! {
            <div class="stock-row-actions" data-rule-id=rid_attr>
                <Button
                    variant=ButtonVariant::Secondary
                    size=Size::Sm
                    test_id="btn-edit-alert-rule"
                    on_click=Callback::new(move |_| {
                        signals.rules.update(|s| {
                            s.form = Some(AlertRuleFormState::from_existing(&r_edit));
                        });
                    })
                >
                    "Modifier"
                </Button>
                <Button
                    variant=ButtonVariant::Ghost
                    size=Size::Sm
                    test_id="btn-delete-alert-rule"
                    on_click=Callback::new(move |_| {
                        signals.rules.update(|s| s.delete_confirm = Some(r_del.clone()));
                    })
                >
                    "Supprimer"
                </Button>
            </div>
        }
        .into_any(),
    ]
}

fn render_rules_tab_content(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
    active_warehouse: Signal<String>,
) -> AnyView {
    let table_state = Signal::derive(move || {
        let s = signals.rules.get();
        if s.loading {
            return TableState::Loading { expected_rows: 4 };
        }
        if let Some(err) = s.error {
            return TableState::Error {
                title: String::from("Impossible de charger les règles d'alerte"),
                message: err,
                on_retry: Some(Callback::new(move |()| {
                    load_alert_rules(session_sv, signals);
                })),
            };
        }
        if s.items.is_empty() {
            return TableState::Empty {
                title: String::from("Aucune règle configurée"),
                description: String::from(
                    "Créez une règle de seuil de stock ou de péremption pour alerter l'équipe.",
                ),
                illustration: EmptyIllustration::Catalogue,
            };
        }
        TableState::Ready(s.items)
    });

    view! {
        <SurfacePanel aria_label="Configuration des règles d'alerte">
            <div class="stock-toolbar">
                <p class="products-detail-desc">
                    "Seuils de stock et fenêtres de péremption (destinataires Admin / Gestionnaire uniquement)."
                </p>
                <div class="stock-toolbar-actions">
                    <Button
                        variant=ButtonVariant::Primary
                        size=Size::Sm
                        test_id="btn-new-alert-rule"
                        on_click=Callback::new(move |_| {
                            let wh = filter_warehouse_param(&active_warehouse.get_untracked())
                                .map_or_default(str::to_owned);
                            signals.rules.update(|s| {
                                s.form = Some(AlertRuleFormState::new_create(wh));
                            });
                        })
                    >
                        "+ Nouvelle règle"
                    </Button>
                </div>
            </div>
            <DataTable
                caption="Règles d'alerte configurées"
                columns=rule_table_columns()
                state=table_state
                key_fn=|r: &AlertRuleDto| r.id.to_string()
                row_cells=move |r: &AlertRuleDto| render_rule_row_cells(r, signals, warehouses)
                sticky_header=true
                density=TableDensity::Comfortable
            />
        </SurfacePanel>
    }
    .into_any()
}

fn notification_table_columns() -> Vec<TableColumn> {
    vec![
        TableColumn::new("created_at", "Date (Dakar)").mobile_priority(),
        TableColumn::new("channel", "Canal"),
        TableColumn::new("recipient", "Destinataire").mobile_priority(),
        TableColumn::new("status", "Statut"),
        TableColumn::new("attempts", "Essais").with_align(ColumnAlign::Right),
        TableColumn::new("detail", "Détail / Erreur"),
        TableColumn::new("actions", "Action").with_align(ColumnAlign::Right),
    ]
}

fn retry_failed_notification(
    notif_id: String,
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
    toast: Option<ToastContext>,
) {
    if signals.notifications.get_untracked().retrying_id.is_some() {
        return;
    }
    signals
        .notifications
        .update(|s| s.retrying_id = Some(notif_id.clone()));
    let client = session_sv.with_value(SessionManager::api_client);
    spawn_client_task(async move {
        match client.retry_notification(&notif_id).await {
            Ok(updated) => {
                let _ = signals.notifications.try_update(|s| {
                    s.retrying_id = None;
                    if let Some(item) = s.items.iter_mut().find(|n| n.id == updated.id) {
                        *item = updated;
                    }
                });
                if let Some(t) = toast {
                    t.success("Notification remise en file d'envoi");
                }
            }
            Err(err) => {
                let _ = signals.notifications.try_update(|s| s.retrying_id = None);
                if let Some(t) = toast {
                    t.error("Relance impossible", err.user_message());
                }
            }
        }
    });
}

fn render_notification_row_cells(
    notif: &NotificationOutboxDto,
    signals: AlertsSignals,
    on_retry: Callback<String>,
) -> Vec<AnyView> {
    let dt_txt = format_iso_utc_dakar(&notif.created_at.to_rfc3339());
    let ch_lbl = channel_label_fr(&notif.channel);
    let (st_lbl, st_tone) = notification_status_presentation(&notif.status);
    let attempts_txt = format!("{}/{}", notif.attempts, notif.max_attempts);
    let subject = notif
        .payload
        .get("subject")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let detail_txt = notif
        .last_error
        .clone()
        .or(subject)
        .unwrap_or_else(|| String::from("—"));
    let quota_badge = notif.quota_exceeded.then(|| {
        notif.fallback_channel.as_deref().map_or_else(
            || String::from("Plafond SMS"),
            |fb| format!("Plafond SMS → {}", channel_label_fr(fb)),
        )
    });
    let is_failed = notif.status == "failed";
    let nid = notif.id.to_string();
    let nid_btn = nid.clone();
    let retrying_sig = Signal::derive(move || {
        signals.notifications.get().retrying_id.as_deref() == Some(nid.as_str())
    });

    vec![
        view! { <span class="tnum">{dt_txt}</span> }.into_any(),
        view! { <span class="products-cell-title">{ch_lbl}</span> }.into_any(),
        view! { <span class="products-cell-sub">{notif.recipient.clone()}</span> }.into_any(),
        view! {
            <div class="products-cell-main">
                <StatusPill tone=st_tone label=st_lbl />
                {quota_badge.map(|msg| view! { <span class="stock-warn-sub">{msg}</span> })}
            </div>
        }
        .into_any(),
        view! { <span class="tnum">{attempts_txt}</span> }.into_any(),
        view! { <span class="products-cell-sub">{detail_txt}</span> }.into_any(),
        view! {
            <div class="stock-row-actions">
                {if is_failed {
                    view! {
                        <Button
                            variant=ButtonVariant::Secondary
                            size=Size::Sm
                            loading=retrying_sig
                            test_id="btn-retry-notification"
                            on_click=Callback::new(move |_| on_retry.run(nid_btn.clone()))
                        >
                            "Relancer"
                        </Button>
                    }
                    .into_any()
                } else {
                    view! { <span class="products-cell-sub">{st_lbl}</span> }.into_any()
                }}
            </div>
        }
        .into_any(),
    ]
}

fn render_notifications_toolbar(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
) -> AnyView {
    const NOTIF_STATUS_OPTS: &[(&str, &str)] = &[
        ("", "Tous les statuts"),
        ("pending", "En attente"),
        ("processing", "En cours"),
        ("sent", "Envoyées"),
        ("failed", "En échec"),
    ];
    const CHANNEL_OPTS: &[(&str, &str)] = &[
        ("", "Tous les canaux"),
        ("in_app", "Dans l'app"),
        ("email", "E-mail"),
        ("sms", "SMS"),
    ];
    view! {
        <div class="stock-toolbar">
            <div class="products-filters alerts-filters">
                {render_filter_select(
                    "Filtrer par statut d'envoi",
                    "notif-filter-status",
                    Signal::derive(move || signals.notifications.get().status_filter),
                    NOTIF_STATUS_OPTS,
                    Callback::new(move |val| {
                        signals.notifications.update(|s| {
                            s.status_filter = val;
                            s.current_cursor = None;
                            s.history.clear();
                        });
                        load_notifications_list(session_sv, signals);
                    }),
                )}
                {render_filter_select(
                    "Filtrer par canal",
                    "notif-filter-channel",
                    Signal::derive(move || signals.notifications.get().channel_filter),
                    CHANNEL_OPTS,
                    Callback::new(move |val| {
                        signals.notifications.update(|s| {
                            s.channel_filter = val;
                            s.current_cursor = None;
                            s.history.clear();
                        });
                        load_notifications_list(session_sv, signals);
                    }),
                )}
            </div>
        </div>
    }
    .into_any()
}

fn render_notifications_tab_content(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
) -> AnyView {
    let toast = use_toast();
    let table_state = Signal::derive(move || {
        let s = signals.notifications.get();
        if s.loading {
            return TableState::Loading { expected_rows: 6 };
        }
        if let Some(err) = s.error {
            return TableState::Error {
                title: String::from("Impossible de charger la file d'envoi"),
                message: err,
                on_retry: Some(Callback::new(move |()| {
                    load_notifications_list(session_sv, signals);
                })),
            };
        }
        if s.items.is_empty() {
            return TableState::Empty {
                title: String::from("Aucune notification dans la file"),
                description: String::from(
                    "Les notifications générées par les alertes apparaissent ici avec leur statut.",
                ),
                illustration: EmptyIllustration::SearchEmpty,
            };
        }
        TableState::Ready(s.items)
    });

    let pagination = Signal::derive(move || {
        let s = signals.notifications.get();
        build_cursor_pagination(
            s.items.is_empty(),
            s.history.len(),
            s.has_more,
            s.next_cursor,
        )
    });

    let on_retry = Callback::new(move |id: String| {
        retry_failed_notification(id, session_sv, signals, toast);
    });

    view! {
        <SurfacePanel aria_label="Supervision de la file d'envoi des notifications">
            {render_notifications_toolbar(session_sv, signals)}
            <DataTable
                caption="File d'expédition des notifications (Admin)"
                columns=notification_table_columns()
                state=table_state
                key_fn=|n: &NotificationOutboxDto| n.id.to_string()
                row_cells=move |n: &NotificationOutboxDto| render_notification_row_cells(n, signals, on_retry)
                pagination=pagination
                on_page=Callback::new(move |cursor: String| {
                    signals.notifications.update(|s| {
                        if cursor == PREV_PAGE_SENTINEL {
                            s.current_cursor = s.history.pop().flatten();
                        } else {
                            s.history.push(s.current_cursor.take());
                            s.current_cursor = Some(cursor);
                        }
                    });
                    load_notifications_list(session_sv, signals);
                })
                sticky_header=true
                density=TableDensity::Comfortable
            />
        </SurfacePanel>
    }
    .into_any()
}

fn render_alert_drawer_content(
    signals: AlertsSignals,
    can_manage: bool,
    on_ack: Callback<String>,
) -> AnyView {
    let Some(alert) = signals.alerts.get().selected else {
        return ().into_any();
    };
    let (type_lbl, type_tone) = alert_type_presentation(&alert.alert_type);
    let (st_lbl, st_tone) = alert_status_presentation(&alert.status);
    let (sev_lbl, sev_tone) = alert_severity_presentation(&alert.severity);
    let created_txt = format_iso_utc_dakar(&alert.created_at.to_rfc3339());
    let can_ack = can_manage && alert.status == "open";
    let aid = alert.id.to_string();
    let ack_busy = Signal::derive(move || signals.alerts.get().acknowledging);

    view! {
        <div class="products-drawer-body" data-testid="alert-detail-drawer">
            <div class="products-detail-head">
                <StatusPill tone=type_tone label=type_lbl />
                <StatusPill tone=sev_tone label=sev_lbl />
                <StatusPill tone=st_tone label=st_lbl />
            </div>

            {can_manage.then(|| alert.message.clone()).flatten().map(|msg| {
                view! { <p class="products-detail-desc">{msg}</p> }
            })}

            <dl class="products-dl tnum">
                <div class="products-dl-row">
                    <dt>"Article"</dt>
                    <dd>{alert.product_name.clone()}</dd>
                </div>
                {can_manage.then(|| alert.product_sku.clone()).flatten().map(|sku| view! {
                    <div class="products-dl-row">
                        <dt>"SKU"</dt>
                        <dd>{sku}</dd>
                    </div>
                })}
                <div class="products-dl-row">
                    <dt>"Dépôt"</dt>
                    <dd>{alert.warehouse_name.clone()}</dd>
                </div>
                {can_manage.then(|| alert.batch_number.clone()).flatten().map(|bn| view! {
                    <div class="products-dl-row">
                        <dt>"Lot concerné"</dt>
                        <dd>{format!("{bn} (exp. {})", format_opt_date(alert.expiry_date))}</dd>
                    </div>
                })}
                <div class="products-dl-row">
                    <dt>"Détectée le (Dakar)"</dt>
                    <dd>{created_txt}</dd>
                </div>
                {can_manage.then_some(alert.acknowledged_at).flatten().map(|ts| view! {
                    <div class="products-dl-row">
                        <dt>"Acquittée le"</dt>
                        <dd>{format_iso_utc_dakar(&ts.to_rfc3339())}</dd>
                    </div>
                })}
                {can_manage.then_some(alert.resolved_at).flatten().map(|ts| view! {
                    <div class="products-dl-row">
                        <dt>"Résolue le"</dt>
                        <dd>{format_iso_utc_dakar(&ts.to_rfc3339())}</dd>
                    </div>
                })}
            </dl>

            {can_ack.then(|| view! {
                <div class="products-drawer-actions">
                    <Button
                        variant=ButtonVariant::Primary
                        size=Size::Sm
                        loading=ack_busy
                        test_id="btn-drawer-ack-alert"
                        on_click=Callback::new(move |_| on_ack.run(aid.clone()))
                    >
                        "Acquitter cette alerte"
                    </Button>
                </div>
            })}
        </div>
    }
    .into_any()
}

fn render_rule_target_picker(
    scope: &str,
    cat_val: String,
    prod_val: String,
    signals: AlertsSignals,
) -> AnyView {
    if scope == "category" {
        return render_labeled_dyn_select(LabeledDynSelectProps {
            id: "rule-cat",
            label: "Catégorie *",
            test_id: "rule-category",
            empty_option: Some("Choisir une catégorie…"),
            value: Signal::stored(cat_val),
            options: Signal::derive(move || signals.categories.get()),
            on_change: Callback::new(move |val| {
                signals.rules.update(|s| {
                    if let Some(f) = &mut s.form {
                        f.category_id = val;
                    }
                });
            }),
        });
    }
    if scope == "product" {
        return render_labeled_dyn_select(LabeledDynSelectProps {
            id: "rule-prod",
            label: "Article *",
            test_id: "rule-product",
            empty_option: Some("Choisir un article…"),
            value: Signal::stored(prod_val),
            options: Signal::derive(move || signals.products.get()),
            on_change: Callback::new(move |val| {
                signals.rules.update(|s| {
                    if let Some(f) = &mut s.form {
                        f.product_id = val;
                    }
                });
            }),
        });
    }
    ().into_any()
}

fn render_rule_scope_fields(
    form: &AlertRuleFormState,
    signals: AlertsSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
) -> AnyView {
    const RULE_TYPES: &[(&str, &str)] = &[
        ("low_stock", "Seuil de stock bas"),
        ("expiry", "Péremption lots"),
    ];
    const RULE_SCOPES: &[(&str, &str)] = &[
        ("global", "Global (tous articles)"),
        ("category", "Par catégorie"),
        ("product", "Par article"),
    ];

    let is_edit = form.edit_id.is_some();
    let rule_type = form.rule_type.clone();
    let scope = form.scope.clone();
    let wh_val = form.warehouse_id.clone();
    let target_picker = render_rule_target_picker(
        &scope,
        form.category_id.clone(),
        form.product_id.clone(),
        signals,
    );

    if is_edit {
        return view! {
            <p class="products-detail-desc">
                "Modification des seuils, canaux, destinataires et activation de la règle."
            </p>
        }
        .into_any();
    }

    let wh_options = Signal::derive(move || {
        warehouses
            .get()
            .into_iter()
            .map(|w| (w.id.to_string(), format!("{} — {}", w.code, w.name)))
            .collect::<Vec<_>>()
    });

    view! {
        <div class="products-form-grid">
            <div class="products-form-row">
                {render_labeled_static_select(
                    "rule-type",
                    "Type de règle *",
                    "rule-type",
                    rule_type,
                    RULE_TYPES,
                    Callback::new(move |val| {
                        signals.rules.update(|s| {
                            if let Some(f) = &mut s.form {
                                f.rule_type = val;
                            }
                        });
                    }),
                )}
                {render_labeled_dyn_select(LabeledDynSelectProps {
                    id: "rule-wh",
                    label: "Dépôt ciblé",
                    test_id: "rule-warehouse",
                    empty_option: Some("Tous les dépôts"),
                    value: Signal::stored(wh_val),
                    options: wh_options,
                    on_change: Callback::new(move |val| {
                        signals.rules.update(|s| {
                            if let Some(f) = &mut s.form {
                                f.warehouse_id = val;
                            }
                        });
                    }),
                })}
            </div>

            <div class="products-form-row">
                {render_labeled_static_select(
                    "rule-scope",
                    "Cible *",
                    "rule-scope",
                    scope,
                    RULE_SCOPES,
                    Callback::new(move |val| {
                        signals.rules.update(|s| {
                            if let Some(f) = &mut s.form {
                                f.scope = val;
                            }
                        });
                    }),
                )}

                {target_picker}
            </div>
        </div>
    }
    .into_any()
}

fn render_rule_thresholds_fields(form: &AlertRuleFormState, signals: AlertsSignals) -> AnyView {
    let min_val = form.min_threshold.clone();
    let warn_val = form.expiry_warning_days.clone();
    let crit_val = form.expiry_critical_days.clone();
    let zero_warn = form.shows_zero_threshold_warning();

    if form.rule_type == "expiry" {
        return view! {
            <div class="products-form-row">
                {render_labeled_text_input(LabeledInputProps {
                    id: "rule-warn-days",
                    label: "Avertissement (jours avant exp.) *",
                    test_id: "rule-expiry-warning",
                    inputmode: Some("numeric"),
                    placeholder: None,
                    numeric_class: true,
                    value: Signal::stored(warn_val),
                    on_input: Callback::new(move |val| {
                        signals.rules.update(|s| {
                            if let Some(f) = &mut s.form {
                                f.expiry_warning_days = val;
                            }
                        });
                    }),
                })}
                {render_labeled_text_input(LabeledInputProps {
                    id: "rule-crit-days",
                    label: "Critique (jours avant exp.) *",
                    test_id: "rule-expiry-critical",
                    inputmode: Some("numeric"),
                    placeholder: None,
                    numeric_class: true,
                    value: Signal::stored(crit_val),
                    on_input: Callback::new(move |val| {
                        signals.rules.update(|s| {
                            if let Some(f) = &mut s.form {
                                f.expiry_critical_days = val;
                            }
                        });
                    }),
                })}
            </div>
        }
        .into_any();
    }

    view! {
        <div class="products-form-grid">
            {render_labeled_text_input(LabeledInputProps {
                id: "rule-threshold",
                label: "Seuil d'alerte minimal (unités) *",
                test_id: "rule-min-threshold",
                inputmode: Some("decimal"),
                placeholder: None,
                numeric_class: true,
                value: Signal::stored(min_val),
                on_input: Callback::new(move |val| {
                    signals.rules.update(|s| {
                        if let Some(f) = &mut s.form {
                            f.min_threshold = val;
                        }
                    });
                }),
            })}
            {zero_warn.then(|| view! {
                <AlertBanner
                    tone=Tone::Warning
                    title="Seuil à 0"
                    message=Signal::stored(String::from(
                        "Un seuil à 0 désactive les alertes de stock bas et de rupture sur cette cible (AL5).",
                    ))
                />
            })}
        </div>
    }
    .into_any()
}

fn render_rule_channels_and_roles(form: &AlertRuleFormState, signals: AlertsSignals) -> AnyView {
    const CHANNELS: &[(&str, &str)] = &[
        ("in_app", "Dans l'application"),
        ("email", "E-mail"),
        ("sms", "SMS"),
    ];
    const ROLES: &[(&str, &str)] = &[
        ("admin", "Administrateurs"),
        ("stock_manager", "Gestionnaires de stock"),
    ];
    let is_active = form.is_active;

    view! {
        <div class="products-form-row">
            <div class="products-field">
                <span class="ui-label">"Canaux actifs *"</span>
                <div class="products-form-checks">
                    {CHANNELS.iter().map(|&(key, label)| {
                        let checked = has_item(&form.channels, key);
                        view! {
                            <Checkbox
                                label=label
                                checked=Signal::stored(checked)
                                on_change=Callback::new(move |val| {
                                    signals.rules.update(|s| {
                                        if let Some(f) = &mut s.form {
                                            toggle_string_item(&mut f.channels, key, val);
                                        }
                                    });
                                })
                            />
                        }
                    }).collect_view()}
                </div>
            </div>
            <div class="products-field">
                <span class="ui-label">"Destinataires habilités *"</span>
                <div class="products-form-checks">
                    {ROLES.iter().map(|&(key, label)| {
                        let checked = has_item(&form.recipient_roles, key);
                        view! {
                            <Checkbox
                                label=label
                                checked=Signal::stored(checked)
                                on_change=Callback::new(move |val| {
                                    signals.rules.update(|s| {
                                        if let Some(f) = &mut s.form {
                                            toggle_string_item(&mut f.recipient_roles, key, val);
                                        }
                                    });
                                })
                            />
                        }
                    }).collect_view()}
                    <Checkbox
                        label="Règle active"
                        checked=Signal::stored(is_active)
                        on_change=Callback::new(move |checked| {
                            signals.rules.update(|s| {
                                if let Some(f) = &mut s.form {
                                    f.is_active = checked;
                                }
                            });
                        })
                    />
                </div>
            </div>
        </div>
    }
    .into_any()
}

fn render_rule_modal_form(
    form: AlertRuleFormState,
    signals: AlertsSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
    on_submit: Callback<()>,
) -> AnyView {
    let scope_fields = render_rule_scope_fields(&form, signals, warehouses);
    let threshold_fields = render_rule_thresholds_fields(&form, signals);
    let channels_fields = render_rule_channels_and_roles(&form, signals);
    let submitting = form.submitting;
    let error = form.error;
    let is_edit = form.edit_id.is_some();

    view! {
        <form
            class="products-form-grid"
            on:submit=move |ev: leptos::ev::SubmitEvent| {
                ev.prevent_default();
                on_submit.run(());
            }
        >
            {scope_fields}
            {threshold_fields}
            {channels_fields}

            {error.map(|msg| view! { <p class="ui-field-error" role="alert">{msg}</p> })}

            {render_modal_form_footer(
                submitting,
                "Annuler",
                if is_edit { "Enregistrer la règle" } else { "Créer la règle" },
                ButtonVariant::Primary,
                "btn-submit-alert-rule",
                Callback::new(move |()| signals.rules.update(|s| s.form = None)),
            )}
        </form>
    }
    .into_any()
}

fn set_rule_form_error(signals: AlertsSignals, msg: String) {
    let _ = signals.rules.try_update(|s| {
        if let Some(f) = &mut s.form {
            f.submitting = false;
            f.error = Some(msg);
        }
    });
}

fn submit_alert_rule_form(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
    toast: Option<ToastContext>,
) {
    let Some(form) = signals.rules.get_untracked().form else {
        return;
    };
    if form.submitting {
        return;
    }
    let client = session_sv.with_value(SessionManager::api_client);
    if let Some(edit_id) = form.edit_id.clone() {
        let req = match build_update_rule_request(&form) {
            Ok(r) => r,
            Err(msg) => return set_rule_form_error(signals, msg),
        };
        signals.rules.update(|s| {
            if let Some(f) = &mut s.form {
                f.submitting = true;
                f.error = None;
            }
        });
        spawn_client_task(async move {
            match client.update_alert_rule(&edit_id, &req).await {
                Ok(_) => {
                    let _ = signals.rules.try_update(|s| s.form = None);
                    if let Some(t) = toast {
                        t.success("Règle d'alerte mise à jour");
                    }
                    load_alert_rules(session_sv, signals);
                }
                Err(err) => set_rule_form_error(signals, err.user_message()),
            }
        });
    } else {
        let req = match build_create_rule_request(&form) {
            Ok(r) => r,
            Err(msg) => return set_rule_form_error(signals, msg),
        };
        signals.rules.update(|s| {
            if let Some(f) = &mut s.form {
                f.submitting = true;
                f.error = None;
            }
        });
        spawn_client_task(async move {
            match client.create_alert_rule(&req).await {
                Ok(_) => {
                    let _ = signals.rules.try_update(|s| s.form = None);
                    if let Some(t) = toast {
                        t.success("Règle d'alerte créée");
                    }
                    load_alert_rules(session_sv, signals);
                }
                Err(err) => set_rule_form_error(signals, err.user_message()),
            }
        });
    }
}

fn render_alerts_overlays(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AlertsSignals,
    warehouses: Signal<Vec<WarehouseDto>>,
    wh_param: Signal<Option<String>>,
    can_manage: bool,
    on_alerts_count_change: Callback<u32>,
) -> AnyView {
    let toast = use_toast();
    let on_ack = Callback::new(move |id: String| {
        acknowledge_single_alert(
            id,
            session_sv,
            signals,
            wh_param,
            on_alerts_count_change,
            toast,
        );
    });
    let on_submit_rule = Callback::new(move |()| {
        submit_alert_rule_form(session_sv, signals, toast);
    });

    view! {
        <>
            <Drawer
                open=Signal::derive(move || signals.alerts.get().selected.is_some())
                title=Signal::derive(move || {
                    signals
                        .alerts
                        .get()
                        .selected
                        .map_or_else(|| String::from("Détail de l'alerte"), |a| a.product_name)
                })
                placement=DrawerPlacement::BottomSheetMobile
                on_close=Callback::new(move |()| {
                    signals.alerts.update(|s| s.selected = None);
                })
            >
                {move || render_alert_drawer_content(signals, can_manage, on_ack)}
            </Drawer>

            <Dialog
                open=Signal::derive(move || can_manage && signals.rules.get().form.is_some())
                title=Signal::derive(move || {
                    if signals.rules.get().form.is_some_and(|f| f.edit_id.is_some()) {
                        String::from("Modifier la règle d'alerte")
                    } else {
                        String::from("Nouvelle règle d'alerte")
                    }
                })
                size=DialogSize::Md
                on_close=Callback::new(move |()| {
                    if !signals.rules.get_untracked().form.is_some_and(|f| f.submitting) {
                        signals.rules.update(|s| s.form = None);
                    }
                })
            >
                {move || signals.rules.get().form.map(|form| {
                    render_rule_modal_form(form, signals, warehouses, on_submit_rule)
                })}
            </Dialog>

            <ConfirmDialog
                open=Signal::derive(move || can_manage && signals.rules.get().delete_confirm.is_some())
                title="Supprimer la règle d'alerte"
                message=Signal::stored(String::from(
                    "Cette règle cessera d'émettre de nouvelles notifications dès sa suppression.",
                ))
                confirm_label="Supprimer"
                confirm_variant=ButtonVariant::Danger
                submitting=Signal::derive(move || signals.rules.get().deleting)
                on_cancel=Callback::new(move |()| {
                    if !signals.rules.get_untracked().deleting {
                        signals.rules.update(|s| s.delete_confirm = None);
                    }
                })
                on_confirm=Callback::new(move |()| {
                    let Some(rule) = signals.rules.get_untracked().delete_confirm else {
                        return;
                    };
                    if signals.rules.get_untracked().deleting {
                        return;
                    }
                    signals.rules.update(|s| s.deleting = true);
                    let client = session_sv.with_value(SessionManager::api_client);
                    spawn_client_task(async move {
                        match client.delete_alert_rule(&rule.id.to_string()).await {
                            Ok(()) => {
                                let _ = signals.rules.try_update(|s| {
                                    s.deleting = false;
                                    s.delete_confirm = None;
                                });
                                if let Some(t) = toast {
                                    t.success("Règle d'alerte supprimée");
                                }
                                load_alert_rules(session_sv, signals);
                            }
                            Err(err) => {
                                let _ = signals.rules.try_update(|s| s.deleting = false);
                                if let Some(t) = toast {
                                    t.error("Suppression impossible", err.user_message());
                                }
                            }
                        }
                    });
                })
            />
        </>
    }
    .into_any()
}

fn build_tab_items(can_manage: bool, can_view_notifs: bool) -> Vec<TabItem> {
    let mut items = vec![TabItem::new("alerts", "Alertes")];
    if can_manage {
        items.push(TabItem::new("rules", "Règles d'alerte"));
    }
    if can_view_notifs {
        items.push(TabItem::new("notifications", "File d'envoi"));
    }
    items
}

fn resolve_active_wh_label(active: &str, warehouses: &[WarehouseDto]) -> String {
    if active == "all" || active.is_empty() {
        return String::from("Tous les dépôts");
    }
    warehouses
        .iter()
        .find(|w| w.id.to_string() == active)
        .map_or_else(
            || String::from("Dépôt sélectionné"),
            |w| format!("{} — {}", w.code, w.name),
        )
}

fn render_alerts_header(
    can_manage: bool,
    active_warehouse: Signal<String>,
    warehouses: Signal<Vec<WarehouseDto>>,
) -> AnyView {
    view! {
        <header class="workspace-header">
            <div>
                <h1 class="workspace-title">
                    {if can_manage { "Alertes & Notifications" } else { "Alertes du dépôt" }}
                </h1>
                <p class="workspace-subtitle">
                    {move || format!("Périmètre actif : {}", resolve_active_wh_label(&active_warehouse.get(), &warehouses.get()))}
                </p>
            </div>
        </header>
    }
    .into_any()
}

/// Page Alertes, Règles d'alerte et File de notifications (`/alerts`).
#[allow(clippy::too_many_arguments)]
#[component]
pub fn AlertsPage(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    role: UserRole,
    #[prop(into)] warehouses: Signal<Vec<WarehouseDto>>,
    #[prop(into)] warehouses_loading: Signal<bool>,
    #[prop(into)] active_warehouse: Signal<String>,
    on_alerts_count_change: Callback<u32>,
) -> impl IntoView {
    let can_manage = alerts_can_manage(role);
    let can_view_notifs = alerts_can_view_notifications(role);
    let signals = AlertsSignals::new();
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
            signals.alerts.update(|s| s.loading = false);
            return;
        }
        let wh = filter_warehouse_param(&active_wh).map(str::to_owned);
        if can_manage && tab == "rules" {
            load_rule_lookups_once(session_sv, signals);
            load_alert_rules(session_sv, signals);
        } else if can_view_notifs && tab == "notifications" {
            load_notifications_list(session_sv, signals);
        } else {
            load_alerts_list(session_sv, signals, wh, on_alerts_count_change);
        }
    });

    let no_warehouse_access = Signal::derive(move || {
        !warehouses_loading.get() && warehouses.get().is_empty() && role != UserRole::Admin
    });
    let tab_items = Signal::stored(build_tab_items(can_manage, can_view_notifs));

    view! {
        <div class="workspace-stack" data-testid="alerts-page">
            {render_alerts_header(can_manage, active_warehouse, warehouses)}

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
                    return render_alerts_tab_content(session_sv, signals, wh_param, false, on_alerts_count_change);
                }

                view! {
                    <div class="stock-tabs-wrap">
                        <Tabs
                            items=tab_items
                            active=Signal::derive(move || signals.active_tab.get())
                            variant=TabsStyle::Underline
                            aria_label="Sections du module alertes"
                            id_prefix=TABS_PREFIX
                            on_change=Callback::new(move |next_tab: String| {
                                signals.active_tab.set(next_tab);
                            })
                        />
                        <TabPanel id_prefix=TABS_PREFIX active=Signal::derive(move || signals.active_tab.get())>
                            {move || match signals.active_tab.get().as_str() {
                                "rules" => render_rules_tab_content(
                                    session_sv,
                                    signals,
                                    warehouses,
                                    active_warehouse,
                                ),
                                "notifications" if can_view_notifs => {
                                    render_notifications_tab_content(session_sv, signals)
                                }
                                _ => render_alerts_tab_content(
                                    session_sv,
                                    signals,
                                    wh_param,
                                    true,
                                    on_alerts_count_change,
                                ),
                            }}
                        </TabPanel>
                    </div>
                }.into_any()
            }}

            {render_alerts_overlays(
                session_sv,
                signals,
                warehouses,
                wh_param,
                can_manage,
                on_alerts_count_change,
            )}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_three_tier_rbac_on_alerts_and_notifications() {
        assert!(alerts_can_manage(UserRole::Admin));
        assert!(alerts_can_view_notifications(UserRole::Admin));

        assert!(alerts_can_manage(UserRole::StockManager));
        assert!(!alerts_can_view_notifications(UserRole::StockManager));

        assert!(!alerts_can_manage(UserRole::Seller));
        assert!(!alerts_can_view_notifications(UserRole::Seller));
    }

    #[test]
    fn maps_alert_notification_types_and_statuses_to_french() {
        assert_eq!(
            alert_type_presentation("out_of_stock"),
            ("Rupture", Tone::Danger)
        );
        assert_eq!(
            alert_type_presentation("expiry_j30"),
            ("Péremption J-30", Tone::Warning)
        );
        assert_eq!(alert_status_presentation("open"), ("Ouverte", Tone::Danger));
        assert_eq!(
            alert_status_presentation("resolved"),
            ("Résolue", Tone::Success)
        );
        assert_eq!(
            notification_status_presentation("failed"),
            ("Échec", Tone::Danger)
        );
        assert_eq!(channel_label_fr("in_app"), "Dans l'app");
    }

    #[test]
    fn validates_rule_create_and_update_payloads_including_al5_and_roles() -> Result<(), String> {
        let mut form = AlertRuleFormState::new_create(String::new());
        form.min_threshold = String::from("0");
        assert!(form.shows_zero_threshold_warning());
        let create_zero = build_create_rule_request(&form)?;
        assert_eq!(create_zero.min_threshold_millis, Some(0));
        assert_eq!(create_zero.expiry_warning_days, None);

        form.rule_type = String::from("expiry");
        form.expiry_warning_days = String::from("7");
        form.expiry_critical_days = String::from("10");
        assert!(build_create_rule_request(&form).is_err());

        form.expiry_warning_days = String::from("30");
        form.expiry_critical_days = String::from("7");
        let create_expiry = build_create_rule_request(&form)?;
        assert_eq!(create_expiry.min_threshold_millis, None);
        assert_eq!(create_expiry.expiry_warning_days, Some(30));
        assert_eq!(create_expiry.expiry_critical_days, Some(7));

        form.recipient_roles = vec![String::from("seller")];
        assert!(build_update_rule_request(&form).is_err());

        form.recipient_roles = vec![String::from("admin")];
        let upd = build_update_rule_request(&form)?;
        assert_eq!(upd.min_threshold_millis, None);
        assert_eq!(upd.expiry_warning_days, Some(30));
        Ok(())
    }
}
