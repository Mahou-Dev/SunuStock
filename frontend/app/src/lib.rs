//! Point d'entrée de l'application Leptos CSR `SunuStock` (socle Lot A).

pub mod api;
#[cfg(feature = "design-system")]
pub mod design_system_preview;
pub mod layouts;
pub mod routes;
pub mod session;

use crate::api::storage::{STORAGE_KEY_THEME, get_preference, set_preference};
use crate::api::time::current_dakar_timestamp;
use crate::session::{SessionManager, SessionState};
use leptos::prelude::*;
use sunustock_shared::HealthResponse;
use sunustock_ui::{MAIN_CONTENT_ID, SkipLink, UI_CRATE_VERSION};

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

fn initial_theme() -> String {
    if let Some(saved) = get_preference(STORAGE_KEY_THEME) {
        return saved;
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(attr) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        .and_then(|el| el.get_attribute("data-theme"))
        && matches!(attr.as_str(), "light" | "dark")
    {
        return attr;
    }
    "light".to_owned()
}

#[component]
fn UnauthenticatedLoginView(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    session_reason: Option<String>,
    set_diag_msg: WriteSignal<String>,
) -> impl IntoView {
    let (email, set_email) = signal(String::new());
    let (password, set_password) = signal(String::new());
    let (submitting, set_submitting) = signal(false);
    let (login_error, set_login_error) = signal(session_reason);

    let on_login_submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if submitting.get_untracked() {
            return;
        }
        let mail = email.get_untracked();
        let pwd = password.get_untracked();
        let mgr = session_sv.get_value();

        set_submitting.set(true);
        set_login_error.set(None);
        spawn_client_task(async move {
            match mgr.login(&mail, &pwd).await {
                Ok(user) => {
                    set_password.set(String::new());
                    set_diag_msg.set(format!("Session ouverte pour {} (RAM).", user.email));
                }
                Err(err) => {
                    set_login_error.set(Some(err.user_message()));
                }
            }
            set_submitting.set(false);
        });
    };

    view! {
        <section data-testid="session-unauthenticated">
            {move || login_error.get().map(|msg| view! {
                <div role="alert" class="lot-a-alert" data-testid="auth-error">
                    {msg}
                </div>
            })}
            <form class="lot-a-form" on:submit=on_login_submit>
                <div class="lot-a-field">
                    <label for="login-email">"Adresse e-mail"</label>
                    <input
                        id="login-email"
                        class="lot-a-input"
                        type="email"
                        autocomplete="email"
                        required=true
                        prop:value=move || email.get()
                        on:input=move |ev| set_email.set(event_target_value(&ev))
                    />
                </div>
                <div class="lot-a-field">
                    <label for="login-password">"Mot de passe"</label>
                    <input
                        id="login-password"
                        class="lot-a-input"
                        type="password"
                        autocomplete="current-password"
                        required=true
                        prop:value=move || password.get()
                        on:input=move |ev| set_password.set(event_target_value(&ev))
                    />
                </div>
                <button
                    type="submit"
                    class="lot-a-btn lot-a-btn-primary"
                    data-testid="login-submit"
                    disabled=move || submitting.get()
                >
                    {move || if submitting.get() { "Connexion..." } else { "Se connecter" }}
                </button>
            </form>
        </section>
    }
}

