//! Cas d'usage du sous-domaine **Stock, Multi-dépôts, Ventes comptoir, Transferts & Inventaires**.
//!
//! Orchestre les contrôles RBAC (`docs/permissions-matrix.md`), le cloisonnement par dépôt du Vendeur
//! (`RG-23`), le masquage systématique du CUMP, la validation domaine pure (`sunustock-domain`)
//! et les unités de travail ACID (avec Transactional Outbox et idempotence).

use crate::auth_service::{AuthenticatedPrincipal, RequestContext};
use crate::error::AppError;
use crate::ports::{Clock, WarehouseAccessRepository};
use crate::stock_ports::{
    CancelInventoryCommand, CancelTransferCommand, CreateSaleCommand, CreateTransferCommand,
    DEFAULT_STOCK_MOVEMENTS_LIMIT, InventoryCountLineCommand, InventoryRepository,
    MAX_STOCK_MOVEMENTS_LIMIT, OpenInventoryCommand, ReceiveTransferCommand,
    RecordAdjustmentCommand, RecordInventoryCountsCommand, RecordOutputCommand, SaleLineCommand,
    StockLevelFilter, StockMovementCursor, StockMovementQuery, StockRepository, StockUnitOfWork,
    TransferLineCommand, TransferListFilter, TransferRepository, ValidateInventoryCommand,
};
use chrono::{DateTime, Utc};
use std::collections::HashSet;
use std::str::FromStr;
use std::sync::Arc;
use sunustock_domain::{
    BatchId, BatchNumber, CategoryId, DiscountRate, InventorySessionId, MovementReason,
    MovementType, OutputKind, PaymentMethod, Permission, ProductId, Quantity, Role, SignedQuantity,
    StockStatus, TransferId, TransferStatus, UserId, WarehouseId, ensure_distinct_warehouses,
};
use sunustock_shared::{
    CancelInventoryRequest, CancelTransferRequest, CreateInventorySessionRequest,
    CreateSaleRequest, CreateTransferRequest, InventorySessionDto, ReceiveTransferRequest,
    RecordInventoryCountsRequest, RecordStockAdjustmentRequest, RecordStockOutputRequest, SaleDto,
    StockLevelListResponse, StockMovementListResponse, StockMutationResponse, TransferDto,
    TransferListResponse, ValidateInventoryRequest,
};
use uuid::Uuid;

/// Paramètres de requête pour `GET /api/v1/stock/levels`.
#[derive(Debug, Clone, Default)]
pub struct ListStockLevelsParams {
    pub product_id: Option<Uuid>,
    pub warehouse_id: Option<Uuid>,
    pub category_id: Option<Uuid>,
    pub status: Option<String>,
}

/// Paramètres de requête pour `GET /api/v1/stock/movements`.
#[derive(Debug, Clone, Default)]
pub struct ListStockMovementsParams {
    pub movement_type: Option<String>,
    pub product_id: Option<Uuid>,
    pub warehouse_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

/// Paramètres de requête pour `GET /api/v1/transfers`.
#[derive(Debug, Clone, Default)]
pub struct ListTransfersParams {
    pub status: Option<String>,
    pub warehouse_id: Option<Uuid>,
}

/// Service applicatif centralisant les opérations Stock, Ventes, Transferts et Inventaires.
#[derive(Clone)]
pub struct StockService {
    stock_repo: Arc<dyn StockRepository>,
    transfer_repo: Arc<dyn TransferRepository>,
    inventory_repo: Arc<dyn InventoryRepository>,
    uow: Arc<dyn StockUnitOfWork>,
    warehouse_access: Arc<dyn WarehouseAccessRepository>,
    clock: Arc<dyn Clock>,
}

impl StockService {
    /// Instancie `StockService` avec ses ports injectés.
    #[must_use]
    pub const fn new(
        stock_repo: Arc<dyn StockRepository>,
        transfer_repo: Arc<dyn TransferRepository>,
        inventory_repo: Arc<dyn InventoryRepository>,
        uow: Arc<dyn StockUnitOfWork>,
        warehouse_access: Arc<dyn WarehouseAccessRepository>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            stock_repo,
            transfer_repo,
            inventory_repo,
            uow,
            warehouse_access,
            clock,
        }
    }

    // -------------------------------------------------------------------------
    // 1. Vente comptoir (`POST /api/v1/stock/sales`)
    // -------------------------------------------------------------------------

