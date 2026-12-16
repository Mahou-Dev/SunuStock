//! Champs de saisie accessibles (`TextField`, `NumberField`, `PasswordField`, `SearchField`, `Textarea`, `Select`)
//! reliés aux messages RFC 7807 via `<label for>` et `aria-describedby`.

use crate::icons::{Icon, IconKind};
use crate::tokens::{Size, next_ui_id};
use leptos::prelude::*;

const TRIVIAL_PASSWORDS: [&str; 20] = [
    "password123",
    "password1234",
    "passw0rd123",
    "1234567890",
    "123456789012",
    "0123456789",
    "9876543210",
    "azerty1234",
    "azertyuiop",
    "qwerty1234",
    "qwertyuiop",
    "sunustock1",
    "sunustock123",
    "sunustock2026",
    "ziguinchor",
    "ziguinchor1",
    "admin12345",
    "administrateur",
    "motdepasse",
    "welcome123",
];

/// Contexte d'usage d'un `PasswordField` : la jauge n'existe que pour un nouveau mot de passe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PasswordPurpose {
    /// Connexion : aucune jauge, `autocomplete="current-password"`.
    #[default]
    SignIn,
    /// Création ou changement de mot de passe : jauge indicative, `autocomplete="new-password"`.
    NewPassword,
}

impl PasswordPurpose {
    /// Valeur `autocomplete` normalisée (WHATWG).
    #[must_use]
    pub const fn autocomplete(self) -> &'static str {
        match self {
            Self::SignIn => "current-password",
            Self::NewPassword => "new-password",
        }
    }

    /// La jauge de robustesse n'est jamais affichée à la connexion.
    #[must_use]
    pub const fn shows_strength_meter(self) -> bool {
        matches!(self, Self::NewPassword)
    }
}

/// Mention affichée sous la jauge : la politique réelle est vérifiée par l'API.
pub const PASSWORD_METER_DISCLAIMER: &str =
    "Indicatif : la règle définitive est vérifiée par le serveur à l'enregistrement.";

/// État calculé (indicatif) de la robustesse d'un mot de passe, aligné sur la politique backend connue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordStrength {
    /// Niveau visuel `0..=4` (`0` = vide, `1` = Faible, `2` = Moyen, `3` = Bon, `4` = Robuste).
    pub level: u8,
    /// Indique si toutes les règles minimales de la politique backend sont satisfaites.
    pub meets_policy: bool,
    /// Libellé synthétique français.
    pub label: &'static str,
    /// Indication concrète de ce qui manque (ou confirmation).
    pub guidance: String,
}

/// Évalue en pur domaine UI la robustesse d'un mot de passe candidat sans I/O.
#[must_use]
pub fn evaluate_password_strength(password: &str, email: Option<&str>) -> PasswordStrength {
    if password.is_empty() {
        return PasswordStrength {
            level: 0,
            meets_policy: false,
            label: "Non renseigné",
            guidance:
                "Au moins 10 caractères combinant 3 types (minuscule, majuscule, chiffre, symbole)."
                    .to_owned(),
        };
    }

    let len = password.chars().count();
    let lower = password.to_ascii_lowercase();
    let trivial = TRIVIAL_PASSWORDS.contains(&lower.as_str());
    let repeated = password
        .chars()
        .next()
        .is_some_and(|first| password.chars().all(|c| c == first));

    let email_match = email
        .and_then(|addr| addr.split('@').next())
        .is_some_and(|local| {
            let trimmed = local.trim().to_ascii_lowercase();
            trimmed.len() >= 4 && lower.contains(&trimmed)
        });

    let has_lower = password.chars().any(char::is_lowercase);
    let has_upper = password.chars().any(char::is_uppercase);
    let has_digit = password.chars().any(|c| c.is_ascii_digit());
    let has_symbol = password.chars().any(|c| !c.is_alphanumeric());
    let classes =
        u8::from(has_lower) + u8::from(has_upper) + u8::from(has_digit) + u8::from(has_symbol);

    let meets_classes = classes >= 3 || (len >= 16 && classes >= 2);
    let meets_policy =
        (10..=128).contains(&len) && !trivial && !repeated && !email_match && meets_classes;

    if len > 128 {
        return PasswordStrength {
            level: 1,
            meets_policy: false,
            label: "Trop long",
            guidance: "Limitez le mot de passe à 128 caractères maximum.".to_owned(),
        };
    }
    if trivial || repeated {
        return PasswordStrength {
            level: 1,
            meets_policy: false,
            label: "Faible",
            guidance: "Évitez les mots de passe courants ou les caractères répétés.".to_owned(),
        };
    }
    if email_match {
        return PasswordStrength {
            level: 1,
            meets_policy: false,
            label: "Faible",
            guidance: "Le mot de passe ne doit pas contenir votre identifiant email.".to_owned(),
        };
    }
    if len < 10 {
        return PasswordStrength {
            level: 1,
            meets_policy: false,
            label: "Faible",
            guidance: format!(
                "Ajoutez encore {} caractère(s) pour atteindre 10 minimum.",
                10 - len
            ),
        };
    }
    if !meets_policy {
        return PasswordStrength {
            level: 2,
            meets_policy: false,
            label: "Moyen",
            guidance: "Combinez au moins 3 types : minuscules, majuscules, chiffres, symboles."
                .to_owned(),
        };
    }
    if len >= 14 && classes == 4 {
        return PasswordStrength {
            level: 4,
            meets_policy: true,
            label: "Robuste",
            guidance: "Mot de passe conforme et très solide.".to_owned(),
        };
    }
    PasswordStrength {
        level: 3,
        meets_policy: true,
        label: "Bon",
        guidance: "Conforme à la politique de sécurité SunuStock.".to_owned(),
    }
}