#[component]
fn AuthenticatedDiagnosticView(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    user: sunustock_shared::UserDto,
    diag_msg: ReadSignal<String>,
    set_diag_msg: WriteSignal<String>,
) -> impl IntoView {
    let on_load_warehouses = move |_| {
        let client = session_sv.with_value(SessionManager::api_client);
        spawn_client_task(async move {
            match client.warehouses(None).await {
                Ok(res) => {
                    let names: Vec<String> = res.items.into_iter().map(|w| w.name).collect();
                    set_diag_msg.set(format!(
                        "Dépôts chargés ({}) : {}",
                        names.len(),
                        names.join(", ")
                    ));
                }
                Err(err) => {
                    set_diag_msg.set(format!("Erreur dépôts : {}", err.user_message()));
                }
            }
        });
    };

    let on_simulate_401 = move |_| {
        let mgr = session_sv.get_value();
        spawn_client_task(async move {
            // Invalide uniquement le jeton d'accès en RAM, puis appelle une route métier hors `/auth/*` (Amendement 5).
            mgr.overwrite_access_token_for_diagnostic("invalid.stale.jwt");
            let client = mgr.api_client();
            match client.warehouses(None).await {
                Ok(res) => {
                    set_diag_msg.set(format!(
                        "Rejeu 401 réussi : {} dépôt(s) après renouvellement unique.",
                        res.items.len()
                    ));
                }
                Err(err) => {
                    set_diag_msg.set(format!("Échec rejeu 401 : {}", err.user_message()));
                }
            }
        });
    };

    let on_logout = move |_| {
        let mgr = session_sv.get_value();
        spawn_client_task(async move {
            mgr.logout().await;
            set_diag_msg.set(String::from("Déconnexion propagée."));
        });
    };

    view! {
        <section data-testid="session-authenticated">
            <p data-testid="session-user">
                {format!("Connecté : {} ({}, rôle {:?})", user.full_name, user.email, user.role)}
            </p>
            <div class="lot-a-actions">
                <button
                    type="button"
                    class="lot-a-btn lot-a-btn-primary"
                    data-testid="btn-load-warehouses"
                    on:click=on_load_warehouses
                >
                    "Charger les dépôts"
                </button>
                <button
                    type="button"
                    class="lot-a-btn"
                    data-testid="btn-sim-401"
                    on:click=on_simulate_401
                >
                    "Simuler 401 + rejeu"
                </button>
                <button
                    type="button"
                    class="lot-a-btn"
                    data-testid="btn-logout"
                    on:click=on_logout
                >
                    "Se déconnecter"
                </button>
            </div>
            <pre class="lot-a-diag" data-testid="diagnostic-output">
                {move || diag_msg.get()}
            </pre>
        </section>
    }
}

/// Harnais technique minimal du socle (Lot A : session en mémoire, client HTTP, CSRF, 401, multi-onglets).
/// Les composants design system et écrans métier relèvent exclusivement des lots B et C.
#[component]
pub fn App() -> impl IntoView {
    let probe = empty_health_probe();
    let session_sv = StoredValue::new_local(SessionManager::new());
    let session_state = session_sv.with_value(SessionManager::state);

    let (diag_msg, set_diag_msg) = signal(String::from("Prêt (session en mémoire uniquement)."));
    let (theme, set_theme) = signal(initial_theme());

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

    let on_toggle_theme = move |_| {
        let next = if theme.get_untracked() == "dark" {
            "light"
        } else {
            "dark"
        };
        if set_preference(STORAGE_KEY_THEME, next).is_ok() {
            set_theme.set(next.to_owned());
        }
    };

    view! {
        <SkipLink />
        <main
            id=MAIN_CONTENT_ID
            tabindex="-1"
            class="lot-a-shell"
            data-app-mounted="true"
            data-session-state=move || session_state.get().as_data_attr()
            data-user-email=move || match session_state.get() {
                SessionState::Authenticated(u) => Some(u.email),
                SessionState::Bootstrapping | SessionState::Unauthenticated(_) => None,
            }
            data-dakar-time=current_dakar_timestamp()
        >
            <header class="lot-a-header">
                <div>
                    <h1>"SunuStock — Socle Lot A"</h1>
                    <p class="lot-a-subtitle">
                        {format!("Client WASM v{} ({})", probe.version, probe.service)}
                    </p>
                </div>
                <button
                    type="button"
                    class="lot-a-btn"
                    data-testid="btn-toggle-theme"
                    on:click=on_toggle_theme
                >
                    {move || if theme.get() == "dark" { "Thème : sombre" } else { "Thème : clair" }}
                </button>
            </header>

            {move || match session_state.get() {
                SessionState::Bootstrapping => view! {
                    <section data-testid="session-bootstrapping">
                        <p>"Vérification silencieuse de la session en cours..."</p>
                    </section>
                }.into_any(),
                SessionState::Unauthenticated(session_reason) => view! {
                    <UnauthenticatedLoginView
                        session_sv=session_sv
                        session_reason=session_reason
                        set_diag_msg=set_diag_msg
                    />
                }.into_any(),
                SessionState::Authenticated(user) => view! {
                    <AuthenticatedDiagnosticView
                        session_sv=session_sv
                        user=user
                        diag_msg=diag_msg
                        set_diag_msg=set_diag_msg
                    />
                }.into_any(),
            }}
        </main>
    }
}

/// Monte l'application Leptos dans `<body>` avec hook de panic console.
pub fn mount_app() {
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
