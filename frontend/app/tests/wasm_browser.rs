//! Tests navigateur `wasm-bindgen-test` exécutés sous moteur V8/Chromium réel.
//!
//! Ces tests valident le comportement réel des API Web (`crypto`, `localStorage`, DOM `data-theme`,
//! `js_sys::Date`, `AbortController`) ainsi que l'accessibilité (ARIA, clavier, stabilité largeur)
//! des composants interactifs `sunustock-ui` sous la cible `wasm32-unknown-unknown`.

#![cfg(target_arch = "wasm32")]

use leptos::mount::mount_to;
use leptos::prelude::*;
use sunustock_app::api::error::{ApiClientError, map_problem_details};
use sunustock_app::api::idempotency::generate_idempotency_key;
use sunustock_app::api::storage::{
    STORAGE_KEY_DENSITY, STORAGE_KEY_THEME, audit_local_storage_whitelist, get_preference,
    set_preference,
};
use sunustock_app::api::time::{current_dakar_timestamp, format_iso_utc_dakar};
use sunustock_app::pages::alerts::{alerts_can_manage, alerts_can_view_notifications};
use sunustock_app::pages::movements::stock_can_manage;
use sunustock_app::pages::pos::{PosPaymentMethod, discount_presets_for_role};
use sunustock_app::pages::products::{catalog_can_write, is_valid_ean13};
use sunustock_app::pages::{
    AlertsPage, DashboardPage, ForbiddenPage, LoginPage, MovementsPage, NotFoundPage, PosPage,
    ProductsPage, ServerErrorPage,
};
use sunustock_app::routes::{UserRole, nav_entries_for_role};
use sunustock_app::session::{CrossTabMessage, SessionManager};
use sunustock_shared::ProblemDetails;
use sunustock_ui::{
    AppShell, Badge, Button, ButtonVariant, ChartPoint, ChartSeries, Checkbox, ColumnAlign,
    CursorPagination, DataTable, DeltaTrend, EmptyIllustration, KpiCard, KpiDelta, KpiHierarchy,
    KpiValue, LineAreaChart, MAIN_CONTENT_ID, MoneyDisplay, OfflineState, PasswordField,
    PasswordPurpose, RadioGroup, RadioOption, Select, SelectOption, SkipLink, SortDirection,
    SortState, StatusPill, Switch, TabItem, TabPanel, TableColumn, TableState, Tabs, TextField,
    ThemeMode, Tone, WarehouseChoice, use_mobile_dock,
};
use wasm_bindgen::JsCast;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen_test]
fn browser_idempotency_key_generates_distinct_v4_uuids() {
    let first = generate_idempotency_key();
    let second = generate_idempotency_key();

    assert_eq!(first.len(), 36);
    assert_eq!(second.len(), 36);
    assert_ne!(first, second);
    assert_eq!(&first[14..15], "4");
}

#[wasm_bindgen_test]
fn browser_local_storage_enforces_whitelist_and_updates_dom_attribute() -> Result<(), &'static str>
{
    let Some(win) = web_sys::window() else {
        return Err("window navigateur indisponible");
    };
    if let Ok(Some(storage)) = win.local_storage() {
        let _ = storage.clear();
    }

    set_preference(STORAGE_KEY_THEME, "dark")?;
    set_preference(STORAGE_KEY_DENSITY, "compact")?;
    assert_eq!(get_preference(STORAGE_KEY_THEME).as_deref(), Some("dark"));
    assert_eq!(
        get_preference(STORAGE_KEY_DENSITY).as_deref(),
        Some("compact")
    );

    assert!(set_preference("access_token", "secret-jwt").is_err());
    assert!(get_preference("access_token").is_none());
    assert_eq!(audit_local_storage_whitelist(), Vec::<String>::new());

    let root_theme = win
        .document()
        .and_then(|d| d.document_element())
        .and_then(|el| el.get_attribute("data-theme"));
    assert_eq!(root_theme.as_deref(), Some("dark"));
    Ok(())
}

#[wasm_bindgen_test]
fn browser_dakar_time_formats_without_chrono() {
    let now_label = current_dakar_timestamp();
    assert_eq!(now_label.len(), 16);
    assert_eq!(&now_label[2..3], "/");
    assert_eq!(&now_label[5..6], "/");
    assert_eq!(&now_label[10..11], " ");
    assert_eq!(&now_label[13..14], ":");

    let converted = format_iso_utc_dakar("2026-12-15T09:05:30Z");
    assert_eq!(converted, "15/12/2026 09:05");
}

#[wasm_bindgen_test]
fn browser_abort_controller_cancels_signal() -> Result<(), &'static str> {
    let controller = web_sys::AbortController::new().map_err(|_| "AbortController indisponible")?;
    let signal = controller.signal();
    assert!(!signal.aborted());
    controller.abort();
    assert!(signal.aborted());
    Ok(())
}

#[wasm_bindgen_test]
fn browser_cross_tab_message_and_ram_session_hold_no_browser_storage()
-> Result<(), serde_json::Error> {
    let raw = r#"{
        "kind": "token_updated",
        "access_token": "jwt-ram-only",
        "expires_in_secs": 900,
        "expires_at_ms": 9999999999999.0,
        "received_at_ms": 100.0,
        "user": {
            "id": "01930000-0000-7000-8000-000000000001",
            "full_name": "Admin Ziguinchor",
            "email": "admin@sunustock.sn",
            "phone": "+221770000001",
            "role": "admin",
            "is_active": true,
            "last_login_at": null,
            "created_at": "2026-09-01T08:00:00Z"
        }
    }"#;
    let msg = CrossTabMessage::from_json(raw)?;
    let mgr = SessionManager::new();
    mgr.handle_cross_tab_message(msg);
    assert_eq!(mgr.access_token().as_deref(), Some("jwt-ram-only"));

    mgr.handle_cross_tab_message(CrossTabMessage::LoggedOut {
        reason: Some("Session fermée".to_owned()),
    });
    assert!(mgr.access_token().is_none());
    assert_eq!(audit_local_storage_whitelist(), Vec::<String>::new());
    Ok(())
}

#[wasm_bindgen_test]
fn browser_problem_details_distinguishes_csrf_from_rbac() {
    let csrf = ProblemDetails {
        problem_type: "https://sunustock.sn/problems/forbidden".to_owned(),
        title: "Accès interdit".to_owned(),
        status: 403,
        detail: "Protection anti-CSRF : en-tête X-Requested-With requis.".to_owned(),
        instance: None,
        errors: Vec::new(),
    };
    assert!(matches!(
        map_problem_details(403, Some(csrf), "", None),
        ApiClientError::CsrfRejected(_)
    ));

    let rbac = ProblemDetails {
        problem_type: "https://sunustock.sn/problems/forbidden".to_owned(),
        title: "Accès interdit".to_owned(),
        status: 403,
        detail: "Permission insuffisante.".to_owned(),
        instance: None,
        errors: Vec::new(),
    };
    assert!(matches!(
        map_problem_details(403, Some(rbac), "", None),
        ApiClientError::Forbidden(_)
    ));
}

// =============================================================================
// Tests DOM des composants interactifs `sunustock-ui` (Amendements B1-4 & B1-5)
// =============================================================================

