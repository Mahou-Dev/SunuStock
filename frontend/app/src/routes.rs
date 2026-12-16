//! Contrats de routage et filtrage de navigation RBAC alignés sur `docs/design/api-coverage.md`
//! et `docs/permissions-matrix.md`.

use sunustock_shared::WarehouseDto;
use sunustock_ui::{IconKind, NavEntry, WarehouseChoice};

/// Rôles applicatifs reconnus côté client (la sécurité réelle reste appliquée par l'API).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserRole {
    Admin,
    StockManager,
    Seller,
}

impl UserRole {
    /// Analyse le rôle issu de `UserDto::role` en mode fail-closed (`None` si inconnu).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "admin" => Some(Self::Admin),
            "stock_manager" => Some(Self::StockManager),
            "seller" => Some(Self::Seller),
            _ => None,
        }
    }

    /// Libellé français affiché dans le menu utilisateur.
    #[must_use]
    pub const fn label_fr(self) -> &'static str {
        match self {
            Self::Admin => "Administrateur",
            Self::StockManager => "Gestionnaire",
            Self::Seller => "Vendeur",
        }
    }
}

/// Routes applicatives principales de `SunuStock` (`docs/frontend/lot-b2-plan.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppRoute {
    Dashboard,
    Pos,
    Products,
    Movements,
    Alerts,
    PurchaseOrders,
    Reports,
    Admin,
}

impl AppRoute {
    /// Toutes les routes métier dans leur ordre de navigation.
    pub const ALL: [Self; 8] = [
        Self::Dashboard,
        Self::Pos,
        Self::Products,
        Self::Movements,
        Self::Alerts,
        Self::PurchaseOrders,
        Self::Reports,
        Self::Admin,
    ];

    /// Chemin canonique de la route.
    #[must_use]
    pub const fn path(self) -> &'static str {
        match self {
            Self::Dashboard => "/",
            Self::Pos => "/pos",
            Self::Products => "/products",
            Self::Movements => "/movements",
            Self::Alerts => "/alerts",
            Self::PurchaseOrders => "/purchase-orders",
            Self::Reports => "/reports",
            Self::Admin => "/admin",
        }
    }

    /// Résout un chemin URI vers `AppRoute`.
    #[must_use]
    pub fn from_path(path: &str) -> Option<Self> {
        let trimmed = path.trim();
        match trimmed {
            "/" | "" => Some(Self::Dashboard),
            "/pos" => Some(Self::Pos),
            "/products" => Some(Self::Products),
            "/movements" => Some(Self::Movements),
            "/alerts" => Some(Self::Alerts),
            "/purchase-orders" => Some(Self::PurchaseOrders),
            "/reports" => Some(Self::Reports),
            "/admin" => Some(Self::Admin),
            _ => None,
        }
    }

    #[must_use]
    const fn nav_id(self) -> &'static str {
        match self {
            Self::Dashboard => "dashboard",
            Self::Pos => "pos",
            Self::Products => "products",
            Self::Movements => "movements",
            Self::Alerts => "alerts",
            Self::PurchaseOrders => "purchase_orders",
            Self::Reports => "reports",
            Self::Admin => "admin",
        }
    }

    #[must_use]
    const fn nav_label(self) -> &'static str {
        match self {
            Self::Dashboard => "Activité du jour",
            Self::Pos => "Caisse comptoir",
            Self::Products => "Catalogue",
            Self::Movements => "Stock & Mouvements",
            Self::Alerts => "Alertes",
            Self::PurchaseOrders => "Approvisionnements",
            Self::Reports => "Exports & Rapports",
            Self::Admin => "Audit & Admin",
        }
    }

    #[must_use]
    const fn nav_icon(self) -> IconKind {
        match self {
            Self::Dashboard => IconKind::Dashboard,
            Self::Pos => IconKind::CashRegister,
            Self::Products => IconKind::Package,
            Self::Movements => IconKind::Warehouse,
            Self::Alerts => IconKind::Bell,
            Self::PurchaseOrders => IconKind::Supplier,
            Self::Reports => IconKind::FileText,
            Self::Admin => IconKind::Shield,
        }
    }

    #[must_use]
    const fn is_mobile_primary(self) -> bool {
        matches!(
            self,
            Self::Dashboard | Self::Pos | Self::Movements | Self::Alerts
        )
    }

    #[must_use]
    const fn mobile_short_label(self) -> Option<&'static str> {
        match self {
            Self::Dashboard => Some("Accueil"),
            Self::Pos => Some("Caisse"),
            Self::Movements => Some("Stock"),
            Self::Alerts => Some("Alertes"),
            _ => None,
        }
    }
}

/// Indique si `role` est autorisé à afficher l'entrée vers `route` (`docs/design/api-coverage.md`).
#[must_use]
pub const fn is_route_allowed(role: UserRole, route: AppRoute) -> bool {
    match role {
        UserRole::Admin => true,
        UserRole::StockManager => !matches!(route, AppRoute::Admin),
        UserRole::Seller => matches!(
            route,
            AppRoute::Dashboard
                | AppRoute::Pos
                | AppRoute::Products
                | AppRoute::Movements
                | AppRoute::Alerts
        ),
    }
}

