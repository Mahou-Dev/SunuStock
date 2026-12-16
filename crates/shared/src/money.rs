//! Règle monétaire unique `RG-01` (centimes `i128` / `i64` → FCFA entiers, zéro flottant)
//! et formatage des quantités en milli-unités (`SunuStock`).
//!
//! Module pur sans dépendance externe (compatible `wasm32-unknown-unknown` sans `chrono-tz`),
//! réutilisé directement par `sunustock-ui` côté frontend et vérifié en parité stricte avec
//! `sunustock-domain` côté backend.

/// Espace insécable fine Unicode (`U+202F`) recommandée en typographie française
/// comme séparateur de milliers et devant l'unité `FCFA` sur le Web.
pub const NARROW_NO_BREAK_SPACE: char = '\u{202F}';

/// Espace insécable classique (`U+00A0`) utilisée par les exports PDF (`printpdf`) dont
/// les polices embarquées garantissent ce glyphe.
pub const NO_BREAK_SPACE: char = '\u{00A0}';

/// Unité monétaire officielle affichée.
pub const FCFA_UNIT: &str = "FCFA";

/// Arrondit un montant exprimé en **centimes exacts** (`i128`) vers le **FCFA entier**
/// le plus proche selon `RG-01` (*half-away-from-zero*, zéro flottant, sans dépassement
/// même pour des montants `i128` très grands).
///
/// Exemples :
/// - `0` → `0`
/// - `49` → `0`, `50` → `1`
/// - `999` → `10`, `1_000` → `10`
/// - `-50` → `-1`, `-999` → `-10`
#[must_use]
pub fn round_centimes_to_fcfa_i128(centimes: i128) -> i128 {
    if centimes == 0 {
        return 0;
    }
    let abs = centimes.unsigned_abs();
    // Évite tout dépassement sur `(abs + 50) / 100` quand `abs` approche `u128::MAX` :
    // `abs = q * 100 + r` avec `r < 100`, donc arrondi = `q + u128::from(r >= 50)`.
    let q = abs / 100;
    let r = abs % 100;
    let rounded_abs = q + u128::from(r >= 50);
    let signed_abs = i128::try_from(rounded_abs).unwrap_or(i128::MAX);
    if centimes < 0 {
        -signed_abs
    } else {
        signed_abs
    }
}

/// Variante `i64` de [`round_centimes_to_fcfa_i128`] (retourne toujours `Some` pour tout `i64`).
#[must_use]
pub fn round_centimes_to_fcfa(centimes: i64) -> Option<i64> {
    i64::try_from(round_centimes_to_fcfa_i128(i128::from(centimes))).ok()
}

/// Formate un entier `i128` signé avec le séparateur de milliers `sep` (sans overflow sur `i128::MIN`).
#[must_use]
pub fn format_grouped_i128(value: i128, sep: char) -> String {
    let negative = value < 0;
    let digits = value.unsigned_abs().to_string();
    let len = digits.len();
    let mut grouped = String::with_capacity(len + (len / 3) * sep.len_utf8() + 1);
    if negative && value != 0 {
        grouped.push('-');
    }
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            grouped.push(sep);
        }
        grouped.push(ch);
    }
    grouped
}

/// Formate un montant en centimes (`i128`) vers le nombre FCFA arrondi sans unité,
/// avec séparateur de milliers français en espace insécable fine (`\u{202F}`).
#[must_use]
pub fn format_fcfa_amount_i128(centimes: i128) -> String {
    format_grouped_i128(round_centimes_to_fcfa_i128(centimes), NARROW_NO_BREAK_SPACE)
}

/// Formate un montant en centimes (`i128`) complet (`"1\u{202F}284\u{202F}750\u{202F}FCFA"`).
#[must_use]
pub fn format_fcfa_i128(centimes: i128) -> String {
    format!(
        "{}{}{FCFA_UNIT}",
        format_fcfa_amount_i128(centimes),
        NARROW_NO_BREAK_SPACE
    )
}

/// Formate un montant `i64` en centimes vers le nombre FCFA arrondi sans unité (`\u{202F}`).
#[must_use]
pub fn format_fcfa_amount(centimes: i64) -> String {
    format_fcfa_amount_i128(i128::from(centimes))
}

/// Formate un montant `i64` en centimes complet (`"1\u{202F}284\u{202F}750\u{202F}FCFA"`).
#[must_use]
pub fn format_fcfa(centimes: i64) -> String {
    format_fcfa_i128(i128::from(centimes))
}