struct HostGuard(web_sys::HtmlElement);

impl Drop for HostGuard {
    fn drop(&mut self) {
        self.0.remove();
    }
}

fn mount_test_host() -> Result<(web_sys::Document, HostGuard), &'static str> {
    let doc = web_sys::window()
        .and_then(|w| w.document())
        .ok_or("document indisponible")?;
    let body = doc.body().ok_or("body indisponible")?;
    let host = doc
        .create_element("div")
        .map_err(|_| "create_element div")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast HtmlElement")?;
    body.append_child(&host).map_err(|_| "append_child host")?;
    Ok((doc, HostGuard(host)))
}

fn query_one(root: &web_sys::Element, selector: &str) -> Result<web_sys::Element, &'static str> {
    root.query_selector(selector)
        .map_err(|_| "query_selector invalide")?
        .ok_or("élément introuvable dans le DOM")
}

fn dispatch_key(target: &web_sys::EventTarget, key: &str) -> Result<(), &'static str> {
    let init = web_sys::KeyboardEventInit::new();
    init.set_key(key);
    init.set_bubbles(true);
    init.set_cancelable(true);
    let ev = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init)
        .map_err(|_| "KeyboardEvent::new")?;
    target
        .dispatch_event(&ev)
        .map_err(|_| "dispatch_event keydown")?;
    Ok(())
}

async fn flush_effects() {
    for _ in 0..3 {
        let _ = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::resolve(
            &wasm_bindgen::JsValue::UNDEFINED,
        ))
        .await;
    }
    gloo_timers::future::TimeoutFuture::new(0).await;
}

#[wasm_bindgen_test]
async fn ui_tabs_aria_and_keyboard_navigation() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (active, set_active) = signal(String::from("all"));
    let _handle = mount_to(host.0.clone(), move || {
        let items = vec![
            TabItem::new("all", "Tout").with_count(5),
            TabItem::new("disabled", "Inactif").disabled(true),
            TabItem::new("sales", "Ventes"),
            TabItem::new("adj", "Ajustements"),
        ];
        view! {
            <Tabs
                items=items
                active=active
                on_change=Callback::new(move |id| set_active.set(id))
                aria_label="Opérations"
                id_prefix="test-tabs"
            />
            <TabPanel id_prefix="test-tabs" active=active>
                <p>{move || format!("Contenu: {}", active.get())}</p>
            </TabPanel>
        }
    });
    flush_effects().await;

    let tablist = query_one(&host.0, "[role='tablist']")?;
    assert_eq!(
        tablist.get_attribute("aria-label").as_deref(),
        Some("Opérations")
    );
    let panel = query_one(&host.0, "[role='tabpanel']")?;
    assert_eq!(panel.id(), "test-tabs-panel");
    assert_eq!(
        panel.get_attribute("aria-labelledby").as_deref(),
        Some("test-tabs-tab-all")
    );

    let tabs = host
        .0
        .query_selector_all("[role='tab']")
        .map_err(|_| "query_selector_all tab")?;
    assert_eq!(tabs.length(), 4);
    let first = tabs
        .item(0)
        .ok_or("tab 0")?
        .dyn_into::<web_sys::Element>()
        .map_err(|_| "cast Element")?;
    assert_eq!(
        first.get_attribute("aria-selected").as_deref(),
        Some("true")
    );
    assert_eq!(
        first.get_attribute("aria-controls").as_deref(),
        Some("test-tabs-panel")
    );

    // ArrowRight depuis le 1er onglet saute l'onglet désactivé et active "sales"
    dispatch_key(&first, "ArrowRight")?;
    flush_effects().await;
    assert_eq!(active.get_untracked(), "sales");
    assert_eq!(
        panel.get_attribute("aria-labelledby").as_deref(),
        Some("test-tabs-tab-sales")
    );

    let sales_tab = tabs.item(2).ok_or("tab 2")?;
    dispatch_key(&sales_tab, "End")?;
    flush_effects().await;
    assert_eq!(active.get_untracked(), "adj");

    let adj_tab = tabs.item(3).ok_or("tab 3")?;
    dispatch_key(&adj_tab, "Home")?;
    flush_effects().await;
    assert_eq!(active.get_untracked(), "all");

    dispatch_key(&first, "ArrowLeft")?;
    flush_effects().await;
    assert_eq!(active.get_untracked(), "adj");
    Ok(())
}

#[wasm_bindgen_test]
async fn ui_switch_aria_and_keyboard_toggle() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (checked, set_checked) = signal(false);
    let _handle = mount_to(host.0.clone(), move || {
        view! {
            <Switch
                label="Alertes rupture"
                checked=checked
                on_toggle=Callback::new(move |v| set_checked.set(v))
                hint=Some("Actif par dépôt".to_owned())
            />
        }
    });
    flush_effects().await;

    let sw = query_one(&host.0, "[role='switch']")?;
    assert_eq!(sw.get_attribute("aria-checked").as_deref(), Some("false"));
    assert!(sw.has_attribute("aria-labelledby"));
    assert!(sw.has_attribute("aria-describedby"));

    dispatch_key(&sw, " ")?;
    flush_effects().await;
    assert!(checked.get_untracked());
    assert_eq!(sw.get_attribute("aria-checked").as_deref(), Some("true"));

    dispatch_key(&sw, "Enter")?;
    flush_effects().await;
    assert!(!checked.get_untracked());
    assert_eq!(sw.get_attribute("aria-checked").as_deref(), Some("false"));
    Ok(())
}

#[wasm_bindgen_test]
fn ui_checkbox_aria_and_toggle() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (checked, set_checked) = signal(false);
    let _handle = mount_to(host.0.clone(), move || {
        view! {
            <Checkbox
                label="Inclure stock nul"
                checked=checked
                on_change=Callback::new(move |v| set_checked.set(v))
                hint=Some("Inclut les articles épuisés".to_owned())
            />
        }
    });

    let input = query_one(&host.0, "input[type='checkbox']")?
        .dyn_into::<web_sys::HtmlInputElement>()
        .map_err(|_| "cast checkbox")?;
    let label = query_one(&host.0, "label")?;
    assert_eq!(
        label.get_attribute("for").as_deref(),
        Some(input.id().as_str())
    );
    assert!(input.has_attribute("aria-describedby"));

    input.click();
    assert!(checked.get_untracked());
    assert!(input.checked());
    Ok(())
}

#[wasm_bindgen_test]
fn ui_radiogroup_aria_and_selection() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (selected, set_selected) = signal(String::from("cash"));
    let _handle = mount_to(host.0.clone(), move || {
        let opts = vec![
            RadioOption::new("cash", "Espèces"),
            RadioOption::new("wave", "Wave"),
        ];
        view! {
            <RadioGroup
                label="Paiement"
                options=opts
                selected=selected
                on_change=Callback::new(move |v| set_selected.set(v))
                tactile=true
            />
        }
    });

    let group = query_one(&host.0, "[role='radiogroup']")?;
    let legend_id = group
        .get_attribute("aria-labelledby")
        .ok_or("aria-labelledby manquant")?;
    let legend = query_one(&host.0, &format!("#{legend_id}"))?;
    assert_eq!(legend.text_content().as_deref(), Some("Paiement"));

    let wave = query_one(&host.0, "input[type='radio'][value='wave']")?
        .dyn_into::<web_sys::HtmlInputElement>()
        .map_err(|_| "cast radio")?;
    wave.click();
    assert_eq!(selected.get_untracked(), "wave");
    Ok(())
}

