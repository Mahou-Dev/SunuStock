//! Point d'entrée de l'application Leptos CSR `SunuStock` (socle complet Lots A, B et C).

pub mod api;
#[cfg(feature = "design-system")]
pub mod design_system_preview;
pub mod i18n;
pub mod layouts;
pub mod pages;
pub mod router;
pub mod routes;
pub mod session;

use crate::api::error::ApiClientError;
use crate::api::storage::{STORAGE_KEY_DENSITY, STORAGE_KEY_THEME, get_preference, set_preference};
use crate::layouts::use_browser_offline_state;
use crate::pages::{
    ChangePasswordDialog, ForbiddenPage, LoginPage, NotFoundPage, ServerErrorPage,
    WorkspaceRouteView,
};
use crate::router::{ResolvedView, resolve_view, use_spa_path};
use crate::routes::{UserRole, nav_entries_for_role, resolve_warehouse_choices};
use crate::session::{SessionManager, SessionState};
use leptos::prelude::*;
use std::rc::Rc;
use sunustock_shared::{HealthResponse, UserDto, WarehouseDto};
use sunustock_ui::{
    AppShell, DensityMode, MAIN_CONTENT_ID, Skeleton, SkeletonKind, SkipLink, SurfacePanel,
    ThemeMode, ToastProvider, UI_CRATE_VERSION, WarehouseChoice, use_toast,
};

/// Vérifie la disponibilité du DTO `HealthResponse` de `sunustock-shared` sans feature `openapi`.
#[must_use]
pub fn empty_health_probe() -> HealthResponse {
    HealthResponse {
        status: "pending".to_owned(),
        service: "sunustock-frontend".to_owned(),
        version: UI_CRATE_VERSION.to_owned(),
    }
}

pub(crate) fn spawn_client_task<F>(fut: F)
where
    F: std::future::Future<Output = ()> + 'static,
{
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(fut);

    #[cfg(not(target_arch = "wasm32"))]
    drop(fut);
}

