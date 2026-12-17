//! Crate UI du design system `SunuStock` (`frontend/ui`).
//!
//! Fournit les primitives visuelles, formatages FCFA (`RG-01`) et composants de base accessibles
//! appuyés exclusivement sur la source unique `docs/design/prototype/tokens.css`,
//! sans dépendance réseau ni état métier global.

pub mod a11y;
pub mod badge;
pub mod button;
pub mod chart;
pub mod controls;
pub mod feedback;
pub mod form;
pub mod icons;
pub mod kpi;
pub mod money;
pub mod overlay;
pub mod shell;
pub mod surface;
pub mod table;
pub mod tabs;
pub mod toast;
pub mod tokens;
pub mod tooltip;

pub use a11y::{
    APP_SHELL_ROOT_ATTR, FOCUSABLE_SELECTOR, MAIN_CONTENT_ID, OverlayStack, SkipLink,
    is_top_overlay, next_overlay_id,
};
pub use badge::{Badge, StatusPill, fallback_tone_label, resolve_pill_label};
pub use button::{Button, ButtonVariant, IconButton};
pub use chart::{
    ChartGeometry, ChartPoint, ChartSeries, DirectLabel, LineAreaChart, PlottedPoint, YAxisTick,
    build_chart_geometry, format_compact_fcfa_from_centimes, separate_vertical_labels,
};
pub use controls::{Checkbox, RadioGroup, RadioOption, Switch};
pub use feedback::{AlertBanner, EmptyIllustration, EmptyState, OfflineBanner, OfflineState};
pub use form::{
    NumberField, PASSWORD_METER_DISCLAIMER, PasswordField, PasswordPurpose, PasswordStrength,
    SearchField, Select, SelectOption, TextField, Textarea, evaluate_password_strength,
};
pub use icons::{Icon, IconKind};
pub use kpi::{
    DeltaTrend, KpiCard, KpiDelta, KpiHierarchy, KpiValue, delta_trend_arrow, format_bps_delta_fr,
    format_bps_percent_fr,
};
pub use money::{
    FCFA_UNIT, MoneyDisplay, NARROW_NO_BREAK_SPACE, format_fcfa, format_fcfa_amount,
    format_fcfa_amount_i128, format_fcfa_i128, format_fcfa_readable, format_quantity_millis,
    round_centimes_to_fcfa, round_centimes_to_fcfa_i128,
};
pub use overlay::{ConfirmDialog, Dialog, DialogSize, Drawer, DrawerPlacement};
pub use shell::{
    AppShell, BrandMark, MobileDockContext, NavEntry, WarehouseChoice, compute_user_initials,
    select_mobile_primary_entries, use_mobile_dock,
};
pub use surface::{
    Divider, Skeleton, SkeletonKind, SurfacePadding, SurfacePanel, UrgencyEmptyLine,
};
pub use table::{
    ColumnAlign, CursorPagination, DataTable, SortDirection, SortState, TableColumn, TableDensity,
    TableState, aria_sort_value, next_sort_state,
};
pub use tabs::{TabItem, TabPanel, Tabs, TabsStyle, next_tab_index, tab_dom_id, tab_panel_dom_id};
pub use toast::{
    DEFAULT_TOAST_DURATION_MS, MAX_VISIBLE_TOASTS, ToastAction, ToastContext, ToastEntry,
    ToastOptions, ToastProvider, effective_duration_ms, insert_toast_bounded, is_assertive_tone,
    use_toast,
};
pub use tokens::{DensityMode, Size, ThemeMode, Tone, next_ui_id};
pub use tooltip::{Tooltip, TooltipPlacement};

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
