//! Ports (traits) hexagonaux, commandes transactionnelles et pagination du sous-domaine **Approvisionnement**.

use crate::auth_service::RequestContext;
use crate::error::AppError;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sunustock_domain::{
    AuditEvent, BoxFuture, Money, ProductId, PurchaseOrderId, PurchaseOrderLineId,
    PurchaseOrderStatus, PurchaseOrderTotals, Quantity, Supplier, SupplierId, TaxRate, UserId,
    WarehouseId,
};
use sunustock_shared::{PurchaseOrderDto, PurchaseOrderHistoryResponse, PurchaseOrderSummaryDto};
use uuid::Uuid;

/// Taille de page par défaut pour les listes fournisseurs / bons de commande.
pub const DEFAULT_PURCHASING_LIMIT: u32 = 20;

/// Plafond strict du paramètre `limit` pour la pagination keyset.
pub const MAX_PURCHASING_LIMIT: u32 = 100;

/// Curseur opaque encodé en base64url pour la liste paginée des fournisseurs (`(name, id)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplierCursor {
    pub name: String,
    pub id: Uuid,
}

impl SupplierCursor {
    /// Construit un curseur à partir du dernier fournisseur retourné.
    #[must_use]
    pub fn from_supplier(supplier: &Supplier) -> Self {
        Self {
            name: supplier.name.as_str().to_owned(),
            id: supplier.id.as_uuid(),
        }
    }

    /// Encode ce curseur en base64url sans padding.
    pub fn encode(&self) -> Result<String, AppError> {
        let json = serde_json::to_vec(self)
            .map_err(|err| AppError::Internal(format!("encodage curseur fournisseur: {err}")))?;
        Ok(URL_SAFE_NO_PAD.encode(json))
    }

    /// Décode un curseur fournisseur base64url.
    pub fn decode(raw: &str) -> Result<Self, AppError> {
        let bytes = URL_SAFE_NO_PAD
            .decode(raw.trim())
            .map_err(|_| AppError::Validation {
                field: "cursor",
                message: "curseur de pagination invalide (base64url attendu)".to_owned(),
            })?;
        serde_json::from_slice(&bytes).map_err(|_| AppError::Validation {
            field: "cursor",
            message: "curseur de pagination fournisseur malformé".to_owned(),
        })
    }
}

/// Requête validée passée à `SupplierRepository::list`.
#[derive(Debug, Clone)]
pub struct SupplierListQuery {
    pub query: Option<String>,
    pub active_only: bool,
    pub limit: u32,
    pub cursor: Option<SupplierCursor>,
}

/// Page retournée par `SupplierRepository::list`.
#[derive(Debug, Clone)]
pub struct SupplierPage {
    pub items: Vec<Supplier>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// Curseur opaque encodé en base64url pour la liste des bons de commande (`(created_at DESC, id DESC)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseOrderCursor {
    pub created_at: DateTime<Utc>,
    pub id: Uuid,
}

impl PurchaseOrderCursor {
    /// Construit un curseur à partir du dernier résumé retourné.
    #[must_use]
    pub const fn from_summary(summary: &PurchaseOrderSummaryDto) -> Self {
        Self {
            created_at: summary.created_at,
            id: summary.id,
        }
    }

    /// Encode ce curseur en base64url sans padding.
    pub fn encode(&self) -> Result<String, AppError> {
        let json = serde_json::to_vec(self)
            .map_err(|err| AppError::Internal(format!("encodage curseur BC: {err}")))?;
        Ok(URL_SAFE_NO_PAD.encode(json))
    }

    /// Décode un curseur BC base64url.
    pub fn decode(raw: &str) -> Result<Self, AppError> {
        let bytes = URL_SAFE_NO_PAD
            .decode(raw.trim())
            .map_err(|_| AppError::Validation {
                field: "cursor",
                message: "curseur de pagination invalide (base64url attendu)".to_owned(),
            })?;
        serde_json::from_slice(&bytes).map_err(|_| AppError::Validation {
            field: "cursor",
            message: "curseur de pagination bon de commande malformé".to_owned(),
        })
    }
}

/// Requête validée passée à `PurchaseOrderRepository::list`.
#[derive(Debug, Clone)]
pub struct PurchaseOrderListQuery {
    pub status: Option<PurchaseOrderStatus>,
    pub supplier_id: Option<SupplierId>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub limit: u32,
    pub cursor: Option<PurchaseOrderCursor>,
}

