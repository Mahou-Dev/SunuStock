//! Contrats DTO partagés pour le module **Audit, Traçabilité & Vérification d'intégrité** (`/api/v1/audit*`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Entrée synthétique de la piste d'audit retournée par `GET /api/v1/audit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditEntrySummaryDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8900-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = 42))]
    pub seq: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000003")
    )]
    pub actor_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "vendeur@exemple.sn"))]
    pub actor_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "Ousmane Sané"))]
    pub actor_full_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "127.0.0.1"))]
    pub actor_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "SunuStockPWA/1.0"))]
    pub user_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "7a1d32a1-2e4b-4a3c-9c9a-111111111111")
    )]
    pub correlation_id: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "sale.created"))]
    pub action: String,
    #[cfg_attr(feature = "openapi", schema(example = "sale"))]
    pub resource_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8700-000000000001")
    )]
    pub resource_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = "success"))]
    pub outcome: String,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T10:15:00Z"))]
    pub occurred_at: DateTime<Utc>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "0000000000000000000000000000000000000000000000000000000000000000")
    )]
    pub prev_hash: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "3d8e2c7f19f1c9a0d5c8b4e2a1f09876543210fedcba9876543210fedcba9876")
    )]
    pub current_hash: String,
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub hash_version: i16,
}

/// Page paginée par curseur keyset de la piste d'audit (`GET /api/v1/audit`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditListResponse {
    pub items: Vec<AuditEntrySummaryDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "ZXhhbXBsZV9hdWRpdF9jdXJzb3I"))]
    pub next_cursor: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub has_more: bool,
    #[cfg_attr(feature = "openapi", schema(example = 25))]
    pub limit: i64,
}

/// Diff lisible d'un champ modifié entre `before_state` et `after_state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditFieldDiffDto {
    /// Chemin pointé du champ (ex. `role` ou `pricing.sale_price_centimes`).
    #[cfg_attr(feature = "openapi", schema(example = "role"))]
    pub path: String,
    /// Nature du changement (`added`, `removed`, `changed`).
    #[cfg_attr(feature = "openapi", schema(example = "changed"))]
    pub kind: String,
    /// Valeur avant modification (absente pour `added`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "seller"))]
    pub before: Option<Value>,
    /// Valeur après modification (absente pour `removed`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "stock_manager"))]
    pub after: Option<Value>,
}

/// Détail complet d'une entrée d'audit (`GET /api/v1/audit/{id}`) incluant le diff avant/après.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditEntryDetailDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8900-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = 42))]
    pub seq: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000001")
    )]
    pub actor_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "admin@exemple.sn"))]
    pub actor_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "Mamadou Diatta"))]
    pub actor_full_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "127.0.0.1"))]
    pub actor_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "SunuStockPWA/1.0"))]
    pub user_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "7a1d32a1-2e4b-4a3c-9c9a-111111111111")
    )]
    pub correlation_id: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "user.role.changed"))]
    pub action: String,
    #[cfg_attr(feature = "openapi", schema(example = "user"))]
    pub resource_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000003")
    )]
    pub resource_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = "success"))]
    pub outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!({"role": "seller"})))]
    pub before_state: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!({"role": "stock_manager"})))]
    pub after_state: Option<Value>,
    /// Liste des champs modifiés, ajoutés ou supprimés entre `before_state` et `after_state`.
    pub changes: Vec<AuditFieldDiffDto>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T10:15:00Z"))]
    pub occurred_at: DateTime<Utc>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "0000000000000000000000000000000000000000000000000000000000000000")
    )]
    pub prev_hash: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "3d8e2c7f19f1c9a0d5c8b4e2a1f09876543210fedcba9876543210fedcba9876")
    )]
    pub current_hash: String,
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub hash_version: i16,
}

/// Première anomalie détectée lors d'une vérification cryptographique (`GET /api/v1/audit/verify`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditAnomalyDto {
    #[cfg_attr(feature = "openapi", schema(example = 18))]
    pub seq: i64,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8900-000000000018")
    )]
    pub id: Uuid,
    /// Type d'anomalie (`sequence_gap`, `prev_hash_mismatch`, `hash_mismatch`).
    #[cfg_attr(feature = "openapi", schema(example = "hash_mismatch"))]
    pub kind: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    )]
    pub expected: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
    )]
    pub actual: String,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T09:00:00Z"))]
    pub occurred_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(example = "sale.created"))]
    pub action: String,
}

