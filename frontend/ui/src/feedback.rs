//! Retours utilisateur et états vides illustrés (`AlertBanner`, `OfflineBanner`, `EmptyState`).

use crate::button::IconButton;
use crate::icons::{Icon, IconKind};
use crate::tokens::{Size, Tone};
use leptos::prelude::*;

/// Bandeau d'alerte ou de confirmation contextuel (utilise `role="alert"` sur erreur/avertissement).
#[component]
pub fn AlertBanner(
    #[prop(default = Tone::Info)] tone: Tone,
    #[prop(optional, into)] title: Option<String>,
    #[prop(into)] message: Signal<String>,
    #[prop(optional)] on_dismiss: Option<Callback<()>>,
) -> impl IntoView {
    let icon = match tone {
        Tone::Success => IconKind::Check,
        Tone::Warning => IconKind::AlertTriangle,
        Tone::Danger => IconKind::AlertCircle,
        _ => IconKind::Info,
    };
    let role_attr = if matches!(tone, Tone::Danger | Tone::Warning) {
        "alert"
    } else {
        "status"
    };
    let cls = format!("ui-alert ui-alert--{}", tone.css_suffix());

    view! {
        <div class=cls role=role_attr>
            <span class="ui-alert-icon" aria-hidden="true">
                <Icon kind=icon size=Size::Md />
            </span>
            <div class="ui-alert-body">
                {title.map(|t| view! { <strong class="ui-alert-title">{t}</strong> })}
                <p class="ui-alert-msg">{move || message.get()}</p>
            </div>
            {on_dismiss.map(|cb| view! {
                <IconButton
                    icon=IconKind::Close
                    aria_label="Fermer le message"
                    size=Size::Sm
                    on_click=Callback::new(move |_| cb.run(()))
                />
            })}
        </div>
    }
}

/// État de connectivité navigateur prêt pour le mode hors-ligne (`P17`/`P18`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OfflineState {
    #[default]
    Online,
    Offline {
        pending_count: usize,
    },
    Syncing {
        pending_count: usize,
    },
}

/// Bandeau persistant discret signalant la perte réseau ou la synchronisation en attente.
#[component]
pub fn OfflineBanner(#[prop(into)] state: Signal<OfflineState>) -> impl IntoView {
    view! {
        {move || match state.get() {
            OfflineState::Online => None,
            OfflineState::Offline { pending_count } => Some(view! {
                <div class="ui-offline-banner ui-offline-banner--offline" role="status" aria-live="polite">
                    <Icon kind=IconKind::WifiOff size=Size::Sm />
                    <span>
                        {if pending_count == 0 {
                            "Mode hors connexion — reconnexion automatique dès retour du réseau.".to_owned()
                        } else {
                            format!("Mode hors connexion — {pending_count} opération(s) en attente d'envoi.")
                        }}
                    </span>
                </div>
            }.into_any()),
            OfflineState::Syncing { pending_count } => Some(view! {
                <div class="ui-offline-banner ui-offline-banner--syncing" role="status" aria-live="polite">
                    <Icon kind=IconKind::Refresh size=Size::Sm />
                    <span>{format!("Synchronisation en cours ({pending_count})...")}</span>
                </div>
            }.into_any()),
        }}
    }
}

/// Illustrations SVG bicolores sur mesure `SunuStock` (mangrove + ocre latérite, sans emoji).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EmptyIllustration {
    #[default]
    Catalogue,
    SearchEmpty,
    Offline,
    Forbidden,
    NotFound,
}

fn render_empty_svg(kind: EmptyIllustration) -> AnyView {
    match kind {
        EmptyIllustration::Catalogue => view! {
            <svg class="ui-empty-svg" width="64" height="64" viewBox="0 0 64 64" fill="none" aria-hidden="true">
                <rect x="8" y="16" width="32" height="36" rx="4" stroke="currentColor" stroke-width="2" />
                <path d="M16 26h16M16 34h12" stroke="currentColor" stroke-width="2" stroke-linecap="round" />
                <circle cx="44" cy="42" r="11" class="ui-svg-accent-fill" />
                <path d="M44 37v10M39 42h10" class="ui-svg-inverse-stroke" stroke-width="2.2" stroke-linecap="round" />
            </svg>
        }
        .into_any(),
        EmptyIllustration::SearchEmpty => view! {
            <svg class="ui-empty-svg" width="64" height="64" viewBox="0 0 64 64" fill="none" aria-hidden="true">
                <circle cx="28" cy="28" r="15" stroke="currentColor" stroke-width="2" />
                <path d="m39 39 13 13" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" />
                <path d="M23 28h10" class="ui-svg-accent-stroke" stroke-width="2.5" stroke-linecap="round" />
            </svg>
        }
        .into_any(),
        EmptyIllustration::Offline => view! {
            <svg class="ui-empty-svg" width="64" height="64" viewBox="0 0 64 64" fill="none" aria-hidden="true">
                <path d="M16 26c9-9 23-9 32 0M22 34c5.5-5.5 14.5-5.5 20 0" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" />
                <circle cx="32" cy="44" r="3.5" class="ui-svg-accent-fill" />
                <path d="M14 48 50 16" class="ui-svg-accent-stroke" stroke-width="2.2" stroke-linecap="round" />
            </svg>
        }
        .into_any(),
        EmptyIllustration::Forbidden => view! {
            <svg class="ui-empty-svg" width="64" height="64" viewBox="0 0 64 64" fill="none" aria-hidden="true">
                <rect x="16" y="28" width="32" height="24" rx="4" stroke="currentColor" stroke-width="2" />
                <path d="M22 28v-6a10 10 0 0 1 20 0v6" stroke="currentColor" stroke-width="2" />
                <circle cx="32" cy="40" r="3.5" class="ui-svg-accent-fill" />
            </svg>
        }
        .into_any(),
        EmptyIllustration::NotFound => view! {
            <svg class="ui-empty-svg" width="64" height="64" viewBox="0 0 64 64" fill="none" aria-hidden="true">
                <path d="M14 18h20l8 8v24a4 4 0 0 1-4 4H14a4 4 0 0 1-4-4V22a4 4 0 0 1 4-4Z" stroke="currentColor" stroke-width="2" />
                <path d="M36 32 48 44M48 32 36 44" class="ui-svg-accent-stroke" stroke-width="2.4" stroke-linecap="round" />
            </svg>
        }
        .into_any(),
    }
}

/// État vide structuré (liste initiale, filtre sans résultat, erreur 403/404 ou mode hors ligne).
#[component]
pub fn EmptyState(
    #[prop(default = EmptyIllustration::Catalogue)] illustration: EmptyIllustration,
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    #[prop(optional)] compact: bool,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let cls = if compact {
        "ui-empty ui-empty--compact"
    } else {
        "ui-empty"
    };

    view! {
        <div class=cls>
            {render_empty_svg(illustration)}
            <h3 class="ui-empty-title">{title}</h3>
            <p class="ui-empty-desc">{description}</p>
            {children.map(|c| view! { <div class="ui-empty-actions">{c()}</div> })}
        </div>
    }
}