/// Page retournée par `PurchaseOrderRepository::list`.
#[derive(Debug, Clone)]
pub struct PurchaseOrderPage {
    pub items: Vec<PurchaseOrderSummaryDto>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// Ligne de bon de commande validée pour création ou remplacement de brouillon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewOrderLineCommand {
    pub id: PurchaseOrderLineId,
    pub product_id: ProductId,
    pub ordered_quantity: Quantity,
    pub unit_cost: Money,
    pub tax_rate: TaxRate,
}

/// Commande atomique de création d'un bon de commande brouillon.
#[derive(Debug, Clone)]
pub struct CreatePurchaseOrderCommand {
    pub id: PurchaseOrderId,
    pub supplier_id: SupplierId,
    pub warehouse_id: WarehouseId,
    pub lines: Vec<NewOrderLineCommand>,
    pub totals: PurchaseOrderTotals,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub request_ctx: RequestContext,
}

/// Commande atomique de mise à jour d'un bon de commande brouillon.
#[derive(Debug, Clone)]
pub struct UpdatePurchaseOrderCommand {
    pub id: PurchaseOrderId,
    pub expected_version: i64,
    pub supplier_id: Option<SupplierId>,
    pub warehouse_id: Option<WarehouseId>,
    pub lines: Option<Vec<NewOrderLineCommand>>,
    pub totals: Option<PurchaseOrderTotals>,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub request_ctx: RequestContext,
}

/// Commande atomique de validation d'un bon de commande (`draft -> validated`).
#[derive(Debug, Clone)]
pub struct ValidatePurchaseOrderCommand {
    pub id: PurchaseOrderId,
    pub expected_version: i64,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub request_ctx: RequestContext,
}

/// Commande atomique d'annulation d'un bon de commande (`draft|validated -> cancelled`).
#[derive(Debug, Clone)]
pub struct CancelPurchaseOrderCommand {
    pub id: PurchaseOrderId,
    pub expected_version: i64,
    pub reason: String,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub request_ctx: RequestContext,
}

/// Ligne validée d'une réception marchandise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveLineCommand {
    pub product_id: ProductId,
    pub received_quantity: Quantity,
    pub batch_number: Option<String>,
    pub expiry_date: Option<NaiveDate>,
}

/// Commande atomique de réception marchandise (une seule transaction SQL, ordre ADR-0004).
#[derive(Debug, Clone)]
pub struct ReceivePurchaseOrderCommand {
    pub id: PurchaseOrderId,
    pub expected_version: i64,
    pub warehouse_id: Option<WarehouseId>,
    pub delivery_note_ref: Option<String>,
    pub notes: Option<String>,
    pub lines: Vec<ReceiveLineCommand>,
    pub close_remainder: bool,
    pub close_remainder_reason: Option<String>,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub request_ctx: RequestContext,
}

/// Commande atomique de solde d'un bon de commande (`received -> settled`).
#[derive(Debug, Clone)]
pub struct SettlePurchaseOrderCommand {
    pub id: PurchaseOrderId,
    pub expected_version: i64,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub request_ctx: RequestContext,
}

/// Port de persistance des fournisseurs (`suppliers`).
///
/// Toutes les mutations prennent un [`AuditEvent`] écrit dans la même transaction ACID.
pub trait SupplierRepository: Send + Sync {
    /// Recherche un fournisseur par identifiant.
    fn find_by_id(&self, id: SupplierId) -> BoxFuture<'_, Result<Option<Supplier>, AppError>>;

    /// Liste paginée (keyset) avec recherche floue `pg_trgm` sur nom/code.
    fn list(&self, query: &SupplierListQuery) -> BoxFuture<'_, Result<SupplierPage, AppError>>;

