//! Aides d'accessibilité transversales (lien d'évitement vers le contenu principal).

use leptos::prelude::*;

/// Identifiant du conteneur principal attendu par [`SkipLink`] (`<main id="main-content" tabindex="-1">`).
pub const MAIN_CONTENT_ID: &str = "main-content";

/// Lien « Aller au contenu » : premier élément focalisable, visible uniquement au focus clavier.
#[component]
pub fn SkipLink(#[prop(default = "Aller au contenu")] label: &'static str) -> impl IntoView {
    view! {
        <a class="ui-skip-link" href=format!("#{MAIN_CONTENT_ID}")>{label}</a>
    }
}