/// Rapport de vérification d'intégrité par lots de la chaîne `audit_log` (`GET /api/v1/audit/verify`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditVerifyResponse {
    /// État global de la plage vérifiée (`ok` ou `corrupted`).
    #[cfg_attr(feature = "openapi", schema(example = "ok"))]
    pub status: String,
    /// Nombre d'entrées cryptographiquement contrôlées sur cet appel.
    #[cfg_attr(feature = "openapi", schema(example = 148))]
    pub checked_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub first_checked_seq: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 148))]
    pub last_checked_seq: Option<i64>,
    /// Séquence de reprise pour poursuivre la vérification lorsque `has_more = true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 149))]
    pub next_from_seq: Option<i64>,
    /// Indique s'il reste des entrées au-delà de la limite `max_rows` demandée.
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub has_more: bool,
    /// Durée d'exécution côté serveur en millisecondes.
    #[cfg_attr(feature = "openapi", schema(example = 12))]
    pub duration_ms: u64,
    /// Première ligne corrompue détectée (absente si `status == "ok"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_anomaly: Option<AuditAnomalyDto>,
}

/// Paramètres de requête de `GET /api/v1/audit`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct AuditListQueryParams {
    /// Filtre par identifiant UUID de l'acteur.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8000-000000000001")
    )]
    pub actor_id: Option<Uuid>,
    /// Filtre par action du catalogue typé (ex. `sale.created`, `user.role.changed`).
    #[cfg_attr(feature = "openapi", param(example = "sale.created"))]
    pub action: Option<String>,
    /// Filtre par type de ressource (ex. `user`, `product`, `purchase_order`, `sale`, `audit_log`).
    #[cfg_attr(feature = "openapi", param(example = "sale"))]
    pub resource_type: Option<String>,
    /// Filtre par identifiant UUID de la ressource ciblée.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8700-000000000001")
    )]
    pub resource_id: Option<Uuid>,
    /// Borne inférieure UTC sur `occurred_at` (ISO 8601).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-01T00:00:00Z"))]
    pub from: Option<DateTime<Utc>>,
    /// Borne supérieure UTC sur `occurred_at` (ISO 8601).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14T23:59:59Z"))]
    pub to: Option<DateTime<Utc>>,
    /// Filtre par résultat (`success` ou `failure`).
    #[cfg_attr(feature = "openapi", param(example = "success"))]
    pub outcome: Option<String>,
    /// Ordre chronologique (`desc` par défaut, ou `asc`).
    #[cfg_attr(feature = "openapi", param(example = "desc"))]
    pub order: Option<String>,
    /// Taille de page (`1..=100`, défaut `25`).
    #[cfg_attr(feature = "openapi", param(example = 25))]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    #[cfg_attr(feature = "openapi", param(example = "ZXhhbXBsZV9hdWRpdF9jdXJzb3I"))]
    pub cursor: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/audit/verify`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct AuditVerifyQueryParams {
    /// Séquence de départ (défaut `1` ; permet la reprise sur plage).
    #[cfg_attr(feature = "openapi", param(example = 1))]
    pub from_seq: Option<i64>,
    /// Séquence de fin inclusive (optionnelle).
    #[cfg_attr(feature = "openapi", param(example = 5000))]
    pub to_seq: Option<i64>,
    /// Nombre maximal d'entrées vérifiées sur cet appel (`1..=50000`, défaut `10000`).
    #[cfg_attr(feature = "openapi", param(example = 10000))]
    pub max_rows: Option<u32>,
    /// Taille de lot interne (`50..=5000`, défaut `500`).
    #[cfg_attr(feature = "openapi", param(example = 500))]
    pub batch_size: Option<u32>,
}

/// Paramètres de requête de `GET /api/v1/audit/export.csv`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct AuditExportQueryParams {
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8000-000000000001")
    )]
    pub actor_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", param(example = "sale.created"))]
    pub action: Option<String>,
    #[cfg_attr(feature = "openapi", param(example = "sale"))]
    pub resource_type: Option<String>,
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8700-000000000001")
    )]
    pub resource_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", param(example = "2026-12-01T00:00:00Z"))]
    pub from: Option<DateTime<Utc>>,
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14T23:59:59Z"))]
    pub to: Option<DateTime<Utc>>,
    #[cfg_attr(feature = "openapi", param(example = "success"))]
    pub outcome: Option<String>,
    /// Ordre chronologique (`asc` par défaut pour les exports comptables, ou `desc`).
    #[cfg_attr(feature = "openapi", param(example = "asc"))]
    pub order: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_verify_response_omits_optional_fields_when_ok() -> Result<(), serde_json::Error> {
        let resp = AuditVerifyResponse {
            status: "ok".to_owned(),
            checked_count: 42,
            first_checked_seq: Some(1),
            last_checked_seq: Some(42),
            next_from_seq: None,
            has_more: false,
            duration_ms: 4,
            first_anomaly: None,
        };
        let encoded = serde_json::to_string(&resp)?;
        assert!(!encoded.contains("first_anomaly"));
        assert!(!encoded.contains("next_from_seq"));
        let decoded: AuditVerifyResponse = serde_json::from_str(&encoded)?;
        assert_eq!(decoded, resp);
        Ok(())
    }
}
