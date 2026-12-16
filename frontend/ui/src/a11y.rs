//! Aides d'accessibilité transversales : lien d'évitement, pile d'overlays, fond `inert`,
//! verrouillage du défilement, piège à focus clavier (`Tab` / `Shift+Tab`) et restitution du focus.

use leptos::prelude::*;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

/// Identifiant du conteneur principal attendu par [`SkipLink`] (`<main id="main-content" tabindex="-1">`).
pub const MAIN_CONTENT_ID: &str = "main-content";

/// Attribut posé sur le conteneur applicatif racine rendu `inert` lorsqu'un `Dialog`/`Drawer` est ouvert.
pub const APP_SHELL_ROOT_ATTR: &str = "data-app-shell-root";

/// Sélecteur CSS des éléments focalisables au clavier dans une fenêtre modale ou un tiroir.
pub const FOCUSABLE_SELECTOR: &str = "a[href], button:not([disabled]), input:not([disabled]):not([type='hidden']), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex='-1'])";

static NEXT_OVERLAY_ID: AtomicU64 = AtomicU64::new(1);

/// Génère un identifiant unique de superposition (`Dialog` / `Drawer`).
#[must_use]
pub fn next_overlay_id() -> u64 {
    NEXT_OVERLAY_ID.fetch_add(1, Ordering::Relaxed)
}

/// Pile pure d'identifiants de superpositions ouvertes (testable sur hôte sans DOM).
#[derive(Debug, Default)]
pub struct OverlayStack {
    ids: Vec<u64>,
}

impl OverlayStack {
    /// Empile `id` s'il n'est pas déjà présent. Retourne `true` s'il s'agit du premier overlay (`0 -> 1`).
    pub fn push(&mut self, id: u64) -> bool {
        if !self.ids.contains(&id) {
            self.ids.push(id);
        }
        self.ids.len() == 1
    }

    /// Retire `id` de la pile. Retourne `true` si la pile devient vide (`>=1 -> 0`).
    pub fn remove(&mut self, id: u64) -> bool {
        let was_non_empty = !self.ids.is_empty();
        self.ids.retain(|&x| x != id);
        was_non_empty && self.ids.is_empty()
    }

    /// Indique si `id` se trouve au sommet actif (seul habilité à traiter `Escape`).
    #[must_use]
    pub fn is_top(&self, id: u64) -> bool {
        self.ids.last().copied() == Some(id)
    }

    /// Nombre d'overlays actuellement ouverts.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Indique si aucun overlay n'est ouvert.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

thread_local! {
    static OVERLAY_STACK: RefCell<OverlayStack> = RefCell::new(OverlayStack::default());
}

/// Lien « Aller au contenu » : premier élément focalisable, visible uniquement au focus clavier.
#[component]
pub fn SkipLink(#[prop(default = "Aller au contenu")] label: &'static str) -> impl IntoView {
    view! {
        <a class="ui-skip-link" href=format!("#{MAIN_CONTENT_ID}")>{label}</a>
    }
}

/// Indique si l'overlay `id` est au sommet de la pile active.
#[must_use]
pub fn is_top_overlay(id: u64) -> bool {
    OVERLAY_STACK.with(|stack| stack.borrow().is_top(id))
}

#[cfg(target_arch = "wasm32")]
mod dom {
    use super::{APP_SHELL_ROOT_ATTR, FOCUSABLE_SELECTOR, MAIN_CONTENT_ID, OVERLAY_STACK};
    use leptos::prelude::*;
    use wasm_bindgen::JsCast;

    fn set_background_inert(inert: bool) {
        let doc = document();
        if let Ok(roots) = doc.query_selector_all(&format!("[{APP_SHELL_ROOT_ATTR}]"))
            && roots.length() > 0
        {
            for idx in 0..roots.length() {
                if let Some(el) = roots
                    .item(idx)
                    .and_then(|n| n.dyn_into::<web_sys::Element>().ok())
                {
                    if inert {
                        let _ = el.set_attribute("inert", "");
                    } else {
                        let _ = el.remove_attribute("inert");
                    }
                }
            }
        } else if let Some(main_el) = doc.get_element_by_id(MAIN_CONTENT_ID) {
            if inert {
                let _ = main_el.set_attribute("inert", "");
            } else {
                let _ = main_el.remove_attribute("inert");
            }
        }

        if let Some(body) = doc.body() {
            let classes = body.class_list();
            if inert {
                let _ = classes.add_1("ui-scroll-locked");
            } else {
                let _ = classes.remove_1("ui-scroll-locked");
            }
        }
    }

