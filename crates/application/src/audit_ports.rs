//! Ports (traits) hexagonaux, pagination keyset et requêtes du module **Audit & Non-répudiation**.

use crate::catalog_ports::SortOrder;
use crate::error::AppError;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sunustock_domain::{
    AuditAction, AuditChainRow, AuditEvent, AuditEventId, AuditOutcome, AuditResourceType,
    BoxFuture, UserId,
};
use sunustock_shared::AuditEntrySummaryDto;
use uuid::Uuid;

/// Taille de page par défaut pour `GET /api/v1/audit`.
pub const DEFAULT_AUDIT_LIMIT: u32 = 25;

/// Plafond strict de `limit` pour `GET /api/v1/audit`.
pub const MAX_AUDIT_LIMIT: u32 = 100;

/// Nombre maximal par défaut de lignes vérifiées par appel à `GET /api/v1/audit/verify`.
pub const DEFAULT_VERIFY_MAX_ROWS: u32 = 10_000;

/// Plafond absolu anti-DoS sur `max_rows` pour `GET /api/v1/audit/verify`.
pub const MAX_VERIFY_ROWS: u32 = 50_000;

/// Taille de lot par défaut pour la vérification cryptographique incrémentale.
pub const DEFAULT_VERIFY_BATCH_SIZE: u32 = 500;

/// Bornes de `batch_size` pour la vérification d'intégrité.
pub const MIN_VERIFY_BATCH_SIZE: u32 = 50;
pub const MAX_VERIFY_BATCH_SIZE: u32 = 5_000;

/// Taille de lot pour l'export CSV en streaming (empreinte mémoire O(1)).
pub const CSV_EXPORT_BATCH_SIZE: u32 = 500;

/// Curseur opaque base64url pour la pagination keyset de `audit_log` sur `(occurred_at, seq)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditCursor {
    pub occurred_at: DateTime<Utc>,
    pub seq: i64,
    pub order: SortOrder,
}

impl AuditCursor {
    /// Construit un curseur à partir de la dernière entrée retournée.
    #[must_use]
    pub const fn from_parts(occurred_at: DateTime<Utc>, seq: i64, order: SortOrder) -> Self {
        Self {
            occurred_at,
            seq,
            order,
        }
    }

    /// Encode ce curseur en base64url sans padding.
    pub fn encode(&self) -> Result<String, AppError> {
        let json = serde_json::to_vec(self)
            .map_err(|err| AppError::Internal(format!("encodage curseur audit: {err}")))?;
        Ok(URL_SAFE_NO_PAD.encode(json))
    }

    /// Décode un curseur et vérifie sa cohérence avec l'ordre chronologique demandé.
    pub fn decode(raw: &str, expected_order: SortOrder) -> Result<Self, AppError> {
        let bytes = URL_SAFE_NO_PAD
            .decode(raw.trim())
            .map_err(|_| AppError::Validation {
                field: "cursor",
                message: "curseur de pagination audit invalide (base64url attendu)".to_owned(),
            })?;
        let cursor: Self = serde_json::from_slice(&bytes).map_err(|_| AppError::Validation {
            field: "cursor",
            message: "curseur de pagination audit malformé".to_owned(),
        })?;
        if cursor.order != expected_order {
            return Err(AppError::Validation {
                field: "cursor",
                message: "le curseur ne correspond pas à l'ordre chronologique demandé".to_owned(),
            });
        }
        Ok(cursor)
    }
}

/// Requête validée de recherche paginée sur `audit_log` (`GET /api/v1/audit`).
#[derive(Debug, Clone)]
pub struct AuditListQuery {
    pub actor_id: Option<UserId>,
    pub action: Option<AuditAction>,
    pub resource_type: Option<AuditResourceType>,
    pub resource_id: Option<Uuid>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub outcome: Option<AuditOutcome>,
    pub order: SortOrder,
    pub limit: u32,
    pub cursor: Option<AuditCursor>,
}

/// Filtres validés pour l'export CSV streaming (`GET /api/v1/audit/export.csv`).
#[derive(Debug, Clone)]
pub struct AuditExportFilter {
    pub actor_id: Option<UserId>,
    pub action: Option<AuditAction>,
    pub resource_type: Option<AuditResourceType>,
    pub resource_id: Option<Uuid>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub outcome: Option<AuditOutcome>,
    pub order: SortOrder,
    /// Borne maximale de `seq` figée avant le début du stream (pour un snapshot cohérent).
    pub max_seq: Option<i64>,
}

