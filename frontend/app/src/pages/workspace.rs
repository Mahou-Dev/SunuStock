//! Écrans socles des routes authentifiées (`AppShell` Lot C).
//!
//! N'invente aucune donnée métier mockée : s'appuie uniquement sur l'état de session réel
//! et la liste des dépôts renvoyée par `GET /api/v1/warehouses`.

use crate::i18n::current_dakar_timestamp;
use crate::routes::{AppRoute, UserRole};
use leptos::prelude::*;
use sunustock_shared::{UserDto, WarehouseDto};
use sunustock_ui::{
    AlertBanner, Badge, Button, ButtonVariant, EmptyIllustration, EmptyState, Size, Skeleton,
    SkeletonKind, SurfacePanel, Tone,
};

#[component]
fn DashboardWorkspaceView(
    user: UserDto,
    role: UserRole,
    #[prop(into)] warehouses: Signal<Vec<WarehouseDto>>,
    #[prop(into)] warehouses_loading: Signal<bool>,
    #[prop(into)] warehouses_error: Signal<Option<String>>,
    #[prop(into)] active_warehouse: Signal<String>,
    on_refresh_warehouses: Callback<()>,
    on_navigate: Callback<String>,
) -> impl IntoView {
    let dakar_now = current_dakar_timestamp();

    view! {
        <div class="workspace-stack" data-testid="workspace-dashboard">
            <header class="workspace-header">
                <div>
                    <h1 class="workspace-title">"Activité du jour"</h1>
                    <p class="workspace-subtitle tnum">
                        {format!("{} · {} · Horloge Dakar : {dakar_now}", user.full_name, role.label_fr())}
                    </p>
                </div>
                <div class="workspace-actions">
                    <Button
                        variant=ButtonVariant::Secondary
                        size=Size::Sm
                        loading=warehouses_loading
                        test_id="btn-refresh-warehouses"
                        on_click=Callback::new(move |_| on_refresh_warehouses.run(()))
                    >
                        "Actualiser les dépôts"
                    </Button>
                    <Button
                        variant=ButtonVariant::Accent
                        size=Size::Sm
                        on_click=Callback::new(move |_| on_navigate.run(String::from("/pos")))
                    >
                        "Ouvrir la caisse"
                    </Button>
                </div>
            </header>

            <SurfacePanel aria_label="Dépôts accessibles">
                <div class="workspace-panel-head">
                    <h2 class="workspace-panel-title">"Dépôts actifs rattachés à votre session"</h2>
                    <span class="workspace-meta tnum" data-testid="workspace-active-warehouse">
                        {move || {
                            let current = active_warehouse.get();
                            if current == "all" {
                                String::from("Sélection : Tous les dépôts")
                            } else {
                                let matched = warehouses
                                    .get()
                                    .into_iter()
                                    .find(|w| w.id.to_string() == current)
                                    .map(|w| w.name);
                                format!("Sélection : {}", matched.unwrap_or(current))
                            }
                        }}
                    </span>
                </div>

                {move || {
                    if warehouses_loading.get() {
                        return view! {
                            <Skeleton kind=SkeletonKind::TableRows(2) aria_label="Chargement des dépôts" />
                        }
                        .into_any();
                    }
                    if let Some(err) = warehouses_error.get() {
                        return view! {
                            <AlertBanner
                                tone=Tone::Danger
                                title="Impossible de charger les dépôts"
                                message=Signal::stored(err)
                            />
                        }
                        .into_any();
                    }
                    let list = warehouses.get();
                    if list.is_empty() {
                        return view! {
                            <EmptyState
                                illustration=EmptyIllustration::Catalogue
                                title="Aucun dépôt actif"
                                description="Demandez à l'administrateur de vous affecter à au moins un dépôt actif."
                                compact=true
                            />
                        }
                        .into_any();
                    }

                    view! {
                        <ul class="warehouse-card-list" data-testid="workspace-warehouse-list">
                            {list.into_iter().map(|wh| {
                                let kind_label = if wh.warehouse_type == "main_store" {
                                    "Boutique principale"
                                } else {
                                    "Entrepôt"
                                };
                                view! {
                                    <li class="warehouse-card-item">
                                        <div class="warehouse-card-main">
                                            <strong>{wh.name}</strong>
                                            <span class="workspace-meta tnum">
                                                {format!("{} · {kind_label}", wh.code)}
                                            </span>
                                            {wh.address.map(|addr| view! {
                                                <span class="workspace-meta">{addr}</span>
                                            })}
                                        </div>
                                        <Badge tone=Tone::Primary dot=true>"Actif"</Badge>
                                    </li>
                                }
                            }).collect_view()}
                        </ul>
                    }
                    .into_any()
                }}
            </SurfacePanel>
        </div>
    }
}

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
    route: AppRoute,
    user: UserDto,
    role: UserRole,
    #[prop(into)] warehouses: Signal<Vec<WarehouseDto>>,
    #[prop(into)] warehouses_loading: Signal<bool>,
    #[prop(into)] warehouses_error: Signal<Option<String>>,
    #[prop(into)] active_warehouse: Signal<String>,
    on_refresh_warehouses: Callback<()>,
    on_navigate: Callback<String>,
) -> impl IntoView {
    if route == AppRoute::Dashboard {
        return view! {
            <DashboardWorkspaceView
                user=user
                role=role
                warehouses=warehouses
                warehouses_loading=warehouses_loading
                warehouses_error=warehouses_error
                active_warehouse=active_warehouse
                on_refresh_warehouses=on_refresh_warehouses
                on_navigate=on_navigate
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
