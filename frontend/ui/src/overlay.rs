//! Superpositions accessibles (`Dialog`, `ConfirmDialog`, `Drawer`) rendues via `Portal`.
//!
//! Garanties d'accessibilité : `role="dialog"`, `aria-modal="true"`, `aria-labelledby`,
//! arrière-plan rendu `inert`, piège à focus (`Tab` / `Shift+Tab`), fermeture `Escape`
//! sur l'overlay au sommet uniquement et restitution du focus à l'élément déclencheur.

#[cfg(target_arch = "wasm32")]
use crate::a11y::{capture_active_element, focus_first_focusable, restore_focus, trap_tab_key};
use crate::a11y::{is_top_overlay, next_overlay_id, register_overlay, unregister_overlay};
use crate::button::{Button, ButtonVariant, IconButton};
use crate::icons::IconKind;
use crate::tokens::{Size, next_ui_id};
use leptos::portal::Portal;
use leptos::prelude::*;

/// Largeur maximale d'une fenêtre modale `Dialog`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DialogSize {
    /// `420 px` : confirmations et actions courtes.
    Sm,
    /// `560 px` : formulaires standards.
    #[default]
    Md,
    /// `720 px` : aperçus et fiches détaillées.
    Lg,
}

impl DialogSize {
    const fn css_class(self) -> &'static str {
        match self {
            Self::Sm => "ui-dialog--sm",
            Self::Md => "ui-dialog--md",
            Self::Lg => "ui-dialog--lg",
        }
    }
}

/// Positionnement du tiroir `Drawer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawerPlacement {
    /// Tiroir latéral droit (`420 px` sur ordinateur).
    Right,
    /// Latéral droit sur ordinateur, feuille basse pleine largeur sous `640 px`.
    #[default]
    BottomSheetMobile,
}

impl DrawerPlacement {
    const fn css_class(self) -> &'static str {
        match self {
            Self::Right => "ui-drawer--right",
            Self::BottomSheetMobile => "ui-drawer--right ui-drawer--bottom-mobile",
        }
    }
}

fn default_true_signal() -> Signal<bool> {
    Signal::stored(true)
}

#[component]
fn OverlaySurface(
    panel_class: String,
    title: Signal<String>,
    description: Signal<Option<String>>,
    on_close: Callback<()>,
    close_on_backdrop: Signal<bool>,
    close_on_escape: Signal<bool>,
    children: ChildrenFn,
) -> impl IntoView {
    let overlay_id = next_overlay_id();
    let title_id = next_ui_id("dlg-title");
    let desc_id = next_ui_id("dlg-desc");
    let title_id_attr = title_id.clone();
    let desc_id_attr = desc_id.clone();
    let panel_ref: NodeRef<leptos::html::Div> = NodeRef::new();

    #[cfg(target_arch = "wasm32")]
    let trigger_sv = StoredValue::new_local(capture_active_element());
    let closed_once = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let trigger_close = {
        let closed_once = std::sync::Arc::clone(&closed_once);
        move || {
            if !closed_once.swap(true, std::sync::atomic::Ordering::SeqCst) {
                on_close.run(());
            }
        }
    };

    register_overlay(overlay_id);

    #[cfg(target_arch = "wasm32")]
    request_animation_frame(move || {
        use leptos::wasm_bindgen::JsCast;
        if let Some(Some(el)) = panel_ref.try_get_untracked()
            && let Some(dom_el) =
                AsRef::<leptos::web_sys::Element>::as_ref(&el).dyn_ref::<leptos::web_sys::Element>()
        {
            focus_first_focusable(dom_el);
        }
    });

    let win_esc_handle = window_event_listener(leptos::ev::keydown, {
        let trigger_close = trigger_close.clone();
        move |ev| {
            if ev.key() == "Escape"
                && close_on_escape.try_get_untracked().unwrap_or(false)
                && is_top_overlay(overlay_id)
            {
                ev.prevent_default();
                ev.stop_propagation();
                trigger_close();
            }
        }
    });

    on_cleanup(move || {
        win_esc_handle.remove();
        unregister_overlay(overlay_id);
        #[cfg(target_arch = "wasm32")]
        {
            let trigger = trigger_sv.try_update_value(Option::take).flatten();
            restore_focus(trigger);
        }
    });

    let on_backdrop_click = {
        let trigger_close = trigger_close.clone();
        move |ev: leptos::ev::MouseEvent| {
            if close_on_backdrop.try_get_untracked().unwrap_or(false)
                && ev.target() == ev.current_target()
            {
                trigger_close();
            }
        }
    };

    let on_keydown = {
        let trigger_close = trigger_close.clone();
        move |ev: leptos::ev::KeyboardEvent| {
            let key = ev.key();
            if key == "Escape" {
                if close_on_escape.try_get_untracked().unwrap_or(false)
                    && is_top_overlay(overlay_id)
                {
                    ev.prevent_default();
                    ev.stop_propagation();
                    trigger_close();
                }
                return;
            }
            #[cfg(target_arch = "wasm32")]
            if key == "Tab"
                && let Some(Some(panel)) = panel_ref.try_get_untracked()
            {
                let dom_el: &leptos::web_sys::Element = panel.as_ref();
                trap_tab_key(dom_el, &ev);
            }
        }
    };

    let described_by = move || description.get().map(|_| desc_id_attr.clone());

    view! {
        <div
            class="ui-overlay-backdrop"
            data-overlay-id=overlay_id.to_string()
            on:click=on_backdrop_click
        >
            <div
                node_ref=panel_ref
                class=panel_class
                role="dialog"
                aria-modal="true"
                aria-labelledby=title_id_attr
                aria-describedby=described_by
                tabindex="-1"
                on:keydown=on_keydown
            >
                <header class="ui-dialog-header">
                    <div class="ui-dialog-heading">
                        <h2 id=title_id class="ui-dialog-title">
                            {move || title.get()}
                        </h2>
                        {move || description.get().map(|desc| view! {
                            <p id=desc_id.clone() class="ui-dialog-desc">{desc}</p>
                        })}
                    </div>
                    <IconButton
                        icon=IconKind::Close
                        aria_label="Fermer la fenêtre"
                        variant=ButtonVariant::Ghost
                        size=Size::Sm
                        on_click=Callback::new(move |_| trigger_close())
                    />
                </header>
                <div class="ui-dialog-body">
                    {children()}
                </div>
            </div>
        </div>
    }
}