/// Vue complète d'une entrée d'audit (jointure optionnelle sur `users` pour email/nom).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRecordView {
    pub id: AuditEventId,
    pub seq: i64,
    pub actor_id: Option<UserId>,
    pub actor_email: Option<String>,
    pub actor_full_name: Option<String>,
    pub actor_ip: Option<String>,
    pub user_agent: Option<String>,
    pub correlation_id: Option<String>,
    pub action: String,
    pub resource_type: String,
    pub resource_id: Option<Uuid>,
    pub outcome: String,
    pub before_state: Option<Value>,
    pub after_state: Option<Value>,
    pub occurred_at: DateTime<Utc>,
    pub prev_hash: String,
    pub current_hash: String,
    pub hash_version: i16,
}

/// Page retournée par `AuditQueryRepository::list`.
#[derive(Debug, Clone)]
pub struct AuditPage {
    pub items: Vec<AuditEntrySummaryDto>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// Port d'écriture autonome dans `audit_log` (réservé aux événements sans autre mutation DB,
/// tels que les tentatives de connexion sur email inconnu et l'auto-audit des consultations).
///
/// Pour toute opération métier qui modifie des tables applicatives, l'écriture d'audit passe
/// obligatoirement par la transaction de mutation (`AuditedTx` / méthodes de dépôts prenant `&AuditEvent`).
pub trait AuditLogRepository: Send + Sync {
    fn append(&self, event: AuditEvent) -> BoxFuture<'_, Result<(), AppError>>;
}

/// Port de lecture, de vérification par lots et d'export streaming sur `audit_log`.
pub trait AuditQueryRepository: Send + Sync {
    /// Liste paginée (curseur keyset) filtrable sur l'ensemble des critères métier.
    fn list(&self, query: &AuditListQuery) -> BoxFuture<'_, Result<AuditPage, AppError>>;

    /// Retourne le détail complet d'une entrée d'audit par son identifiant `UUID`.
    fn find_by_id(
        &self,
        id: AuditEventId,
    ) -> BoxFuture<'_, Result<Option<AuditRecordView>, AppError>>;

    /// Retourne la séquence maximale actuellement présente dans `audit_log` (`None` si table vide).
    fn max_seq(&self) -> BoxFuture<'_, Result<Option<i64>, AppError>>;

    /// Retourne le `current_hash` de l'entrée `seq` (ancre de reprise pour `from_seq > 1`).
    fn fetch_hash_at_seq(&self, seq: i64) -> BoxFuture<'_, Result<Option<String>, AppError>>;

    /// Lit un lot ordonné par `seq ASC` dans `[from_seq, to_seq]` (borné par `batch_size`).
    fn fetch_chain_batch(
        &self,
        from_seq: i64,
        to_seq: Option<i64>,
        batch_size: u32,
    ) -> BoxFuture<'_, Result<Vec<AuditChainRow>, AppError>>;

    /// Recalcule le hash historique v1 côté PostgreSQL pour les rares lignes pré-migration 15.
    fn recompute_v1_hash(&self, seq: i64) -> BoxFuture<'_, Result<Option<String>, AppError>>;

    /// Lit un lot paginé par curseur keyset pour le streaming CSV (`GET /api/v1/audit/export.csv`).
    fn fetch_export_batch(
        &self,
        filter: &AuditExportFilter,
        cursor: Option<&AuditCursor>,
        batch_size: u32,
    ) -> BoxFuture<'_, Result<Vec<AuditRecordView>, AppError>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn audit_cursor_roundtrips_and_enforces_matching_sort_order() -> Result<(), AppError> {
        let ts = Utc
            .with_ymd_and_hms(2026, 12, 7, 10, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let cur = AuditCursor::from_parts(ts, 42, SortOrder::Desc);
        let encoded = cur.encode()?;
        assert_eq!(AuditCursor::decode(&encoded, SortOrder::Desc)?, cur);
        assert!(AuditCursor::decode(&encoded, SortOrder::Asc).is_err());
        assert!(AuditCursor::decode("!!!bad!!!", SortOrder::Desc).is_err());
        Ok(())
    }
}