fn described_by_attr(has_err: bool, err_id: &str, has_help: bool, help_id: &str) -> Option<String> {
    match (has_err, has_help) {
        (true, true) => Some(format!("{err_id} {help_id}")),
        (true, false) => Some(err_id.to_owned()),
        (false, true) => Some(help_id.to_owned()),
        (false, false) => None,
    }
}

#[component]
fn FieldMessages(
    err_id: String,
    help_id: String,
    error: Signal<Option<String>>,
    help: Signal<Option<String>>,
) -> impl IntoView {
    view! {
        {move || error.get().map(|err_msg| view! {
            <p id=err_id.clone() class="ui-field-error" role="alert">
                {err_msg}
            </p>
        })}
        {move || help.get().map(|help_msg| view! {
            <p id=help_id.clone() class="ui-field-help">
                {help_msg}
            </p>
        })}
    }
}

/// Champ texte standard avec `<label>`, aide optionnelle et restitution d'erreur RFC 7807.
#[allow(clippy::too_many_arguments)]
#[component]
pub fn TextField(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] value: Signal<String>,
    on_input: Callback<String>,
    #[prop(default = "text")] input_type: &'static str,
    #[prop(default = Size::Md)] size: Size,
    #[prop(optional, into)] autocomplete: Option<&'static str>,
    #[prop(optional, into)] placeholder: Option<String>,
    #[prop(optional, into)] error: Signal<Option<String>>,
    #[prop(optional, into)] help: Signal<Option<String>>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional)] readonly: bool,
    #[prop(optional)] required: bool,
    #[prop(optional)] input_id: Option<&'static str>,
) -> impl IntoView {
    let field_id = input_id.map_or_else(|| next_ui_id("tf"), str::to_owned);
    let err_id = format!("{field_id}-err");
    let help_id = format!("{field_id}-help");
    let err_id_desc = err_id.clone();
    let help_id_desc = help_id.clone();
    let base_cls = format!("ui-input ui-input--{}", size.css_suffix());

    view! {
        <div class="ui-field">
            <label for=field_id.clone() class="ui-field-label">
                {move || label.get()}
            </label>
            <input
                id=field_id
                class=move || if error.get().is_some() { format!("{base_cls} is-invalid") } else { base_cls.clone() }
                type=input_type
                autocomplete=autocomplete
                placeholder=placeholder
                prop:value=move || value.get()
                disabled=move || disabled.get()
                readonly=readonly
                required=required
                aria-invalid=move || if error.get().is_some() { "true" } else { "false" }
                aria-describedby=move || described_by_attr(
                    error.get().is_some(),
                    &err_id_desc,
                    help.get().is_some(),
                    &help_id_desc,
                )
                on:input=move |ev| on_input.run(event_target_value(&ev))
            />
            <FieldMessages err_id=err_id help_id=help_id error=error help=help />
        </div>
    }
}