#[wasm_bindgen_test]
fn ui_select_aria_and_change() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (val, set_val) = signal(String::from("esc"));
    let _handle = mount_to(host.0.clone(), move || {
        let opts = vec![
            SelectOption::new("esc", "Boutique Escale"),
            SelectOption::new("bou", "Dépôt Boucotte"),
        ];
        view! {
            <Select
                label="Dépôt"
                options=opts
                value=val
                on_change=Callback::new(move |v| set_val.set(v))
                error=Some("Sélection obligatoire".to_owned())
            />
        }
    });

    let sel = query_one(&host.0, "select")?
        .dyn_into::<web_sys::HtmlSelectElement>()
        .map_err(|_| "cast select")?;
    let label = query_one(&host.0, "label")?;
    assert_eq!(
        label.get_attribute("for").as_deref(),
        Some(sel.id().as_str())
    );
    assert_eq!(sel.get_attribute("aria-invalid").as_deref(), Some("true"));
    assert!(sel.has_attribute("aria-describedby"));

    sel.set_value("bou");
    let init = web_sys::EventInit::new();
    init.set_bubbles(true);
    let ev = web_sys::Event::new_with_event_init_dict("change", &init)
        .map_err(|_| "Event::new change")?;
    sel.dispatch_event(&ev).map_err(|_| "dispatch change")?;
    assert_eq!(val.get_untracked(), "bou");
    Ok(())
}

#[wasm_bindgen_test]
async fn ui_fields_and_password_purpose_aria() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (txt, set_txt) = signal(String::new());
    let (pwd_in, set_pwd_in) = signal(String::new());
    let (pwd_new, set_pwd_new) = signal(String::from("Boutique#26"));

    let _handle = mount_to(host.0.clone(), move || {
        view! {
            <TextField
                label="Nom"
                value=txt
                on_input=Callback::new(move |v| set_txt.set(v))
                error=Some("Champ requis".to_owned())
            />
            <div data-test="signin-wrap">
                <PasswordField
                    label="Connexion"
                    value=pwd_in
                    on_input=Callback::new(move |v| set_pwd_in.set(v))
                    purpose=PasswordPurpose::SignIn
                />
            </div>
            <div data-test="newpwd-wrap">
                <PasswordField
                    label="Nouveau"
                    value=pwd_new
                    on_input=Callback::new(move |v| set_pwd_new.set(v))
                    purpose=PasswordPurpose::NewPassword
                />
            </div>
        }
    });
    flush_effects().await;

    let tf_input = query_one(&host.0, "input[type='text']")?;
    assert_eq!(
        tf_input.get_attribute("aria-invalid").as_deref(),
        Some("true")
    );
    let err_id = tf_input
        .get_attribute("aria-describedby")
        .ok_or("aria-describedby manquant")?;
    let err_el = query_one(&host.0, &format!("#{err_id}"))?;
    assert_eq!(err_el.get_attribute("role").as_deref(), Some("alert"));

    // SignIn : aucune jauge, bascule œil fonctionnelle
    let signin = query_one(&host.0, "[data-test='signin-wrap']")?;
    assert!(
        signin
            .query_selector(".ui-pwd-meter")
            .map_err(|_| "query meter")?
            .is_none()
    );
    let signin_input = query_one(&signin, "input")?;
    assert_eq!(
        signin_input.get_attribute("autocomplete").as_deref(),
        Some("current-password")
    );
    let eye = query_one(&signin, "button.ui-input-addon-btn")?
        .dyn_into::<web_sys::HtmlButtonElement>()
        .map_err(|_| "cast eye btn")?;
    assert_eq!(eye.get_attribute("aria-pressed").as_deref(), Some("false"));
    eye.click();
    flush_effects().await;
    assert_eq!(eye.get_attribute("aria-pressed").as_deref(), Some("true"));
    assert_eq!(signin_input.get_attribute("type").as_deref(), Some("text"));

    // NewPassword : jauge indicative affichée
    let newpwd = query_one(&host.0, "[data-test='newpwd-wrap']")?;
    let meter = query_one(&newpwd, ".ui-pwd-meter")?;
    let meter_text = meter.text_content().unwrap_or_default().to_lowercase();
    assert!(meter_text.contains("indicatif"));
    Ok(())
}

#[wasm_bindgen_test]
async fn ui_button_preserves_width_in_loading_state() -> Result<(), &'static str> {
    let (doc, host) = mount_test_host()?;
    let stylesheet = doc
        .create_element("style")
        .map_err(|_| "create_element style")?;
    stylesheet.set_text_content(Some(include_str!("../../ui/styles/ui.css")));
    doc.head()
        .ok_or("head indisponible")?
        .append_child(&stylesheet)
        .map_err(|_| "append_child style")?;

    let (loading, set_loading) = signal(false);
    let _handle = mount_to(host.0.clone(), move || {
        view! {
            <Button variant=ButtonVariant::Primary loading=loading>
                "Enregistrer le bon"
            </Button>
        }
    });
    flush_effects().await;

    let btn = query_one(&host.0, "button.ui-btn")?
        .dyn_into::<web_sys::HtmlButtonElement>()
        .map_err(|_| "cast button")?;
    let w_idle = btn.get_bounding_client_rect().width();
    assert!(w_idle > 20.0);
    assert_eq!(btn.get_attribute("aria-busy").as_deref(), Some("false"));

    set_loading.set(true);
    flush_effects().await;
    let w_loading = btn.get_bounding_client_rect().width();
    stylesheet.remove();
    assert!(
        (w_loading - w_idle).abs() < 0.5,
        "w_idle={w_idle} w_loading={w_loading}"
    );
    assert_eq!(btn.get_attribute("aria-busy").as_deref(), Some("true"));
    assert!(btn.disabled());
    Ok(())
}

#[wasm_bindgen_test]
fn ui_status_pill_and_badge_never_use_color_alone() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let _handle = mount_to(host.0.clone(), || {
        view! {
            <Badge tone=Tone::Danger dot=true>"Rupture"</Badge>
            <StatusPill tone=Tone::Warning label="J-7" dot=true />
            <StatusPill tone=Tone::Danger label="   " dot=true />
        }
    });

    let badges = host
        .0
        .query_selector_all(".ui-badge")
        .map_err(|_| "query_selector_all .ui-badge")?;
    assert_eq!(badges.length(), 3);
    for idx in 0..badges.length() {
        let el = badges
            .item(idx)
            .ok_or("badge manquant")?
            .dyn_into::<web_sys::Element>()
            .map_err(|_| "cast badge")?;
        let text = el.text_content().unwrap_or_default();
        assert_ne!(text.trim(), "", "badge #{idx} sans texte");
        let dot = query_one(&el, ".ui-badge-dot")?;
        assert_eq!(dot.get_attribute("aria-hidden").as_deref(), Some("true"));
    }
    Ok(())
}

