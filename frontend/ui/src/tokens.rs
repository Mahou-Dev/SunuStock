//! Types de conception, thèmes, densités, tonalités et générateur d'identifiants ARIA.

use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

/// Génère un identifiant HTML unique déterministe par session pour relier `<label>` et `aria-*`.
#[must_use]
pub fn next_ui_id(prefix: &str) -> String {
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{seq}")
}

/// Thème visuel supporté par `tokens.css`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
}

impl ThemeMode {
    /// Attribut `data-theme` attendu par `tokens.css` et `theme-init.js`.
    #[must_use]
    pub const fn as_data_attr(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// Libellé français affiché à l'utilisateur.
    #[must_use]
    pub const fn label_fr(self) -> &'static str {
        match self {
            Self::Light => "Clair",
            Self::Dark => "Sombre",
        }
    }

    /// Bascule vers le thème opposé.
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }
}

/// Densité d'affichage prise en charge sur ordinateur (`tokens.css`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DensityMode {
    #[default]
    Comfortable,
    Compact,
}

impl DensityMode {
    /// Attribut `data-density` attendu par `tokens.css`.
    #[must_use]
    pub const fn as_data_attr(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Compact => "compact",
        }
    }

    /// Libellé français affiché dans les préférences.
    #[must_use]
    pub const fn label_fr(self) -> &'static str {
        match self {
            Self::Comfortable => "Confort",
            Self::Compact => "Compact",
        }
    }
}

/// Tonalité sémantique partagée entre badges, bandeaux et jauges (jamais décorative).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Neutral,
    Primary,
    Accent,
    Success,
    Warning,
    Danger,
    Info,
}

impl Tone {
    /// Suffixe de classe CSS normalisé.
    #[must_use]
    pub const fn css_suffix(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Primary => "primary",
            Self::Accent => "accent",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Danger => "danger",
            Self::Info => "info",
        }
    }
}

/// Échelle de taille normalisée des contrôles UI (`44 px` min sur mobile).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Size {
    Sm,
    #[default]
    Md,
    Lg,
}

impl Size {
    /// Suffixe de classe CSS normalisé.
    #[must_use]
    pub const fn css_suffix(self) -> &'static str {
        match self {
            Self::Sm => "sm",
            Self::Md => "md",
            Self::Lg => "lg",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_and_density_map_to_expected_attributes() {
        assert_eq!(ThemeMode::Light.as_data_attr(), "light");
        assert_eq!(ThemeMode::Dark.as_data_attr(), "dark");
        assert_eq!(ThemeMode::Light.toggled(), ThemeMode::Dark);
        assert_eq!(DensityMode::Comfortable.as_data_attr(), "comfortable");
        assert_eq!(DensityMode::Compact.as_data_attr(), "compact");
    }

    #[test]
    fn generated_ids_are_unique_and_prefixed() {
        let a = next_ui_id("field");
        let b = next_ui_id("field");
        assert!(a.starts_with("field-"));
        assert!(b.starts_with("field-"));
        assert_ne!(a, b);
    }
}