    pub fn register_overlay(id: u64) {
        let became_active = OVERLAY_STACK.with(|stack| stack.borrow_mut().push(id));
        if became_active {
            set_background_inert(true);
        }
    }

    pub fn unregister_overlay(id: u64) {
        let became_empty = OVERLAY_STACK.with(|stack| stack.borrow_mut().remove(id));
        if became_empty {
            set_background_inert(false);
        }
    }

    pub fn capture_active_element() -> Option<web_sys::HtmlElement> {
        document()
            .active_element()
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
    }

    pub fn restore_focus(trigger: Option<web_sys::HtmlElement>) {
        request_animation_frame(move || {
            if let Some(el) = trigger
                && el.is_connected()
            {
                let _ = el.focus();
                return;
            }
            if let Some(main_el) = document()
                .get_element_by_id(MAIN_CONTENT_ID)
                .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
            {
                let _ = main_el.focus();
            }
        });
    }

    fn collect_focusable(container: &web_sys::Element) -> Vec<web_sys::HtmlElement> {
        let Ok(list) = container.query_selector_all(FOCUSABLE_SELECTOR) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for idx in 0..list.length() {
            let Some(node) = list.item(idx) else {
                continue;
            };
            let Ok(el) = node.dyn_into::<web_sys::HtmlElement>() else {
                continue;
            };
            if el.closest("[hidden],[inert]").ok().flatten().is_some() {
                continue;
            }
            out.push(el);
        }
        out
    }

    pub fn focus_first_focusable(container: &web_sys::Element) {
        if let Some(first) = collect_focusable(container).into_iter().next() {
            let _ = first.focus();
        } else if let Ok(el) = container.clone().dyn_into::<web_sys::HtmlElement>() {
            let _ = el.focus();
        }
    }

    pub fn trap_tab_key(container: &web_sys::Element, ev: &leptos::ev::KeyboardEvent) {
        if ev.key() != "Tab" {
            return;
        }
        let focusables = collect_focusable(container);
        let Some(first) = focusables.first() else {
            ev.prevent_default();
            if let Ok(el) = container.clone().dyn_into::<web_sys::HtmlElement>() {
                let _ = el.focus();
            }
            return;
        };
        let Some(last) = focusables.last() else {
            return;
        };

        let active = document().active_element();
        let active_inside = active
            .as_deref()
            .is_some_and(|el| container.contains(Some(el)));
        let active_is_container = active
            .as_deref()
            .is_some_and(|el| el.is_same_node(Some(container.as_ref())));

        if ev.shift_key() {
            let on_first = active
                .as_deref()
                .is_some_and(|el| el.is_same_node(Some(first.as_ref())));
            if !active_inside || active_is_container || on_first {
                ev.prevent_default();
                let _ = last.focus();
            }
        } else {
            let on_last = active
                .as_deref()
                .is_some_and(|el| el.is_same_node(Some(last.as_ref())));
            if !active_inside || on_last {
                ev.prevent_default();
                let _ = first.focus();
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod dom {
    pub fn register_overlay(id: u64) {
        super::OVERLAY_STACK.with(|stack| {
            let _ = stack.borrow_mut().push(id);
        });
    }

    pub fn unregister_overlay(id: u64) {
        super::OVERLAY_STACK.with(|stack| {
            let _ = stack.borrow_mut().remove(id);
        });
    }
}

pub use dom::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_stack_tracks_top_and_empty_transitions() {
        let mut stack = OverlayStack::default();
        assert!(stack.is_empty());
        assert!(!stack.is_top(1));

        assert!(stack.push(1));
        assert!(!stack.push(2));
        assert_eq!(stack.len(), 2);
        assert!(stack.is_top(2));
        assert!(!stack.is_top(1));

        // Retrait d'un overlay inférieur : la pile reste active
        assert!(!stack.remove(1));
        assert_eq!(stack.len(), 1);
        assert!(stack.is_top(2));

        // Dernier retrait : transition vers vide
        assert!(stack.remove(2));
        assert!(stack.is_empty());
        assert!(!stack.remove(2));
    }
}
