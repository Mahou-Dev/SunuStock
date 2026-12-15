//! Stockage navigateur strictement restreint par liste blanche (Amendement 7).
//!
//! Aucun jeton d'accès, refresh token, identifiant ni donnée sensible ne doit jamais
//! être écrit dans `localStorage` ou `sessionStorage`.

/// Clé de préférence du thème visuel (`light` | `dark`).
pub const STORAGE_KEY_THEME: &str = "sunustock.theme";

/// Clé de préférence de densité (`comfortable` | `compact`).
pub const STORAGE_KEY_DENSITY: &str = "sunustock.density";

/// Liste blanche stricte des clés autorisées dans `localStorage`.
pub const ALLOWED_STORAGE_KEYS: [&str; 2] = [STORAGE_KEY_THEME, STORAGE_KEY_DENSITY];

/// Vérifie qu'une clé figure dans la liste blanche `ALLOWED_STORAGE_KEYS`.
#[must_use]
pub fn is_allowed_storage_key(key: &str) -> bool {
    ALLOWED_STORAGE_KEYS.contains(&key)
}

/// Valide la paire `(clé, valeur)` avant écriture en stockage navigateur.
pub fn validate_preference_value(key: &str, value: &str) -> Result<(), &'static str> {
    match key {
        STORAGE_KEY_THEME if matches!(value, "light" | "dark") => Ok(()),
        STORAGE_KEY_THEME => Err("Thème invalide (attendu : light ou dark)."),
        STORAGE_KEY_DENSITY if matches!(value, "comfortable" | "compact") => Ok(()),
        STORAGE_KEY_DENSITY => Err("Densité invalide (attendu : comfortable ou compact)."),
        _ => Err("Clé de stockage refusée : absente de la liste blanche SunuStock."),
    }
}

/// Lit une préférence autorisée depuis `localStorage` (retourne `None` hors liste blanche).
#[must_use]
pub fn get_preference(key: &str) -> Option<String> {
    if !is_allowed_storage_key(key) {
        return None;
    }

    #[cfg(target_arch = "wasm32")]
    {
        let storage = web_sys::window()?.local_storage().ok().flatten()?;
        let val = storage.get_item(key).ok().flatten()?;
        if validate_preference_value(key, &val).is_ok() {
            return Some(val);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    let _ = key;

    None
}

/// Écrit une préférence non sensible autorisée dans `localStorage` et applique l'attribut DOM associé.
pub fn set_preference(key: &str, value: &str) -> Result<(), &'static str> {
    validate_preference_value(key, value)?;

    #[cfg(target_arch = "wasm32")]
    {
        let win = web_sys::window().ok_or("Fenêtre navigateur indisponible.")?;
        if let Ok(Some(storage)) = win.local_storage() {
            storage
                .set_item(key, value)
                .map_err(|_| "Échec d'écriture dans localStorage.")?;
        }
        if let Some(doc) = win.document()
            && let Some(root) = doc.document_element()
        {
            let attr = match key {
                STORAGE_KEY_THEME => "data-theme",
                STORAGE_KEY_DENSITY => "data-density",
                _ => return Err("Clé de stockage inconnue."),
            };
            let _ = root.set_attribute(attr, value);
        }
    }

    Ok(())
}

/// Contrôle toutes les clés présentes dans `localStorage` et retourne les clés hors liste blanche.
#[must_use]
pub fn audit_local_storage_whitelist() -> Vec<String> {
    #[cfg(target_arch = "wasm32")]
    {
        let mut unexpected = Vec::new();
        if let Some(win) = web_sys::window()
            && let Ok(Some(storage)) = win.local_storage()
            && let Ok(len) = storage.length()
        {
            for idx in 0..len {
                if let Ok(Some(key)) = storage.key(idx)
                    && !is_allowed_storage_key(&key)
                {
                    unexpected.push(key);
                }
            }
        }
        unexpected
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_tokens_or_unwhitelisted_storage_keys() {
        assert!(is_allowed_storage_key(STORAGE_KEY_THEME));
        assert!(is_allowed_storage_key(STORAGE_KEY_DENSITY));
        assert!(!is_allowed_storage_key("access_token"));
        assert!(!is_allowed_storage_key("refresh_token"));
        assert!(!is_allowed_storage_key("user_id"));

        assert!(validate_preference_value(STORAGE_KEY_THEME, "dark").is_ok());
        assert!(validate_preference_value(STORAGE_KEY_THEME, "light").is_ok());
        assert!(validate_preference_value(STORAGE_KEY_THEME, "jwt-abc").is_err());
        assert!(validate_preference_value("jwt", "abc").is_err());
        assert!(set_preference("access_token", "secret").is_err());
    }
}
