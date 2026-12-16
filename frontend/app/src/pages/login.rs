//! Écran de connexion `SunuStock` fidèle à `docs/design/prototype/login.html`.
//!
//! Utilise exclusivement les primitives `sunustock-ui` (`TextField`, `PasswordField` sans jauge,
//! `Button` sans saut en chargement, `AlertBanner`, `SurfacePanel`, `OfflineBanner`, `SkipLink`).

use crate::i18n::login as txt;
use leptos::ev;
use leptos::prelude::*;
use sunustock_ui::{
    AlertBanner, Button, ButtonVariant, Icon, IconKind, MAIN_CONTENT_ID, OfflineBanner,
    OfflineState, PasswordField, PasswordPurpose, Size, SkipLink, SurfacePanel, TextField,
    ThemeMode, Tone,
};

#[component]
fn LoginBrandPanel() -> impl IntoView {
    view! {
        <section class="login-brand" aria-label="Présentation SunuStock">
            <div class="login-brand-top">
                <div class="login-brand-mark">
                    <svg
                        class="ui-brand-logo"
                        width="32"
                        height="32"
                        viewBox="0 0 32 32"
                        fill="none"
                        aria-hidden="true"
                    >
                        <rect width="32" height="32" rx="8" class="ui-brand-logo-bg" />
                        <path
                            d="M9 21V13L16 8L23 13V21"
                            class="ui-brand-logo-roof"
                            stroke-width="2"
                            stroke-linecap="round"
                            stroke-linejoin="round"
                        />
                        <rect x="13" y="15" width="6" height="6" rx="1" class="ui-brand-logo-core" />
                    </svg>
                    <span>"SunuStock"</span>
                </div>
                <span class="login-brand-city">"Ziguinchor · Casamance"</span>
            </div>

            <div class="login-brand-copy">
                <span class="login-brand-rule" aria-hidden="true"></span>
                <h1 class="login-brand-title">{txt::HERO_TITLE}</h1>
                <p class="login-brand-lead">{txt::HERO_LEAD}</p>
                <ul class="login-brand-list">
                    <li>
                        <span class="login-brand-check" aria-hidden="true">
                            <Icon kind=IconKind::Check size=Size::Sm />
                        </span>
                        <span>{txt::HERO_POINT_1}</span>
                    </li>
                    <li>
                        <span class="login-brand-check" aria-hidden="true">
                            <Icon kind=IconKind::Check size=Size::Sm />
                        </span>
                        <span>{txt::HERO_POINT_2}</span>
                    </li>
                    <li>
                        <span class="login-brand-check" aria-hidden="true">
                            <Icon kind=IconKind::Check size=Size::Sm />
                        </span>
                        <span>{txt::HERO_POINT_3}</span>
                    </li>
                </ul>
            </div>

            <div class="login-brand-foot">{txt::HERO_FOOT}</div>
        </section>
    }
}

#[component]
fn LoginThemeTopbar(theme: Signal<ThemeMode>, on_toggle_theme: Callback<()>) -> impl IntoView {
    view! {
        <div class="login-topbar">
            <button
                type="button"
                class="login-theme-pill"
                data-testid="btn-toggle-theme"
                aria-pressed=move || if theme.get() == ThemeMode::Dark { "true" } else { "false" }
                aria-label=move || match theme.get() {
                    ThemeMode::Light => "Mode clair actif — passer en mode sombre",
                    ThemeMode::Dark => "Mode sombre actif — passer en mode clair",
                }
                on:click=move |_| on_toggle_theme.run(())
            >
                {move || match theme.get() {
                    ThemeMode::Light => view! {
                        <Icon kind=IconKind::Moon size=Size::Sm />
                        <span>"Mode clair"</span>
                    }.into_any(),
                    ThemeMode::Dark => view! {
                        <Icon kind=IconKind::Sun size=Size::Sm />
                        <span>"Mode sombre"</span>
                    }.into_any(),
                }}
            </button>
        </div>
    }
}

