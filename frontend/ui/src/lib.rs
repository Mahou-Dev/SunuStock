//! Crate UI du design system `SunuStock` (`frontend/ui`).
//!
//! Fournit les primitives visuelles, formatages FCFA (`RG-01`) et composants de base accessibles
//! appuyés exclusivement sur la source unique `docs/design/prototype/tokens.css`,
//! sans dépendance réseau ni état métier global.

pub mod badge;
pub mod button;
pub mod controls;
pub mod feedback;
pub mod form;
pub mod icons;
pub mod money;
pub mod surface;
pub mod tabs;
pub mod tokens;

pub use badge::{Badge, StatusPill};
pub use button::{Button, ButtonVariant, IconButton};
pub use controls::{Checkbox, RadioGroup, RadioOption, Switch};
pub use feedback::{AlertBanner, EmptyIllustration, EmptyState, OfflineBanner, OfflineState};
pub use form::{
    NumberField, PasswordField, PasswordStrength, SearchField, Select, SelectOption, TextField,
    Textarea, evaluate_password_strength,
};
pub use icons::{Icon, IconKind};
pub use money::{
    MoneyDisplay, format_fcfa, format_fcfa_amount, format_quantity_millis, round_centimes_to_fcfa,
};
pub use surface::{
    Divider, Skeleton, SkeletonKind, SurfacePadding, SurfacePanel, UrgencyEmptyLine,
};
pub use tabs::{TabItem, Tabs, TabsStyle, next_tab_index};
pub use tokens::{DensityMode, Size, ThemeMode, Tone, next_ui_id};

/// Version du crate UI exposée pour les diagnostics.
pub const UI_CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_crate_version_is_non_empty() {
        assert_ne!(UI_CRATE_VERSION, "");
    }
}
