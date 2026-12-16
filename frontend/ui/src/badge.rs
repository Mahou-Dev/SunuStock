//! Badges et pilules de statut (`Badge`, `StatusPill`) toujours accompagnés d'un texte explicite.

use crate::tokens::{Size, Tone};
use leptos::prelude::*;

/// Badge sémantique générique (toujours porteur de sens : rupture, J-7, litige, erreur).
#[component]
pub fn Badge(
    #[prop(default = Tone::Neutral)] tone: Tone,
    #[prop(default = Size::Md)] size: Size,
    #[prop(optional)] dot: bool,
    children: Children,
) -> impl IntoView {
    let cls = format!(
        "ui-badge ui-badge--{} ui-badge--{}",
        tone.css_suffix(),
        size.css_suffix()
    );

    view! {
        <span class=cls>
            {dot.then(|| view! { <span class="ui-badge-dot" aria-hidden="true"></span> })}
            <span>{children()}</span>
        </span>
    }
}

/// Pilule de statut concise prête pour les tableaux et fiches produits.
#[component]
pub fn StatusPill(
    tone: Tone,
    #[prop(into)] label: Signal<String>,
    #[prop(optional)] dot: bool,
) -> impl IntoView {
    let cls = format!("ui-badge ui-badge--{} ui-badge--sm", tone.css_suffix());

    view! {
        <span class=cls>
            {dot.then(|| view! { <span class="ui-badge-dot" aria-hidden="true"></span> })}
            <span>{move || label.get()}</span>
        </span>
    }
}
