//! Crate UI du design system `SunuStock` (rempli au Lot B).

/// Version du crate UI (espace réservé minimal pour le Lot A).
pub const UI_CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_crate_version_is_non_empty() {
        assert_ne!(UI_CRATE_VERSION, "");
    }
}
