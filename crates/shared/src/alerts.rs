//! Contrats DTO partagés du sous-domaine **Alertes & Notifications** (`/api/v1/alerts*`,
//! `/api/v1/alert-rules*`, `/api/v1/notifications*`).

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Représentation d'une alerte (`GET /api/v1/alerts`, `GET /api/v1/alerts/{id}`).
///
/// Pour le rôle **Vendeur** (amendement `AL6`), seuls les champs minimaux du bandeau caisse
/// (`id`, `alert_type`, `severity`, `status`, `product_id`, `product_name`, `warehouse_id`,
/// `warehouse_name`, `created_at`) sont renseignés — aucune donnée de coût/CUMP ni métadonnée
/// d'administration n'est exposée.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AlertDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8500-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "low_stock"))]
    pub alert_type: String,
    #[cfg_attr(feature = "openapi", schema(example = "warning"))]
    pub severity: String,
    #[cfg_attr(feature = "openapi", schema(example = "open"))]
    pub status: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "PRD-CIM-50KG"))]
    pub product_sku: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "Ciment Portland 50kg"))]
    pub product_name: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "MAG-BOUCOTTE"))]
    pub warehouse_code: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "Magasin Principal Boucotte"))]
    pub warehouse_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8510-000000000001")
    )]
    pub alert_rule_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub expiry_date: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(
            example = "low_stock:01930000-0000-7000-8400-000000000001:01930000-0000-7000-8100-000000000001"
        )
    )]
    pub deduplication_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Stock bas détecté sur Ciment Portland 50kg (8.000 <= seuil 10.000)")
    )]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub acknowledged_by: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub acknowledged_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub resolved_at: Option<DateTime<Utc>>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T08:15:00Z"))]
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T08:15:00Z"))]
    pub updated_at: Option<DateTime<Utc>>,
}

impl AlertDto {
    /// Réduit ce DTO à la vue minimale autorisée pour le rôle **Vendeur** (`AlertBannerRead`).
    #[must_use]
    pub fn into_seller_banner(self) -> Self {
        Self {
            id: self.id,
            alert_type: self.alert_type,
            severity: self.severity,
            status: self.status,
            product_id: self.product_id,
            product_sku: None,
            product_name: self.product_name,
            warehouse_id: self.warehouse_id,
            warehouse_code: None,
            warehouse_name: self.warehouse_name,
            alert_rule_id: None,
            batch_id: None,
            batch_number: None,
            expiry_date: None,
            deduplication_key: None,
            message: None,
            acknowledged_by: None,
            acknowledged_at: None,
            resolved_at: None,
            created_at: self.created_at,
            updated_at: None,
        }
    }
}

/// Page paginée par curseur keyset d'alertes (`GET /api/v1/alerts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AlertListResponse {
    pub items: Vec<AlertDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "ZXhhbXBsZV9hbGVydF9jdXJzb3I"))]
    pub next_cursor: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub has_more: bool,
    #[cfg_attr(feature = "openapi", schema(example = 25))]
    pub limit: i64,
}

/// Représentation d'une règle d'alerte configurée (`GET /api/v1/alert-rules`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AlertRuleDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8510-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "low_stock"))]
    pub rule_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub category_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 10000))]
    pub min_threshold_millis: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 30))]
    pub expiry_warning_days: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 7))]
    pub expiry_critical_days: Option<u16>,
    #[cfg_attr(feature = "openapi", schema(example = json!(["email", "sms", "in_app"])))]
    pub channels: Vec<String>,
    #[cfg_attr(feature = "openapi", schema(example = json!(["admin", "stock_manager"])))]
    pub recipient_roles: Vec<String>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = json!(["01930000-0000-7000-8000-000000000001"]))
    )]
    pub recipient_user_ids: Vec<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub is_active: bool,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-01T08:00:00Z"))]
    pub created_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-01T08:00:00Z"))]
    pub updated_at: DateTime<Utc>,
}

/// Liste des règles d'alertes (`GET /api/v1/alert-rules`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AlertRuleListResponse {
    pub items: Vec<AlertRuleDto>,
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub total: usize,
}

