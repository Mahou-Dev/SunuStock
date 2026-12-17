//! Formatage monétaire strict FCFA (`RG-01`, zéro flottant) et quantités `SunuStock`.
//!
//! Réutilise directement la règle canonique `RG-01` définie dans `sunustock-shared::money`
//! (arithmétique entière `i128`, séparateur de milliers français en espace insécable fine `\u{202F}`,
//! unité `FCFA` atténuée) sans aucune réimplémentation côté frontend.

use leptos::prelude::*;
pub use sunustock_shared::money::{
    FCFA_UNIT, NARROW_NO_BREAK_SPACE, format_fcfa, format_fcfa_amount, format_fcfa_amount_i128,
    format_fcfa_i128, format_grouped_i128, format_quantity_millis_fr,
    format_quantity_millis_with_unit as format_quantity_millis, round_centimes_to_fcfa_i128,
};

/// Arrondit un montant `i64` exprimé en centimes vers le FCFA entier le plus proche (`RG-01`)
/// en déléguant à `sunustock_shared::money::round_centimes_to_fcfa`.
#[must_use]
pub fn round_centimes_to_fcfa(centimes: i64) -> i64 {
    sunustock_shared::money::round_centimes_to_fcfa(centimes).unwrap_or(if centimes < 0 {
        i64::MIN
    } else {
        i64::MAX
    })
}

/// Formate un montant `i64` en FCFA (`RG-01`) avec espace insécable standard `\u{00A0}`
/// pour garantir un séparateur de milliers lisible dans les polices dépourvues de chasse sur `U+202F`.
#[must_use]
pub fn format_fcfa_readable(centimes: i64) -> String {
    format_fcfa(centimes).replace(NARROW_NO_BREAK_SPACE, "\u{00A0}")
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
            let formatted = format_fcfa_amount(raw).replace(NARROW_NO_BREAK_SPACE, "\u{00A0}");
            view! {
                <span class=root_class.clone()>
                    <span class="ui-ledger-number">{formatted}</span>
                    {(!hide_currency).then(|| view! {
                        <span class="ui-currency-unit">{FCFA_UNIT}</span>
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
    fn reuses_shared_rg01_for_all_edge_cases() {
        let s = NARROW_NO_BREAK_SPACE;
        // Parité exacte avec les cas RG-01 backend : 0, négatif, 999, 1000, seuils 49/50, très grand i128
        assert_eq!(round_centimes_to_fcfa(0), 0);
        assert_eq!(round_centimes_to_fcfa(49), 0);
        assert_eq!(round_centimes_to_fcfa(50), 1);
        assert_eq!(round_centimes_to_fcfa(-50), -1);
        assert_eq!(round_centimes_to_fcfa(999), 10);
        assert_eq!(round_centimes_to_fcfa(1_000), 10);
        assert_eq!(round_centimes_to_fcfa(-999), -10);
        assert_eq!(round_centimes_to_fcfa(-1_000), -10);
        assert_eq!(round_centimes_to_fcfa(150_049), 1_500);
        assert_eq!(round_centimes_to_fcfa(150_050), 1_501);
        assert_eq!(round_centimes_to_fcfa(-250_050), -2_501);
        assert_eq!(round_centimes_to_fcfa(128_475_000), 1_284_750);

        let huge = 98_765_432_109_876_543_210_987_650_i128;
        assert_eq!(
            round_centimes_to_fcfa_i128(huge),
            987_654_321_098_765_432_109_877
        );
        assert_eq!(
            format_fcfa_i128(huge),
            format!("987{s}654{s}321{s}098{s}765{s}432{s}109{s}877{s}FCFA")
        );
    }

    #[test]
    fn formats_fcfa_with_french_thin_nbsp_grouping() {
        let s = NARROW_NO_BREAK_SPACE;
        assert_eq!(format_fcfa(0), format!("0{s}FCFA"));
        assert_eq!(format_fcfa(999), format!("10{s}FCFA"));
        assert_eq!(format_fcfa(1_000), format!("10{s}FCFA"));
        assert_eq!(format_fcfa(128_475_000), format!("1{s}284{s}750{s}FCFA"));
        assert_eq!(format_fcfa(-5_580_000), format!("-55{s}800{s}FCFA"));
    }

    #[test]
    fn formats_readable_fcfa_with_visible_nbsp_grouping() {
        assert_eq!(
            format_fcfa_readable(128_475_000),
            "1\u{00A0}284\u{00A0}750\u{00A0}FCFA"
        );
        assert_eq!(format_fcfa_readable(0), "0\u{00A0}FCFA");
    }

    #[test]
    fn formats_quantities_in_milli_units_without_floating_point() {
        let s = NARROW_NO_BREAK_SPACE;
        assert_eq!(format_quantity_millis(12_000, "sacs"), "12 sacs");
        assert_eq!(format_quantity_millis(-2_500, "kg"), "-2,5 kg");
        assert_eq!(
            format_quantity_millis(1_250_750, "L"),
            format!("1{s}250,75 L")
        );
        assert_eq!(format_quantity_millis(1_005, "m"), "1,005 m");
        assert_eq!(format_quantity_millis(0, "u"), "0 u");
    }
}