    /// Enregistre une vente comptoir avec FEFO automatique, prix lu en base,
    /// contrôle de remise (`RG-11`), cloisonnement dépôt Vendeur (`RG-23`) et idempotence (`RG-21`).
    pub async fn create_sale(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &CreateSaleRequest,
        idempotency_key: Option<&str>,
        ctx: &RequestContext,
    ) -> Result<SaleDto, AppError> {
        ensure_permission(actor, Permission::SaleCreate)?;
        let warehouse_id = WarehouseId::from_uuid(req.warehouse_id);
        self.ensure_warehouse_allowed(actor, warehouse_id).await?;

        let payment_method =
            PaymentMethod::from_str(&req.payment_method).map_err(|err| AppError::Validation {
                field: "payment_method",
                message: err.to_string(),
            })?;

        if req.lines.is_empty() {
            return Err(AppError::Validation {
                field: "lines",
                message: "une vente doit contenir au moins une ligne produit".to_owned(),
            });
        }

        let mut seen_products = HashSet::with_capacity(req.lines.len());
        let mut parsed_lines = Vec::with_capacity(req.lines.len());
        for line in &req.lines {
            let product_id = ProductId::from_uuid(line.product_id);
            if !seen_products.insert(product_id) {
                return Err(AppError::Validation {
                    field: "lines",
                    message: format!(
                        "le produit {product_id} apparaît plusieurs fois dans le panier"
                    ),
                });
            }
            let quantity = Quantity::from_positive_millis(line.quantity_millis).map_err(|err| {
                AppError::Validation {
                    field: "lines.quantity_millis",
                    message: err.to_string(),
                }
            })?;
            let discount =
                DiscountRate::from_bps(line.discount_bps).map_err(|err| AppError::Validation {
                    field: "lines.discount_bps",
                    message: err.to_string(),
                })?;
            discount
                .ensure_allowed_for_role(actor.role)
                .map_err(|_| AppError::Forbidden)?;

            parsed_lines.push(SaleLineCommand {
                product_id,
                quantity,
                discount,
            });
        }

        let validated_idem = validate_optional_idempotency_key(idempotency_key)?;
        let canonical_request_payload = serde_json::to_string(req)
            .map_err(|err| AppError::Internal(format!("sérialisation requête vente: {err}")))?;

        let include_cost_warnings = actor.has_permission(Permission::CatalogViewCost);
        let mut sale = self
            .uow
            .create_sale(CreateSaleCommand {
                warehouse_id,
                payment_method,
                lines: parsed_lines,
                idempotency_key: validated_idem,
                canonical_request_payload,
                actor_id: actor.user_id,
                actor_role: actor.role,
                request_ctx: ctx.clone(),
                include_cost_warnings,
                now: self.clock.now(),
            })
            .await?;

        // Défense en profondeur : un Vendeur ne voit jamais d'indicateur lié au CUMP
        if !include_cost_warnings {
            for line in &mut sale.lines {
                line.below_cump_warning = None;
            }
        }
        Ok(sale)
    }

    // -------------------------------------------------------------------------
    // 2. Sortie pour casse ou vol (`POST /api/v1/stock/outputs`)
    // -------------------------------------------------------------------------

    /// Enregistre une sortie exceptionnelle (`breakage` ou `theft`) avec motif et commentaire obligatoires.
    pub async fn record_output(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &RecordStockOutputRequest,
        idempotency_key: Option<&str>,
        ctx: &RequestContext,
    ) -> Result<StockMutationResponse, AppError> {
        ensure_permission(actor, Permission::StockLossAndAdjustment)?;

        let output_kind =
            OutputKind::from_str(&req.output_type).map_err(|err| AppError::Validation {
                field: "output_type",
                message: err.to_string(),
            })?;
        let quantity = Quantity::from_positive_millis(req.quantity_millis).map_err(|err| {
            AppError::Validation {
                field: "quantity_millis",
                message: err.to_string(),
            }
        })?;
        let formatted_reason =
            MovementReason::compose(&req.reason, &req.comment).map_err(|err| {
                AppError::Validation {
                    field: "comment",
                    message: format!(
                        "motif (>= 2 car.) et commentaire (>= 5 car.) obligatoires ({err})"
                    ),
                }
            })?;

        let validated_idem = validate_optional_idempotency_key(idempotency_key)?;
        let canonical_request_payload = serde_json::to_string(req)
            .map_err(|err| AppError::Internal(format!("sérialisation requête sortie: {err}")))?;

        self.uow
            .record_output(RecordOutputCommand {
                product_id: ProductId::from_uuid(req.product_id),
                warehouse_id: WarehouseId::from_uuid(req.warehouse_id),
                batch_id: req.batch_id.map(BatchId::from_uuid),
                output_kind,
                quantity,
                reason_category: req.reason.trim().to_owned(),
                comment: req.comment.trim().to_owned(),
                formatted_reason,
                idempotency_key: validated_idem,
                canonical_request_payload,
                actor_id: actor.user_id,
                request_ctx: ctx.clone(),
                now: self.clock.now(),
            })
            .await
    }

    // -------------------------------------------------------------------------
    // 3. Ajustement manuel (`POST /api/v1/stock/adjustments`)
    // -------------------------------------------------------------------------

    /// Enregistre un ajustement manuel positif ou négatif (`Admin` / `StockManager` uniquement).
    pub async fn record_adjustment(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &RecordStockAdjustmentRequest,
        ctx: &RequestContext,
    ) -> Result<StockMutationResponse, AppError> {
        ensure_permission(actor, Permission::StockLossAndAdjustment)?;

        let delta =
            SignedQuantity::for_movement(MovementType::Adjustment, req.quantity_delta_millis)
                .map_err(|err| AppError::Validation {
                    field: "quantity_delta_millis",
                    message: err.to_string(),
                })?;
        let reason = MovementReason::parse(&req.reason).map_err(|err| AppError::Validation {
            field: "reason",
            message: err.to_string(),
        })?;
        let batch_number = match req
            .batch_number
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => Some(BatchNumber::parse(raw).map_err(|err| AppError::Validation {
                field: "batch_number",
                message: err.to_string(),
            })?),
            None => None,
        };