/// Requête de création d'une règle d'alerte (`POST /api/v1/alert-rules`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreateAlertRuleRequest {
    /// Type de règle (`low_stock` ou `expiry`).
    #[cfg_attr(feature = "openapi", schema(example = "low_stock"))]
    pub rule_type: String,
    /// Produit ciblé (mutuellement exclusif avec `category_id`).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Option<Uuid>,
    /// Catégorie ciblée (mutuellement exclusif avec `product_id`).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub category_id: Option<Uuid>,
    /// Dépôt ciblé (`null` = tous les dépôts).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Seuil minimum en millièmes (`>= 0`, obligatoire si `rule_type == "low_stock"`).
    /// Note : un seuil à `0` désactive l'alerte de stock bas/rupture sur la cible.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 10000))]
    pub min_threshold_millis: Option<i64>,
    /// Fenêtre d'avertissement de péremption en jours (défaut `30` si `rule_type == "expiry"`).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 30))]
    pub expiry_warning_days: Option<u16>,
    /// Fenêtre critique de péremption en jours (défaut `7` si `rule_type == "expiry"`).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 7))]
    pub expiry_critical_days: Option<u16>,
    /// Canaux activés (`email`, `sms`, `in_app`).
    #[cfg_attr(feature = "openapi", schema(example = json!(["email", "sms", "in_app"])))]
    pub channels: Vec<String>,
    /// Rôles destinataires habilités (`admin`, `stock_manager` — jamais `seller`).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = json!(["admin", "stock_manager"])))]
    pub recipient_roles: Vec<String>,
    /// Identifiants d'utilisateurs actifs habilités (`admin` ou `stock_manager`) validés en base.
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = json!(["01930000-0000-7000-8000-000000000001"]))
    )]
    pub recipient_user_ids: Vec<Uuid>,
    /// Active immédiatement la règle (défaut `true`).
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub is_active: bool,
}

/// Requête de mise à jour partielle d'une règle d'alerte (`PATCH /api/v1/alert-rules/{id}`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UpdateAlertRuleRequest {
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 15000))]
    pub min_threshold_millis: Option<i64>,
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 30))]
    pub expiry_warning_days: Option<u16>,
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 7))]
    pub expiry_critical_days: Option<u16>,
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = json!(["email", "in_app"])))]
    pub channels: Option<Vec<String>>,
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = json!(["admin"])))]
    pub recipient_roles: Option<Vec<String>>,
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = json!(["01930000-0000-7000-8000-000000000001"]))
    )]
    pub recipient_user_ids: Option<Vec<Uuid>>,
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub is_active: Option<bool>,
}

/// Entrée de la file d'envoi de notifications persistée (`GET /api/v1/notifications` — Admin).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NotificationOutboxDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8520-000000000001")
    )]
    pub id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8500-000000000001")
    )]
    pub alert_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = "email"))]
    pub channel: String,
    #[cfg_attr(feature = "openapi", schema(example = "gestionnaire@exemple.sn"))]
    pub recipient: String,
    #[cfg_attr(feature = "openapi", schema(example = "sent"))]
    pub status: String,
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub attempts: i16,
    #[cfg_attr(feature = "openapi", schema(example = 5))]
    pub max_attempts: i16,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T08:16:00Z"))]
    pub next_retry_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub last_error: Option<String>,
    /// Indique qu'un plafond journalier SMS a été dépassé (bascule vers `email` / `in_app`).
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub quota_exceeded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub fallback_channel: Option<String>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = json!(["01930000-0000-7000-8500-000000000001"]))
    )]
    pub digest_alert_ids: Vec<Uuid>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = json!({"subject": "Alerte stock bas — Ciment Portland 50kg"}))
    )]
    pub payload: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T08:15:05Z"))]
    pub sent_at: Option<DateTime<Utc>>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T08:15:00Z"))]
    pub created_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T08:15:05Z"))]
    pub updated_at: DateTime<Utc>,
}

/// Page paginée de notifications (`GET /api/v1/notifications`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NotificationListResponse {
    pub items: Vec<NotificationOutboxDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "ZXhhbXBsZV9ub3RpZl9jdXJzb3I"))]
    pub next_cursor: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub has_more: bool,
    #[cfg_attr(feature = "openapi", schema(example = 25))]
    pub limit: i64,
}