#[wasm_bindgen_test]
fn ui_skip_link_targets_main_content() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let _handle = mount_to(host.0.clone(), || {
        view! {
            <SkipLink />
            <main id=MAIN_CONTENT_ID tabindex="-1">"Contenu"</main>
        }
    });

    let link = query_one(&host.0, "a.ui-skip-link")?;
    assert_eq!(link.get_attribute("href").as_deref(), Some("#main-content"));
    assert_ne!(link.text_content().unwrap_or_default().trim(), "");
    Ok(())
}

// =============================================================================
// Tests DOM des composants B2a : Dialog, Drawer, ToastProvider & Tooltip
// =============================================================================

use sunustock_ui::{
    APP_SHELL_ROOT_ATTR, Dialog, DialogSize, Drawer, DrawerPlacement, ToastAction, ToastOptions,
    ToastProvider, Tooltip, TooltipPlacement, use_toast,
};

#[wasm_bindgen_test]
async fn ui_dialog_aria_inert_escape_and_focus_return() -> Result<(), &'static str> {
    let (doc, host) = mount_test_host()?;
    let (open, set_open) = signal(false);
    let handle = mount_to(host.0.clone(), move || {
        view! {
            <div data-app-shell-root="true">
                <button
                    type="button"
                    data-test="open-dlg-btn"
                    on:click=move |_| set_open.set(true)
                >
                    "Ouvrir"
                </button>
            </div>
            <Dialog
                open=open
                on_close=Callback::new(move |()| set_open.set(false))
                title="Confirmer réception"
                description=Some("Vérifiez les quantités".to_owned())
                size=DialogSize::Sm
            >
                <button type="button" data-test="inner-dlg-btn">"Valider"</button>
            </Dialog>
        }
    });
    flush_effects().await;

    let trigger = query_one(&host.0, "[data-test='open-dlg-btn']")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast trigger")?;
    let shell_root = query_one(&host.0, &format!("[{APP_SHELL_ROOT_ATTR}]"))?;
    let _ = trigger.focus();
    trigger.click();
    flush_effects().await;

    let body = doc.body().ok_or("body indisponible")?;
    let dialog = query_one(&body, "[role='dialog']")?;
    assert_eq!(dialog.get_attribute("aria-modal").as_deref(), Some("true"));
    assert!(dialog.has_attribute("aria-labelledby"));
    assert!(dialog.has_attribute("aria-describedby"));
    assert!(shell_root.has_attribute("inert"));

    dispatch_key(&dialog, "Escape")?;
    flush_effects().await;
    assert!(!open.get_untracked());
    assert!(!shell_root.has_attribute("inert"));
    assert!(
        body.query_selector("[role='dialog']")
            .map_err(|_| "query dialog")?
            .is_none()
    );
    drop(handle);
    flush_effects().await;
    Ok(())
}

#[wasm_bindgen_test]
async fn ui_drawer_aria_and_escape() -> Result<(), &'static str> {
    let (doc, host) = mount_test_host()?;
    let (open, set_open) = signal(true);
    let handle = mount_to(host.0.clone(), move || {
        view! {
            <div data-app-shell-root="true">"Contenu"</div>
            <Drawer
                open=open
                on_close=Callback::new(move |()| set_open.set(false))
                title="Alertes"
                placement=DrawerPlacement::BottomSheetMobile
            >
                <p>"Contenu tiroir"</p>
            </Drawer>
        }
    });
    flush_effects().await;

    let body = doc.body().ok_or("body indisponible")?;
    let drawer = query_one(&body, ".ui-drawer[role='dialog']")?;
    assert_eq!(drawer.get_attribute("aria-modal").as_deref(), Some("true"));
    let shell_root = query_one(&host.0, "[data-app-shell-root]")?;
    assert!(shell_root.has_attribute("inert"));

    dispatch_key(&drawer, "Escape")?;
    flush_effects().await;
    assert!(!open.get_untracked());
    assert!(!shell_root.has_attribute("inert"));
    drop(handle);
    flush_effects().await;
    Ok(())
}

#[wasm_bindgen_test]
async fn ui_toast_live_regions_danger_persists_and_undo_action() -> Result<(), &'static str> {
    let (doc, host) = mount_test_host()?;
    let (undone, set_undone) = signal(false);

    #[component]
    fn ToastHarness(set_undone: WriteSignal<bool>) -> impl IntoView {
        let toast = use_toast();
        view! {
            <button
                type="button"
                data-test="emit-undo"
                on:click=move |_| {
                    if let Some(ctx) = toast {
                        ctx.push(
                            ToastOptions::new(Tone::Success, "Ligne retirée")
                                .with_action(ToastAction::new(
                                    "Annuler",
                                    Callback::new(move |()| set_undone.set(true)),
                                )),
                        );
                    }
                }
            >
                "Succès"
            </button>
            <button
                type="button"
                data-test="emit-err"
                on:click=move |_| {
                    if let Some(ctx) = toast {
                        ctx.error("Erreur API", "Échec d'enregistrement");
                    }
                }
            >
                "Erreur"
            </button>
        }
    }

    let handle = mount_to(host.0.clone(), move || {
        view! {
            <ToastProvider>
                <ToastHarness set_undone=set_undone />
            </ToastProvider>
        }
    });
    flush_effects().await;

    let body = doc.body().ok_or("body indisponible")?;
    let polite = query_one(&body, ".ui-toast-region--polite")?;
    let assertive = query_one(&body, ".ui-toast-region--assertive")?;
    assert_eq!(polite.get_attribute("aria-live").as_deref(), Some("polite"));
    assert_eq!(
        assertive.get_attribute("aria-live").as_deref(),
        Some("assertive")
    );

    query_one(&host.0, "[data-test='emit-undo']")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast emit-undo")?
        .click();
    query_one(&host.0, "[data-test='emit-err']")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast emit-err")?
        .click();
    flush_effects().await;

    let status_toast = query_one(&polite, "[role='status']")?;
    let alert_toast = query_one(&assertive, "[role='alert']")?;
    assert_eq!(
        alert_toast.get_attribute("data-toast-tone").as_deref(),
        Some("danger")
    );

    let undo_btn = query_one(&status_toast, ".ui-toast-actions button.ui-btn")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast undo")?;
    undo_btn.click();
    flush_effects().await;
    assert!(undone.get_untracked());
    assert!(
        polite
            .query_selector("[role='status']")
            .map_err(|_| "query status")?
            .is_none()
    );
    drop(handle);
    flush_effects().await;
    Ok(())
}

