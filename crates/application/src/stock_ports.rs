//! Ports (traits) hexagonaux, commandes transactionnelles, pagination et outbox
//! du sous-domaine **Stock, Ventes comptoir, Transferts & Inventaires**.

use crate::auth_service::RequestContext;
use crate::error::AppError;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sunustock_domain::{
    BatchId, BatchNumber, BoxFuture, CategoryId, DiscountRate, DomainEvent, InventorySessionId,
    MovementReason, MovementType, OutputKind, PaymentMethod, ProductId, Quantity, Role,
    SignedQuantity, StockStatus, TransferId, TransferStatus, UserId, WarehouseId,
};
use sunustock_shared::{
    InventorySessionDto, SaleDto, StockLevelDto, StockMovementDto, StockMutationResponse,
    TransferDto,
};
use uuid::Uuid;

/// Taille de page par défaut pour `GET /api/v1/stock/movements`.
pub const DEFAULT_STOCK_MOVEMENTS_LIMIT: u32 = 25;

/// Plafond strict du paramètre `limit` sur `GET /api/v1/stock/movements`.
pub const MAX_STOCK_MOVEMENTS_LIMIT: u32 = 100;

/// Durée par défaut de conservation d'une clé d'idempotence (7 jours pour la sync offline PWA).
pub const IDEMPOTENCY_TTL_HOURS: i64 = 24 * 7;

/// Curseur opaque encodé en base64url pour la pagination keyset de `GET /stock/movements`
/// (`(occurred_at DESC, id DESC)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StockMovementCursor {
    pub occurred_at: DateTime<Utc>,
    pub id: Uuid,
}

impl StockMovementCursor {
    /// Construit un curseur à partir du dernier mouvement retourné.
    #[must_use]
    pub const fn from_dto(mvt: &StockMovementDto) -> Self {
        Self {
            occurred_at: mvt.occurred_at,
            id: mvt.id,
        }
    }

    /// Encode ce curseur en base64url sans padding.
    pub fn encode(&self) -> Result<String, AppError> {
        let json = serde_json::to_vec(self)
            .map_err(|err| AppError::Internal(format!("encodage curseur mouvement: {err}")))?;
        Ok(URL_SAFE_NO_PAD.encode(json))
    }

    /// Décode un curseur base64url.
    pub fn decode(raw: &str) -> Result<Self, AppError> {
        let bytes = URL_SAFE_NO_PAD
            .decode(raw.trim())
            .map_err(|_| AppError::Validation {
                field: "cursor",
                message: "curseur de pagination invalide (base64url attendu)".to_owned(),
            })?;
        serde_json::from_slice(&bytes).map_err(|_| AppError::Validation {
            field: "cursor",
            message: "curseur de pagination mouvement malformé".to_owned(),
        })
    }
}

/// Filtres validés passés à [`StockRepository::list_levels`].
#[derive(Debug, Clone)]
pub struct StockLevelFilter {
    pub product_id: Option<ProductId>,
    /// `None` = tous les dépôts (Admin/Gestionnaire), `Some(vec)` = sous-ensemble autorisé/filtré.
    pub warehouse_ids: Option<Vec<WarehouseId>>,
    /// Filtre famille ou sous-famille (inclut automatiquement les sous-catégories).
    pub category_id: Option<CategoryId>,
    pub stock_status: Option<StockStatus>,
    /// `false` pour le rôle `Seller` (masque le CUMP et la valorisation).
    pub include_cost: bool,
    pub today: NaiveDate,
}

/// Requête validée passée à [`StockRepository::list_movements`].
#[derive(Debug, Clone)]
pub struct StockMovementQuery {
    pub movement_type: Option<MovementType>,
    pub product_id: Option<ProductId>,
    pub warehouse_id: Option<WarehouseId>,
    pub user_id: Option<UserId>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub limit: u32,
    pub cursor: Option<StockMovementCursor>,
}