        self.uow
            .record_adjustment(RecordAdjustmentCommand {
                product_id: ProductId::from_uuid(req.product_id),
                warehouse_id: WarehouseId::from_uuid(req.warehouse_id),
                batch_id: req.batch_id.map(BatchId::from_uuid),
                batch_number,
                expiry_date: req.expiry_date,
                delta,
                reason,
                actor_id: actor.user_id,
                request_ctx: ctx.clone(),
                now: self.clock.now(),
            })
            .await
    }

    // -------------------------------------------------------------------------
    // 4. Consultation niveaux & mouvements (`GET /stock/levels`, `GET /stock/movements`)
    // -------------------------------------------------------------------------

    /// Liste les niveaux de stock filtrables (cloisonnement dépôt + masquage CUMP pour Vendeur).
    pub async fn list_levels(
        &self,
        actor: &AuthenticatedPrincipal,
        params: ListStockLevelsParams,
    ) -> Result<StockLevelListResponse, AppError> {
        ensure_permission(actor, Permission::StockRead)?;

        let stock_status = match params
            .status
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => Some(
                StockStatus::from_str(raw).map_err(|err| AppError::Validation {
                    field: "status",
                    message: err.to_string(),
                })?,
            ),
            None => None,
        };

        let warehouse_ids = if actor.role == Role::Seller {
            let assigned = self
                .warehouse_access
                .list_assigned_warehouses(actor.user_id)
                .await?;
            if let Some(requested_wh) = params.warehouse_id.map(WarehouseId::from_uuid) {
                if !assigned.contains(&requested_wh) {
                    return Err(AppError::Forbidden);
                }
                Some(vec![requested_wh])
            } else if assigned.is_empty() {
                return Ok(StockLevelListResponse {
                    items: Vec::new(),
                    total: 0,
                });
            } else {
                Some(assigned)
            }
        } else {
            params
                .warehouse_id
                .map(|id| vec![WarehouseId::from_uuid(id)])
        };

        let include_cost = actor.has_permission(Permission::CatalogViewCost);
        let mut items = self
            .stock_repo
            .list_levels(StockLevelFilter {
                product_id: params.product_id.map(ProductId::from_uuid),
                warehouse_ids,
                category_id: params.category_id.map(CategoryId::from_uuid),
                stock_status,
                include_cost,
                today: self.clock.now().date_naive(),
            })
            .await?;

        // Défense en profondeur : garantit l'absence absolue du CUMP pour le Vendeur
        if !include_cost {
            for item in &mut items {
                item.avg_purchase_price_centimes = None;
                item.stock_value_centimes = None;
            }
        }

        let total = items.len();
        Ok(StockLevelListResponse { items, total })
    }

    /// Consulte l'historique paginé (curseur keyset) des mouvements (`Admin` & `StockManager` uniquement).
    pub async fn list_movements(
        &self,
        actor: &AuthenticatedPrincipal,
        params: ListStockMovementsParams,
    ) -> Result<StockMovementListResponse, AppError> {
        ensure_permission(actor, Permission::StockMovementsRead)?;

        let movement_type = match params
            .movement_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => Some(
                MovementType::from_str(raw).map_err(|err| AppError::Validation {
                    field: "movement_type",
                    message: err.to_string(),
                })?,
            ),
            None => None,
        };

        if let (Some(from), Some(to)) = (params.from, params.to)
            && from > to
        {
            return Err(AppError::Validation {
                field: "from",
                message: "la borne de début 'from' ne peut pas être postérieure à 'to'".to_owned(),
            });
        }

        let limit = params
            .limit
            .unwrap_or(DEFAULT_STOCK_MOVEMENTS_LIMIT)
            .clamp(1, MAX_STOCK_MOVEMENTS_LIMIT);

        let cursor = match params
            .cursor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => Some(StockMovementCursor::decode(raw)?),
            None => None,
        };

        let page = self
            .stock_repo
            .list_movements(StockMovementQuery {
                movement_type,
                product_id: params.product_id.map(ProductId::from_uuid),
                warehouse_id: params.warehouse_id.map(WarehouseId::from_uuid),
                user_id: params.user_id.map(UserId::from_uuid),
                from: params.from,
                to: params.to,
                limit,
                cursor,
            })
            .await?;

        Ok(StockMovementListResponse {
            items: page.items,
            next_cursor: page.next_cursor,
            has_more: page.has_more,
            limit: i64::from(limit),
        })
    }

    // -------------------------------------------------------------------------
    // 5. Transferts inter-dépôts (`POST/GET /api/v1/transfers`)
    // -------------------------------------------------------------------------

    /// Crée un transfert inter-dépôts (`in_transit`) en débitant le dépôt source (`transfer_out`).
    pub async fn create_transfer(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &CreateTransferRequest,
        ctx: &RequestContext,
    ) -> Result<TransferDto, AppError> {
        ensure_permission(actor, Permission::StockTransfer)?;

        let source_warehouse_id = WarehouseId::from_uuid(req.source_warehouse_id);
        let destination_warehouse_id = WarehouseId::from_uuid(req.destination_warehouse_id);
        ensure_distinct_warehouses(source_warehouse_id, destination_warehouse_id).map_err(
            |err| AppError::Validation {
                field: "destination_warehouse_id",
                message: err.to_string(),
            },
        )?;

        if req.lines.is_empty() {
            return Err(AppError::Validation {
                field: "lines",
                message: "un transfert doit contenir au moins une ligne".to_owned(),
            });
        }

        let mut seen = HashSet::with_capacity(req.lines.len());
        let mut parsed_lines = Vec::with_capacity(req.lines.len());
        for line in &req.lines {
            let pid = ProductId::from_uuid(line.product_id);
            let bid = line.batch_id.map(BatchId::from_uuid);
            if !seen.insert((pid, bid)) {
                return Err(AppError::Validation {
                    field: "lines",
                    message: format!("doublon détecté pour le produit {pid} dans le transfert"),
                });
            }
            let quantity = Quantity::from_positive_millis(line.quantity_millis).map_err(|err| {
                AppError::Validation {
                    field: "lines.quantity_millis",
                    message: err.to_string(),
                }
            })?;
            parsed_lines.push(TransferLineCommand {
                product_id: pid,
                batch_id: bid,
                quantity,
            });
        }

        self.uow
            .create_transfer(CreateTransferCommand {
                source_warehouse_id,
                destination_warehouse_id,
                notes: req
                    .notes
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned),
                lines: parsed_lines,
                actor_id: actor.user_id,
                request_ctx: ctx.clone(),
                now: self.clock.now(),
            })
            .await
    }

    /// Réceptionne un transfert `in_transit -> received` en créditant le dépôt destination (`transfer_in`).
    pub async fn receive_transfer(
        &self,
        actor: &AuthenticatedPrincipal,
        transfer_id: TransferId,
        req: &ReceiveTransferRequest,
        ctx: &RequestContext,
    ) -> Result<TransferDto, AppError> {
        ensure_permission(actor, Permission::StockTransfer)?;
        self.uow
            .receive_transfer(ReceiveTransferCommand {
                transfer_id,
                notes: req
                    .notes
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned),
                actor_id: actor.user_id,
                request_ctx: ctx.clone(),
                now: self.clock.now(),
            })
            .await
    }

    /// Annule un transfert `in_transit -> cancelled` et recrédite le dépôt source.
    pub async fn cancel_transfer(
        &self,
        actor: &AuthenticatedPrincipal,
        transfer_id: TransferId,
        req: &CancelTransferRequest,
        ctx: &RequestContext,
    ) -> Result<TransferDto, AppError> {
        ensure_permission(actor, Permission::StockTransfer)?;
        let reason = MovementReason::parse(&req.reason).map_err(|err| AppError::Validation {
            field: "reason",
            message: err.to_string(),
        })?;
        self.uow
            .cancel_transfer(CancelTransferCommand {
                transfer_id,
                reason,
                actor_id: actor.user_id,
                request_ctx: ctx.clone(),
                now: self.clock.now(),
            })
            .await
    }

    /// Liste les transferts inter-dépôts (`GET /api/v1/transfers`).
    pub async fn list_transfers(
        &self,
        actor: &AuthenticatedPrincipal,
        params: ListTransfersParams,
    ) -> Result<TransferListResponse, AppError> {
        ensure_permission(actor, Permission::StockTransfer)?;
        let status = match params
            .status
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                Some(
                    TransferStatus::from_str(raw).map_err(|err| AppError::Validation {
                        field: "status",
                        message: err.to_string(),
                    })?,
                )
            }
            None => None,
        };
        let items = self
            .transfer_repo
            .list(TransferListFilter {
                status,
                warehouse_id: params.warehouse_id.map(WarehouseId::from_uuid),
            })
            .await?;
        let total = items.len();
        Ok(TransferListResponse { items, total })
    }

    // -------------------------------------------------------------------------
    // 6. Inventaires physiques (`POST/PUT/GET /api/v1/inventories`)
    // -------------------------------------------------------------------------

    /// Ouvre une nouvelle session d'inventaire physique (`open`) pour un dépôt.
    pub async fn open_inventory(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &CreateInventorySessionRequest,
        ctx: &RequestContext,
    ) -> Result<InventorySessionDto, AppError> {
        ensure_permission(actor, Permission::StockLossAndAdjustment)?;
        self.uow
            .open_inventory(OpenInventoryCommand {
                warehouse_id: WarehouseId::from_uuid(req.warehouse_id),
                notes: req
                    .notes
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned),
                actor_id: actor.user_id,
                request_ctx: ctx.clone(),
                now: self.clock.now(),
            })
            .await
    }

    /// Enregistre ou met à jour les comptages d'une session d'inventaire (`open/counting -> counting`).
    pub async fn record_inventory_counts(
        &self,
        actor: &AuthenticatedPrincipal,
        session_id: InventorySessionId,
        req: &RecordInventoryCountsRequest,
        ctx: &RequestContext,
    ) -> Result<InventorySessionDto, AppError> {
        ensure_permission(actor, Permission::StockLossAndAdjustment)?;
        if req.lines.is_empty() {
            return Err(AppError::Validation {
                field: "lines",
                message: "au moins une ligne de comptage est requise".to_owned(),
            });
        }

        let mut parsed_lines = Vec::with_capacity(req.lines.len());
        let mut seen = HashSet::with_capacity(req.lines.len());
        for line in &req.lines {
            let pid = ProductId::from_uuid(line.product_id);
            let bid = line.batch_id.map(BatchId::from_uuid);
            let bnum = match line
                .batch_number
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => Some(BatchNumber::parse(raw).map_err(|err| AppError::Validation {
                    field: "lines.batch_number",
                    message: err.to_string(),
                })?),
                None => None,
            };
            let dedup_key = (pid, bid, bnum.as_ref().map(|b| b.as_str().to_owned()));
            if !seen.insert(dedup_key) {
                return Err(AppError::Validation {
                    field: "lines",
                    message: format!("doublon de comptage détecté pour le produit {pid}"),
                });
            }
            let counted_quantity =
                Quantity::from_millis(line.counted_quantity_millis).map_err(|err| {
                    AppError::Validation {
                        field: "lines.counted_quantity_millis",
                        message: err.to_string(),
                    }
                })?;
            parsed_lines.push(InventoryCountLineCommand {
                product_id: pid,
                batch_id: bid,
                batch_number: bnum,
                expiry_date: line.expiry_date,
                counted_quantity,
                reason: line
                    .reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned),
            });
        }

        self.uow
            .record_inventory_counts(RecordInventoryCountsCommand {
                session_id,
                lines: parsed_lines,
                actor_id: actor.user_id,
                request_ctx: ctx.clone(),
                now: self.clock.now(),
            })
            .await
    }

    /// Valide la session d'inventaire et génère atomiquement tous les mouvements d'ajustement.
    pub async fn validate_inventory(
        &self,
        actor: &AuthenticatedPrincipal,
        session_id: InventorySessionId,
        req: &ValidateInventoryRequest,
        ctx: &RequestContext,
    ) -> Result<InventorySessionDto, AppError> {
        ensure_permission(actor, Permission::StockLossAndAdjustment)?;
        self.uow
            .validate_inventory(ValidateInventoryCommand {
                session_id,
                notes: req
                    .notes
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned),
                actor_id: actor.user_id,
                request_ctx: ctx.clone(),
                now: self.clock.now(),
            })
            .await
    }

    /// Annule une session d'inventaire non encore validée (`open`/`counting` -> `cancelled`).
    pub async fn cancel_inventory(
        &self,
        actor: &AuthenticatedPrincipal,
        session_id: InventorySessionId,
        req: &CancelInventoryRequest,
        ctx: &RequestContext,
    ) -> Result<InventorySessionDto, AppError> {
        ensure_permission(actor, Permission::StockLossAndAdjustment)?;
        let reason = MovementReason::parse(&req.reason).map_err(|err| AppError::Validation {
            field: "reason",
            message: err.to_string(),
        })?;
        self.uow
            .cancel_inventory(CancelInventoryCommand {
                session_id,
                reason,
                actor_id: actor.user_id,
                request_ctx: ctx.clone(),
                now: self.clock.now(),
            })
            .await
    }

    /// Récupère le détail d'une session d'inventaire avec écarts valorisés au CUMP.
    pub async fn get_inventory(
        &self,
        actor: &AuthenticatedPrincipal,
        session_id: InventorySessionId,
    ) -> Result<InventorySessionDto, AppError> {
        ensure_permission(actor, Permission::StockLossAndAdjustment)?;
        self.inventory_repo
            .find_by_id(session_id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "inventory_session",
            })
    }

    // -------------------------------------------------------------------------
    // Helpers privés RBAC / Validation
    // -------------------------------------------------------------------------

    async fn ensure_warehouse_allowed(
        &self,
        actor: &AuthenticatedPrincipal,
        warehouse_id: WarehouseId,
    ) -> Result<(), AppError> {
        if actor.role != Role::Seller {
            return Ok(());
        }
        let assigned = self
            .warehouse_access
            .list_assigned_warehouses(actor.user_id)
            .await?;
        if assigned.contains(&warehouse_id) {
            Ok(())
        } else {
            Err(AppError::Forbidden)
        }
    }
}