/// Champ numérique aligné à droite en chiffres tabulaires avec unité optionnelle (`FCFA`, `sacs`, `kg`).
#[allow(clippy::too_many_arguments)]
#[component]
pub fn NumberField(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] value: Signal<String>,
    on_input: Callback<String>,
    #[prop(optional, into)] unit_suffix: Option<String>,
    #[prop(optional, into)] placeholder: Option<String>,
    #[prop(optional, into)] error: Signal<Option<String>>,
    #[prop(optional, into)] help: Signal<Option<String>>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional)] readonly: bool,
) -> impl IntoView {
    let field_id = next_ui_id("nf");
    let err_id = format!("{field_id}-err");
    let help_id = format!("{field_id}-help");
    let err_id_desc = err_id.clone();
    let help_id_desc = help_id.clone();
    let has_suffix = unit_suffix.is_some();

    view! {
        <div class="ui-field">
            <label for=field_id.clone() class="ui-field-label">
                {move || label.get()}
            </label>
            <div class="ui-input-group">
                <input
                    id=field_id
                    class=move || {
                        let suffix_cls = if has_suffix { " ui-input--with-suffix" } else { "" };
                        let inv_cls = if error.get().is_some() { " is-invalid" } else { "" };
                        format!("ui-input ui-input--num tnum{suffix_cls}{inv_cls}")
                    }
                    type="text"
                    inputmode="decimal"
                    placeholder=placeholder
                    prop:value=move || value.get()
                    disabled=move || disabled.get()
                    readonly=readonly
                    aria-invalid=move || if error.get().is_some() { "true" } else { "false" }
                    aria-describedby=move || described_by_attr(
                        error.get().is_some(),
                        &err_id_desc,
                        help.get().is_some(),
                        &help_id_desc,
                    )
                    on:input=move |ev| on_input.run(event_target_value(&ev))
                />
                {unit_suffix.map(|unit| view! {
                    <span class="ui-input-suffix" aria-hidden="true">{unit}</span>
                })}
            </div>
            <FieldMessages err_id=err_id help_id=help_id error=error help=help />
        </div>
    }
}

#[component]
fn PasswordStrengthMeter(meter_id: String, strength: Memo<PasswordStrength>) -> impl IntoView {
    view! {
        <div id=meter_id class="ui-pwd-meter">
            <div class="ui-pwd-bars" aria-hidden="true">
                {(1_u8..=4_u8).map(|step| {
                    let cls = move || {
                        let s = strength.get();
                        if s.level >= step {
                            match s.level {
                                1 => "ui-pwd-bar is-danger",
                                2 => "ui-pwd-bar is-warning",
                                _ => "ui-pwd-bar is-success",
                            }
                        } else {
                            "ui-pwd-bar"
                        }
                    };
                    view! { <span class=cls></span> }
                }).collect_view()}
            </div>
            <p class="ui-field-help">
                {move || {
                    let s = strength.get();
                    format!("Niveau indicatif : {} — {}", s.label, s.guidance)
                }}
            </p>
            <p class="ui-field-help">{PASSWORD_METER_DISCLAIMER}</p>
        </div>
    }
}

