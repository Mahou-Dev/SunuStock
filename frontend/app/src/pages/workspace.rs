//! Écrans des routes authentifiées (`AppShell`).

use crate::pages::{DashboardPage, PosPage, ProductsPage};
use crate::routes::{AppRoute, UserRole};
use crate::session::SessionManager;
use leptos::prelude::*;
use sunustock_shared::{UserDto, WarehouseDto};
use sunustock_ui::{Button, ButtonVariant, EmptyIllustration, EmptyState, Size, SurfacePanel};

const fn route_section_meta(route: AppRoute) -> (&'static str, &'static str) {
    match route {
        AppRoute::Dashboard => (
            "Activité du jour",
            "Synthèse des dépôts et accès rapide aux opérations.",
        ),
        AppRoute::Pos => (
            "Caisse comptoir",
            "Écran d'encaissement rapide connecté à /api/v1/stock/sales (prochaine étape P16).",
        ),
        AppRoute::Products => (
            "Catalogue produits",
            "Recherche, fiches articles et seuils d'alerte via /api/v1/products.",
        ),
        AppRoute::Movements => (
            "Stock & Mouvements",
            "Niveaux en temps réel, entrées/sorties, transferts et inventaires.",
        ),
        AppRoute::Alerts => (
            "Alertes",
            "Suivi des ruptures, seuils bas et échéances de lots.",
        ),
        AppRoute::PurchaseOrders => (
            "Approvisionnements",
            "Bons de commande, réceptions et règlements fournisseurs.",
        ),
        AppRoute::Reports => (
            "Exports & Rapports",
            "Génération PDF, XLSX et séries analytiques.",
        ),
        AppRoute::Admin => (
            "Audit & Administration",
            "Utilisateurs, règles d'alertes, notifications et journal d'audit.",
        ),
    }
}

/// Vue de contenu pour chaque route applicative autorisée dans `AppShell`.
#[component]
pub fn WorkspaceRouteView(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    route: AppRoute,
    user: UserDto,
    role: UserRole,
    #[prop(into)] warehouses: Signal<Vec<WarehouseDto>>,
    #[prop(into)] warehouses_loading: Signal<bool>,
    #[prop(into)] warehouses_error: Signal<Option<String>>,
    #[prop(into)] active_warehouse: Signal<String>,
    on_refresh_warehouses: Callback<()>,
    on_alerts_count_change: Callback<u32>,
    on_navigate: Callback<String>,
) -> impl IntoView {
    if route == AppRoute::Dashboard {
        return view! {
            <DashboardPage
                session_sv=session_sv
                user=user
                role=role
                warehouses=warehouses
                warehouses_loading=warehouses_loading
                warehouses_error=warehouses_error
                active_warehouse=active_warehouse
                on_refresh_warehouses=on_refresh_warehouses
                on_alerts_count_change=on_alerts_count_change
                on_navigate=on_navigate
            />
        }
        .into_any();
    }

    if route == AppRoute::Pos {
        return view! {
            <PosPage
                session_sv=session_sv
                role=role
                warehouses=warehouses
                warehouses_loading=warehouses_loading
                active_warehouse=active_warehouse
                on_alerts_count_change=on_alerts_count_change
            />
        }
        .into_any();
    }

    if route == AppRoute::Products {
        return view! {
            <ProductsPage
                session_sv=session_sv
                role=role
                warehouses=warehouses
                active_warehouse=active_warehouse
            />
        }
        .into_any();
    }

    let (title, description) = route_section_meta(route);
    view! {
        <div class="workspace-stack" data-testid="workspace-route-panel">
            <header class="workspace-header">
                <div>
                    <h1 class="workspace-title">{title}</h1>
                    <p class="workspace-subtitle">{description}</p>
                </div>
                <Button
                    variant=ButtonVariant::Secondary
                    size=Size::Sm
                    on_click=Callback::new(move |_| on_navigate.run(String::from("/")))
                >
                    "Retour à l'accueil"
                </Button>
            </header>
            <SurfacePanel aria_label=title>
                <EmptyState
                    illustration=EmptyIllustration::Catalogue
                    title=title
                    description="Socle prêt : les écrans métier de ce module seront branchés à partir de P16."
                    compact=true
                />
            </SurfacePanel>
        </div>
    }
    .into_any()
}
