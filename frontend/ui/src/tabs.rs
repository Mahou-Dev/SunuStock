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

/// Identifiant DOM stable d'un onglet (`{prefix}-tab-{item_id}`), réutilisable par `TabPanel`.
#[must_use]
pub fn tab_dom_id(prefix: &str, item_id: &str) -> String {
    format!("{prefix}-tab-{item_id}")
}

/// Identifiant DOM du panneau unique associé à une barre d'onglets (`{prefix}-panel`).
#[must_use]
pub fn tab_panel_dom_id(prefix: &str) -> String {
    format!("{prefix}-panel")
}

fn focus_element_by_id(id: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        use leptos::wasm_bindgen::JsCast;
        if let Some(el) = document()
            .get_element_by_id(id)
            .and_then(|e| e.dyn_into::<leptos::web_sys::HtmlElement>().ok())
        {
            let _ = el.focus();
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = id;
}

/// Barre d'onglets `role="tablist"` accessible au clavier (focus itinérant WAI-ARIA).
///
/// Chaque onglet référence le panneau `tab_panel_dom_id(id_prefix)` via `aria-controls` ;
/// la page affiche ce panneau avec [`TabPanel`] (même `id_prefix`).
#[component]
pub fn Tabs(
    #[prop(into)] items: Signal<Vec<TabItem>>,
    #[prop(into)] active: Signal<String>,
    on_change: Callback<String>,
    #[prop(default = TabsStyle::Underline)] variant: TabsStyle,
    #[prop(into)] aria_label: String,
    #[prop(optional, into)] id_prefix: Option<String>,
) -> impl IntoView {
    let prefix = id_prefix.unwrap_or_else(|| next_ui_id("tabs"));
    let panel_id = tab_panel_dom_id(&prefix);
    let root_cls = match variant {
        TabsStyle::Underline => "ui-tabs ui-tabs--underline",
        TabsStyle::Segmented => "ui-tabs ui-tabs--segmented",
    };

    view! {
        <div class=root_cls role="tablist" aria-label=aria_label>
            {move || {
                let list = items.get();
                let disabled_flags: Vec<bool> = list.iter().map(|t| t.disabled).collect();

                list.into_iter().enumerate().map(|(idx, item)| {
                    let item_id = item.id.clone();
                    let id_cls = item_id.clone();
                    let id_aria = item_id.clone();
                    let id_tabindex = item_id.clone();
                    let click_id = item_id.clone();
                    let dom_id = tab_dom_id(&prefix, &item_id);
                    let items_snapshot = items.get_untracked();
                    let flags = disabled_flags.clone();
                    let key_prefix = prefix.clone();

                    view! {
                        <button
                            id=dom_id
                            type="button"
                            role="tab"
                            class=move || {
                                if active.with(|cur| cur == &id_cls) {
                                    "ui-tab is-active"
                                } else {
                                    "ui-tab"
                                }
                            }
                            aria-selected=move || {
                                if active.with(|cur| cur == &id_aria) {
                                    "true"
                                } else {
                                    "false"
                                }
                            }
                            aria-controls=panel_id.clone()
                            tabindex=move || {
                                if active.with(|cur| cur == &id_tabindex) {
                                    "0"
                                } else {
                                    "-1"
                                }
                            }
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
                                    focus_element_by_id(&tab_dom_id(&key_prefix, &target.id));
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

/// Panneau `role="tabpanel"` relié à l'onglet actif (`aria-labelledby`).
#[component]
pub fn TabPanel(
    #[prop(into)] id_prefix: String,
    #[prop(into)] active: Signal<String>,
    children: Children,
) -> impl IntoView {
    let panel_id = tab_panel_dom_id(&id_prefix);
    view! {
        <div
            id=panel_id
            role="tabpanel"
            class="ui-tabpanel"
            tabindex="0"
            aria-labelledby=move || tab_dom_id(&id_prefix, &active.get())
        >
            {children()}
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

    #[test]
    fn tab_and_panel_ids_are_stable_and_linked() {
        assert_eq!(tab_dom_id("mov", "sales"), "mov-tab-sales");
        assert_eq!(tab_panel_dom_id("mov"), "mov-panel");
    }
}
