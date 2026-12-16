//! Boutons accessibles (`Button`, `IconButton`) avec cibles tactiles et état de chargement sans saut.

use crate::icons::{Icon, IconKind};
use crate::tokens::Size;
use leptos::prelude::*;

/// Variantes visuelles conformes au système `SunuStock`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonVariant {
    #[default]
    Primary,
    Secondary,
    Accent,
    Ghost,
    Danger,
}

impl ButtonVariant {
    const fn css_class(self) -> &'static str {
        match self {
            Self::Primary => "ui-btn--primary",
            Self::Secondary => "ui-btn--secondary",
            Self::Accent => "ui-btn--accent",
            Self::Ghost => "ui-btn--ghost",
            Self::Danger => "ui-btn--danger",
        }
    }
}

/// Bouton principal multi-variantes avec spinner centré conservant la largeur pendant `loading`.
#[component]
pub fn Button(
    #[prop(default = ButtonVariant::Primary)] variant: ButtonVariant,
    #[prop(default = Size::Md)] size: Size,
    #[prop(default = "button")] button_type: &'static str,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] loading: Signal<bool>,
    #[prop(optional)] block: bool,
    #[prop(optional)] test_id: Option<&'static str>,
    #[prop(optional)] on_click: Option<Callback<leptos::ev::MouseEvent>>,
    children: Children,
) -> impl IntoView {
    let block_cls = if block { " ui-btn--block" } else { "" };
    let base = format!(
        "ui-btn {} ui-btn--{}{block_cls}",
        variant.css_class(),
        size.css_suffix()
    );

    view! {
        <button
            type=button_type
            data-testid=test_id
            class=move || {
                if loading.get() {
                    format!("{base} is-loading")
                } else {
                    base.clone()
                }
            }
            disabled=move || disabled.get() || loading.get()
            aria-disabled=move || if disabled.get() || loading.get() { "true" } else { "false" }
            aria-busy=move || if loading.get() { "true" } else { "false" }
            on:click=move |ev| {
                if !disabled.get_untracked()
                    && !loading.get_untracked()
                    && let Some(cb) = on_click
                {
                    cb.run(ev);
                }
            }
        >
            <span class="ui-btn-label">{children()}</span>
            {move || loading.get().then(|| view! {
                <span class="ui-btn-spinner" aria-hidden="true"></span>
            })}
        </button>
    }
}

/// Bouton icône seule avec `aria-label` obligatoire et zone tactile minimale `44 × 44 px` sur mobile.
#[component]
pub fn IconButton(
    icon: IconKind,
    #[prop(into)] aria_label: Signal<String>,
    #[prop(default = ButtonVariant::Ghost)] variant: ButtonVariant,
    #[prop(default = Size::Md)] size: Size,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] pressed: Signal<Option<bool>>,
    #[prop(optional)] on_click: Option<Callback<leptos::ev::MouseEvent>>,
) -> impl IntoView {
    let cls = format!(
        "ui-icon-btn {} ui-icon-btn--{}",
        variant.css_class(),
        size.css_suffix()
    );

    view! {
        <button
            type="button"
            class=cls
            disabled=move || disabled.get()
            aria-label=move || aria_label.get()
            aria-pressed=move || pressed.get().map(|v| if v { "true" } else { "false" })
            on:click=move |ev| {
                if !disabled.get_untracked()
                    && let Some(cb) = on_click
                {
                    cb.run(ev);
                }
            }
        >
            <Icon kind=icon size=size />
        </button>
    }
}
