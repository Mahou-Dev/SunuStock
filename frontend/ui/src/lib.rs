//! Crate UI du design system `SunuStock` (`frontend/ui`).
//!
//! Fournit les primitives visuelles, formatages FCFA (`RG-01`) et composants de base accessibles
//! appuyés exclusivement sur la source unique `docs/design/prototype/tokens.css`,
//! sans dépendance réseau ni état métier global.

pub mod a11y;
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

pub use a11y::{MAIN_CONTENT_ID, SkipLink};
pub use badge::{Badge, StatusPill, fallback_tone_label, resolve_pill_label};
pub use button::{Button, ButtonVariant, IconButton};
pub use controls::{Checkbox, RadioGroup, RadioOption, Switch};
pub use feedback::{AlertBanner, EmptyIllustration, EmptyState, OfflineBanner, OfflineState};
pub use form::{
    NumberField, PASSWORD_METER_DISCLAIMER, PasswordField, PasswordPurpose, PasswordStrength,
    SearchField, Select, SelectOption, TextField, Textarea, evaluate_password_strength,
};
pub use icons::{Icon, IconKind};
pub use money::{
    FCFA_UNIT, MoneyDisplay, NARROW_NO_BREAK_SPACE, format_fcfa, format_fcfa_amount,
    format_fcfa_amount_i128, format_fcfa_i128, format_quantity_millis, round_centimes_to_fcfa,
    round_centimes_to_fcfa_i128,
};
pub use surface::{
    Divider, Skeleton, SkeletonKind, SurfacePadding, SurfacePanel, UrgencyEmptyLine,
};
pub use tabs::{TabItem, TabPanel, Tabs, TabsStyle, next_tab_index, tab_dom_id, tab_panel_dom_id};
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
