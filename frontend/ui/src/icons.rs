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

fn render_nav_paths(kind: IconKind) -> Option<AnyView> {
    let view = match kind {
        IconKind::Dashboard => view! {
            <rect x="3" y="3" width="7" height="9" rx="1" />
            <rect x="14" y="3" width="7" height="5" rx="1" />
            <rect x="14" y="12" width="7" height="9" rx="1" />
            <rect x="3" y="16" width="7" height="5" rx="1" />
        }
        .into_any(),
        IconKind::CashRegister => view! {
            <rect x="2" y="4" width="20" height="14" rx="2" />
            <path d="M6 20h12M12 18v2M7 9h2M11 9h6M7 13h4" />
        }
        .into_any(),
        IconKind::Package => view! {
            <path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z" />
            <path d="m3.3 7 8.7 5 8.7-5M12 22V12" />
        }
        .into_any(),
        IconKind::Warehouse => view! {
            <path d="M3 9h18v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V9Z" />
            <path d="m3 9 2.45-4.9A2 2 0 0 1 7.24 3h9.52a2 2 0 0 1 1.8 1.1L21 9" />
            <path d="M12 3v6" />
        }
        .into_any(),
        IconKind::Bell => view! {
            <path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9" />
            <path d="M10.3 21a1.94 1.94 0 0 0 3.4 0" />
        }
        .into_any(),
        IconKind::Supplier => view! {
            <rect x="2" y="5" width="20" height="14" rx="2" />
            <path d="M2 10h20" />
        }
        .into_any(),
        IconKind::FileText => view! {
            <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8Z" />
            <path d="M14 2v6h6M8 13h8M8 17h6" />
        }
        .into_any(),
        IconKind::Shield => view! {
            <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10Z" />
            <path d="m9 12 2 2 4-4" />
        }
        .into_any(),
        IconKind::Search => view! {
            <circle cx="11" cy="11" r="8" />
            <path d="m21 21-4.3-4.3" />
        }
        .into_any(),
        IconKind::Logout => view! {
            <path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4M16 17l5-5-5-5M21 12H9" />
        }
        .into_any(),
        IconKind::Menu => view! { <path d="M4 6h16M4 12h16M4 18h16" /> }.into_any(),
        IconKind::MoreHorizontal => view! {
            <circle cx="5" cy="12" r="1.5" />
            <circle cx="12" cy="12" r="1.5" />
            <circle cx="19" cy="12" r="1.5" />
        }
        .into_any(),
        IconKind::PanelLeftClose => view! {
            <rect x="3" y="3" width="18" height="18" rx="2" />
            <path d="M9 3v18M16 9l-3 3 3 3" />
        }
        .into_any(),
        IconKind::PanelLeftOpen => view! {
            <rect x="3" y="3" width="18" height="18" rx="2" />
            <path d="M9 3v18M13 9l3 3-3 3" />
        }
        .into_any(),
        _ => return None,
    };
    Some(view)
}

fn render_paths(kind: IconKind) -> AnyView {
    if let Some(nav) = render_nav_paths(kind) {
        return nav;
    }
    match kind {
        IconKind::Sun => view! {
            <circle cx="12" cy="12" r="4" />
            <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41" />
        }
        .into_any(),
        IconKind::Moon => view! {
            <path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z" />
        }
        .into_any(),
        IconKind::Eye => view! {
            <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z" />
            <circle cx="12" cy="12" r="3" />
        }
        .into_any(),
        IconKind::EyeOff => view! {
            <path d="M9.88 9.88a3 3 0 1 0 4.24 4.24" />
            <path d="M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68" />
            <path d="M6.61 6.61A13.52 13.52 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61" />
            <line x1="2" y1="2" x2="22" y2="22" />
        }
        .into_any(),
        IconKind::Check => view! { <path d="M20 6 9 17l-5-5" /> }.into_any(),
        IconKind::AlertTriangle => view! {
            <path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z" />
            <path d="M12 9v4M12 17h.01" />
        }
        .into_any(),
        IconKind::AlertCircle => view! {
            <circle cx="12" cy="12" r="10" />
            <path d="M12 8v4M12 16h.01" />
        }
        .into_any(),
        IconKind::Info => view! {
            <circle cx="12" cy="12" r="10" />
            <path d="M12 16v-4M12 8h.01" />
        }
        .into_any(),
        IconKind::WifiOff => view! {
            <path d="M12 20h.01M8.5 16.429a5 5 0 0 1 7 0M5 12.859a10 10 0 0 1 5.17-2.69M19 12.859a10 10 0 0 0-2.007-1.523M2 8.82a15 15 0 0 1 4.177-2.643M22 8.82a15 15 0 0 0-11.288-3.764" />
            <line x1="2" y1="2" x2="22" y2="22" />
        }
        .into_any(),
        IconKind::Close => view! { <path d="M18 6 6 18M6 6l12 12" /> }.into_any(),
        IconKind::ChevronDown => view! { <path d="m6 9 6 6 6-6" /> }.into_any(),
        IconKind::ChevronLeft => view! { <path d="m15 18-6-6 6-6" /> }.into_any(),
        IconKind::ChevronRight => view! { <path d="m9 18 6-6-6-6" /> }.into_any(),
        IconKind::Plus => view! { <path d="M12 5v14M5 12h14" /> }.into_any(),
        IconKind::Minus => view! { <path d="M5 12h14" /> }.into_any(),
        IconKind::Refresh => view! {
            <path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8" />
            <path d="M3 3v5h5M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16" />
            <path d="M16 16h5v5" />
        }
        .into_any(),
        _ => view! { <path d="" /> }.into_any(),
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
            {render_paths(kind)}
        </svg>
    }
}