#[wasm_bindgen_test]
async fn ui_tooltip_focus_aria_and_escape() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let _handle = mount_to(host.0.clone(), || {
        view! {
            <Tooltip text="Aide dépôt" placement=TooltipPlacement::Bottom>
                <button type="button" data-test="tip-btn">"?"</button>
            </Tooltip>
        }
    });
    flush_effects().await;

    let wrap = query_one(&host.0, ".ui-tooltip-wrap")?;
    let trigger = query_one(&wrap, ".ui-tooltip-trigger")?;
    let tip = query_one(&wrap, "[role='tooltip']")?;
    assert_eq!(
        trigger.get_attribute("aria-describedby").as_deref(),
        Some(tip.id().as_str())
    );
    assert_eq!(wrap.get_attribute("data-open").as_deref(), Some("false"));

    let focusin = web_sys::Event::new("focusin").map_err(|_| "Event focusin")?;
    wrap.dispatch_event(&focusin)
        .map_err(|_| "dispatch focusin")?;
    flush_effects().await;
    assert_eq!(wrap.get_attribute("data-open").as_deref(), Some("true"));
    assert_eq!(tip.get_attribute("aria-hidden").as_deref(), Some("false"));

    dispatch_key(&wrap, "Escape")?;
    flush_effects().await;
    assert_eq!(wrap.get_attribute("data-open").as_deref(), Some("false"));
    assert_eq!(tip.get_attribute("aria-hidden").as_deref(), Some("true"));
    Ok(())
}

#[wasm_bindgen_test]
fn ui_kpi_card_hierarchy_delta_and_masked_cost() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let _handle = mount_to(host.0.clone(), || {
        view! {
            <div data-test="hero-wrap">
                <KpiCard
                    label="Ventes du jour"
                    hierarchy=KpiHierarchy::Hero
                    value=Signal::stored(KpiValue::Money(Some(128_475_000)))
                    delta=Signal::stored(Some(KpiDelta::new(
                        1420,
                        "vs dimanche",
                        DeltaTrend::Up,
                        Some(true),
                    )))
                />
            </div>
            <div data-test="masked-wrap">
                <KpiCard
                    label="Marge masquée"
                    value=Signal::stored(KpiValue::Money(None))
                />
            </div>
        }
    });

    let hero = query_one(&host.0, "[data-test='hero-wrap'] .ui-kpi")?;
    assert_eq!(
        hero.get_attribute("data-kpi-hierarchy").as_deref(),
        Some("hero")
    );
    let hero_txt = hero.text_content().unwrap_or_default();
    assert!(hero_txt.contains("FCFA"));
    assert!(hero_txt.contains("↑"));
    assert!(hero_txt.contains("+14,2"));

    let masked = query_one(&host.0, "[data-test='masked-wrap']")?;
    assert!(
        masked
            .query_selector(".ui-kpi")
            .map_err(|_| "query masked")?
            .is_none()
    );
    assert!(!masked.text_content().unwrap_or_default().contains('0'));
    Ok(())
}

#[wasm_bindgen_test]
async fn ui_line_area_chart_svg_no_gradient_and_sr_table() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (series, set_series) = signal(ChartSeries::new(
        "Cette sem.",
        vec![
            ChartPoint::new("Mar 8", "Mardi 8 déc.", 86_400_000),
            ChartPoint::new("Mer 9", "Mercredi 9 déc.", 141_280_000),
        ],
    ));
    let _handle = mount_to(host.0.clone(), move || {
        view! { <LineAreaChart title="Ventes 7 j" primary=series /> }
    });
    flush_effects().await;

    let svg = query_one(&host.0, "svg.ui-chart-svg")?;
    assert_eq!(svg.get_attribute("role").as_deref(), Some("img"));
    assert!(
        svg.query_selector("linearGradient")
            .map_err(|_| "query linearGradient")?
            .is_none()
    );

    let sr_table = query_one(&host.0, "table.ui-sr-only")?;
    let sr_rows = sr_table
        .query_selector_all("tbody tr")
        .map_err(|_| "query sr rows")?;
    assert_eq!(sr_rows.length(), 2);
    assert!(sr_table.text_content().unwrap_or_default().contains("FCFA"));

    set_series.set(ChartSeries::new("Vide", vec![]));
    flush_effects().await;
    let empty = query_one(&host.0, ".ui-empty")?;
    assert!(
        empty
            .text_content()
            .unwrap_or_default()
            .contains("Aucune vente")
    );
    Ok(())
}

#[derive(Debug, Clone)]
struct TestRow {
    id: &'static str,
    label: &'static str,
    amount_centimes: Option<i64>,
}

#[wasm_bindgen_test]
async fn ui_data_table_api_sort_pagination_and_states() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (sort_state, set_sort_state) = signal(None::<SortState>);
    let (page_calls, set_page_calls) = signal(Vec::<String>::new());
    let (retried, set_retried) = signal(false);

    let rows = vec![
        TestRow {
            id: "r1",
            label: "Z-Premier serveur",
            amount_centimes: Some(5_000_000),
        },
        TestRow {
            id: "r2",
            label: "A-Second serveur",
            amount_centimes: None,
        },
    ];
    let (table_state, set_table_state) = signal(TableState::Ready(rows));

    let _handle = mount_to(host.0.clone(), move || {
        let cols = vec![
            TableColumn::new("label", "Produit").sortable(),
            TableColumn::new("amount", "Montant")
                .with_align(ColumnAlign::Right)
                .sortable(),
        ];
        view! {
            <DataTable
                caption="Test tableau"
                columns=cols
                state=table_state
                key_fn=|r: &TestRow| r.id.to_owned()
                row_cells=|r: &TestRow| {
                    let amt = r.amount_centimes;
                    vec![
                        view! { <span>{r.label}</span> }.into_any(),
                        view! { <MoneyDisplay centimes=Signal::stored(amt) /> }.into_any(),
                    ]
                }
                sort=sort_state
                on_sort=Callback::new(move |next| set_sort_state.set(Some(next)))
                pagination=Signal::stored(Some(CursorPagination {
                    has_prev: false,
                    has_next: true,
                    prev_cursor: None,
                    next_cursor: Some(String::from("cur_2")),
                    page_summary: Some(String::from("Page 1")),
                }))
                on_page=Callback::new(move |cur| {
                    set_page_calls.update(|v| v.push(cur));
                })
            />
        }
    });
    flush_effects().await;

    // Cliquer le tri ne réordonne jamais les lignes localement (seul on_sort est appelé)
    let sort_btn = query_one(&host.0, "th button.ui-table-sort-btn")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast sort btn")?;
    sort_btn.click();
    flush_effects().await;
    assert_eq!(
        sort_state.get_untracked(),
        Some(SortState::new("label", SortDirection::Desc))
    );
    let rendered_rows = host
        .0
        .query_selector_all("tbody tr")
        .map_err(|_| "query tbody tr")?;
    assert_eq!(rendered_rows.length(), 2);
    let first_key = rendered_rows
        .item(0)
        .and_then(|n| n.dyn_into::<web_sys::Element>().ok())
        .and_then(|el| el.get_attribute("data-row-key"));
    assert_eq!(first_key.as_deref(), Some("r1"));

    // Pagination curseur
    let next_btn = query_one(
        &host.0,
        "nav[aria-label='Pagination du tableau'] button:not(:disabled)",
    )?
    .dyn_into::<web_sys::HtmlElement>()
    .map_err(|_| "cast next btn")?;
    next_btn.click();
    assert_eq!(page_calls.get_untracked(), vec![String::from("cur_2")]);

    // États Loading / Empty / Error avec Réessayer
    verify_table_state_transitions(&host.0, set_table_state, retried, set_retried).await
}

