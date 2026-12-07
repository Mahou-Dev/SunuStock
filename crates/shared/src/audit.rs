//! Contrats DTO partagés pour le module **Audit, Traçabilité & Vérification d'intégrité** (`/api/v1/audit*`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Entrée synthétique de la piste d'audit retournée par `GET /api/v1/audit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditEntrySummaryDto {
    pub id: Uuid,
    pub seq: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_full_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "sale.created"))]
    pub action: String,
    #[cfg_attr(feature = "openapi", schema(example = "sale"))]
    pub resource_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = "success"))]
    pub outcome: String,
    pub occurred_at: DateTime<Utc>,
    pub prev_hash: String,
    pub current_hash: String,
    pub hash_version: i16,
}

/// Page paginée par curseur keyset de la piste d'audit (`GET /api/v1/audit`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditListResponse {
    pub items: Vec<AuditEntrySummaryDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub has_more: bool,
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
    pub before: Option<Value>,
    /// Valeur après modification (absente pour `removed`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Value>,
}

/// Détail complet d'une entrée d'audit (`GET /api/v1/audit/{id}`) incluant le diff avant/après.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditEntryDetailDto {
    pub id: Uuid,
    pub seq: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_full_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    pub action: String,
    pub resource_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<Uuid>,
    pub outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_state: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_state: Option<Value>,
    /// Liste des champs modifiés, ajoutés ou supprimés entre `before_state` et `after_state`.
    pub changes: Vec<AuditFieldDiffDto>,
    pub occurred_at: DateTime<Utc>,
    pub prev_hash: String,
    pub current_hash: String,
    pub hash_version: i16,
}

/// Première anomalie détectée lors d'une vérification cryptographique (`GET /api/v1/audit/verify`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditAnomalyDto {
    pub seq: i64,
    pub id: Uuid,
    /// Type d'anomalie (`sequence_gap`, `prev_hash_mismatch`, `hash_mismatch`).
    #[cfg_attr(feature = "openapi", schema(example = "hash_mismatch"))]
    pub kind: String,
    pub expected: String,
    pub actual: String,
    pub occurred_at: DateTime<Utc>,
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
    pub checked_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_checked_seq: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_checked_seq: Option<i64>,
    /// Séquence de reprise pour poursuivre la vérification lorsque `has_more = true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_from_seq: Option<i64>,
    /// Indique s'il reste des entrées au-delà de la limite `max_rows` demandée.
    pub has_more: bool,
    /// Durée d'exécution côté serveur en millisecondes.
    pub duration_ms: u64,
    /// Première ligne corrompue détectée (absente si `status == "ok"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_anomaly: Option<AuditAnomalyDto>,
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