/// Page retournée par [`StockRepository::list_movements`].
#[derive(Debug, Clone)]
pub struct StockMovementPage {
    pub items: Vec<StockMovementDto>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// Filtres de consultation des transferts (`GET /api/v1/transfers`).
#[derive(Debug, Clone, Default)]
pub struct TransferListFilter {
    pub status: Option<TransferStatus>,
    pub warehouse_id: Option<WarehouseId>,
}

/// Ligne validée d'une vente comptoir.
#[derive(Debug, Clone)]
pub struct SaleLineCommand {
    pub product_id: ProductId,
    pub quantity: Quantity,
    pub discount: DiscountRate,
}

/// Commande atomique de vente comptoir (`POST /api/v1/stock/sales`).
#[derive(Debug, Clone)]
pub struct CreateSaleCommand {
    pub warehouse_id: WarehouseId,
    pub payment_method: PaymentMethod,
    pub lines: Vec<SaleLineCommand>,
    pub idempotency_key: Option<String>,
    /// Empreinte canonique JSON de la requête pour détecter une réutilisation conflictuelle.
    pub canonical_request_payload: String,
    pub actor_id: UserId,
    pub actor_role: Role,
    pub request_ctx: RequestContext,
    pub include_cost_warnings: bool,
    pub now: DateTime<Utc>,
}

/// Commande atomique de sortie exceptionnelle pour casse ou vol (`POST /api/v1/stock/outputs`).
#[derive(Debug, Clone)]
pub struct RecordOutputCommand {
    pub product_id: ProductId,
    pub warehouse_id: WarehouseId,
    pub batch_id: Option<BatchId>,
    pub output_kind: OutputKind,
    pub quantity: Quantity,
    pub reason_category: String,
    pub comment: String,
    pub formatted_reason: MovementReason,
    pub idempotency_key: Option<String>,
    pub canonical_request_payload: String,
    pub actor_id: UserId,
    pub request_ctx: RequestContext,
    pub now: DateTime<Utc>,
}

/// Commande atomique d'ajustement manuel (`POST /api/v1/stock/adjustments`).
#[derive(Debug, Clone)]
pub struct RecordAdjustmentCommand {
    pub product_id: ProductId,
    pub warehouse_id: WarehouseId,
    pub batch_id: Option<BatchId>,
    pub batch_number: Option<BatchNumber>,
    pub expiry_date: Option<NaiveDate>,
    pub delta: SignedQuantity,
    pub reason: MovementReason,
    pub actor_id: UserId,
    pub request_ctx: RequestContext,
    pub now: DateTime<Utc>,
}

/// Ligne validée d'un transfert inter-dépôts.
#[derive(Debug, Clone)]
pub struct TransferLineCommand {
    pub product_id: ProductId,
    pub batch_id: Option<BatchId>,
    pub quantity: Quantity,
}

/// Commande atomique de création d'un transfert (`in_transit`, `POST /api/v1/transfers`).
#[derive(Debug, Clone)]
pub struct CreateTransferCommand {
    pub source_warehouse_id: WarehouseId,
    pub destination_warehouse_id: WarehouseId,
    pub notes: Option<String>,
    pub lines: Vec<TransferLineCommand>,
    pub actor_id: UserId,
    pub request_ctx: RequestContext,
    pub now: DateTime<Utc>,
}

/// Commande atomique de réception d'un transfert (`in_transit -> received`).
#[derive(Debug, Clone)]
pub struct ReceiveTransferCommand {
    pub transfer_id: TransferId,
    pub notes: Option<String>,
    pub actor_id: UserId,
    pub request_ctx: RequestContext,
    pub now: DateTime<Utc>,
}

/// Commande atomique d'annulation d'un transfert (`in_transit -> cancelled`).
#[derive(Debug, Clone)]
pub struct CancelTransferCommand {
    pub transfer_id: TransferId,
    pub reason: MovementReason,
    pub actor_id: UserId,
    pub request_ctx: RequestContext,
    pub now: DateTime<Utc>,
}

/// Commande d'ouverture d'une session d'inventaire (`POST /api/v1/inventories`).
#[derive(Debug, Clone)]
pub struct OpenInventoryCommand {
    pub warehouse_id: WarehouseId,
    pub notes: Option<String>,
    pub actor_id: UserId,
    pub request_ctx: RequestContext,
    pub now: DateTime<Utc>,
}

/// Ligne de comptage validée pour une session d'inventaire.
#[derive(Debug, Clone)]
pub struct InventoryCountLineCommand {
    pub product_id: ProductId,
    pub batch_id: Option<BatchId>,
    pub batch_number: Option<BatchNumber>,
    pub expiry_date: Option<NaiveDate>,
    pub counted_quantity: Quantity,
    pub reason: Option<String>,
}

/// Commande d'enregistrement des comptages (`PUT /api/v1/inventories/{id}/counts`).
#[derive(Debug, Clone)]
pub struct RecordInventoryCountsCommand {
    pub session_id: InventorySessionId,
    pub lines: Vec<InventoryCountLineCommand>,
    pub actor_id: UserId,
    pub request_ctx: RequestContext,
    pub now: DateTime<Utc>,
}

/// Commande atomique de validation d'inventaire (`POST /api/v1/inventories/{id}/validate`).
#[derive(Debug, Clone)]
pub struct ValidateInventoryCommand {
    pub session_id: InventorySessionId,
    pub notes: Option<String>,
    pub actor_id: UserId,
    pub request_ctx: RequestContext,
    pub now: DateTime<Utc>,
}

/// Commande d'annulation d'une session d'inventaire (`POST /api/v1/inventories/{id}/cancel`).
#[derive(Debug, Clone)]
pub struct CancelInventoryCommand {
    pub session_id: InventorySessionId,
    pub reason: MovementReason,
    pub actor_id: UserId,
    pub request_ctx: RequestContext,
    pub now: DateTime<Utc>,
}

/// Enregistrement lu depuis le Transactional Outbox (`domain_events_outbox`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxEventRecord {
    pub id: Uuid,
    pub aggregate_type: String,
    pub aggregate_id: Uuid,
    pub event_type: String,
    pub payload: Value,
    pub occurred_at: DateTime<Utc>,
    pub published_at: Option<DateTime<Utc>>,
    pub attempts: i16,
}

