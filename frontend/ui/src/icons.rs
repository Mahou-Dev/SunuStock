//! Jeu d'icônes vectorielles cohérent (`stroke-width="1.75"`, trait géométrique uniforme).

use crate::tokens::Size;
use leptos::prelude::*;

/// Catalogue fermé d'icônes SVG `SunuStock` (aucune icône emoji ni bibliothèque externe).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Dashboard,
    CashRegister,
    Package,
    Warehouse,
    Bell,
    Supplier,
    Search,
    Sun,
    Moon,
    Eye,
    EyeOff,
    Check,
    AlertTriangle,
    AlertCircle,
    Info,
    WifiOff,
    Close,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    Plus,
    Minus,
    Refresh,
    Logout,
    Menu,
    FileText,
    Shield,
    MoreHorizontal,
    PanelLeftClose,
    PanelLeftOpen,
}

const fn pixel_size(size: Size) -> &'static str {
    match size {
        Size::Sm => "16",
        Size::Md => "18",
        Size::Lg => "22",
    }
}

const fn icon_path_data(kind: IconKind) -> &'static str {
    match kind {
        IconKind::Dashboard => {
            "M4 3h5a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1ZM15 3h5a1 1 0 0 1 1 1v3a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1ZM15 12h5a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1ZM4 16h5a1 1 0 0 1 1 1v3a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-3a1 1 0 0 1 1-1Z"
        }
        IconKind::CashRegister => {
            "M4 4h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2ZM6 20h12M12 18v2M7 9h2M11 9h6M7 13h4"
        }
        IconKind::Package => {
            "M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16ZM3.3 7l8.7 5 8.7-5M12 22V12"
        }
        IconKind::Warehouse => {
            "M3 9h18v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V9ZM3 9l2.45-4.9A2 2 0 0 1 7.24 3h9.52a2 2 0 0 1 1.8 1.1L21 9M12 3v6"
        }
        IconKind::Bell => "M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9M10.3 21a1.94 1.94 0 0 0 3.4 0",
        IconKind::Supplier => {
            "M4 5h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2ZM2 10h20"
        }
        IconKind::Search => "M3 11a8 8 0 1 0 16 0a8 8 0 1 0-16 0M21 21l-4.3-4.3",
        IconKind::Sun => {
            "M8 12a4 4 0 1 0 8 0a4 4 0 1 0-8 0M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"
        }
        IconKind::Moon => "M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z",
        IconKind::Eye => {
            "M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7ZM9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0"
        }
        IconKind::EyeOff => {
            "M9.88 9.88a3 3 0 1 0 4.24 4.24M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68M6.61 6.61A13.52 13.52 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61M2 2l20 20"
        }
        IconKind::Check => "M20 6 9 17l-5-5",
        IconKind::AlertTriangle => {
            "m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3ZM12 9v4M12 17h.01"
        }
        IconKind::AlertCircle => "M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M12 8v4M12 16h.01",
        IconKind::Info => "M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M12 16v-4M12 8h.01",
        IconKind::WifiOff => {
            "M12 20h.01M8.5 16.429a5 5 0 0 1 7 0M5 12.859a10 10 0 0 1 5.17-2.69M19 12.859a10 10 0 0 0-2.007-1.523M2 8.82a15 15 0 0 1 4.177-2.643M22 8.82a15 15 0 0 0-11.288-3.764M2 2l20 20"
        }
        IconKind::Close => "M18 6 6 18M6 6l12 12",
        IconKind::ChevronDown => "m6 9 6 6 6-6",
        IconKind::ChevronLeft => "m15 18-6-6 6-6",
        IconKind::ChevronRight => "m9 18 6-6-6-6",
        IconKind::Plus => "M12 5v14M5 12h14",
        IconKind::Minus => "M5 12h14",
        IconKind::Refresh => {
            "M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16M16 16h5v5"
        }
        IconKind::Logout => "M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4M16 17l5-5-5-5M21 12H9",
        IconKind::Menu => "M4 6h16M4 12h16M4 18h16",
        IconKind::FileText => {
            "M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8ZM14 2v6h6M8 13h8M8 17h6"
        }
        IconKind::Shield => "M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10ZM9 12l2 2 4-4",
        IconKind::MoreHorizontal => {
            "M3.5 12a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0M10.5 12a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0M17.5 12a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0"
        }
        IconKind::PanelLeftClose => {
            "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2ZM9 3v18M16 9l-3 3 3 3"
        }
        IconKind::PanelLeftOpen => {
            "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2ZM9 3v18M13 9l3 3-3 3"
        }
    }
}

/// Icône SVG inline uniforme (`aria-hidden="true"`).
#[component]
pub fn Icon(
    kind: IconKind,
    #[prop(default = Size::Md)] size: Size,
    #[prop(optional)] class: &'static str,
) -> impl IntoView {
    let px = pixel_size(size);
    let cls = if class.trim().is_empty() {
        "ui-icon".to_owned()
    } else {
        format!("ui-icon {}", class.trim())
    };

    view! {
        <svg
            class=cls
            width=px
            height=px
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.75"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
        >
            <path d=icon_path_data(kind) />
        </svg>
    }
}