/// Champ mot de passe avec bascule Afficher/Masquer (`aria-pressed`).
///
/// La jauge indicative n'apparaît qu'avec `purpose = PasswordPurpose::NewPassword`,
/// jamais sur l'écran de connexion.
#[allow(clippy::too_many_arguments)]
#[component]
pub fn PasswordField(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] value: Signal<String>,
    on_input: Callback<String>,
    #[prop(default = PasswordPurpose::SignIn)] purpose: PasswordPurpose,
    #[prop(optional, into)] email_for_policy: Signal<Option<String>>,
    #[prop(optional, into)] error: Signal<Option<String>>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional)] required: bool,
    #[prop(optional)] input_id: Option<&'static str>,
) -> impl IntoView {
    let show_strength = purpose.shows_strength_meter();
    let autocomplete = purpose.autocomplete();
    let field_id = input_id.map_or_else(|| next_ui_id("pf"), str::to_owned);
    let err_id = format!("{field_id}-err");
    let meter_id = format!("{field_id}-meter");
    let (revealed, set_revealed) = signal(false);

    let strength = Memo::new(move |_| {
        let pwd = value.get();
        let email = email_for_policy.get();
        evaluate_password_strength(&pwd, email.as_deref())
    });

    let err_id_desc = err_id.clone();
    let meter_id_desc = meter_id.clone();

    view! {
        <div class="ui-field">
            <label for=field_id.clone() class="ui-field-label">
                {move || label.get()}
            </label>
            <div class="ui-input-group">
                <input
                    id=field_id
                    class=move || {
                        if error.get().is_some() {
                            "ui-input ui-input--with-addon is-invalid"
                        } else {
                            "ui-input ui-input--with-addon"
                        }
                    }
                    type=move || if revealed.get() { "text" } else { "password" }
                    autocomplete=autocomplete
                    prop:value=move || value.get()
                    disabled=move || disabled.get()
                    required=required
                    aria-invalid=move || if error.get().is_some() { "true" } else { "false" }
                    aria-describedby=move || described_by_attr(
                        error.get().is_some(),
                        &err_id_desc,
                        show_strength,
                        &meter_id_desc,
                    )
                    on:input=move |ev| on_input.run(event_target_value(&ev))
                />
                <button
                    type="button"
                    class="ui-input-addon-btn"
                    aria-label=move || {
                        if revealed.get() {
                            "Masquer le mot de passe"
                        } else {
                            "Afficher le mot de passe"
                        }
                    }
                    aria-pressed=move || if revealed.get() { "true" } else { "false" }
                    on:click=move |_| set_revealed.update(|v| *v = !*v)
                >
                    {move || if revealed.get() {
                        view! { <Icon kind=IconKind::EyeOff size=Size::Sm /> }.into_any()
                    } else {
                        view! { <Icon kind=IconKind::Eye size=Size::Sm /> }.into_any()
                    }}
                </button>
            </div>
            {move || error.get().map(|err_msg| view! {
                <p id=err_id.clone() class="ui-field-error" role="alert">
                    {err_msg}
                </p>
            })}
            {show_strength.then(|| view! {
                <PasswordStrengthMeter meter_id=meter_id strength=strength />
            })}
        </div>
    }
}

/// Champ de recherche avec icône loupe et bouton d'effacement rapide.
#[component]
pub fn SearchField(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] value: Signal<String>,
    on_input: Callback<String>,
    #[prop(default = "Rechercher...")] placeholder: &'static str,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let field_id = next_ui_id("sf");

    view! {
        <div class="ui-field">
            <label for=field_id.clone() class="ui-sr-only">
                {move || label.get()}
            </label>
            <div class="ui-input-group">
                <span class="ui-input-lead-icon" aria-hidden="true">
                    <Icon kind=IconKind::Search size=Size::Sm />
                </span>
                <input
                    id=field_id
                    class="ui-input ui-input--search"
                    type="search"
                    placeholder=placeholder
                    prop:value=move || value.get()
                    disabled=move || disabled.get()
                    on:input=move |ev| on_input.run(event_target_value(&ev))
                />
                {move || (!value.get().is_empty() && !disabled.get()).then(|| view! {
                    <button
                        type="button"
                        class="ui-input-addon-btn"
                        aria-label="Effacer la recherche"
                        on:click=move |_| on_input.run(String::new())
                    >
                        <Icon kind=IconKind::Close size=Size::Sm />
                    </button>
                })}
            </div>
        </div>
    }
}

