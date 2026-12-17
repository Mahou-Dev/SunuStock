//! Formatage horaire `Africa/Dakar` (`UTC+0`) via `js_sys::Date` sans dépendance `chrono` (Amendement 9).

/// Formate un instant décomposé UTC (= `Africa/Dakar`) en `"JJ/MM/AAAA HH:MM"`.
#[must_use]
pub fn format_dakar_datetime(year: i32, month: u32, day: u32, hours: u32, minutes: u32) -> String {
    format!("{day:02}/{month:02}/{year:04} {hours:02}:{minutes:02}")
}

/// Retourne l'horodatage courant à Dakar (`UTC+0`, format `"JJ/MM/AAAA HH:MM"`).
#[must_use]
pub fn current_dakar_timestamp() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let now = js_sys::Date::new_0();
        let year = i32::try_from(now.get_utc_full_year()).unwrap_or(2026);
        let month = now.get_utc_month().saturating_add(1);
        let day = now.get_utc_date();
        let hours = now.get_utc_hours();
        let minutes = now.get_utc_minutes();
        format_dakar_datetime(year, month, day, hours, minutes)
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        "01/01/1970 00:00".to_owned()
    }
}

/// Retourne l'instant courant en millisecondes Epoch UTC via `js_sys::Date::now()`.
#[must_use]
pub fn now_epoch_ms() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now()
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        0.0
    }
}

/// Convertit un horodatage ISO-8601 UTC (`2026-12-14T18:12:07Z`) vers l'affichage Dakar (`14/12/2026 18:12`).
#[must_use]
pub fn format_iso_utc_dakar(iso: &str) -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let ms = js_sys::Date::parse(iso);
        if ms.is_finite() {
            let dt = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms));
            let year = i32::try_from(dt.get_utc_full_year()).unwrap_or(2026);
            let month = dt.get_utc_month().saturating_add(1);
            let day = dt.get_utc_date();
            let hours = dt.get_utc_hours();
            let minutes = dt.get_utc_minutes();
            return format_dakar_datetime(year, month, day, hours, minutes);
        }
    }

    format_iso_fallback(iso)
}

fn format_iso_fallback(iso: &str) -> String {
    let bytes = iso.as_bytes();
    if bytes.len() >= 16
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && (bytes[10] == b'T' || bytes[10] == b' ')
        && bytes[13] == b':'
        && let (Ok(y), Ok(m), Ok(d), Ok(hh), Ok(mm)) = (
            iso[0..4].parse::<i32>(),
            iso[5..7].parse::<u32>(),
            iso[8..10].parse::<u32>(),
            iso[11..13].parse::<u32>(),
            iso[14..16].parse::<u32>(),
        )
    {
        return format_dakar_datetime(y, m, d, hh, mm);
    }
    iso.to_owned()
}

/// Paires de bornes `YYYY-MM-DD` pour comparer les 7 derniers jours (`Africa/Dakar`) à la semaine précédente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SevenDayRanges {
    pub current_from: String,
    pub current_to: String,
    pub previous_from: String,
    pub previous_to: String,
}

const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

const fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 30,
    }
}

/// Décale une date civile (`year`, `month`, `day`) d'un nombre entier de jours (positif ou négatif).
#[must_use]
pub fn shift_ymd(mut year: i32, mut month: u32, mut day: u32, delta_days: i32) -> (i32, u32, u32) {
    let mut rem = delta_days;
    while rem > 0 {
        let dim = days_in_month(year, month);
        if day < dim {
            day += 1;
        } else {
            day = 1;
            if month == 12 {
                month = 1;
                year += 1;
            } else {
                month += 1;
            }
        }
        rem -= 1;
    }
    while rem < 0 {
        if day > 1 {
            day -= 1;
        } else {
            if month == 1 {
                month = 12;
                year -= 1;
            } else {
                month -= 1;
            }
            day = days_in_month(year, month);
        }
        rem += 1;
    }
    (year, month, day)
}

/// Formate `(year, month, day)` en `"YYYY-MM-DD"`.
#[must_use]
pub fn format_ymd(year: i32, month: u32, day: u32) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// Retourne la date du jour à `Africa/Dakar` (`UTC+0`) au format `"YYYY-MM-DD"`.
#[must_use]
pub fn dakar_today_ymd() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let now = js_sys::Date::new_0();
        let year = i32::try_from(now.get_utc_full_year()).unwrap_or(2026);
        let month = now.get_utc_month().saturating_add(1);
        let day = now.get_utc_date();
        format_ymd(year, month, day)
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        String::from("2026-12-16")
    }
}

