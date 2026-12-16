//! Infobulle simple non interactive (`Tooltip`), déclenchée au survol et au focus clavier.
//!
//! Ne doit jamais contenir d'éléments interactifs ni masquer d'information critique sur tactile.

use crate::tokens::next_ui_id;
use leptos::prelude::*;

/// Positionnement vertical de la bulle par rapport au déclencheur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TooltipPlacement {
    #[default]
    Top,
    Bottom,
}

impl TooltipPlacement {
    const fn css_class(self) -> &'static str {
        match self {
            Self::Top => "ui-tooltip--top",
            Self::Bottom => "ui-tooltip--bottom",
        }
    }
}

/// Infobulle accessible (`role="tooltip"`, `aria-describedby`, fermeture immédiate sur `Escape`).
#[component]
pub fn Tooltip(
    #[prop(into)] text: Signal<String>,
    #[prop(default = TooltipPlacement::Top)] placement: TooltipPlacement,
    children: Children,
) -> impl IntoView {
    let tip_id = next_ui_id("tip");
    let tip_id_attr = tip_id.clone();
    let (open, set_open) = signal(false);
    let tip_cls = format!("ui-tooltip {}", placement.css_class());

    view! {
        <span
            class="ui-tooltip-wrap"
            data-open=move || if open.get() { "true" } else { "false" }
            on:mouseenter=move |_| set_open.set(true)
            on:mouseleave=move |_| set_open.set(false)
            on:focusin=move |_| set_open.set(true)
            on:focusout=move |_| set_open.set(false)
            on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                if ev.key() == "Escape" && open.get_untracked() {
                    ev.stop_propagation();
                    set_open.set(false);
                }
            }
        >
            <span class="ui-tooltip-trigger" aria-describedby=tip_id_attr>
                {children()}
            </span>
            <span
                id=tip_id
                role="tooltip"
                class=tip_cls
                aria-hidden=move || if open.get() { "false" } else { "true" }
            >
                {move || text.get()}
            </span>
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_placements_map_to_expected_classes() {
        assert_eq!(TooltipPlacement::Top.css_class(), "ui-tooltip--top");
        assert_eq!(TooltipPlacement::Bottom.css_class(), "ui-tooltip--bottom");
    }
}
