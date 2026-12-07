//! Contrats DTO partagés des requêtes d'exports PDF & Excel (`.xlsx`) (`SunuStock` — P12).

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Paramètres de requête de `GET /api/v1/reports/inventory.{pdf,xlsx}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct InventoryReportQueryDto {
    /// Date d'arrêté (`YYYY-MM-DD`, fuseau `Africa/Dakar`). Omis ou `aujourd'hui` = temps réel ; date future -> `422`.
    pub as_of_date: Option<NaiveDate>,
    /// Filtrer sur un dépôt précis (contrôlé par les droits `user_warehouses` pour le Gestionnaire).
    pub warehouse_id: Option<Uuid>,
    /// Filtrer sur une catégorie précise.
    pub category_id: Option<Uuid>,
}

/// Paramètres de requête de `GET /api/v1/reports/products.xlsx`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct ProductsReportQueryDto {
    /// Inclure les produits archivés (`false` par défaut).
    #[serde(default)]
    pub include_archived: bool,
    /// Filtrer sur une catégorie précise.
    pub category_id: Option<Uuid>,
    /// Filtrer les quantités/valeurs par dépôt (obligatoire dans les dépôts affectés pour un Gestionnaire).
    pub warehouse_id: Option<Uuid>,
}

/// Paramètres de requête de `GET /api/v1/reports/stock-movements.xlsx`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct StockMovementsReportQueryDto {
    /// Date de début incluse (`YYYY-MM-DD`, `Africa/Dakar` — obligatoire, plage max 366 jours).
    pub from: Option<NaiveDate>,
    /// Date de fin incluse (`YYYY-MM-DD`, `Africa/Dakar` — obligatoire, plage max 366 jours).
    pub to: Option<NaiveDate>,
    /// Filtrer par dépôt.
    pub warehouse_id: Option<Uuid>,
    /// Filtrer par produit.
    pub product_id: Option<Uuid>,
    /// Filtrer par type de mouvement (`reception`, `sale`, `transfer_in`, `transfer_out`, `adjustment`, `breakage`, `theft`, `customer_return`).
    pub movement_type: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/reports/purchase-orders.xlsx`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct PurchaseOrdersReportQueryDto {
    /// Date de début sur `created_at` (`YYYY-MM-DD`, `Africa/Dakar`).
    pub from: Option<NaiveDate>,
    /// Date de fin incluse sur `created_at` (`YYYY-MM-DD`, `Africa/Dakar`).
    pub to: Option<NaiveDate>,
    /// Filtrer par dépôt destinataire.
    pub warehouse_id: Option<Uuid>,
    /// Filtrer par fournisseur.
    pub supplier_id: Option<Uuid>,
    /// Filtrer par statut (`draft`, `validated`, `partially_received`, `received`, `settled`, `cancelled`).
    pub status: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/reports/analytics.xlsx`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct AnalyticsReportQueryDto {
    /// Date de début (`YYYY-MM-DD`, défaut = `to - 29 jours` en `Africa/Dakar`).
    pub from: Option<NaiveDate>,
    /// Date de fin (`YYYY-MM-DD`, défaut = `aujourd'hui Africa/Dakar`).
    pub to: Option<NaiveDate>,
    /// Filtrer par dépôt.
    pub warehouse_id: Option<Uuid>,
    /// Seuil d'inactivité en jours pour l'onglet Produits dormants (défaut `30`).
    pub dormant_days: Option<i64>,
    /// Fenêtre de calcul CMD en jours pour l'onglet Réapprovisionnement (défaut `30`).
    pub forecast_window_days: Option<i64>,
    /// Jours de stock de sécurité pour l'onglet Réapprovisionnement (défaut `7`).
    pub safety_days: Option<u16>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_query_dtos_roundtrip_json() -> Result<(), serde_json::Error> {
        let dto = InventoryReportQueryDto {
            as_of_date: NaiveDate::from_ymd_opt(2026, 12, 7),
            warehouse_id: Some(Uuid::nil()),
            category_id: None,
        };
        let s = serde_json::to_string(&dto)?;
        let decoded: InventoryReportQueryDto = serde_json::from_str(&s)?;
        assert_eq!(decoded, dto);
        Ok(())
    }
}
