//! Génération d'`Idempotency-Key` UUID v4 compatible contextes sécurisés et HTTP non sécurisés (`Amendement 3`).

use std::sync::atomic::{AtomicU64, Ordering};

static FALLBACK_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Formate 16 octets aléatoires en UUID v4 conforme RFC 4122 (minuscule avec tirets).
#[must_use]
pub fn format_uuid_v4(mut bytes: [u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    // Version 4 (bits 4..=7 de l'octet 6) et variante RFC 4122 (10xx dans l'octet 8)
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;

    let mut out = String::with_capacity(36);
    for (idx, b) in bytes.iter().enumerate() {
        if matches!(idx, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    out
}

fn counter_fallback_uuid() -> String {
    let seq = FALLBACK_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&seq.to_be_bytes());
    bytes[8..].copy_from_slice(&(seq.wrapping_mul(0x9e37_79b9_7f4a_7c15)).to_be_bytes());
    format_uuid_v4(bytes)
}

/// Génère une clé d'idempotence UUID v4.
///
/// - En contexte sécurisé (`https://` ou `localhost`), utilise `crypto.randomUUID()` s'il est exposé.
/// - En contexte non sécurisé (ex. HTTP sur réseau local mobile), bascule vers
///   `crypto.getRandomValues()` puis `format_uuid_v4` (Amendement 3).
#[must_use]
pub fn generate_idempotency_key() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(key) = generate_browser_uuid_v4() {
            return key;
        }
    }
    counter_fallback_uuid()
}

/// Remplit un tampon d'octets aléatoires via `crypto.getRandomValues` (repli sûr sans `crypto.randomUUID`).
#[cfg(target_arch = "wasm32")]
pub fn fill_random_bytes(dest: &mut [u8]) -> bool {
    let Some(win) = web_sys::window() else {
        return false;
    };
    let Ok(crypto) = win.crypto() else {
        return false;
    };
    crypto.get_random_values_with_u8_array(dest).is_ok()
}

#[cfg(target_arch = "wasm32")]
fn generate_browser_uuid_v4() -> Option<String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::JsValue;

    let win = web_sys::window()?;
    let crypto = win.crypto().ok()?;

    // 1. Contexte sécurisé : crypto.randomUUID() si disponible
    if let Ok(prop) = js_sys::Reflect::get(&crypto, &JsValue::from_str("randomUUID"))
        && let Ok(func) = prop.dyn_into::<js_sys::Function>()
        && let Ok(val) = func.call0(&crypto)
        && let Some(uuid) = val.as_string()
        && uuid.len() == 36
    {
        return Some(uuid);
    }

    // 2. Contexte non sécurisé (HTTP LAN) : crypto.getRandomValues + format UUID v4
    let mut bytes = [0u8; 16];
    if crypto.get_random_values_with_u8_array(&mut bytes).is_ok() {
        return Some(format_uuid_v4(bytes));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_uuid_v4_enforces_version_and_variant() {
        let formatted = format_uuid_v4([0xff; 16]);
        assert_eq!(formatted.len(), 36);
        let bytes = formatted.as_bytes();
        assert_eq!(bytes[8], b'-');
        assert_eq!(bytes[13], b'-');
        assert_eq!(bytes[18], b'-');
        assert_eq!(bytes[23], b'-');
        // Version nibble = '4'
        assert_eq!(bytes[14], b'4');
        // Variant nibble in {'8','9','a','b'} -> 0xff masked & 0x3f | 0x80 = 0xbf -> 'b'
        assert_eq!(bytes[19], b'b');
    }

    #[test]
    fn fallback_keys_are_distinct() {
        let a = generate_idempotency_key();
        let b = generate_idempotency_key();
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(b.len(), 36);
    }
}
