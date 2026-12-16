//! Onglets accessibles (`Underline` et `Segmented`) avec navigation clavier `←/→/Home/End`.

use crate::tokens::next_ui_id;
use leptos::prelude::*;

/// Description d'un onglet dans `Tabs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabItem {
    pub id: String,
    pub label: String,
    pub count: Option<u32>,
    pub disabled: bool,
}

impl TabItem {
    /// Crée un onglet actif avec identifiant machine et libellé français.
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            count: None,
            disabled: false,
        }
    }

    /// Ajoute un compteur numérique affiché en `tabular-nums`.
    #[must_use]
    pub fn with_count(mut self, count: u32) -> Self {
        self.count = Some(count);
        self
    }

    /// Marque l'onglet comme désactivé.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Présentation visuelle de la barre d'onglets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabsStyle {
    #[default]
    Underline,
    Segmented,
}

/// Calcule l'index du prochain onglet actif selon les touches WAI-ARIA (`ArrowLeft`, `ArrowRight`, `Home`, `End`).
#[must_use]
pub fn next_tab_index(disabled: &[bool], current: usize, key: &str) -> Option<usize> {
    let len = disabled.len();
    if len == 0 || current >= len {
        return None;
    }

    match key {
        "ArrowRight" => (1..=len)
            .map(|step| (current + step) % len)
            .find(|&idx| !disabled[idx]),
        "ArrowLeft" => (1..=len)
            .map(|step| (current + len - (step % len)) % len)
            .find(|&idx| !disabled[idx]),
        "Home" => (0..len).find(|&idx| !disabled[idx]),
        "End" => (0..len).rev().find(|&idx| !disabled[idx]),
        _ => None,
    }
}

/// Barre d'onglets `role="tablist"` accessible au clavier.
#[component]
pub fn Tabs(
    #[prop(into)] items: Signal<Vec<TabItem>>,
    #[prop(into)] active: Signal<String>,
    on_change: Callback<String>,
    #[prop(default = TabsStyle::Underline)] variant: TabsStyle,
    #[prop(into)] aria_label: String,
) -> impl IntoView {
    let prefix = next_ui_id("tabs");
    let root_cls = match variant {
        TabsStyle::Underline => "ui-tabs ui-tabs--underline",
        TabsStyle::Segmented => "ui-tabs ui-tabs--segmented",
    };

    view! {
        <div class=root_cls role="tablist" aria-label=aria_label>
            {move || {
                let list = items.get();
                let current_id = active.get();
                let disabled_flags: Vec<bool> = list.iter().map(|t| t.disabled).collect();

                list.into_iter().enumerate().map(|(idx, item)| {
                    let item_id = item.id.clone();
                    let click_id = item_id.clone();
                    let dom_id = format!("{prefix}-tab-{idx}");
                    let is_active = current_id == item_id;
                    let items_snapshot = items.get_untracked();
                    let flags = disabled_flags.clone();

                    view! {
                        <button
                            id=dom_id
                            type="button"
                            role="tab"
                            class=move || if is_active { "ui-tab is-active" } else { "ui-tab" }
                            aria-selected=if is_active { "true" } else { "false" }
                            tabindex=if is_active { "0" } else { "-1" }
                            disabled=item.disabled
                            on:click=move |_| {
                                if !item.disabled {
                                    on_change.run(click_id.clone());
                                }
                            }
                            on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                let key = ev.key();
                                if let Some(next_idx) = next_tab_index(&flags, idx, &key)
                                    && let Some(target) = items_snapshot.get(next_idx)
                                {
                                    ev.prevent_default();
                                    on_change.run(target.id.clone());
                                }
                            }
                        >
                            <span>{item.label}</span>
                            {item.count.map(|n| view! {
                                <span class="ui-tab-count tnum">{format!("({n})")}</span>
                            })}
                        </button>
                    }
                }).collect_view()
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_navigation_wraps_and_skips_disabled_tabs() {
        let disabled = [false, true, false, false];
        assert_eq!(next_tab_index(&disabled, 0, "ArrowRight"), Some(2));
        assert_eq!(next_tab_index(&disabled, 2, "ArrowLeft"), Some(0));
        assert_eq!(next_tab_index(&disabled, 3, "ArrowRight"), Some(0));
        assert_eq!(next_tab_index(&disabled, 0, "ArrowLeft"), Some(3));
        assert_eq!(next_tab_index(&disabled, 2, "Home"), Some(0));
        assert_eq!(next_tab_index(&disabled, 0, "End"), Some(3));
        assert_eq!(next_tab_index(&disabled, 0, "Enter"), None);
    }
}