async fn verify_table_state_transitions(
    host: &web_sys::Element,
    set_table_state: WriteSignal<TableState<TestRow>>,
    retried: ReadSignal<bool>,
    set_retried: WriteSignal<bool>,
) -> Result<(), &'static str> {
    set_table_state.set(TableState::Loading { expected_rows: 3 });
    flush_effects().await;
    let _skel = query_one(host, ".ui-skel-table")?;

    set_table_state.set(TableState::Empty {
        title: "Vide".to_owned(),
        description: "Aucune ligne".to_owned(),
        illustration: EmptyIllustration::Catalogue,
    });
    flush_effects().await;
    let _empty = query_one(host, ".ui-empty")?;

    set_table_state.set(TableState::Error {
        title: "Erreur".to_owned(),
        message: "Réseau indisponible".to_owned(),
        on_retry: Some(Callback::new(move |()| set_retried.set(true))),
    });
    flush_effects().await;
    let retry_btn = query_one(host, ".ui-table-error-actions button")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast retry")?;
    retry_btn.click();
    assert!(retried.get_untracked());
    Ok(())
}

#[component]
fn DockToggleTestChild() -> impl IntoView {
    let ctx = use_mobile_dock();
    view! {
        <button
            type="button"
            data-test="hide-dock"
            on:click=move |_| {
                if let Some(c) = ctx {
                    c.set_hidden(true);
                }
            }
        >
            "Masquer"
        </button>
    }
}

#[wasm_bindgen_test]
async fn ui_app_shell_landmarks_nav_offline_and_fail_closed_warehouses() -> Result<(), &'static str>
{
    let (_doc, host) = mount_test_host()?;
    let (active_route, set_active_route) = signal(String::from("/"));
    let (warehouses, set_warehouses) = signal(vec![WarehouseChoice::new("esc", "Boutique Escale")]);
    let (active_wh, set_active_wh) = signal(String::from("esc"));
    let (offline, set_offline) = signal(OfflineState::Online);

    let _handle = mount_to(host.0.clone(), move || {
        let nav = nav_entries_for_role(UserRole::Seller, 3);
        view! {
            <AppShell
                nav_items=nav
                active_route=active_route
                on_navigate=Callback::new(move |href| set_active_route.set(href))
                warehouses=warehouses
                active_warehouse=active_wh
                on_warehouse_change=Callback::new(move |wh| set_active_wh.set(wh))
                unread_alerts=Signal::stored(3_u32)
                on_open_alerts=Callback::new(|()| {})
                user_display_name=Signal::stored(String::from("Fatou Diallo"))
                user_role_label=Signal::stored(String::from("Vendeur"))
                theme=Signal::stored(ThemeMode::Light)
                on_toggle_theme=Callback::new(|()| {})
                offline_state=offline
                on_logout=Callback::new(|()| {})
            >
                <DockToggleTestChild />
            </AppShell>
        }
    });
    flush_effects().await;

    let aside = query_one(&host.0, "aside[aria-label='Navigation principale']")?;
    let _bottom_nav = query_one(&host.0, "nav[aria-label='Navigation secondaire']")?;
    let active_link = query_one(&aside, "a[aria-current='page']")?;
    assert_eq!(active_link.get_attribute("href").as_deref(), Some("/"));
    assert!(
        host.0
            .query_selector("[data-testid='shell-no-warehouse-banner']")
            .map_err(|_| "query rg23")?
            .is_none()
    );

    // Fail-closed RG-23 si aucun dépôt affecté
    set_warehouses.set(Vec::new());
    flush_effects().await;
    let _rg23 = query_one(&host.0, "[data-testid='shell-no-warehouse-banner']")?;

    // Bandeau hors ligne réactif
    assert!(
        host.0
            .query_selector(".ui-offline-banner")
            .map_err(|_| "query offline")?
            .is_none()
    );
    set_offline.set(OfflineState::Offline { pending_count: 1 });
    flush_effects().await;
    let banner = query_one(&host.0, ".ui-offline-banner")?;
    assert!(banner.text_content().unwrap_or_default().contains('1'));

    // Masquage dock mobile par MobileDockContext
    let hide_btn = query_one(&host.0, "[data-test='hide-dock']")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast hide dock")?;
    hide_btn.click();
    flush_effects().await;
    assert!(
        host.0
            .query_selector("nav.ui-bottom-nav")
            .map_err(|_| "query bottom nav")?
            .is_none()
    );
    Ok(())
}

#[wasm_bindgen_test]
fn app_routes_and_logout_cleanup_hooks_integration() {
    use std::cell::Cell;
    use std::rc::Rc;

    assert_eq!(nav_entries_for_role(UserRole::Admin, 0).len(), 8);
    assert_eq!(nav_entries_for_role(UserRole::StockManager, 0).len(), 7);
    assert_eq!(nav_entries_for_role(UserRole::Seller, 0).len(), 5);

    let mgr = SessionManager::new();
    let hits = Rc::new(Cell::new(0_u32));
    let hits_hook = Rc::clone(&hits);
    mgr.register_logout_cleanup(Rc::new(move || {
        hits_hook.set(hits_hook.get() + 1);
    }));

    mgr.handle_cross_tab_message(CrossTabMessage::LoggedOut { reason: None });
    assert_eq!(hits.get(), 1);
}

#[wasm_bindgen_test]
async fn lot_c_login_page_aria_and_no_strength_meter() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (submitted, set_submitted) = signal(Option::<(String, String)>::None);
    let (err, set_err) = signal(Option::<String>::None);
    let (locked, set_locked) = signal(false);

    let _handle = mount_to(host.0.clone(), move || {
        view! {
            <LoginPage
                on_submit=Callback::new(move |creds| set_submitted.set(Some(creds)))
                submitting=Signal::stored(false)
                error_message=err
                account_locked=locked
                theme=Signal::stored(ThemeMode::Light)
                on_toggle_theme=Callback::new(|()| {})
                offline_state=Signal::stored(OfflineState::Online)
            />
        }
    });
    flush_effects().await;

    let email = query_one(&host.0, "#login-email")?
        .dyn_into::<web_sys::HtmlInputElement>()
        .map_err(|_| "cast email")?;
    let pwd = query_one(&host.0, "#login-password")?
        .dyn_into::<web_sys::HtmlInputElement>()
        .map_err(|_| "cast pwd")?;
    assert_eq!(
        email.get_attribute("autocomplete").as_deref(),
        Some("email")
    );
    assert_eq!(
        pwd.get_attribute("autocomplete").as_deref(),
        Some("current-password")
    );
    assert!(
        host.0
            .query_selector(".ui-pwd-meter")
            .map_err(|_| "query pwd meter")?
            .is_none()
    );

    set_locked.set(true);
    set_err.set(Some("Compte bloqué.".to_owned()));
    flush_effects().await;
    let banner = query_one(&host.0, "[data-testid='auth-error'] [role='alert']")?;
    let txt = banner.text_content().unwrap_or_default();
    assert!(txt.contains("Compte temporairement verrouillé"));
    assert!(txt.contains("Compte bloqué."));

    email.set_value("admin@sunustock.sn");
    let init = web_sys::EventInit::new();
    init.set_bubbles(true);
    let ev_e = web_sys::Event::new_with_event_init_dict("input", &init).map_err(|_| "ev_e")?;
    email.dispatch_event(&ev_e).map_err(|_| "dispatch e")?;

    pwd.set_value("Secret#2026");
    let ev_p = web_sys::Event::new_with_event_init_dict("input", &init).map_err(|_| "ev_p")?;
    pwd.dispatch_event(&ev_p).map_err(|_| "dispatch p")?;

    let submit_btn = query_one(&host.0, "[data-testid='login-submit']")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast submit")?;
    submit_btn.click();
    flush_effects().await;
    assert_eq!(
        submitted.get_untracked(),
        Some(("admin@sunustock.sn".to_owned(), "Secret#2026".to_owned()))
    );
    Ok(())
}

