//! Formatage monétaire strict FCFA (`RG-01`, zéro flottant) et quantités `SunuStock`.
//!
//! Conventions alignées sur Wave / RG-01 : séparateur de milliers par espace insécable (`\u{00a0}`),
//! arrondi au FCFA entier (demi-unité éloignée de zéro) et suffixe `FCFA` atténué.

use leptos::prelude::*;

/// Arrondit un montant exprimé en centimes vers le FCFA entier le plus proche (`RG-01`),
/// en arithmétique entière pure (`i128`, demi-unité éloignée de zéro).
#[must_use]
pub fn round_centimes_to_fcfa(centimes: i64) -> i64 {
    let wide = i128::from(centimes);
    let abs = wide.unsigned_abs();
    let rounded_abs = (abs + 50) / 100;
    let signed = if wide < 0 {
        -(rounded_abs.cast_signed())
    } else {
        rounded_abs.cast_signed()
    };
    i64::try_from(signed).unwrap_or(if wide < 0 { i64::MIN } else { i64::MAX })
}

/// Formate un entier quelconque avec séparateur de milliers insécable (`"1 284 750"`, `"-55 800"`).
#[must_use]
pub fn format_grouped_int(value: i64) -> String {
    let negative = value < 0;
    let digits = value.unsigned_abs().to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if negative && value != 0 {
        grouped.push('-');
    }

    let len = digits.len();
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            grouped.push('\u{00a0}');
        }
        grouped.push(ch);
    }
    grouped
}

/// Formate un montant en centimes vers le nombre FCFA arrondi sans suffixe (`"1 284 750"`).
#[must_use]
pub fn format_fcfa_amount(centimes: i64) -> String {
    format_grouped_int(round_centimes_to_fcfa(centimes))
}

/// Formate un montant en centimes complet (`"1 284 750 FCFA"` avec espace insécable).
#[must_use]
pub fn format_fcfa(centimes: i64) -> String {
    format!("{}\u{00a0}FCFA", format_fcfa_amount(centimes))
}

/// Formate une quantité exprimée en milli-unités (`signed_quantity_millis`) sans flottant.
/// Exemple : `12_000` + `"sacs"` → `"12 sacs"` ; `-2_500` + `"kg"` → `"-2,5 kg"`.
#[must_use]
pub fn format_quantity_millis(millis: i64, unit: &str) -> String {
    let negative = millis < 0;
    let abs = millis.unsigned_abs();
    let whole = abs / 1000;
    let frac = abs % 1000;

    let whole_i64 = i64::try_from(whole).unwrap_or(i64::MAX);
    let mut num = String::new();
    if negative && millis != 0 {
        num.push('-');
    }
    num.push_str(&format_grouped_int(whole_i64));

    if frac != 0 {
        let mut frac_str = format!("{frac:03}");
        while frac_str.ends_with('0') {
            frac_str.pop();
        }
        num.push(',');
        num.push_str(&frac_str);
    }

    let trimmed = unit.trim();
    if trimmed.is_empty() {
        num
    } else {
        format!("{num} {trimmed}")
    }
}

/// Affiche un montant « Grand-Livre FCFA » en chiffres tabulaires sans jamais exposer `0 FCFA`
/// si la donnée financière est masquée côté serveur (`None`, ex. coût CUMP masqué au Vendeur).
#[component]
pub fn MoneyDisplay(
    #[prop(into)] centimes: Signal<Option<i64>>,
    #[prop(optional)] class: &'static str,
    #[prop(optional)] hide_currency: bool,
) -> impl IntoView {
    let root_class = if class.trim().is_empty() {
        "ui-ledger-amount".to_owned()
    } else {
        format!("ui-ledger-amount {}", class.trim())
    };

    view! {
        {move || centimes.get().map(|raw| {
            let formatted = format_fcfa_amount(raw);
            view! {
                <span class=root_class.clone()>
                    <span>{formatted}</span>
                    {(!hide_currency).then(|| view! {
                        <span class="ui-currency-unit">"FCFA"</span>
                    })}
                </span>
            }
        })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_centimes_half_away_from_zero() {
        assert_eq!(round_centimes_to_fcfa(0), 0);
        assert_eq!(round_centimes_to_fcfa(49), 0);
        assert_eq!(round_centimes_to_fcfa(50), 1);
        assert_eq!(round_centimes_to_fcfa(-50), -1);
        assert_eq!(round_centimes_to_fcfa(128_475_000), 1_284_750);
    }

    #[test]
    fn formats_fcfa_with_nbsp_grouping() {
        assert_eq!(format_fcfa(0), "0\u{00a0}FCFA");
        assert_eq!(
            format_fcfa(128_475_000),
            "1\u{00a0}284\u{00a0}750\u{00a0}FCFA"
        );
        assert_eq!(format_fcfa(-5_580_000), "-55\u{00a0}800\u{00a0}FCFA");
    }

    #[test]
    fn formats_quantities_without_floating_point() {
        assert_eq!(format_quantity_millis(12_000, "sacs"), "12 sacs");
        assert_eq!(format_quantity_millis(-2_500, "kg"), "-2,5 kg");
        assert_eq!(format_quantity_millis(1_250_750, "L"), "1\u{00a0}250,75 L");
        assert_eq!(format_quantity_millis(0, "u"), "0 u");
    }
}
