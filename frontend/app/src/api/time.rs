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
}