/// Analyse `"YYYY-MM-DD"` en `(year, month, day)`.
#[must_use]
pub fn parse_ymd(raw: &str) -> Option<(i32, u32, u32)> {
    let bytes = raw.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let y = raw[0..4].parse::<i32>().ok()?;
    let m = raw[5..7].parse::<u32>().ok()?;
    let d = raw[8..10].parse::<u32>().ok()?;
    Some((y, m, d))
}

/// Calcule les fenêtres de 7 jours courants (`today - 6 .. today`) et précédents (`today - 13 .. today - 7`).
#[must_use]
pub fn dakar_last_7_days_ranges(today_ymd: &str) -> Option<SevenDayRanges> {
    let (y, m, d) = parse_ymd(today_ymd)?;
    let (cfy, cfm, cfd) = shift_ymd(y, m, d, -6);
    let (pfy, pfm, pfd) = shift_ymd(y, m, d, -13);
    let (pty, ptm, ptd) = shift_ymd(y, m, d, -7);
    Some(SevenDayRanges {
        current_from: format_ymd(cfy, cfm, cfd),
        current_to: format_ymd(y, m, d),
        previous_from: format_ymd(pfy, pfm, pfd),
        previous_to: format_ymd(pty, ptm, ptd),
    })
}

/// Formate `"YYYY-MM-DD"` en libellé court français (ex. `"2026-12-14"` -> `"14 déc."`).
#[must_use]
pub fn format_short_fr_date(ymd: &str) -> String {
    let Some((_, month, day)) = parse_ymd(ymd) else {
        return ymd.to_owned();
    };
    let abbr = match month {
        1 => "janv.",
        2 => "févr.",
        3 => "mars",
        4 => "avr.",
        5 => "mai",
        6 => "juin",
        7 => "juil.",
        8 => "août",
        9 => "sept.",
        10 => "oct.",
        11 => "nov.",
        12 => "déc.",
        _ => "",
    };
    format!("{day} {abbr}")
}

/// Convertit une date civile (algorithme de Howard Hinnant) en nombre de jours depuis Epoch.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Calcule le nombre entier de jours entre `from_ymd` et `to_ymd` (`to - from`), sans dépendance `chrono`.
#[must_use]
pub fn days_between_ymd(from_ymd: &str, to_ymd: &str) -> Option<i64> {
    let (fy, fm, fd) = parse_ymd(from_ymd)?;
    let (ty, tm, td) = parse_ymd(to_ymd)?;
    Some(days_from_civil(ty, tm, td) - days_from_civil(fy, fm, fd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_dakar_dates_without_chrono() {
        assert_eq!(
            format_dakar_datetime(2026, 12, 15, 7, 5),
            "15/12/2026 07:05"
        );
        assert_eq!(
            format_iso_utc_dakar("2026-12-14T18:05:09Z"),
            "14/12/2026 18:05"
        );
    }

    #[test]
    fn shifts_dates_across_month_year_and_leap_day() {
        assert_eq!(shift_ymd(2026, 1, 3, -5), (2025, 12, 29));
        assert_eq!(shift_ymd(2024, 3, 1, -1), (2024, 2, 29));
        assert_eq!(shift_ymd(2025, 3, 1, -1), (2025, 2, 28));
        assert_eq!(shift_ymd(2026, 12, 28, 5), (2027, 1, 2));

        let ranges = dakar_last_7_days_ranges("2026-01-03");
        assert_eq!(
            ranges,
            Some(SevenDayRanges {
                current_from: String::from("2025-12-28"),
                current_to: String::from("2026-01-03"),
                previous_from: String::from("2025-12-21"),
                previous_to: String::from("2025-12-27"),
            })
        );
        assert_eq!(format_short_fr_date("2026-12-14"), "14 déc.");
    }

    #[test]
    fn computes_days_between_ymd_across_year_and_leap_day() {
        assert_eq!(days_between_ymd("2026-12-16", "2026-12-16"), Some(0));
        assert_eq!(days_between_ymd("2026-12-29", "2027-01-03"), Some(5));
        assert_eq!(days_between_ymd("2024-02-28", "2024-03-01"), Some(2));
        assert_eq!(days_between_ymd("2025-02-28", "2025-03-01"), Some(1));
        assert_eq!(days_between_ymd("2026-12-20", "2026-12-16"), Some(-4));
        assert_eq!(days_between_ymd("invalid", "2026-12-16"), None);
    }
}