/// Paramètres de requête de `GET /api/v1/alerts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct AlertListQueryParams {
    /// Filtre par statut (`open`, `acknowledged`, `resolved`).
    #[cfg_attr(feature = "openapi", param(example = "open"))]
    pub status: Option<String>,
    /// Filtre par type (`low_stock`, `out_of_stock`, `expiry_j30`, `expiry_j7`, `expired`).
    #[cfg_attr(feature = "openapi", param(example = "low_stock"))]
    pub alert_type: Option<String>,
    /// Filtre par identifiant UUID de produit.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Option<Uuid>,
    /// Filtre par identifiant UUID de dépôt (cloisonné aux dépôts affectés pour un Vendeur).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Taille de page (`1..=100`, défaut `25`).
    #[cfg_attr(feature = "openapi", param(example = 25))]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    #[cfg_attr(feature = "openapi", param(example = "ZXhhbXBsZV9hbGVydF9jdXJzb3I"))]
    pub cursor: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/notifications`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct NotificationListQueryParams {
    /// Filtre par statut (`pending`, `processing`, `sent`, `failed`).
    #[cfg_attr(feature = "openapi", param(example = "failed"))]
    pub status: Option<String>,
    /// Filtre par canal (`email`, `sms`, `in_app`).
    #[cfg_attr(feature = "openapi", param(example = "sms"))]
    pub channel: Option<String>,
    /// Filtre par identifiant UUID d'alerte source.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8500-000000000001")
    )]
    pub alert_id: Option<Uuid>,
    /// Taille de page (`1..=100`, défaut `25`).
    #[cfg_attr(feature = "openapi", param(example = 25))]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    #[cfg_attr(feature = "openapi", param(example = "ZXhhbXBsZV9ub3RpZl9jdXJzb3I"))]
    pub cursor: Option<String>,
}

const fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seller_banner_dto_strips_admin_metadata_and_has_zero_cost_fields()
    -> Result<(), serde_json::Error> {
        let now = Utc::now();
        let sample_id = |suffix: &str| {
            Uuid::parse_str(&format!("01930000-0000-7000-8500-{suffix}"))
                .unwrap_or_else(|_| Uuid::nil())
        };
        let full = AlertDto {
            id: sample_id("000000000001"),
            alert_type: "low_stock".to_owned(),
            severity: "warning".to_owned(),
            status: "open".to_owned(),
            product_id: sample_id("000000000002"),
            product_sku: Some("CIM-50".to_owned()),
            product_name: "Ciment 50kg".to_owned(),
            warehouse_id: sample_id("000000000003"),
            warehouse_code: Some("MAG-BOUCOTTE".to_owned()),
            warehouse_name: "Magasin Boucotte".to_owned(),
            alert_rule_id: Some(sample_id("000000000004")),
            batch_id: Some(sample_id("000000000005")),
            batch_number: Some("LOT-1".to_owned()),
            expiry_date: None,
            deduplication_key: Some("low_stock:x:y".to_owned()),
            message: Some("Message interne".to_owned()),
            acknowledged_by: Some(sample_id("000000000006")),
            acknowledged_at: Some(now),
            resolved_at: None,
            created_at: now,
            updated_at: Some(now),
        };
        let banner = full.into_seller_banner();
        let raw = serde_json::to_string(&banner)?;
        assert!(raw.contains("\"alert_type\":\"low_stock\""));
        assert!(raw.contains("\"product_name\":\"Ciment 50kg\""));
        assert!(raw.contains("\"warehouse_name\":\"Magasin Boucotte\""));
        assert!(raw.contains("\"severity\":\"warning\""));
        for forbidden in [
            "alert_rule_id",
            "deduplication_key",
            "acknowledged_by",
            "message",
            "batch_id",
            "cost",
            "cump",
            "price",
        ] {
            assert!(
                !raw.contains(forbidden),
                "champ interdit présent: {forbidden}"
            );
        }
        Ok(())
    }
}