    /// Crée un nouveau fournisseur et audite dans la même transaction (`Conflict` si code dupliqué).
    fn create(
        &self,
        supplier: &Supplier,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<Supplier, AppError>>;

    /// Met à jour un fournisseur existant et audite dans la même transaction (`Conflict` si code dupliqué).
    fn update(
        &self,
        supplier: &Supplier,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<Supplier, AppError>>;

    /// Indique si le fournisseur possède un historique (bons de commande ou paiements).
    fn has_history(&self, id: SupplierId) -> BoxFuture<'_, Result<bool, AppError>>;

    /// Archive logiquement un fournisseur (`is_active = FALSE`, `deleted_at = NOW()`) et audite en TX.
    fn archive(
        &self,
        id: SupplierId,
        deleted_at: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>>;

    /// Supprime physiquement un fournisseur sans historique et audite dans la même transaction.
    fn delete_physically(
        &self,
        id: SupplierId,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>>;
}

/// Port de lecture des bons de commande et de leur historique (`purchase_orders`).
pub trait PurchaseOrderRepository: Send + Sync {
    /// Charge la vue complète d'un bon de commande (lignes, réceptions, fournisseur, dépôt — prête PDF).
    fn find_detail_by_id(
        &self,
        id: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<Option<PurchaseOrderDto>, AppError>>;

    /// Liste paginée (keyset) filtrable par statut, fournisseur et période de création.
    fn list(
        &self,
        query: &PurchaseOrderListQuery,
    ) -> BoxFuture<'_, Result<PurchaseOrderPage, AppError>>;

    /// Retourne la chronologie des transitions de statut d'un bon de commande.
    fn list_history(
        &self,
        id: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<Option<PurchaseOrderHistoryResponse>, AppError>>;
}

/// Unité de travail transactionnelle du sous-domaine Approvisionnement (`UnitOfWork`).
///
/// Garantit l'atomicité totale (numérotation sans trou, verrouillage optimiste `version`,
/// verrouillage pessimiste dans l'ordre ADR-0004, lots, `stock_levels`, `stock_movements`,
/// recalcul CUMP, `goods_receipts`, `purchase_order_status_history` et `audit_log`).
pub trait PurchasingUnitOfWork: Send + Sync {
    fn create_purchase_order(
        &self,
        cmd: CreatePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>>;

    fn update_purchase_order(
        &self,
        cmd: UpdatePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>>;

    fn validate_purchase_order(
        &self,
        cmd: ValidatePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>>;

    fn cancel_purchase_order(
        &self,
        cmd: CancelPurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>>;

    fn receive_purchase_order(
        &self,
        cmd: ReceivePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>>;

    fn settle_purchase_order(
        &self,
        cmd: SettlePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>>;
}

/// Port anti-corruption vers le futur module Paiements fournisseurs Wave (P13, `RG-20`).
pub trait PaymentStatusProvider: Send + Sync {
    /// Retourne `true` uniquement si un règlement confirmé au statut `paid` existe pour ce BC.
    fn is_purchase_order_paid(&self, id: PurchaseOrderId) -> BoxFuture<'_, Result<bool, AppError>>;
}

/// Implémentation sécurisée par défaut avant P13 : interdit tout passage à `settled` sans paiement confirmé.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnavailablePaymentStatusProvider;

impl PaymentStatusProvider for UnavailablePaymentStatusProvider {
    fn is_purchase_order_paid(
        &self,
        _id: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<bool, AppError>> {
        Box::pin(async { Ok(false) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use sunustock_domain::{PhoneNumber, SupplierCode, SupplierName};

    #[tokio::test]
    async fn cursors_roundtrip_and_unavailable_payment_provider_returns_false()
    -> Result<(), Box<dyn std::error::Error>> {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 6, 12, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);

        let supplier = Supplier {
            id: SupplierId::new(),
            code: SupplierCode::parse("SUP-TEST")?,
            name: SupplierName::parse("SOCOCIM")?,
            contact_name: None,
            phone: PhoneNumber::parse("+221771234567")?,
            email: None,
            address: None,
            wave_phone: None,
            wave_phone_changed_at: None,
            payment_terms_days: 30,
            lead_time_days: 5,
            is_active: true,
            created_at: now,
            updated_at: now,
            deleted_at: None,
        };
        let s_cur = SupplierCursor::from_supplier(&supplier);
        let s_enc = s_cur.encode()?;
        assert_eq!(SupplierCursor::decode(&s_enc)?, s_cur);
        assert!(SupplierCursor::decode("!!!bad!!!").is_err());

        let summary = PurchaseOrderSummaryDto {
            id: Uuid::now_v7(),
            order_number: "BC-2026-0001".to_owned(),
            status: "draft".to_owned(),
            version: 1,
            supplier_id: supplier.id.as_uuid(),
            supplier_name: "SOCOCIM".to_owned(),
            warehouse_id: Uuid::now_v7(),
            warehouse_name: "Magasin Principal".to_owned(),
            line_count: 2,
            subtotal_centimes: 100_000,
            vat_centimes: 18_000,
            total_centimes: 118_000,
            created_at: now,
            updated_at: now,
        };
        let po_cur = PurchaseOrderCursor::from_summary(&summary);
        let po_enc = po_cur.encode()?;
        assert_eq!(PurchaseOrderCursor::decode(&po_enc)?, po_cur);
        assert!(PurchaseOrderCursor::decode("not-valid-json").is_err());

        let provider = UnavailablePaymentStatusProvider;
        let is_paid = provider
            .is_purchase_order_paid(PurchaseOrderId::new())
            .await?;
        assert!(!is_paid);
        Ok(())
    }
}