/// Formate une quantité en milli-unités (`i64`) au format français (séparateur de milliers `sep`,
/// virgule décimale uniquement si fractionnaire non nul, zéros finaux supprimés).
#[must_use]
pub fn format_quantity_millis_fr(millis: i64, sep: char) -> String {
    let negative = millis < 0;
    let abs = millis.unsigned_abs();
    let whole = i128::from(abs / 1_000);
    let frac = abs % 1_000;

    let mut out = String::new();
    if negative && millis != 0 {
        out.push('-');
    }
    out.push_str(&format_grouped_i128(whole, sep));

    if frac != 0 {
        let frac_str = format!("{frac:03}");
        let trimmed = frac_str.trim_end_matches('0');
        out.push(',');
        out.push_str(trimmed);
    }
    out
}

/// Formate une quantité en milli-unités avec unité optionnelle (`"12 sacs"`, `"-2,5 kg"`, `"1\u{202F}250,75 L"`).
#[must_use]
pub fn format_quantity_millis_with_unit(millis: i64, unit: &str) -> String {
    let num = format_quantity_millis_fr(millis, NARROW_NO_BREAK_SPACE);
    let trimmed = unit.trim();
    if trimmed.is_empty() {
        num
    } else {
        format!("{num} {trimmed}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rg01_rounds_zero_negative_boundaries_and_huge_i128() {
        assert_eq!(round_centimes_to_fcfa_i128(0), 0);
        assert_eq!(round_centimes_to_fcfa_i128(49), 0);
        assert_eq!(round_centimes_to_fcfa_i128(50), 1);
        assert_eq!(round_centimes_to_fcfa_i128(-49), 0);
        assert_eq!(round_centimes_to_fcfa_i128(-50), -1);
        assert_eq!(round_centimes_to_fcfa_i128(999), 10);
        assert_eq!(round_centimes_to_fcfa_i128(1_000), 10);
        assert_eq!(round_centimes_to_fcfa_i128(-999), -10);
        assert_eq!(round_centimes_to_fcfa_i128(-1_000), -10);
        assert_eq!(round_centimes_to_fcfa_i128(150_049), 1_500);
        assert_eq!(round_centimes_to_fcfa_i128(150_050), 1_501);
        assert_eq!(round_centimes_to_fcfa_i128(-250_050), -2_501);

        // Très grand i128 (au-delà de i64::MAX, proche de i128::MAX sans overflow)
        let huge_pos: i128 = 123_456_789_012_345_678_901_234_567_850;
        assert_eq!(
            round_centimes_to_fcfa_i128(huge_pos),
            1_234_567_890_123_456_789_012_345_679
        );
        assert_eq!(
            round_centimes_to_fcfa_i128(-huge_pos),
            -1_234_567_890_123_456_789_012_345_679
        );
        // Même aux bornes extrêmes i128::MAX / i128::MIN, zéro panic ni overflow
        assert_eq!(round_centimes_to_fcfa_i128(i128::MAX), i128::MAX / 100);
        assert_eq!(round_centimes_to_fcfa_i128(i128::MIN), i128::MIN / 100);
    }

    #[test]
    fn formats_fcfa_with_french_narrow_nbsp_and_unit() {
        let s = NARROW_NO_BREAK_SPACE;
        assert_eq!(format_fcfa(0), format!("0{s}FCFA"));
        assert_eq!(format_fcfa(999), format!("10{s}FCFA"));
        assert_eq!(format_fcfa(1_000), format!("10{s}FCFA"));
        assert_eq!(format_fcfa(-999), format!("-10{s}FCFA"));
        assert_eq!(format_fcfa(128_475_000), format!("1{s}284{s}750{s}FCFA"));
        assert_eq!(format_fcfa(-5_580_000), format!("-55{s}800{s}FCFA"));
        assert_eq!(
            format_fcfa_i128(1_000_000_000_000_000_000_000_000),
            format!("10{s}000{s}000{s}000{s}000{s}000{s}000{s}000{s}FCFA")
        );
    }

    #[test]
    fn formats_quantities_in_milli_units_without_floats() {
        let s = NARROW_NO_BREAK_SPACE;
        assert_eq!(format_quantity_millis_with_unit(0, "u"), "0 u");
        assert_eq!(format_quantity_millis_with_unit(12_000, "sacs"), "12 sacs");
        assert_eq!(format_quantity_millis_with_unit(-2_500, "kg"), "-2,5 kg");
        assert_eq!(format_quantity_millis_with_unit(1_005, "m"), "1,005 m");
        assert_eq!(
            format_quantity_millis_with_unit(1_250_750, "L"),
            format!("1{s}250,75 L")
        );
        assert_eq!(
            format_quantity_millis_with_unit(-1_000_250, ""),
            format!("-1{s}000,25")
        );
    }
}
