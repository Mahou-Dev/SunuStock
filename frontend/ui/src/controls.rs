//! Contrôles booléens et choix tactiles (`Switch`, `Checkbox`, `RadioGroup`).

use crate::tokens::next_ui_id;
use leptos::prelude::*;

/// Interrupteur accessible (`role="switch"`, activable par clic, `Space` et `Enter`).
#[component]
pub fn Switch(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] checked: Signal<bool>,
    on_toggle: Callback<bool>,
    #[prop(optional, into)] hint: Signal<Option<String>>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let label_id = next_ui_id("switch-lbl");
    let label_id_attr = label_id.clone();
    let hint_id = format!("{label_id}-hint");
    let hint_id_attr = hint_id.clone();

    let trigger = move || {
        if !disabled.get_untracked() {
            on_toggle.run(!checked.get_untracked());
        }
    };

    view! {
        <div class="ui-control-row">
            <button
                type="button"
                role="switch"
                class=move || if checked.get() { "ui-switch is-checked" } else { "ui-switch" }
                aria-checked=move || if checked.get() { "true" } else { "false" }
                aria-labelledby=label_id_attr
                aria-describedby=move || hint.get().map(|_| hint_id_attr.clone())
                disabled=move || disabled.get()
                on:click=move |_| trigger()
                on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                    let key = ev.key();
                    if key == " " || key == "Enter" {
                        ev.prevent_default();
                        trigger();
                    }
                }
            >
                <span class="ui-switch-thumb" aria-hidden="true"></span>
            </button>
            <div class="ui-control-copy">
                <span id=label_id class="ui-control-label">{move || label.get()}</span>
                {move || hint.get().map(|h| view! {
                    <span id=hint_id.clone() class="ui-field-help">{h}</span>
                })}
            </div>
        </div>
    }
}

/// Case à cocher native accessible dans une cible tactile confortable (`>= 44 px` sur mobile).
#[component]
pub fn Checkbox(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] checked: Signal<bool>,
    on_change: Callback<bool>,
    #[prop(optional, into)] hint: Signal<Option<String>>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let id = next_ui_id("check");
    let label_for = id.clone();
    let hint_id = format!("{id}-hint");
    let hint_id_attr = hint_id.clone();

    view! {
        <label for=label_for class="ui-checkbox-row">
            <input
                id=id
                type="checkbox"
                class="ui-checkbox"
                prop:checked=move || checked.get()
                disabled=move || disabled.get()
                aria-describedby=move || hint.get().map(|_| hint_id_attr.clone())
                on:change=move |ev| on_change.run(event_target_checked(&ev))
            />
            <span class="ui-control-copy">
                <span class="ui-control-label">{move || label.get()}</span>
                {move || hint.get().map(|h| view! {
                    <span id=hint_id.clone() class="ui-field-help">{h}</span>
                })}
            </span>
        </label>
    }
}

/// Option d'un groupe `RadioGroup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RadioOption {
    pub value: String,
    pub label: String,
    pub description: Option<String>,
    pub disabled: bool,
}

impl RadioOption {
    /// Crée une option active de groupe radio.
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            description: None,
            disabled: false,
        }
    }

    /// Ajoute un sous-libellé explicatif.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// Groupe de sélection exclusive (`role="radiogroup"`) avec variante pavés tactiles (`>= 48 px`).
#[component]
pub fn RadioGroup(
    #[prop(into)] label: String,
    #[prop(into)] options: Signal<Vec<RadioOption>>,
    #[prop(into)] selected: Signal<String>,
    on_change: Callback<String>,
    #[prop(optional)] tactile: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let group_id = next_ui_id("radio");
    let legend_id = format!("{group_id}-legend");
    let legend_ref = legend_id.clone();
    let group_cls = if tactile {
        "ui-radio-group ui-radio-group--tactile"
    } else {
        "ui-radio-group"
    };

    view! {
        <fieldset class="ui-fieldset">
            <legend id=legend_id class="ui-field-label">{label}</legend>
            <div class=group_cls role="radiogroup" aria-labelledby=legend_ref>
                {move || {
                    let opts = options.get();
                    let cur = selected.get();
                    let name = group_id.clone();

                    opts.into_iter().enumerate().map(|(idx, opt)| {
                        let opt_id = format!("{name}-{idx}");
                        let opt_for = opt_id.clone();
                        let val_for_click = opt.value.clone();
                        let is_selected = cur == opt.value;
                        let is_disabled = disabled.get() || opt.disabled;

                        view! {
                            <label
                                for=opt_for
                                class=if is_selected { "ui-radio-item is-selected" } else { "ui-radio-item" }
                            >
                                <input
                                    id=opt_id
                                    type="radio"
                                    name=name.clone()
                                    class="ui-radio-input"
                                    value=opt.value
                                    prop:checked=is_selected
                                    disabled=is_disabled
                                    on:change=move |_| on_change.run(val_for_click.clone())
                                />
                                <span class="ui-control-copy">
                                    <span class="ui-control-label">{opt.label}</span>
                                    {opt.description.map(|desc| view! {
                                        <span class="ui-field-help">{desc}</span>
                                    })}
                                </span>
                            </label>
                        }
                    }).collect_view()
                }}
            </div>
        </fieldset>
    }
}