/// Construit les entrées `AppShell` strictement filtrées pour `role`.
#[must_use]
pub fn nav_entries_for_role(role: UserRole, unread_alerts: u32) -> Vec<NavEntry> {
    AppRoute::ALL
        .into_iter()
        .filter(|&route| is_route_allowed(role, route))
        .map(|route| {
            let badge = if route == AppRoute::Alerts && unread_alerts > 0 {
                Some(unread_alerts)
            } else {
                None
            };
            let mut entry = NavEntry::new(
                route.nav_id(),
                route.path(),
                route.nav_label(),
                route.nav_icon(),
            )
            .with_badge_count(badge)
            .mobile_primary(route.is_mobile_primary());
            if let Some(short) = route.mobile_short_label() {
                entry = entry.with_mobile_label(short);
            }
            entry
        })
        .collect()
}

/// Indique si sur mobile (`< 768 px`), « À traiter maintenant » passe avant « Ventes du jour » (Arbitrage 2).
#[must_use]
pub const fn should_prioritize_urgencies_on_mobile(role: UserRole) -> bool {
    matches!(role, UserRole::StockManager)
}

/// Construit la liste des dépôts sélectionnables pour `AppShell` en mode fail-closed (`RG-23`).
///
/// Retourne une liste vide si `warehouses` est vide pour signaler le blocage d'accès au stock.
#[must_use]
pub fn resolve_warehouse_choices(
    role: UserRole,
    warehouses: &[WarehouseDto],
) -> Vec<WarehouseChoice> {
    let active: Vec<&WarehouseDto> = warehouses.iter().filter(|w| w.is_active).collect();
    if active.is_empty() {
        return Vec::new();
    }

    let mut choices = Vec::with_capacity(active.len() + 1);
    if active.len() > 1 && matches!(role, UserRole::Admin | UserRole::StockManager) {
        choices.push(WarehouseChoice::new(
            "all",
            format!("Tous dépôts ({})", active.len()),
        ));
    }
    for wh in active {
        choices.push(WarehouseChoice::new(wh.id.to_string(), wh.name.clone()));
    }
    choices
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_warehouse(suffix: &str, name: &str, active: bool) -> WarehouseDto {
        let json = format!(
            r#"{{
                "id": "01930000-0000-7000-8100-0000000000{suffix}",
                "code": "DEP-{suffix}",
                "name": "{name}",
                "warehouse_type": "warehouse",
                "address": null,
                "is_active": {active}
            }}"#
        );
        serde_json::from_str(&json)
            .unwrap_or_else(|err| unreachable!("Fixture JSON WarehouseDto valide attendue : {err}"))
    }

    #[test]
    fn parses_roles_fail_closed() {
        assert_eq!(UserRole::parse("admin"), Some(UserRole::Admin));
        assert_eq!(
            UserRole::parse("stock_manager"),
            Some(UserRole::StockManager)
        );
        assert_eq!(UserRole::parse("seller"), Some(UserRole::Seller));
        assert_eq!(UserRole::parse("superadmin"), None);
        assert_eq!(UserRole::parse(""), None);
    }

    #[test]
    fn filters_navigation_strictly_for_each_role_and_caps_mobile_primary() {
        let admin_nav = nav_entries_for_role(UserRole::Admin, 2);
        assert_eq!(admin_nav.len(), 8);
        assert!(admin_nav.iter().filter(|n| n.mobile_primary).count() <= 4);
        assert_eq!(
            admin_nav
                .iter()
                .find(|n| n.id == "alerts")
                .and_then(|n| n.badge_count),
            Some(2)
        );

        let manager_nav = nav_entries_for_role(UserRole::StockManager, 0);
        assert_eq!(manager_nav.len(), 7);
        assert!(!manager_nav.iter().any(|n| n.href == "/admin"));
        assert!(manager_nav.iter().filter(|n| n.mobile_primary).count() <= 4);

        let seller_nav = nav_entries_for_role(UserRole::Seller, 1);
        assert_eq!(seller_nav.len(), 5);
        for forbidden in ["/purchase-orders", "/reports", "/admin"] {
            assert!(!seller_nav.iter().any(|n| n.href == forbidden));
        }
        assert!(seller_nav.iter().filter(|n| n.mobile_primary).count() <= 4);
    }

    #[test]
    fn mobile_urgency_priority_applies_only_to_stock_manager() {
        assert!(!should_prioritize_urgencies_on_mobile(UserRole::Admin));
        assert!(should_prioritize_urgencies_on_mobile(
            UserRole::StockManager
        ));
        assert!(!should_prioritize_urgencies_on_mobile(UserRole::Seller));
    }

    #[test]
    fn warehouse_choices_are_fail_closed_when_unassigned() {
        let empty: Vec<WarehouseDto> = Vec::new();
        assert_eq!(
            resolve_warehouse_choices(UserRole::StockManager, &empty),
            Vec::<WarehouseChoice>::new()
        );
        assert_eq!(
            resolve_warehouse_choices(UserRole::Seller, &empty),
            Vec::<WarehouseChoice>::new()
        );

        let inactive_only = vec![sample_warehouse("01", "Ancien dépôt", false)];
        assert_eq!(
            resolve_warehouse_choices(UserRole::Admin, &inactive_only),
            Vec::<WarehouseChoice>::new()
        );

        let two = vec![
            sample_warehouse("01", "Boutique Escale", true),
            sample_warehouse("02", "Dépôt Boucotte", true),
        ];
        let admin_choices = resolve_warehouse_choices(UserRole::Admin, &two);
        assert_eq!(admin_choices.len(), 3);
        assert_eq!(admin_choices[0].id, "all");

        let seller_choices = resolve_warehouse_choices(UserRole::Seller, &two);
        assert_eq!(seller_choices.len(), 2);
        assert_ne!(seller_choices[0].id, "all");
    }
}