/// Zone de saisie multi-ligne accessible.
#[allow(clippy::too_many_arguments)]
#[component]
pub fn Textarea(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] value: Signal<String>,
    on_input: Callback<String>,
    #[prop(default = 3)] rows: u32,
    #[prop(optional, into)] placeholder: Option<String>,
    #[prop(optional, into)] error: Signal<Option<String>>,
    #[prop(optional, into)] help: Signal<Option<String>>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let field_id = next_ui_id("ta");
    let err_id = format!("{field_id}-err");
    let help_id = format!("{field_id}-help");
    let err_id_desc = err_id.clone();
    let help_id_desc = help_id.clone();

    view! {
        <div class="ui-field">
            <label for=field_id.clone() class="ui-field-label">
                {move || label.get()}
            </label>
            <textarea
                id=field_id
                class=move || if error.get().is_some() { "ui-textarea is-invalid" } else { "ui-textarea" }
                rows=rows
                placeholder=placeholder
                prop:value=move || value.get()
                disabled=move || disabled.get()
                aria-invalid=move || if error.get().is_some() { "true" } else { "false" }
                aria-describedby=move || described_by_attr(
                    error.get().is_some(),
                    &err_id_desc,
                    help.get().is_some(),
                    &help_id_desc,
                )
                on:input=move |ev| on_input.run(event_target_value(&ev))
            ></textarea>
            <FieldMessages err_id=err_id help_id=help_id error=error help=help />
        </div>
    }
}

/// Option d'un sélecteur `<Select>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
    pub disabled: bool,
}

impl SelectOption {
    /// Crée une option active pour `<Select>`.
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            disabled: false,
        }
    }
}

/// Sélecteur natif stylé accessible (compatible mobile, sans menu détaché fragile).
#[allow(clippy::too_many_arguments)]
#[component]
pub fn Select(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] options: Signal<Vec<SelectOption>>,
    #[prop(into)] value: Signal<String>,
    on_change: Callback<String>,
    #[prop(optional, into)] error: Signal<Option<String>>,
    #[prop(optional, into)] help: Signal<Option<String>>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let field_id = next_ui_id("sel");
    let err_id = format!("{field_id}-err");
    let help_id = format!("{field_id}-help");
    let err_id_desc = err_id.clone();
    let help_id_desc = help_id.clone();

    view! {
        <div class="ui-field">
            <label for=field_id.clone() class="ui-field-label">
                {move || label.get()}
            </label>
            <select
                id=field_id
                class=move || if error.get().is_some() { "ui-select is-invalid" } else { "ui-select" }
                prop:value=move || value.get()
                disabled=move || disabled.get()
                aria-invalid=move || if error.get().is_some() { "true" } else { "false" }
                aria-describedby=move || described_by_attr(
                    error.get().is_some(),
                    &err_id_desc,
                    help.get().is_some(),
                    &help_id_desc,
                )
                on:change=move |ev| on_change.run(event_target_value(&ev))
            >
                {move || {
                    let current = value.get();
                    options.get().into_iter().map(|opt| {
                        let is_selected = opt.value == current;
                        view! {
                            <option
                                value=opt.value
                                selected=is_selected
                                disabled=opt.disabled
                            >
                                {opt.label}
                            </option>
                        }
                    }).collect_view()
                }}
            </select>
            <FieldMessages err_id=err_id help_id=help_id error=error help=help />
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_strength_aligns_with_backend_policy() {
        assert!(!evaluate_password_strength("", None).meets_policy);
        assert!(!evaluate_password_strength("abc123", None).meets_policy);
        assert!(!evaluate_password_strength("sunustock2026", None).meets_policy);
        assert!(!evaluate_password_strength("aaaaaaaaaa", None).meets_policy);
        assert!(
            !evaluate_password_strength("Mamadou#2026!", Some("mamadou@sunustock.sn")).meets_policy
        );

        let good = evaluate_password_strength("Boutique#26", Some("admin@sunustock.sn"));
        assert!(good.meets_policy);
        assert_eq!(good.level, 3);

        let strong =
            evaluate_password_strength("Ziguinchor@Caisse#2026", Some("admin@sunustock.sn"));
        assert!(strong.meets_policy);
        assert_eq!(strong.level, 4);
    }

    #[test]
    fn strength_meter_only_for_new_password_and_marked_indicative() {
        assert!(!PasswordPurpose::SignIn.shows_strength_meter());
        assert!(!PasswordPurpose::default().shows_strength_meter());
        assert!(PasswordPurpose::NewPassword.shows_strength_meter());
        assert_eq!(PasswordPurpose::SignIn.autocomplete(), "current-password");
        assert_eq!(PasswordPurpose::NewPassword.autocomplete(), "new-password");
        assert!(PASSWORD_METER_DISCLAIMER.starts_with("Indicatif"));
    }
}