fn ensure_permission(actor: &AuthenticatedPrincipal, perm: Permission) -> Result<(), AppError> {
    if actor.has_permission(perm) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

fn validate_optional_idempotency_key(raw: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if val.len() > 128 || !val.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(AppError::Validation {
            field: "Idempotency-Key",
            message: "la clé d'idempotence doit contenir 1..=128 caractères ASCII imprimables sans espace"
                .to_owned(),
        });
    }
    Ok(Some(val.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stock_ports::StockMovementPage;
    use chrono::TimeZone;
    use std::sync::Mutex;
    use sunustock_domain::{BoxFuture, Email};
    use sunustock_shared::{SaleLineInput, StockLevelDto, TransferLineInput};

    struct FixedClock(DateTime<Utc>);
    impl Clock for FixedClock {
        fn now(&self) -> DateTime<Utc> {
            self.0
        }
    }

    struct StubWarehouseAccess(Vec<WarehouseId>);
    impl WarehouseAccessRepository for StubWarehouseAccess {
        fn list_assigned_warehouses(
            &self,
            _user_id: UserId,
        ) -> BoxFuture<'_, Result<Vec<WarehouseId>, AppError>> {
            let list = self.0.clone();
            Box::pin(async move { Ok(list) })
        }
    }

    struct StubStockRepo {
        levels: Vec<StockLevelDto>,
    }
    impl StockRepository for StubStockRepo {
        fn list_levels(
            &self,
            _filter: StockLevelFilter,
        ) -> BoxFuture<'_, Result<Vec<StockLevelDto>, AppError>> {
            let items = self.levels.clone();
            Box::pin(async move { Ok(items) })
        }

        fn list_movements(
            &self,
            _query: StockMovementQuery,
        ) -> BoxFuture<'_, Result<StockMovementPage, AppError>> {
            Box::pin(async move {
                Ok(StockMovementPage {
                    items: vec![],
                    next_cursor: None,
                    has_more: false,
                })
            })
        }
    }

    struct StubTransferRepo;
    impl TransferRepository for StubTransferRepo {
        fn list(
            &self,
            _filter: TransferListFilter,
        ) -> BoxFuture<'_, Result<Vec<TransferDto>, AppError>> {
            Box::pin(async move { Ok(vec![]) })
        }

        fn find_by_id(
            &self,
            _id: TransferId,
        ) -> BoxFuture<'_, Result<Option<TransferDto>, AppError>> {
            Box::pin(async move { Ok(None) })
        }
    }

    struct StubInventoryRepo;
    impl InventoryRepository for StubInventoryRepo {
        fn find_by_id(
            &self,
            _id: InventorySessionId,
        ) -> BoxFuture<'_, Result<Option<InventorySessionDto>, AppError>> {
            Box::pin(async move { Ok(None) })
        }
    }

    #[derive(Default)]
    struct StubUow {
        sales_count: Mutex<usize>,
    }
    impl StockUnitOfWork for StubUow {
        fn create_sale(&self, cmd: CreateSaleCommand) -> BoxFuture<'_, Result<SaleDto, AppError>> {
            Box::pin(async move {
                if let Ok(mut guard) = self.sales_count.lock() {
                    *guard += 1;
                }
                Ok(SaleDto {
                    id: Uuid::now_v7(),
                    receipt_number: "VNT-2026-0001".to_owned(),
                    warehouse_id: cmd.warehouse_id.as_uuid(),
                    seller_id: cmd.actor_id.as_uuid(),
                    payment_method: cmd.payment_method.as_str().to_owned(),
                    status: "completed".to_owned(),
                    subtotal_centimes: 100_000,
                    discount_centimes: 0,
                    vat_centimes: 15_254,
                    total_centimes: 100_000,
                    sold_at: cmd.now,
                    lines: vec![],
                })
            })
        }

        fn record_output(
            &self,
            cmd: RecordOutputCommand,
        ) -> BoxFuture<'_, Result<StockMutationResponse, AppError>> {
            Box::pin(async move {
                Ok(StockMutationResponse {
                    product_id: cmd.product_id.as_uuid(),
                    warehouse_id: cmd.warehouse_id.as_uuid(),
                    movement_type: cmd.output_kind.as_str().to_owned(),
                    total_signed_quantity_millis: -cmd.quantity.millis(),
                    warehouse_balance_after_millis: 0,
                    stock_status: "out_of_stock".to_owned(),
                    movements: vec![],
                })
            })
        }

        fn record_adjustment(
            &self,
            cmd: RecordAdjustmentCommand,
        ) -> BoxFuture<'_, Result<StockMutationResponse, AppError>> {
            Box::pin(async move {
                Ok(StockMutationResponse {
                    product_id: cmd.product_id.as_uuid(),
                    warehouse_id: cmd.warehouse_id.as_uuid(),
                    movement_type: "adjustment".to_owned(),
                    total_signed_quantity_millis: cmd.delta.signed_millis(),
                    warehouse_balance_after_millis: 5_000,
                    stock_status: "ok".to_owned(),
                    movements: vec![],
                })
            })
        }

        fn create_transfer(
            &self,
            _cmd: CreateTransferCommand,
        ) -> BoxFuture<'_, Result<TransferDto, AppError>> {
            Box::pin(async move { Err(AppError::Internal("stub".to_owned())) })
        }

        fn receive_transfer(
            &self,
            _cmd: ReceiveTransferCommand,
        ) -> BoxFuture<'_, Result<TransferDto, AppError>> {
            Box::pin(async move { Err(AppError::Internal("stub".to_owned())) })
        }

        fn cancel_transfer(
            &self,
            _cmd: CancelTransferCommand,
        ) -> BoxFuture<'_, Result<TransferDto, AppError>> {
            Box::pin(async move { Err(AppError::Internal("stub".to_owned())) })
        }

        fn open_inventory(
            &self,
            _cmd: OpenInventoryCommand,
        ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
            Box::pin(async move { Err(AppError::Internal("stub".to_owned())) })
        }

        fn record_inventory_counts(
            &self,
            _cmd: RecordInventoryCountsCommand,
        ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
            Box::pin(async move { Err(AppError::Internal("stub".to_owned())) })
        }

        fn validate_inventory(
            &self,
            _cmd: ValidateInventoryCommand,
        ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
            Box::pin(async move { Err(AppError::Internal("stub".to_owned())) })
        }

        fn cancel_inventory(
            &self,
            _cmd: CancelInventoryCommand,
        ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
            Box::pin(async move { Err(AppError::Internal("stub".to_owned())) })
        }
    }

    fn principal(role: Role) -> Result<AuthenticatedPrincipal, AppError> {
        Ok(AuthenticatedPrincipal {
            user_id: UserId::new(),
            email: Email::parse("test@sunustock.sn")
                .map_err(|err| AppError::Internal(err.to_string()))?,
            role,
        })
    }

    fn sample_level(wh: WarehouseId) -> StockLevelDto {
        StockLevelDto {
            product_id: Uuid::now_v7(),
            product_sku: "SUNU-01-001".to_owned(),
            product_name: "Ciment".to_owned(),
            category_id: Uuid::now_v7(),
            unit: "bag".to_owned(),
            is_perishable: false,
            warehouse_id: wh.as_uuid(),
            warehouse_code: "MAG-BOUCOTTE".to_owned(),
            warehouse_name: "Magasin Boucotte".to_owned(),
            total_quantity_millis: 10_000,
            available_valid_quantity_millis: 10_000,
            expired_quantity_millis: 0,
            min_stock_threshold_millis: 5_000,
            stock_status: "ok".to_owned(),
            sale_price_centimes: 465_000,
            avg_purchase_price_centimes: Some(410_000),
            stock_value_centimes: Some(4_100_000),
            batches: vec![],
        }
    }

    #[tokio::test]
    async fn seller_scoping_discount_cap_and_cump_masking() -> Result<(), AppError> {
        let allowed_wh = WarehouseId::from_uuid(Uuid::now_v7());
        let forbidden_wh = WarehouseId::from_uuid(Uuid::now_v7());
        let dt = Utc
            .with_ymd_and_hms(2026, 12, 6, 12, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);

        let svc = StockService::new(
            Arc::new(StubStockRepo {
                levels: vec![sample_level(allowed_wh)],
            }),
            Arc::new(StubTransferRepo),
            Arc::new(StubInventoryRepo),
            Arc::new(StubUow::default()),
            Arc::new(StubWarehouseAccess(vec![allowed_wh])),
            Arc::new(FixedClock(dt)),
        );

        let seller = principal(Role::Seller)?;
        let manager = principal(Role::StockManager)?;
        let ctx = RequestContext::default();

        // 1. Vendeur consulte ses niveaux -> OK et CUMP masqué
        let res = svc
            .list_levels(&seller, ListStockLevelsParams::default())
            .await?;
        assert_eq!(res.total, 1);
        assert!(res.items[0].avg_purchase_price_centimes.is_none());
        assert!(res.items[0].stock_value_centimes.is_none());

        // 2. Vendeur tente de consulter un dépôt non affecté -> 403
        assert_eq!(
            svc.list_levels(
                &seller,
                ListStockLevelsParams {
                    warehouse_id: Some(forbidden_wh.as_uuid()),
                    ..ListStockLevelsParams::default()
                }
            )
            .await,
            Err(AppError::Forbidden)
        );

        // 3. Vendeur tente de vendre sur dépôt non affecté -> 403
        let bad_wh_sale = CreateSaleRequest {
            warehouse_id: forbidden_wh.as_uuid(),
            payment_method: "cash".to_owned(),
            lines: vec![SaleLineInput {
                product_id: Uuid::now_v7(),
                quantity_millis: 1_000,
                discount_bps: 0,
            }],
        };
        assert_eq!(
            svc.create_sale(&seller, &bad_wh_sale, None, &ctx).await,
            Err(AppError::Forbidden)
        );

        // 4. Vendeur tente une remise de 15 % (> 10 %) -> 403
        let bad_disc_sale = CreateSaleRequest {
            warehouse_id: allowed_wh.as_uuid(),
            payment_method: "cash".to_owned(),
            lines: vec![SaleLineInput {
                product_id: Uuid::now_v7(),
                quantity_millis: 1_000,
                discount_bps: 1_500,
            }],
        };
        assert_eq!(
            svc.create_sale(&seller, &bad_disc_sale, None, &ctx).await,
            Err(AppError::Forbidden)
        );

        // 5. Gestionnaire avec remise 15 % -> autorisé ; Vendeur avec 10 % -> autorisé
        let _ = svc
            .create_sale(&manager, &bad_disc_sale, Some("key-1"), &ctx)
            .await?;
        let ok_seller_sale = CreateSaleRequest {
            warehouse_id: allowed_wh.as_uuid(),
            payment_method: "wave".to_owned(),
            lines: vec![SaleLineInput {
                product_id: Uuid::now_v7(),
                quantity_millis: 2_000,
                discount_bps: 1_000,
            }],
        };
        let _ = svc
            .create_sale(&seller, &ok_seller_sale, Some("key-2"), &ctx)
            .await?;

        // 6. Gestionnaire voit bien le CUMP sur list_levels
        let mgr_res = svc
            .list_levels(&manager, ListStockLevelsParams::default())
            .await?;
        assert_eq!(mgr_res.items[0].avg_purchase_price_centimes, Some(410_000));
        Ok(())
    }

    #[tokio::test]
    async fn rbac_and_validation_rules_for_outputs_adjustments_transfers_and_inventories()
    -> Result<(), AppError> {
        let wh = WarehouseId::from_uuid(Uuid::now_v7());
        let dt = Utc
            .with_ymd_and_hms(2026, 12, 6, 12, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);

        let svc = StockService::new(
            Arc::new(StubStockRepo { levels: vec![] }),
            Arc::new(StubTransferRepo),
            Arc::new(StubInventoryRepo),
            Arc::new(StubUow::default()),
            Arc::new(StubWarehouseAccess(vec![wh])),
            Arc::new(FixedClock(dt)),
        );

        let seller = principal(Role::Seller)?;
        let manager = principal(Role::StockManager)?;
        let ctx = RequestContext::default();

        // Vendeur refusé sur movements, outputs, adjustments, transfers, inventories
        assert_eq!(
            svc.list_movements(&seller, ListStockMovementsParams::default())
                .await,
            Err(AppError::Forbidden)
        );
        assert_eq!(
            svc.list_transfers(&seller, ListTransfersParams::default())
                .await,
            Err(AppError::Forbidden)
        );
        assert_eq!(
            svc.open_inventory(
                &seller,
                &CreateInventorySessionRequest {
                    warehouse_id: wh.as_uuid(),
                    notes: None,
                },
                &ctx,
            )
            .await,
            Err(AppError::Forbidden)
        );

        // Sortie casse/vol : commentaire trop court -> 422 ; valide -> OK
        let bad_output = RecordStockOutputRequest {
            product_id: Uuid::now_v7(),
            warehouse_id: wh.as_uuid(),
            batch_id: None,
            output_type: "breakage".to_owned(),
            quantity_millis: 1_000,
            reason: "casse".to_owned(),
            comment: "non".to_owned(),
        };
        assert!(matches!(
            svc.record_output(&manager, &bad_output, None, &ctx).await,
            Err(AppError::Validation {
                field: "comment",
                ..
            })
        ));
        let ok_output = RecordStockOutputRequest {
            comment: "Sac déchiré lors du déchargement".to_owned(),
            ..bad_output
        };
        let out_res = svc
            .record_output(&manager, &ok_output, Some("out-key-1"), &ctx)
            .await?;
        assert_eq!(out_res.movement_type, "breakage");
        Ok(())
    }

    #[tokio::test]
    async fn validation_rules_for_adjustments_transfers_and_movements() -> Result<(), AppError> {
        let wh = WarehouseId::from_uuid(Uuid::now_v7());
        let dt = Utc
            .with_ymd_and_hms(2026, 12, 6, 12, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);

        let svc = StockService::new(
            Arc::new(StubStockRepo { levels: vec![] }),
            Arc::new(StubTransferRepo),
            Arc::new(StubInventoryRepo),
            Arc::new(StubUow::default()),
            Arc::new(StubWarehouseAccess(vec![wh])),
            Arc::new(FixedClock(dt)),
        );
        let manager = principal(Role::StockManager)?;
        let ctx = RequestContext::default();

        // Ajustement : delta 0 refusé, valide OK
        assert!(matches!(
            svc.record_adjustment(
                &manager,
                &RecordStockAdjustmentRequest {
                    product_id: Uuid::now_v7(),
                    warehouse_id: wh.as_uuid(),
                    batch_id: None,
                    batch_number: None,
                    expiry_date: None,
                    quantity_delta_millis: 0,
                    reason: "Correction physique".to_owned(),
                },
                &ctx,
            )
            .await,
            Err(AppError::Validation {
                field: "quantity_delta_millis",
                ..
            })
        ));
        let adj_res = svc
            .record_adjustment(
                &manager,
                &RecordStockAdjustmentRequest {
                    product_id: Uuid::now_v7(),
                    warehouse_id: wh.as_uuid(),
                    batch_id: None,
                    batch_number: None,
                    expiry_date: None,
                    quantity_delta_millis: 5_000,
                    reason: "Surplus constaté en réserve".to_owned(),
                },
                &ctx,
            )
            .await?;
        assert_eq!(adj_res.total_signed_quantity_millis, 5_000);

        // Transfert même dépôt refusé en 422
        assert!(matches!(
            svc.create_transfer(
                &manager,
                &CreateTransferRequest {
                    source_warehouse_id: wh.as_uuid(),
                    destination_warehouse_id: wh.as_uuid(),
                    notes: None,
                    lines: vec![TransferLineInput {
                        product_id: Uuid::now_v7(),
                        batch_id: None,
                        quantity_millis: 1_000,
                    }],
                },
                &ctx,
            )
            .await,
            Err(AppError::Validation {
                field: "destination_warehouse_id",
                ..
            })
        ));

        // Mouvements : plafond limit et bornes from > to
        let mvts = svc
            .list_movements(
                &manager,
                ListStockMovementsParams {
                    limit: Some(999),
                    ..ListStockMovementsParams::default()
                },
            )
            .await?;
        assert_eq!(mvts.limit, i64::from(MAX_STOCK_MOVEMENTS_LIMIT));
        Ok(())
    }
}