#[wasm_bindgen_test]
fn lot_c_error_pages_403_404_500_render_and_actions() -> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (home_hits, set_home_hits) = signal(0_u32);
    let (retry_hits, set_retry_hits) = signal(0_u32);

    let _handle = mount_to(host.0.clone(), move || {
        view! {
            <ForbiddenPage
                attempted_path="/admin"
                on_go_home=Callback::new(move |()| set_home_hits.update(|v| *v += 1))
            />
            <NotFoundPage
                attempted_path="/inconnu"
                on_go_home=Callback::new(move |()| set_home_hits.update(|v| *v += 1))
            />
            <ServerErrorPage
                on_retry=Callback::new(move |()| set_retry_hits.update(|v| *v += 1))
                on_go_home=Callback::new(move |()| set_home_hits.update(|v| *v += 1))
            />
        }
    });

    assert!(
        query_one(&host.0, "[data-testid='page-403']")?
            .text_content()
            .unwrap_or_default()
            .contains("403")
    );
    assert!(
        query_one(&host.0, "[data-testid='page-404']")?
            .text_content()
            .unwrap_or_default()
            .contains("404")
    );
    let p500 = query_one(&host.0, "[data-testid='page-500']")?;
    assert!(p500.text_content().unwrap_or_default().contains("500"));

    query_one(&p500, "[data-testid='error-retry']")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast retry")?
        .click();
    query_one(&p500, "[data-testid='error-go-home']")?
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "cast home")?
        .click();
    assert_eq!(retry_hits.get_untracked(), 1);
    assert_eq!(home_hits.get_untracked(), 1);
    Ok(())
}

#[wasm_bindgen_test]
async fn p16a_dashboard_renders_role_views_and_mobile_urgency_priority() -> Result<(), &'static str>
{
    let (_doc, host) = mount_test_host()?;
    let (role, set_role) = signal(UserRole::StockManager);
    let mgr_sv = StoredValue::new_local(SessionManager::new());

    let user: sunustock_shared::UserDto = serde_json::from_str(
        r#"{
            "id": "01930000-0000-7000-8000-000000000002",
            "full_name": "Aïssatou Badji",
            "email": "gestionnaire@sunustock.sn",
            "phone": "+221771001002",
            "role": "stock_manager",
            "is_active": true,
            "created_at": "2026-12-01T00:00:00Z"
        }"#,
    )
    .map_err(|_| "UserDto fixture invalide")?;

    let handle = mount_to(host.0.clone(), move || {
        let user_clone = user.clone();
        view! {
            <ToastProvider>
                {move || {
                    let cur_role = role.get();
                    view! {
                        <DashboardPage
                            session_sv=mgr_sv
                            user=user_clone.clone()
                            role=cur_role
                            warehouses=Vec::new()
                            warehouses_loading=false
                            warehouses_error=None
                            active_warehouse=String::from("all")
                            on_refresh_warehouses=Callback::new(|()| {})
                            on_alerts_count_change=Callback::new(|_| {})
                            on_navigate=Callback::new(|_| {})
                        />
                    }
                }}
            </ToastProvider>
        }
    });
    flush_effects().await;

    let grid = query_one(&host.0, ".ui-dashboard-hero-grid")?;
    assert_eq!(
        grid.get_attribute("data-priority-urgencies-mobile")
            .as_deref(),
        Some("true")
    );
    let _export = query_one(&host.0, "[data-testid='btn-export-inventory']")?;
    let _movements = query_one(&host.0, "[data-testid='dashboard-movements-block']")?;

    set_role.set(UserRole::Seller);
    flush_effects().await;
    let seller_grid = query_one(&host.0, ".ui-dashboard-hero-grid")?;
    assert_eq!(
        seller_grid
            .get_attribute("data-priority-urgencies-mobile")
            .as_deref(),
        Some("false")
    );
    assert!(
        host.0
            .query_selector("[data-testid='btn-export-inventory']")
            .map_err(|_| "query export")?
            .is_none()
    );
    assert!(
        host.0
            .query_selector("[data-testid='dashboard-movements-block']")
            .map_err(|_| "query movements")?
            .is_none()
    );
    drop(handle);
    flush_effects().await;
    Ok(())
}

#[wasm_bindgen_test]
async fn p16b_pos_renders_workspace_payment_options_and_seller_discount_cap()
-> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let mgr_sv = StoredValue::new_local(SessionManager::new());

    let wh: sunustock_shared::WarehouseDto = serde_json::from_str(
        r#"{
            "id": "01930000-0000-7000-8100-000000000002",
            "code": "BTQ-ESC",
            "name": "Boutique Escale",
            "warehouse_type": "main_store",
            "address": "Ziguinchor",
            "is_active": true
        }"#,
    )
    .map_err(|_| "WarehouseDto fixture invalide")?;

    let handle = mount_to(host.0.clone(), move || {
        view! {
            <ToastProvider>
                <PosPage
                    session_sv=mgr_sv
                    role=UserRole::Seller
                    warehouses=vec![wh.clone()]
                    warehouses_loading=false
                    active_warehouse=String::from("all")
                    on_alerts_count_change=Callback::new(|_| {})
                />
            </ToastProvider>
        }
    });
    flush_effects().await;

    let _root = query_one(&host.0, "[data-testid='pos-page']")?;
    let wh_bar = query_one(&host.0, "[data-testid='pos-warehouse-bar']")?;
    assert!(
        wh_bar
            .text_content()
            .unwrap_or_default()
            .contains("Boutique Escale")
    );
    let _tab_cat = query_one(&host.0, "[data-testid='pos-mobile-tab-catalog']")?;
    let _tab_cart = query_one(&host.0, "[data-testid='pos-mobile-tab-cart']")?;
    let _search = query_one(&host.0, "#pos-search")?;
    let _cat_all = query_one(&host.0, "[data-testid='pos-cat-all']")?;
    let _empty = query_one(&host.0, "[data-testid='pos-cart-empty']")?;

    assert!(
        host.0
            .query_selector("#client-phone")
            .map_err(|_| "query client phone")?
            .is_none()
    );
    assert!(
        host.0
            .query_selector("[data-pay='card']")
            .map_err(|_| "query card")?
            .is_none()
    );

    assert_eq!(PosPaymentMethod::ALL.len(), 3);
    assert!(
        discount_presets_for_role(UserRole::Seller)
            .iter()
            .all(|(bps, _)| *bps <= 1_000)
    );

    drop(handle);
    flush_effects().await;
    Ok(())
}

