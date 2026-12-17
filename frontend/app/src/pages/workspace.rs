//! Écrans des routes authentifiées (`AppShell`).

use crate::pages::{AlertsPage, DashboardPage, MovementsPage, PosPage, ProductsPage};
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
            "Consultez les quantités par dépôt, les transferts et les ajustements d'inventaire.",
        ),
        AppRoute::Alerts => (
            "Alertes",
            "Suivez les ruptures, seuils bas et lots proches de la péremption.",
        ),
        AppRoute::PurchaseOrders => (
            "Approvisionnements",
            "Préparez vos bons de commande, enregistrez les réceptions et suivez les règlements.",
        ),
        AppRoute::Reports => (
            "Exports & Rapports",
            "Téléchargez vos inventaires valorisés et relevés comptables en PDF ou Excel.",
        ),
        AppRoute::Admin => (
            "Audit & Administration",
            "Gérez les comptes vendeurs, les règles d'alerte et le journal d'audit.",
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

    if route == AppRoute::Movements {
        return view! {
            <MovementsPage
                session_sv=session_sv
                role=role
                warehouses=warehouses
                warehouses_loading=warehouses_loading
                active_warehouse=active_warehouse
            />
        }
        .into_any();
    }

    if route == AppRoute::Alerts {
        return view! {
            <AlertsPage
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

    render_placeholder_route_view(route, role, on_navigate)
}

fn render_placeholder_route_view(
    route: AppRoute,
    role: UserRole,
    on_navigate: Callback<String>,
) -> AnyView {
    let (title, description) = route_section_meta(route);
    let can_open_catalog = matches!(
        role,
        UserRole::Admin | UserRole::StockManager | UserRole::Seller
    );
    let nav_to_catalog = on_navigate;
    let nav_to_pos = on_navigate;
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
                    description="Cet écran détaillé arrive dans le prochain lot. Utilisez dès maintenant la caisse comptoir, le catalogue produits et l'activité du jour."
                    compact=true
                >
                    <div class="workspace-module-actions">
                        <Button
                            variant=ButtonVariant::Primary
                            size=Size::Sm
                            on_click=Callback::new(move |_| nav_to_pos.run(String::from("/pos")))
                        >
                            "Ouvrir la caisse"
                        </Button>
                        {can_open_catalog.then(|| view! {
                            <Button
                                variant=ButtonVariant::Secondary
                                size=Size::Sm
                                on_click=Callback::new(move |_| nav_to_catalog.run(String::from("/products")))
                            >
                                "Voir le catalogue"
                            </Button>
                        })}
                    </div>
                </EmptyState>
            </SurfacePanel>
        </div>
    }
    .into_any()
}