fn initial_theme() -> ThemeMode {
    if let Some(saved) = get_preference(STORAGE_KEY_THEME) {
        return match saved.as_str() {
            "dark" => ThemeMode::Dark,
            _ => ThemeMode::Light,
        };
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(attr) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        .and_then(|el| el.get_attribute("data-theme"))
        && attr == "dark"
    {
        return ThemeMode::Dark;
    }
    ThemeMode::Light
}

fn initial_density() -> DensityMode {
    match get_preference(STORAGE_KEY_DENSITY).as_deref() {
        Some("compact") => DensityMode::Compact,
        _ => DensityMode::Comfortable,
    }
}

#[derive(Clone, Copy)]
struct AuthenticatedStateSignals {
    warehouses: RwSignal<Vec<WarehouseDto>>,
    warehouses_loading: RwSignal<bool>,
    warehouses_error: RwSignal<Option<String>>,
    warehouses_server_error: RwSignal<bool>,
    active_warehouse: RwSignal<String>,
    unread_alerts: RwSignal<u32>,
    loaded_for_user: RwSignal<Option<String>>,
    pwd_dialog_open: RwSignal<bool>,
}

impl AuthenticatedStateSignals {
    fn new() -> Self {
        Self {
            warehouses: RwSignal::new(Vec::new()),
            warehouses_loading: RwSignal::new(false),
            warehouses_error: RwSignal::new(None),
            warehouses_server_error: RwSignal::new(false),
            active_warehouse: RwSignal::new(String::from("all")),
            unread_alerts: RwSignal::new(0),
            loaded_for_user: RwSignal::new(None),
            pwd_dialog_open: RwSignal::new(false),
        }
    }

    fn reset_all(&self) {
        self.warehouses.set(Vec::new());
        self.warehouses_loading.set(false);
        self.warehouses_error.set(None);
        self.warehouses_server_error.set(false);
        self.active_warehouse.set(String::from("all"));
        self.unread_alerts.set(0);
        self.loaded_for_user.set(None);
        self.pwd_dialog_open.set(false);
    }
}

fn fetch_warehouses_for_session(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AuthenticatedStateSignals,
    role: Option<UserRole>,
) {
    let client = session_sv.with_value(SessionManager::api_client);
    signals.warehouses_loading.set(true);
    signals.warehouses_error.set(None);
    signals.warehouses_server_error.set(false);

    spawn_client_task(async move {
        match client.warehouses(None).await {
            Ok(res) => {
                let items = res.items;
                if let Some(r) = role {
                    let choices = resolve_warehouse_choices(r, &items);
                    let cur = signals.active_warehouse.get_untracked();
                    if !choices.iter().any(|c| c.id == cur)
                        && let Some(first) = choices.first()
                    {
                        signals.active_warehouse.set(first.id.clone());
                    }
                }
                signals.warehouses.set(items);
            }
            Err(err) => {
                let is_srv = matches!(
                    err,
                    ApiClientError::ServiceUnavailable { .. } | ApiClientError::ServerError { .. }
                );
                signals.warehouses_server_error.set(is_srv);
                signals.warehouses_error.set(Some(err.user_message()));
            }
        }
        signals.warehouses_loading.set(false);
    });
}

#[component]
fn AuthenticatedAppShell(
    user: UserDto,
    session_sv: StoredValue<SessionManager, LocalStorage>,
    signals: AuthenticatedStateSignals,
    current_path: ReadSignal<String>,
    navigate: Callback<String>,
    theme: ReadSignal<ThemeMode>,
    on_toggle_theme: Callback<()>,
    density: ReadSignal<DensityMode>,
    on_toggle_density: Callback<()>,
    offline_state: ReadSignal<sunustock_ui::OfflineState>,
) -> impl IntoView {
    let role_opt = UserRole::parse(&user.role);
    let user_id_key = user.id.to_string();
    let user_email = user.email.clone();
    let user_name = user.full_name.clone();
    let role_label = role_opt
        .map_or("Rôle non reconnu", UserRole::label_fr)
        .to_owned();
    let toast = use_toast();

    if signals.loaded_for_user.get_untracked().as_deref() != Some(user_id_key.as_str()) {
        signals.loaded_for_user.set(Some(user_id_key));
        fetch_warehouses_for_session(session_sv, signals, role_opt);
    }

    let nav_items = Signal::derive(move || {
        role_opt.map_or_else(Vec::new, |role| {
            nav_entries_for_role(role, signals.unread_alerts.get())
        })
    });
    let warehouse_choices = Signal::derive(move || {
        role_opt.map_or_else(Vec::<WarehouseChoice>::new, |role| {
            resolve_warehouse_choices(role, &signals.warehouses.get())
        })
    });

    let on_refresh_warehouses = Callback::new(move |()| {
        fetch_warehouses_for_session(session_sv, signals, role_opt);
    });
    let on_logout = Callback::new(move |()| {
        let mgr = session_sv.get_value();
        spawn_client_task(async move {
            mgr.logout().await;
            if let Some(t) = toast {
                t.info("Session fermée.");
            }
        });
    });
    let on_go_home = Callback::new(move |()| navigate.run(String::from("/")));

    let user_for_view = user.clone();
    let email_for_shell = Some(user_email.clone());

    view! {
        <AppShell
            nav_items=nav_items
            active_route=current_path
            on_navigate=navigate
            warehouses=warehouse_choices
            active_warehouse=signals.active_warehouse.read_only()
            on_warehouse_change=Callback::new(move |id| signals.active_warehouse.set(id))
            unread_alerts=signals.unread_alerts.read_only()
            on_open_alerts=Callback::new(move |()| navigate.run(String::from("/alerts")))
            user_display_name=Signal::stored(user_name)
            user_role_label=Signal::stored(role_label)
            theme=theme
            on_toggle_theme=on_toggle_theme
            density=Signal::derive(move || Some(density.get()))
            on_toggle_density=on_toggle_density
            offline_state=offline_state
            on_logout=on_logout
            on_change_password=Callback::new(move |()| signals.pwd_dialog_open.set(true))
            main_session_state=Signal::stored(Some("authenticated"))
            main_user_email=Signal::stored(email_for_shell)
        >
            {move || {
                let path_now = current_path.get();
                if signals.warehouses_server_error.get() && path_now == "/" {
                    return view! {
                        <ServerErrorPage
                            detail=signals.warehouses_error.get()
                            on_retry=on_refresh_warehouses
                            on_go_home=on_go_home
                        />
                    }
                    .into_any();
                }

                match resolve_view(&path_now, role_opt) {
                    ResolvedView::Login => view! {
                        <NotFoundPage attempted_path=path_now on_go_home=on_go_home />
                    }
                    .into_any(),
                    ResolvedView::Authorized(route) => {
                        let Some(role) = role_opt else {
                            return view! {
                                <ForbiddenPage attempted_path=path_now on_go_home=on_go_home />
                            }
                            .into_any();
                        };
                        view! {
                            <WorkspaceRouteView
                                session_sv=session_sv
                                route=route
                                user=user_for_view.clone()
                                role=role
                                warehouses=signals.warehouses.read_only()
                                warehouses_loading=signals.warehouses_loading.read_only()
                                warehouses_error=signals.warehouses_error.read_only()
                                active_warehouse=signals.active_warehouse.read_only()
                                on_refresh_warehouses=on_refresh_warehouses
                                on_alerts_count_change=Callback::new(move |n| signals.unread_alerts.set(n))
                                on_navigate=navigate
                            />
                        }
                        .into_any()
                    }
                    ResolvedView::Forbidden { attempted_path } => view! {
                        <ForbiddenPage attempted_path=attempted_path on_go_home=on_go_home />
                    }
                    .into_any(),
                    ResolvedView::NotFound { attempted_path } => view! {
                        <NotFoundPage attempted_path=attempted_path on_go_home=on_go_home />
                    }
                    .into_any(),
                    ResolvedView::ServerError => view! {
                        <ServerErrorPage
                            detail=signals.warehouses_error.get()
                            on_retry=on_refresh_warehouses
                            on_go_home=on_go_home
                        />
                    }
                    .into_any(),
                }
            }}
        </AppShell>

        <ChangePasswordDialog
            open=signals.pwd_dialog_open.read_only()
            on_close=Callback::new(move |()| signals.pwd_dialog_open.set(false))
            session_sv=session_sv
            user_email=Signal::stored(Some(user_email))
        />
    }
}

#[component]
fn RootAppShell() -> impl IntoView {
    let session_sv = StoredValue::new_local(SessionManager::new());
    let session_state = session_sv.with_value(SessionManager::state);
    let auth_signals = AuthenticatedStateSignals::new();

    session_sv.with_value(|mgr| {
        mgr.register_logout_cleanup(Rc::new(move || {
            auth_signals.reset_all();
        }));
    });

    let (current_path, navigate) = use_spa_path();
    let (offline_state, _set_offline_state) = use_browser_offline_state();
    let (theme, set_theme) = signal(initial_theme());
    let (density, set_density) = signal(initial_density());

    let (login_submitting, set_login_submitting) = signal(false);
    let (login_error, set_login_error) = signal(Option::<String>::None);
    let (account_locked, set_account_locked) = signal(false);

    Effect::new(move |started: Option<bool>| {
        if started.unwrap_or(false) {
            return true;
        }
        let mgr = session_sv.get_value();
        spawn_client_task(async move {
            mgr.bootstrap().await;
        });
        true
    });

    let on_toggle_theme = Callback::new(move |()| {
        let next = theme.get_untracked().toggled();
        if set_preference(STORAGE_KEY_THEME, next.as_data_attr()).is_ok() {
            set_theme.set(next);
        }
    });
    let on_toggle_density = Callback::new(move |()| {
        let next = match density.get_untracked() {
            DensityMode::Comfortable => DensityMode::Compact,
            DensityMode::Compact => DensityMode::Comfortable,
        };
        if set_preference(STORAGE_KEY_DENSITY, next.as_data_attr()).is_ok() {
            set_density.set(next);
        }
    });

    let on_login_submit = Callback::new(move |(email, password): (String, String)| {
        let mgr = session_sv.get_value();
        set_login_submitting.set(true);
        set_login_error.set(None);
        set_account_locked.set(false);
        spawn_client_task(async move {
            match mgr.login(&email, &password).await {
                Ok(_) => {
                    set_login_error.set(None);
                    set_account_locked.set(false);
                }
                Err(err) => {
                    set_account_locked.set(matches!(err, ApiClientError::AccountLocked(_)));
                    set_login_error.set(Some(err.user_message()));
                }
            }
            set_login_submitting.set(false);
        });
    });

    view! {
        {move || match session_state.get() {
            SessionState::Bootstrapping => view! {
                <SkipLink />
                <main
                    id=MAIN_CONTENT_ID
                    tabindex="-1"
                    class="boot-shell"
                    data-app-mounted="true"
                    data-session-state="bootstrapping"
                >
                    <div class="boot-card" data-testid="session-bootstrapping">
                        <SurfacePanel aria_label="Initialisation de la session">
                            <Skeleton
                                kind=SkeletonKind::Card
                                aria_label="Vérification de la session en cours"
                            />
                        </SurfacePanel>
                    </div>
                </main>
            }
            .into_any(),
            SessionState::Unauthenticated(session_reason) => {
                let effective_error = Signal::derive(move || {
                    login_error.get().or_else(|| session_reason.clone())
                });
                view! {
                    <LoginPage
                        on_submit=on_login_submit
                        submitting=login_submitting
                        error_message=effective_error
                        account_locked=account_locked
                        theme=theme
                        on_toggle_theme=on_toggle_theme
                        offline_state=offline_state
                    />
                }
                .into_any()
            }
            SessionState::Authenticated(user) => view! {
                <AuthenticatedAppShell
                    user=user
                    session_sv=session_sv
                    signals=auth_signals
                    current_path=current_path
                    navigate=navigate
                    theme=theme
                    on_toggle_theme=on_toggle_theme
                    density=density
                    on_toggle_density=on_toggle_density
                    offline_state=offline_state
                />
            }
            .into_any(),
        }}
    }
}

/// Application racine `SunuStock` encapsulée dans `ToastProvider`.
#[component]
pub fn App() -> impl IntoView {
    view! {
        <ToastProvider>
            <RootAppShell />
        </ToastProvider>
    }
}

/// Monte l'application Leptos dans `<body>` avec hook de panic console.
pub fn mount_app() {
    #[cfg(debug_assertions)]
    console_error_panic_hook::set_once();
    #[cfg(feature = "design-system")]
    if design_system_preview::is_design_system_route() {
        leptos::mount::mount_to_body(design_system_preview::DesignSystemPage);
        return;
    }
    leptos::mount::mount_to_body(App);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_probe_uses_shared_dto_and_ui_crate() {
        let probe = empty_health_probe();
        assert_eq!(probe.service, "sunustock-frontend");
        assert_ne!(probe.version, "");
    }
}