/// Fenêtre modale centrée accessible (`role="dialog"`, `aria-modal="true"`, focus piégé).
#[allow(clippy::too_many_arguments)]
#[component]
pub fn Dialog(
    #[prop(into)] open: Signal<bool>,
    on_close: Callback<()>,
    #[prop(into)] title: Signal<String>,
    #[prop(default = DialogSize::Md)] size: DialogSize,
    #[prop(optional, into)] description: Signal<Option<String>>,
    #[prop(default = default_true_signal(), into)] close_on_backdrop: Signal<bool>,
    #[prop(default = default_true_signal(), into)] close_on_escape: Signal<bool>,
    children: ChildrenFn,
) -> impl IntoView {
    let panel_class = format!("ui-dialog {}", size.css_class());

    view! {
        {move || {
            let children_fn = children.clone();
            let panel_cls = panel_class.clone();
            open.get().then(move || view! {
                <Portal>
                    {
                        let ch = children_fn.clone();
                        let cls = panel_cls.clone();
                        view! {
                            <OverlaySurface
                                panel_class=cls
                                title=title
                                description=description
                                on_close=on_close
                                close_on_backdrop=close_on_backdrop
                                close_on_escape=close_on_escape
                            >
                                {ch()}
                            </OverlaySurface>
                        }
                    }
                </Portal>
            })
        }}
    }
}

/// Boîte de confirmation standard ou destructrice avec verrouillage de soumission.
#[allow(clippy::too_many_arguments)]
#[component]
pub fn ConfirmDialog(
    #[prop(into)] open: Signal<bool>,
    on_confirm: Callback<()>,
    on_cancel: Callback<()>,
    #[prop(into)] title: Signal<String>,
    #[prop(into)] message: Signal<String>,
    #[prop(default = "Confirmer")] confirm_label: &'static str,
    #[prop(default = "Annuler")] cancel_label: &'static str,
    #[prop(default = ButtonVariant::Primary)] confirm_variant: ButtonVariant,
    #[prop(optional, into)] submitting: Signal<bool>,
) -> impl IntoView {
    let allow_close = Signal::derive(move || !submitting.get());

    view! {
        <Dialog
            open=open
            on_close=on_cancel
            title=title
            size=DialogSize::Sm
            close_on_backdrop=allow_close
            close_on_escape=allow_close
        >
            <div class="ui-confirm-stack">
                <p class="ui-confirm-message">{move || message.get()}</p>
                <footer class="ui-dialog-footer">
                    <Button
                        variant=ButtonVariant::Secondary
                        disabled=submitting
                        on_click=Callback::new(move |_| on_cancel.run(()))
                    >
                        {cancel_label}
                    </Button>
                    <Button
                        variant=confirm_variant
                        loading=submitting
                        on_click=Callback::new(move |_| on_confirm.run(()))
                    >
                        {confirm_label}
                    </Button>
                </footer>
            </div>
        </Dialog>
    }
}

/// Tiroir latéral (desktop) / feuille basse tactile (mobile) partageant les garanties de `Dialog`.
#[allow(clippy::too_many_arguments)]
#[component]
pub fn Drawer(
    #[prop(into)] open: Signal<bool>,
    on_close: Callback<()>,
    #[prop(into)] title: Signal<String>,
    #[prop(default = DrawerPlacement::BottomSheetMobile)] placement: DrawerPlacement,
    #[prop(optional, into)] description: Signal<Option<String>>,
    #[prop(default = default_true_signal(), into)] close_on_backdrop: Signal<bool>,
    #[prop(default = default_true_signal(), into)] close_on_escape: Signal<bool>,
    children: ChildrenFn,
) -> impl IntoView {
    let panel_class = format!("ui-drawer {}", placement.css_class());

    view! {
        {move || {
            let children_fn = children.clone();
            let panel_cls = panel_class.clone();
            open.get().then(move || view! {
                <Portal>
                    {
                        let ch = children_fn.clone();
                        let cls = panel_cls.clone();
                        view! {
                            <OverlaySurface
                                panel_class=cls
                                title=title
                                description=description
                                on_close=on_close
                                close_on_backdrop=close_on_backdrop
                                close_on_escape=close_on_escape
                            >
                                {ch()}
                            </OverlaySurface>
                        }
                    }
                </Portal>
            })
        }}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_sizes_and_drawer_placements_map_to_expected_classes() {
        assert_eq!(DialogSize::Sm.css_class(), "ui-dialog--sm");
        assert_eq!(DialogSize::Md.css_class(), "ui-dialog--md");
        assert_eq!(DialogSize::Lg.css_class(), "ui-dialog--lg");
        assert_eq!(DrawerPlacement::Right.css_class(), "ui-drawer--right");
        assert_eq!(
            DrawerPlacement::BottomSheetMobile.css_class(),
            "ui-drawer--right ui-drawer--bottom-mobile"
        );
    }
}