/// Écran d'authentification complet (`/` / `/login` lorsque non connecté).
#[component]
pub fn LoginPage(
    on_submit: Callback<(String, String)>,
    #[prop(into)] submitting: Signal<bool>,
    #[prop(into)] error_message: Signal<Option<String>>,
    #[prop(into)] account_locked: Signal<bool>,
    #[prop(into)] theme: Signal<ThemeMode>,
    on_toggle_theme: Callback<()>,
    #[prop(into)] offline_state: Signal<OfflineState>,
) -> impl IntoView {
    let (email, set_email) = signal(String::new());
    let (password, set_password) = signal(String::new());
    let (client_error, set_client_error) = signal(Option::<String>::None);

    let active_error = Signal::derive(move || {
        if let Some(local) = client_error.get() {
            return Some(local);
        }
        let server = error_message.get()?;
        if account_locked.get() {
            Some(format!("{server} {}", txt::LOCKOUT_EXPLANATION))
        } else {
            Some(server)
        }
    });

    let on_form_submit = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        if submitting.get_untracked() {
            return;
        }
        let mail = email.get_untracked();
        let pwd = password.get_untracked();
        if mail.trim().is_empty() || pwd.is_empty() {
            set_client_error.set(Some(txt::EMPTY_CREDENTIALS_ERR.to_owned()));
            return;
        }
        set_client_error.set(None);
        on_submit.run((mail, pwd));
    };

    view! {
        <SkipLink />
        <main
            id=MAIN_CONTENT_ID
            tabindex="-1"
            class="login-layout"
            data-app-mounted="true"
            data-session-state="unauthenticated"
            data-testid="session-unauthenticated"
        >
            <LoginBrandPanel />

            <section class="login-main" aria-label="Espace de connexion">
                <LoginThemeTopbar theme=theme on_toggle_theme=on_toggle_theme />

                <div class="login-stage">
                    <SurfacePanel elevated=true aria_label="Formulaire de connexion">
                        <div class="login-card-inner">
                            <div class="login-card-head">
                                <h2 class="login-card-title">{txt::PAGE_TITLE}</h2>
                                <p class="login-card-sub">{txt::PAGE_SUBTITLE}</p>
                            </div>

                            <OfflineBanner state=offline_state />
                            <LoginErrorAlert active_error=active_error account_locked=account_locked />

                            <form class="login-form" novalidate=true on:submit=on_form_submit>
                                <TextField
                                    input_id="login-email"
                                    label=txt::EMAIL_LABEL
                                    value=email
                                    on_input=Callback::new(move |v| {
                                        set_client_error.set(None);
                                        set_email.set(v);
                                    })
                                    input_type="email"
                                    autocomplete="email"
                                    placeholder=txt::EMAIL_PLACEHOLDER.to_owned()
                                    disabled=submitting
                                    required=true
                                />

                                <PasswordField
                                    input_id="login-password"
                                    label=txt::PASSWORD_LABEL
                                    value=password
                                    on_input=Callback::new(move |v| {
                                        set_client_error.set(None);
                                        set_password.set(v);
                                    })
                                    purpose=PasswordPurpose::SignIn
                                    disabled=submitting
                                    required=true
                                />

                                <Button
                                    variant=ButtonVariant::Primary
                                    size=Size::Lg
                                    button_type="submit"
                                    block=true
                                    loading=submitting
                                    test_id="login-submit"
                                >
                                    {move || if submitting.get() {
                                        txt::SUBMIT_LOADING
                                    } else {
                                        txt::SUBMIT_LABEL
                                    }}
                                </Button>
                            </form>

                            <p class="login-help">{txt::HELP_FOOT}</p>
                        </div>
                    </SurfacePanel>
                </div>
            </section>
        </main>
    }
}

#[component]
fn LoginErrorAlert(
    active_error: Signal<Option<String>>,
    account_locked: Signal<bool>,
) -> impl IntoView {
    move || {
        active_error.get().map(|msg| {
            view! {
                <div data-testid="auth-error">
                    {if account_locked.get() {
                        view! {
                            <AlertBanner
                                tone=Tone::Danger
                                title=txt::LOCKOUT_TITLE
                                message=Signal::stored(msg)
                            />
                        }.into_any()
                    } else {
                        view! {
                            <AlertBanner
                                tone=Tone::Danger
                                message=Signal::stored(msg)
                            />
                        }.into_any()
                    }}
                </div>
            }
        })
    }
}