#[wasm_bindgen_test]
async fn p16c_products_renders_role_columns_and_blocks_seller_write_actions()
-> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (role, set_role) = signal(UserRole::Admin);
    let mgr_sv = StoredValue::new_local(SessionManager::new());

    let handle = mount_to(host.0.clone(), move || {
        view! {
            <ToastProvider>
                {move || {
                    let cur_role = role.get();
                    view! {
                        <ProductsPage
                            session_sv=mgr_sv
                            role=cur_role
                            warehouses=Vec::new()
                            active_warehouse=String::from("all")
                        />
                    }
                }}
            </ToastProvider>
        }
    });
    flush_effects().await;

    let _page = query_one(&host.0, "[data-testid='products-page']")?;
    let _search = query_one(&host.0, "#products-search")?;
    let _new_btn = query_one(&host.0, "[data-testid='btn-new-product']")?;
    let _archived_filter = query_one(&host.0, "[data-testid='products-filter-archived']")?;

    assert!(catalog_can_write(UserRole::Admin));
    assert!(catalog_can_write(UserRole::StockManager));
    assert!(!catalog_can_write(UserRole::Seller));
    assert!(is_valid_ean13("4006381333931"));
    assert!(!is_valid_ean13("4006381333932"));

    set_role.set(UserRole::Seller);
    flush_effects().await;

    let _seller_page = query_one(&host.0, "[data-testid='products-page']")?;
    let _seller_search = query_one(&host.0, "#products-search")?;
    assert!(
        host.0
            .query_selector("[data-testid='btn-new-product']")
            .map_err(|_| "query new btn")?
            .is_none()
    );
    assert!(
        host.0
            .query_selector("[data-testid='products-filter-archived']")
            .map_err(|_| "query archived filter")?
            .is_none()
    );

    drop(handle);
    flush_effects().await;
    Ok(())
}

#[wasm_bindgen_test]
async fn p16d_movements_enforces_role_tabs_and_hides_cump_and_mutations_for_seller()
-> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (role, set_role) = signal(UserRole::Admin);
    let mgr_sv = StoredValue::new_local(SessionManager::new());

    let handle = mount_to(host.0.clone(), move || {
        view! {
            <ToastProvider>
                {move || {
                    let cur_role = role.get();
                    view! {
                        <MovementsPage
                            session_sv=mgr_sv
                            role=cur_role
                            warehouses=Vec::new()
                            warehouses_loading=false
                            active_warehouse=String::from("all")
                        />
                    }
                }}
            </ToastProvider>
        }
    });
    flush_effects().await;

    let _page = query_one(&host.0, "[data-testid='movements-page']")?;
    let _adj_btn = query_one(&host.0, "[data-testid='btn-open-adjustment']")?;
    let _out_btn = query_one(&host.0, "[data-testid='btn-open-output']")?;
    let _tabs = query_one(&host.0, "#stock-mov-tab-movements")?;
    let _tr_tab = query_one(&host.0, "#stock-mov-tab-transfers")?;

    assert!(stock_can_manage(UserRole::Admin));
    assert!(stock_can_manage(UserRole::StockManager));
    assert!(!stock_can_manage(UserRole::Seller));

    set_role.set(UserRole::Seller);
    flush_effects().await;

    let _seller_page = query_one(&host.0, "[data-testid='movements-page']")?;
    assert!(
        host.0
            .query_selector("[data-testid='btn-open-adjustment']")
            .map_err(|_| "query adj btn")?
            .is_none()
    );
    assert!(
        host.0
            .query_selector("[data-testid='btn-open-output']")
            .map_err(|_| "query out btn")?
            .is_none()
    );
    assert!(
        host.0
            .query_selector("#stock-mov-tab-movements")
            .map_err(|_| "query mov tab")?
            .is_none()
    );
    assert!(
        host.0
            .query_selector("#stock-mov-tab-transfers")
            .map_err(|_| "query tr tab")?
            .is_none()
    );

    drop(handle);
    flush_effects().await;
    Ok(())
}

#[wasm_bindgen_test]
async fn p16e_alerts_enforces_three_tier_rbac_for_admin_manager_and_seller()
-> Result<(), &'static str> {
    let (_doc, host) = mount_test_host()?;
    let (role, set_role) = signal(UserRole::Admin);
    let sample_wh: sunustock_shared::WarehouseDto = serde_json::from_str(
        r#"{"id":"01930000-0000-7000-8100-000000000001","code":"MAG-BOUCOTTE","name":"Boucotte","warehouse_type":"main_store","is_active":true}"#,
    )
    .map_err(|_| "parse wh json")?;
    let (wh_sig, set_wh_sig) = signal(vec![sample_wh]);
    let mgr_sv = StoredValue::new_local(SessionManager::new());

    let handle = mount_to(host.0.clone(), move || {
        view! {
            <ToastProvider>
                {move || {
                    let cur_role = role.get();
                    view! {
                        <AlertsPage
                            session_sv=mgr_sv
                            role=cur_role
                            warehouses=wh_sig
                            warehouses_loading=false
                            active_warehouse=String::from("all")
                            on_alerts_count_change=Callback::new(|_| {})
                        />
                    }
                }}
            </ToastProvider>
        }
    });
    flush_effects().await;

    let _page = query_one(&host.0, "[data-testid='alerts-page']")?;
    let _rules_tab = query_one(&host.0, "#alerts-tab-rules")?;
    let _notif_tab = query_one(&host.0, "#alerts-tab-notifications")?;
    assert!(alerts_can_manage(UserRole::Admin));
    assert!(alerts_can_view_notifications(UserRole::Admin));

    set_role.set(UserRole::StockManager);
    flush_effects().await;
    assert!(alerts_can_manage(UserRole::StockManager));
    assert!(!alerts_can_view_notifications(UserRole::StockManager));
    let _mgr_rules = query_one(&host.0, "#alerts-tab-rules")?;
    assert!(
        host.0
            .query_selector("#alerts-tab-notifications")
            .map_err(|_| "query notif tab manager")?
            .is_none()
    );

    set_role.set(UserRole::Seller);
    flush_effects().await;
    assert!(!alerts_can_manage(UserRole::Seller));
    assert!(!alerts_can_view_notifications(UserRole::Seller));
    assert!(
        host.0
            .query_selector("#alerts-tab-rules")
            .map_err(|_| "query rules tab seller")?
            .is_none()
    );
    assert!(
        host.0
            .query_selector("#alerts-tab-notifications")
            .map_err(|_| "query notif tab seller")?
            .is_none()
    );
    assert!(
        host.0
            .query_selector("[data-testid='btn-ack-alert']")
            .map_err(|_| "query ack seller")?
            .is_none()
    );

    set_role.set(UserRole::StockManager);
    set_wh_sig.set(Vec::new());
    flush_effects().await;
    assert!(
        host.0
            .query_selector("#alerts-tab-rules")
            .map_err(|_| "query rules tab fail-closed")?
            .is_none()
    );
    let txt = host.0.text_content().unwrap_or_default();
    assert!(txt.contains("Aucun dépôt affecté"));

    drop(handle);
    flush_effects().await;
    Ok(())
}