/// Port de publication d'événements de domaine (implémenté en `SQLx` via Transactional Outbox
/// ou en mémoire dans les tests unitaires).
pub trait DomainEventPublisher: Send + Sync {
    fn publish(&self, events: &[DomainEvent]) -> BoxFuture<'_, Result<(), AppError>>;
}

/// Port consommateur du Transactional Outbox (utilisé par le consommateur de test au P8
/// et par le worker d'alertes au P10).
pub trait DomainEventOutboxConsumer: Send + Sync {
    /// Réclame jusqu'à `batch_size` événements non publiés (`FOR UPDATE SKIP LOCKED`)
    /// et les marque comme consommés (`published_at = now()`).
    fn claim_and_mark_published(
        &self,
        batch_size: i64,
    ) -> BoxFuture<'_, Result<Vec<OutboxEventRecord>, AppError>>;

    /// Retourne le nombre d'événements encore en attente de publication.
    fn count_pending(&self) -> BoxFuture<'_, Result<i64, AppError>>;
}

/// Port de lecture des niveaux de stock et du grand livre des mouvements.
pub trait StockRepository: Send + Sync {
    fn list_levels(
        &self,
        filter: StockLevelFilter,
    ) -> BoxFuture<'_, Result<Vec<StockLevelDto>, AppError>>;

    fn list_movements(
        &self,
        query: StockMovementQuery,
    ) -> BoxFuture<'_, Result<StockMovementPage, AppError>>;
}

/// Port de lecture des transferts inter-dépôts.
pub trait TransferRepository: Send + Sync {
    fn list(&self, filter: TransferListFilter)
    -> BoxFuture<'_, Result<Vec<TransferDto>, AppError>>;

    fn find_by_id(&self, id: TransferId) -> BoxFuture<'_, Result<Option<TransferDto>, AppError>>;
}

/// Port de lecture des sessions d'inventaire physique.
pub trait InventoryRepository: Send + Sync {
    fn find_by_id(
        &self,
        id: InventorySessionId,
    ) -> BoxFuture<'_, Result<Option<InventorySessionDto>, AppError>>;
}

/// Port **Unit of Work** transactionnel exécutant chaque mutation de stock, ses mouvements immuables,
/// son idempotence, son audit et son **Transactional Outbox** dans une **unique transaction ACID**.
pub trait StockUnitOfWork: Send + Sync {
    fn create_sale(&self, cmd: CreateSaleCommand) -> BoxFuture<'_, Result<SaleDto, AppError>>;

    fn record_output(
        &self,
        cmd: RecordOutputCommand,
    ) -> BoxFuture<'_, Result<StockMutationResponse, AppError>>;

    fn record_adjustment(
        &self,
        cmd: RecordAdjustmentCommand,
    ) -> BoxFuture<'_, Result<StockMutationResponse, AppError>>;

    fn create_transfer(
        &self,
        cmd: CreateTransferCommand,
    ) -> BoxFuture<'_, Result<TransferDto, AppError>>;

    fn receive_transfer(
        &self,
        cmd: ReceiveTransferCommand,
    ) -> BoxFuture<'_, Result<TransferDto, AppError>>;

    fn cancel_transfer(
        &self,
        cmd: CancelTransferCommand,
    ) -> BoxFuture<'_, Result<TransferDto, AppError>>;

    fn open_inventory(
        &self,
        cmd: OpenInventoryCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>>;

    fn record_inventory_counts(
        &self,
        cmd: RecordInventoryCountsCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>>;

    fn validate_inventory(
        &self,
        cmd: ValidateInventoryCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>>;

    fn cancel_inventory(
        &self,
        cmd: CancelInventoryCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn stock_movement_cursor_roundtrips_and_rejects_garbage() -> Result<(), AppError> {
        let dt = Utc
            .with_ymd_and_hms(2026, 12, 6, 10, 30, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let cur = StockMovementCursor {
            occurred_at: dt,
            id: Uuid::now_v7(),
        };
        let encoded = cur.encode()?;
        let decoded = StockMovementCursor::decode(&encoded)?;
        assert_eq!(decoded, cur);
        assert!(matches!(
            StockMovementCursor::decode("!!!not-base64!!!"),
            Err(AppError::Validation {
                field: "cursor",
                ..
            })
        ));
        Ok(())
    }
}
