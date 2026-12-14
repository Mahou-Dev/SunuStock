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
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14"))]
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub as_of_date: Option<NaiveDate>,
    /// Filtrer sur un dépôt précis (contrôlé par les droits `user_warehouses` pour le Gestionnaire).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Filtrer sur une catégorie précise.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8200-000000000001")
    )]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub category_id: Option<Uuid>,
}

/// Paramètres de requête de `GET /api/v1/reports/products.xlsx`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct ProductsReportQueryDto {
    /// Inclure les produits archivés (`false` par défaut).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", param(example = false))]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub include_archived: bool,
    /// Filtrer sur une catégorie précise.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8200-000000000001")
    )]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub category_id: Option<Uuid>,
    /// Filtrer les quantités/valeurs par dépôt (obligatoire dans les dépôts affectés pour un Gestionnaire).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
}

/// Paramètres de requête de `GET /api/v1/reports/stock-movements.xlsx`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct StockMovementsReportQueryDto {
    /// Date de début incluse (`YYYY-MM-DD`, `Africa/Dakar` — obligatoire, plage max 366 jours).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-01"))]
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-01"))]
    pub from: Option<NaiveDate>,
    /// Date de fin incluse (`YYYY-MM-DD`, `Africa/Dakar` — obligatoire, plage max 366 jours).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14"))]
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub to: Option<NaiveDate>,
    /// Filtrer par dépôt.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Filtrer par produit.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8400-000000000001")
    )]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Option<Uuid>,
    /// Filtrer par type de mouvement (`reception`, `sale`, `transfer_in`, `transfer_out`, `adjustment`, `breakage`, `theft`, `customer_return`).
    #[cfg_attr(feature = "openapi", param(example = "sale"))]
    #[cfg_attr(feature = "openapi", schema(example = "sale"))]
    pub movement_type: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/reports/purchase-orders.xlsx`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct PurchaseOrdersReportQueryDto {
    /// Date de début sur `created_at` (`YYYY-MM-DD`, `Africa/Dakar`).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-01"))]
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-01"))]
    pub from: Option<NaiveDate>,
    /// Date de fin incluse sur `created_at` (`YYYY-MM-DD`, `Africa/Dakar`).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14"))]
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub to: Option<NaiveDate>,
    /// Filtrer par dépôt destinataire.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Filtrer par fournisseur.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8300-000000000001")
    )]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8300-000000000001")
    )]
    pub supplier_id: Option<Uuid>,
    /// Filtrer par statut (`draft`, `validated`, `partially_received`, `received`, `settled`, `cancelled`).
    #[cfg_attr(feature = "openapi", param(example = "received"))]
    #[cfg_attr(feature = "openapi", schema(example = "received"))]
    pub status: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/reports/analytics.xlsx`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct AnalyticsReportQueryDto {
    /// Date de début (`YYYY-MM-DD`, défaut = `to - 29 jours` en `Africa/Dakar`).
    #[cfg_attr(feature = "openapi", param(example = "2026-11-15"))]
    #[cfg_attr(feature = "openapi", schema(example = "2026-11-15"))]
    pub from: Option<NaiveDate>,
    /// Date de fin (`YYYY-MM-DD`, défaut = `aujourd'hui Africa/Dakar`).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14"))]
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub to: Option<NaiveDate>,
    /// Filtrer par dépôt.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Seuil d'inactivité en jours pour l'onglet Produits dormants (défaut `30`).
    #[cfg_attr(feature = "openapi", param(example = 30))]
    #[cfg_attr(feature = "openapi", schema(example = 30))]
    pub dormant_days: Option<i64>,
    /// Fenêtre de calcul CMD en jours pour l'onglet Réapprovisionnement (défaut `30`).
    #[cfg_attr(feature = "openapi", param(example = 30))]
    #[cfg_attr(feature = "openapi", schema(example = 30))]
    pub forecast_window_days: Option<i64>,
    /// Jours de stock de sécurité pour l'onglet Réapprovisionnement (défaut `7`).
    #[cfg_attr(feature = "openapi", param(example = 7))]
    #[cfg_attr(feature = "openapi", schema(example = 7))]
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
