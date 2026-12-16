//! Badges et pilules de statut (`Badge`, `StatusPill`) toujours accompagnés d'un texte explicite.

use crate::tokens::{Size, Tone};
use leptos::prelude::*;

/// Libellé textuel de secours garanti par tonalité pour ne jamais porter l'état par la couleur seule.
#[must_use]
pub const fn fallback_tone_label(tone: Tone) -> &'static str {
    match tone {
        Tone::Neutral => "Information",
        Tone::Primary => "Actif",
        Tone::Accent => "Prioritaire",
        Tone::Success => "Validé",
        Tone::Warning => "Attention",
        Tone::Danger => "Critique",
        Tone::Info => "En cours",
    }
}

/// Retourne le libellé nettoyé ou, s'il est vide, le libellé explicite de secours [`fallback_tone_label`].
#[must_use]
pub fn resolve_pill_label(tone: Tone, label: &str) -> String {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        fallback_tone_label(tone).to_owned()
    } else {
        trimmed.to_owned()
    }
}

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
///
/// Garantit un texte explicite non vide (repli automatique sur [`fallback_tone_label`])
/// afin que l'information ne repose jamais sur la couleur seule.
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
            <span>{move || resolve_pill_label(tone, &label.get())}</span>
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_pill_always_resolves_non_empty_text_for_every_tone() {
        for tone in [
            Tone::Neutral,
            Tone::Primary,
            Tone::Accent,
            Tone::Success,
            Tone::Warning,
            Tone::Danger,
            Tone::Info,
        ] {
            assert_ne!(resolve_pill_label(tone, "").trim(), "");
            assert_ne!(resolve_pill_label(tone, "   ").trim(), "");
        }
        assert_eq!(resolve_pill_label(Tone::Danger, " Rupture "), "Rupture");
        assert_eq!(resolve_pill_label(Tone::Warning, ""), "Attention");
    }
}
