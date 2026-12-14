//! Cas d'usage du sous-domaine **Approvisionnement** (`SunuStock`).
//!
//! Couvre le CRUD / archivage des fournisseurs, le cycle de vie complet des bons de commande
//! (`draft -> validated -> partially_received -> received -> settled` + `cancelled`), la réception
//! transactionnelle atomique, la clôture de reliquat réservée à l'Admin (`P4`), le garde-fou
//! de solde sans paiement (`P8`/`RG-20`) et la piste d'audit (`RG-24`).

use crate::auth_service::{AuthenticatedPrincipal, RequestContext};
use crate::error::AppError;
use crate::ports::Clock;
use crate::purchasing_ports::{
    CancelPurchaseOrderCommand, CreatePurchaseOrderCommand, DEFAULT_PURCHASING_LIMIT,
    MAX_PURCHASING_LIMIT, NewOrderLineCommand, PaymentStatusProvider, PurchaseOrderCursor,
    PurchaseOrderListQuery, PurchaseOrderRepository, PurchasingUnitOfWork, ReceiveLineCommand,
    ReceivePurchaseOrderCommand, SettlePurchaseOrderCommand, SupplierCursor, SupplierListQuery,
    SupplierRepository, UpdatePurchaseOrderCommand, ValidatePurchaseOrderCommand,
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::str::FromStr;
use std::sync::Arc;
use sunustock_domain::{
    AuditAction, AuditResourceType, BatchNumber, DomainError, Email, MAX_SUPPLIER_LEAD_TIME_DAYS,
    Money, OrderLine, Permission, PhoneNumber, ProductId, PurchaseOrderId, PurchaseOrderLineId,
    PurchaseOrderStatus, Quantity, Role, Supplier, SupplierCode, SupplierDeletionMode, SupplierId,
    SupplierName, TaxRate, WarehouseId, compute_purchase_order_totals, validate_mandatory_reason,
};
use sunustock_shared::{
    CancelPurchaseOrderRequest, CreatePurchaseOrderRequest, CreateSupplierRequest,
    PurchaseOrderDto, PurchaseOrderHistoryResponse, PurchaseOrderLineInput,
    PurchaseOrderListResponse, ReceivePurchaseOrderRequest, SettlePurchaseOrderRequest,
    SupplierDeletionResponse, SupplierDto, SupplierListResponse, UpdatePurchaseOrderRequest,
    UpdateSupplierRequest, ValidatePurchaseOrderRequest,
};
use uuid::Uuid;

/// Paramètres bruts de liste / recherche fournisseurs (`GET /api/v1/suppliers`).
#[derive(Debug, Clone, Default)]
pub struct ListSuppliersParams {
    pub query: Option<String>,
    pub include_inactive: bool,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

/// Paramètres bruts de liste / filtrage bons de commande (`GET /api/v1/purchase-orders`).
#[derive(Debug, Clone, Default)]
pub struct ListPurchaseOrdersParams {
    pub status: Option<String>,
    pub supplier_id: Option<Uuid>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

/// Convertit un agrégat `Supplier` en DTO public.
#[must_use]
pub fn to_supplier_dto(supplier: &Supplier) -> SupplierDto {
    SupplierDto {
        id: supplier.id.as_uuid(),
        code: supplier.code.as_str().to_owned(),
        name: supplier.name.as_str().to_owned(),
        contact_name: supplier.contact_name.clone(),
        phone: supplier.phone.as_str().to_owned(),
        email: supplier.email.as_ref().map(|e| e.as_str().to_owned()),
        address: supplier.address.clone(),
        wave_phone: supplier.wave_phone.as_ref().map(|p| p.as_str().to_owned()),
        wave_phone_changed_at: supplier.wave_phone_changed_at,
        payment_terms_days: supplier.payment_terms_days,
        lead_time_days: supplier.lead_time_days,
        is_active: supplier.is_active,
        created_at: supplier.created_at,
        updated_at: supplier.updated_at,
        deleted_at: supplier.deleted_at,
    }
}

/// Service applicatif du sous-domaine Approvisionnement.
#[derive(Clone)]
pub struct PurchasingService {
    suppliers: Arc<dyn SupplierRepository>,
    purchase_orders: Arc<dyn PurchaseOrderRepository>,
    uow: Arc<dyn PurchasingUnitOfWork>,
    payment_status: Arc<dyn PaymentStatusProvider>,
    clock: Arc<dyn Clock>,
}

impl PurchasingService {
    /// Construit le service avec ses ports hexagonaux injectés.
    #[must_use]
    pub fn new(
        suppliers: Arc<dyn SupplierRepository>,
        purchase_orders: Arc<dyn PurchaseOrderRepository>,
        uow: Arc<dyn PurchasingUnitOfWork>,
        payment_status: Arc<dyn PaymentStatusProvider>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            suppliers,
            purchase_orders,
            uow,
            payment_status,
            clock,
        }
    }

    // =========================================================================
    // Fournisseurs (CRUD + archivage conditionnel RG-25)
    // =========================================================================

    /// Liste paginée (keyset) des fournisseurs avec recherche floue `pg_trgm`.
    pub async fn list_suppliers(
        &self,
        principal: &AuthenticatedPrincipal,
        params: &ListSuppliersParams,
    ) -> Result<SupplierListResponse, AppError> {
        ensure_permission(principal, Permission::SupplierRead)?;

        let limit = normalize_limit(params.limit)?;
        let cursor = params
            .cursor
            .as_deref()
            .filter(|raw| !raw.trim().is_empty())
            .map(SupplierCursor::decode)
            .transpose()?;
        let query = params
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let page = self
            .suppliers
            .list(&SupplierListQuery {
                query,
                active_only: !params.include_inactive,
                limit,
                cursor,
            })
            .await?;

        Ok(SupplierListResponse {
            items: page.items.iter().map(to_supplier_dto).collect(),
            next_cursor: page.next_cursor,
            has_more: page.has_more,
            limit,
        })
    }

    /// Retourne le détail d'un fournisseur par identifiant.
    pub async fn get_supplier(
        &self,
        principal: &AuthenticatedPrincipal,
        id: SupplierId,
    ) -> Result<SupplierDto, AppError> {
        ensure_permission(principal, Permission::SupplierRead)?;
        let supplier = self
            .suppliers
            .find_by_id(id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "supplier",
            })?;
        Ok(to_supplier_dto(&supplier))
    }

    /// Crée un nouveau fournisseur actif.
    pub async fn create_supplier(
        &self,
        principal: &AuthenticatedPrincipal,
        req: &CreateSupplierRequest,
        ctx: &RequestContext,
    ) -> Result<SupplierDto, AppError> {
        ensure_permission(principal, Permission::SupplierWrite)?;

        let code = SupplierCode::parse(&req.code).map_err(|e| validation_err("code", &e))?;
        let name = SupplierName::parse(&req.name).map_err(|e| validation_err("name", &e))?;
        let phone = PhoneNumber::parse(&req.phone).map_err(|e| validation_err("phone", &e))?;
        let email = parse_optional_email(req.email.as_deref())?;
        let wave_phone = parse_optional_phone("wave_phone", req.wave_phone.as_deref())?;
        let contact_name =
            normalize_optional_text("contact_name", req.contact_name.as_deref(), 120)?;
        let address = normalize_optional_text("address", req.address.as_deref(), 300)?;
        validate_payment_terms(req.payment_terms_days)?;
        validate_lead_time_days(req.lead_time_days)?;

        let now = self.clock.now();
        let supplier = Supplier {
            id: SupplierId::new(),
            code,
            name,
            contact_name,
            phone,
            email,
            address,
            wave_phone,
            wave_phone_changed_at: None,
            payment_terms_days: req.payment_terms_days,
            lead_time_days: req.lead_time_days,
            is_active: true,
            created_at: now,
            updated_at: now,
            deleted_at: None,
        };

        let audit = ctx.build_audit_event(
            Some(principal.user_id),
            AuditAction::SupplierCreated,
            AuditResourceType::Supplier,
            Some(supplier.id.as_uuid()),
            None,
            Some(supplier_audit_snapshot(&supplier)),
            now,
        );
        let created = self.suppliers.create(&supplier, &audit).await?;
        Ok(to_supplier_dto(&created))
    }

    /// Met à jour partiellement un fournisseur existant.
    pub async fn update_supplier(
        &self,
        principal: &AuthenticatedPrincipal,
        id: SupplierId,
        req: &UpdateSupplierRequest,
        ctx: &RequestContext,
    ) -> Result<SupplierDto, AppError> {
        ensure_permission(principal, Permission::SupplierWrite)?;

        let existing = self
            .suppliers
            .find_by_id(id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "supplier",
            })?;
        let before = supplier_audit_snapshot(&existing);
        let previous_wave_phone = existing.wave_phone.clone();

        let mut updated = existing;
        if let Some(raw_code) = req.code.as_deref() {
            updated.code = SupplierCode::parse(raw_code).map_err(|e| validation_err("code", &e))?;
        }
        if let Some(raw_name) = req.name.as_deref() {
            updated.name = SupplierName::parse(raw_name).map_err(|e| validation_err("name", &e))?;
        }
        if req.clear_contact_name {
            updated.contact_name = None;
        } else if let Some(raw) = req.contact_name.as_deref() {
            updated.contact_name = normalize_optional_text("contact_name", Some(raw), 120)?;
        }
        if let Some(raw_phone) = req.phone.as_deref() {
            updated.phone =
                PhoneNumber::parse(raw_phone).map_err(|e| validation_err("phone", &e))?;
        }
        if req.clear_email {
            updated.email = None;
        } else if let Some(raw) = req.email.as_deref() {
            updated.email = parse_optional_email(Some(raw))?;
        }
        if req.clear_address {
            updated.address = None;
        } else if let Some(raw) = req.address.as_deref() {
            updated.address = normalize_optional_text("address", Some(raw), 300)?;
        }
        if req.clear_wave_phone {
            updated.wave_phone = None;
        } else if let Some(raw) = req.wave_phone.as_deref() {
            updated.wave_phone = parse_optional_phone("wave_phone", Some(raw))?;
        }
        if let Some(terms) = req.payment_terms_days {
            validate_payment_terms(terms)?;
            updated.payment_terms_days = terms;
        }
        if let Some(lead) = req.lead_time_days {
            validate_lead_time_days(lead)?;
            updated.lead_time_days = lead;
        }
        if let Some(active) = req.is_active {
            updated.is_active = active;
            if active {
                updated.deleted_at = None;
            } else if updated.deleted_at.is_none() {
                updated.deleted_at = Some(self.clock.now());
            }
        }
        let now = self.clock.now();
        let wave_phone_changed = updated.wave_phone != previous_wave_phone;
        if wave_phone_changed {
            updated.wave_phone_changed_at = Some(now);
        }
        updated.updated_at = now;
        let mut after = supplier_audit_snapshot(&updated);
        if wave_phone_changed && let Some(obj) = after.as_object_mut() {
            obj.insert("wave_phone_changed".to_owned(), Value::Bool(true));
        }
        let audit = ctx.build_audit_event(
            Some(principal.user_id),
            AuditAction::SupplierUpdated,
            AuditResourceType::Supplier,
            Some(updated.id.as_uuid()),
            Some(before),
            Some(after),
            now,
        );
        let saved = self.suppliers.update(&updated, &audit).await?;
        Ok(to_supplier_dto(&saved))
    }

    /// Supprime ou archive un fournisseur selon l'existence d'historique (`RG-25`).
    pub async fn delete_supplier(
        &self,
        principal: &AuthenticatedPrincipal,
        id: SupplierId,
        ctx: &RequestContext,
    ) -> Result<SupplierDeletionResponse, AppError> {
        ensure_permission(principal, Permission::SupplierWrite)?;

        let existing = self
            .suppliers
            .find_by_id(id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "supplier",
            })?;
        let before = supplier_audit_snapshot(&existing);

        let has_history = self.suppliers.has_history(id).await?;
        let mode = Supplier::evaluate_deletion(has_history);
        let now = self.clock.now();

        let deleted_at = match mode {
            SupplierDeletionMode::Archive => {
                let audit = ctx.build_audit_event(
                    Some(principal.user_id),
                    AuditAction::SupplierArchived,
                    AuditResourceType::Supplier,
                    Some(id.as_uuid()),
                    Some(before),
                    Some(json!({ "mode": mode.as_str(), "deleted_at": now })),
                    now,
                );
                self.suppliers.archive(id, now, &audit).await?;
                Some(now)
            }
            SupplierDeletionMode::Delete => {
                let audit = ctx.build_audit_event(
                    Some(principal.user_id),
                    AuditAction::SupplierDeleted,
                    AuditResourceType::Supplier,
                    Some(id.as_uuid()),
                    Some(before),
                    Some(json!({ "mode": mode.as_str(), "deleted_at": Value::Null })),
                    now,
                );
                self.suppliers.delete_physically(id, &audit).await?;
                None
            }
        };

        Ok(SupplierDeletionResponse {
            id: id.as_uuid(),
            mode: mode.as_str().to_owned(),
            deleted_at,
        })
    }

    // =========================================================================
    // Bons de commande (cycle de vie strict, réception atomique, historique)
    // =========================================================================

    /// Liste paginée (keyset) des bons de commande avec filtres `status`, `supplier_id`, `from`, `to`.
    pub async fn list_purchase_orders(
        &self,
        principal: &AuthenticatedPrincipal,
        params: &ListPurchaseOrdersParams,
    ) -> Result<PurchaseOrderListResponse, AppError> {
        ensure_permission(principal, Permission::PurchaseOrderRead)?;

        let limit = normalize_limit(params.limit)?;
        let status = params
            .status
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PurchaseOrderStatus::from_str)
            .transpose()
            .map_err(|e| validation_err("status", &e))?;
        let cursor = params
            .cursor
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PurchaseOrderCursor::decode)
            .transpose()?;

        if let (Some(from), Some(to)) = (params.from, params.to)
            && from > to
        {
            return Err(AppError::Validation {
                field: "from",
                message: "la borne 'from' doit être antérieure ou égale à 'to'".to_owned(),
            });
        }

        let page = self
            .purchase_orders
            .list(&PurchaseOrderListQuery {
                status,
                supplier_id: params.supplier_id.map(SupplierId::from_uuid),
                from: params.from,
                to: params.to,
                limit,
                cursor,
            })
            .await?;

        Ok(PurchaseOrderListResponse {
            items: page.items,
            next_cursor: page.next_cursor,
            has_more: page.has_more,
            limit,
        })
    }

    /// Retourne le détail complet (prêt PDF) d'un bon de commande.
    pub async fn get_purchase_order(
        &self,
        principal: &AuthenticatedPrincipal,
        id: PurchaseOrderId,
    ) -> Result<PurchaseOrderDto, AppError> {
        ensure_permission(principal, Permission::PurchaseOrderRead)?;
        self.purchase_orders
            .find_detail_by_id(id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "purchase_order",
            })
    }

    /// Retourne l'historique chronologique des transitions de statut d'un bon de commande.
    pub async fn get_purchase_order_history(
        &self,
        principal: &AuthenticatedPrincipal,
        id: PurchaseOrderId,
    ) -> Result<PurchaseOrderHistoryResponse, AppError> {
        ensure_permission(principal, Permission::PurchaseOrderRead)?;
        self.purchase_orders
            .list_history(id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "purchase_order",
            })
    }

    /// Crée un bon de commande au statut `draft` avec numérotation séquentielle `BC-AAAA-NNNN`.
    pub async fn create_purchase_order(
        &self,
        principal: &AuthenticatedPrincipal,
        req: &CreatePurchaseOrderRequest,
        ctx: &RequestContext,
    ) -> Result<PurchaseOrderDto, AppError> {
        ensure_permission(principal, Permission::PurchaseOrderWrite)?;

        let (line_cmds, domain_lines) = parse_order_lines(&req.lines)?;
        let totals = compute_purchase_order_totals(&domain_lines)
            .map_err(|e| validation_err("lines", &e))?;

        let cmd = CreatePurchaseOrderCommand {
            id: PurchaseOrderId::new(),
            supplier_id: SupplierId::from_uuid(req.supplier_id),
            warehouse_id: WarehouseId::from_uuid(req.warehouse_id),
            lines: line_cmds,
            totals,
            actor_id: principal.user_id,
            now: self.clock.now(),
            request_ctx: ctx.clone(),
        };

        self.uow.create_purchase_order(cmd).await
    }

    /// Modifie un bon de commande au statut `draft` uniquement (verrou optimiste `expected_version`).
    pub async fn update_purchase_order(
        &self,
        principal: &AuthenticatedPrincipal,
        id: PurchaseOrderId,
        req: &UpdatePurchaseOrderRequest,
        ctx: &RequestContext,
    ) -> Result<PurchaseOrderDto, AppError> {
        ensure_permission(principal, Permission::PurchaseOrderWrite)?;
        validate_expected_version(req.expected_version)?;

        let (parsed_lines, totals) = if let Some(raw_lines) = req.lines.as_deref() {
            let (cmds, domain_lines) = parse_order_lines(raw_lines)?;
            let computed = compute_purchase_order_totals(&domain_lines)
                .map_err(|e| validation_err("lines", &e))?;
            (Some(cmds), Some(computed))
        } else {
            (None, None)
        };

        let cmd = UpdatePurchaseOrderCommand {
            id,
            expected_version: req.expected_version,
            supplier_id: req.supplier_id.map(SupplierId::from_uuid),
            warehouse_id: req.warehouse_id.map(WarehouseId::from_uuid),
            lines: parsed_lines,
            totals,
            actor_id: principal.user_id,
            now: self.clock.now(),
            request_ctx: ctx.clone(),
        };

        self.uow.update_purchase_order(cmd).await
    }

    /// Valide un bon de commande (`draft -> validated`) et verrouille ses lignes/prix/fournisseur.
    pub async fn validate_purchase_order(
        &self,
        principal: &AuthenticatedPrincipal,
        id: PurchaseOrderId,
        req: &ValidatePurchaseOrderRequest,
        ctx: &RequestContext,
    ) -> Result<PurchaseOrderDto, AppError> {
        ensure_permission(principal, Permission::PurchaseOrderWrite)?;
        validate_expected_version(req.expected_version)?;

        let cmd = ValidatePurchaseOrderCommand {
            id,
            expected_version: req.expected_version,
            actor_id: principal.user_id,
            now: self.clock.now(),
            request_ctx: ctx.clone(),
        };

        self.uow.validate_purchase_order(cmd).await
    }

    /// Annule un bon de commande (`draft` ou `validated` sans réception) avec motif `>= 5` car.
    pub async fn cancel_purchase_order(
        &self,
        principal: &AuthenticatedPrincipal,
        id: PurchaseOrderId,
        req: &CancelPurchaseOrderRequest,
        ctx: &RequestContext,
    ) -> Result<PurchaseOrderDto, AppError> {
        ensure_permission(principal, Permission::PurchaseOrderWrite)?;
        validate_expected_version(req.expected_version)?;
        let reason =
            validate_mandatory_reason(&req.reason).map_err(|e| validation_err("reason", &e))?;

        let cmd = CancelPurchaseOrderCommand {
            id,
            expected_version: req.expected_version,
            reason,
            actor_id: principal.user_id,
            now: self.clock.now(),
            request_ctx: ctx.clone(),
        };

        self.uow.cancel_purchase_order(cmd).await
    }

    /// Enregistre une réception (partielle ou totale) dans une transaction SQL atomique.
    ///
    /// - `close_remainder == true` est **strictement réservé à l'Admin** (`403 Forbidden` sinon, `P4`)
    ///   et exige `close_remainder_reason >= 5` caractères (`422` sinon).
    pub async fn receive_purchase_order(
        &self,
        principal: &AuthenticatedPrincipal,
        id: PurchaseOrderId,
        req: &ReceivePurchaseOrderRequest,
        ctx: &RequestContext,
    ) -> Result<PurchaseOrderDto, AppError> {
        ensure_permission(principal, Permission::PurchaseOrderReceive)?;
        validate_expected_version(req.expected_version)?;

        let close_remainder_reason = if req.close_remainder {
            if principal.role != Role::Admin {
                return Err(AppError::Forbidden);
            }
            let raw_reason = req.close_remainder_reason.as_deref().unwrap_or("");
            let validated = validate_mandatory_reason(raw_reason)
                .map_err(|e| validation_err("close_remainder_reason", &e))?;
            Some(validated)
        } else {
            None
        };

        if req.lines.is_empty() && !req.close_remainder {
            return Err(AppError::Validation {
                field: "lines",
                message: "au moins une ligne réceptionnée est requise".to_owned(),
            });
        }

        let mut seen_products = HashSet::with_capacity(req.lines.len());
        let mut parsed_lines = Vec::with_capacity(req.lines.len());
        for line in &req.lines {
            let pid = ProductId::from_uuid(line.product_id);
            if !seen_products.insert(pid) {
                return Err(AppError::Validation {
                    field: "lines",
                    message: format!("le produit {pid} apparaît en doublon dans la réception"),
                });
            }
            let qty = Quantity::from_positive_millis(line.received_quantity_millis)
                .map_err(|e| validation_err("received_quantity_millis", &e))?;
            let batch_number = match line.batch_number.as_deref().map(str::trim) {
                Some(raw) if !raw.is_empty() => {
                    let parsed =
                        BatchNumber::parse(raw).map_err(|e| validation_err("batch_number", &e))?;
                    Some(parsed.as_str().to_owned())
                }
                _ => None,
            };
            parsed_lines.push(ReceiveLineCommand {
                product_id: pid,
                received_quantity: qty,
                batch_number,
                expiry_date: line.expiry_date,
            });
        }

        let delivery_note_ref =
            normalize_optional_text("delivery_note_ref", req.delivery_note_ref.as_deref(), 80)?;
        let notes = normalize_optional_text("notes", req.notes.as_deref(), 1000)?;

        let cmd = ReceivePurchaseOrderCommand {
            id,
            expected_version: req.expected_version,
            warehouse_id: req.warehouse_id.map(WarehouseId::from_uuid),
            delivery_note_ref,
            notes,
            lines: parsed_lines,
            close_remainder: req.close_remainder,
            close_remainder_reason,
            actor_id: principal.user_id,
            now: self.clock.now(),
            request_ctx: ctx.clone(),
        };

        self.uow.receive_purchase_order(cmd).await
    }

    /// Passe un bon de commande de `received` à `settled` (`RG-20`, amendement `P8`).
    ///
    /// Sécurité `SoD` (`docs/permissions-matrix.md`) : **réservé à l'Admin** (`Permission::SupplierPaymentManage`)
    /// et **refusé (`409 Conflict`)** tant que `PaymentStatusProvider` ne confirme pas un règlement `paid`.
    pub async fn settle_purchase_order(
        &self,
        principal: &AuthenticatedPrincipal,
        id: PurchaseOrderId,
        req: &SettlePurchaseOrderRequest,
        ctx: &RequestContext,
    ) -> Result<PurchaseOrderDto, AppError> {
        ensure_permission(principal, Permission::SupplierPaymentManage)?;
        validate_expected_version(req.expected_version)?;

        let current =
            self.purchase_orders
                .find_detail_by_id(id)
                .await?
                .ok_or(AppError::NotFound {
                    resource: "purchase_order",
                })?;
        let status = PurchaseOrderStatus::from_str(&current.status)
            .map_err(|err| AppError::Internal(format!("statut BC corrompu: {err}")))?;
        status
            .ensure_transition(PurchaseOrderStatus::Settled)
            .map_err(|err| AppError::Conflict(err.to_string()))?;

        if current.version != req.expected_version {
            return Err(AppError::Conflict(format!(
                "conflit de version sur le bon de commande : attendue {}, courante {}",
                req.expected_version, current.version
            )));
        }

        let is_paid = self.payment_status.is_purchase_order_paid(id).await?;
        if !is_paid {
            return Err(AppError::Conflict(
                DomainError::PaymentNotSettled.to_string(),
            ));
        }

        let cmd = SettlePurchaseOrderCommand {
            id,
            expected_version: req.expected_version,
            actor_id: principal.user_id,
            now: self.clock.now(),
            request_ctx: ctx.clone(),
        };

        self.uow.settle_purchase_order(cmd).await
    }
}

fn ensure_permission(
    principal: &AuthenticatedPrincipal,
    permission: Permission,
) -> Result<(), AppError> {
    if principal.role.has_permission(permission) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

fn validation_err(field: &'static str, err: &DomainError) -> AppError {
    AppError::Validation {
        field,
        message: err.to_string(),
    }
}

fn validate_expected_version(version: i64) -> Result<(), AppError> {
    if version < 1 {
        return Err(AppError::Validation {
            field: "expected_version",
            message: "expected_version doit être un entier >= 1".to_owned(),
        });
    }
    Ok(())
}

fn normalize_limit(raw: Option<u32>) -> Result<u32, AppError> {
    let limit = raw.unwrap_or(DEFAULT_PURCHASING_LIMIT);
    if limit == 0 {
        return Err(AppError::Validation {
            field: "limit",
            message: "la taille de page doit être >= 1".to_owned(),
        });
    }
    Ok(limit.min(MAX_PURCHASING_LIMIT))
}

fn validate_payment_terms(days: i16) -> Result<(), AppError> {
    if days < 0 {
        return Err(AppError::Validation {
            field: "payment_terms_days",
            message: "le délai de paiement ne peut pas être négatif".to_owned(),
        });
    }
    Ok(())
}

fn validate_lead_time_days(days: i16) -> Result<(), AppError> {
    if !(0..=MAX_SUPPLIER_LEAD_TIME_DAYS).contains(&days) {
        return Err(AppError::Validation {
            field: "lead_time_days",
            message: format!(
                "le délai de livraison doit être compris entre 0 et {MAX_SUPPLIER_LEAD_TIME_DAYS} jours"
            ),
        });
    }
    Ok(())
}

fn parse_optional_email(raw: Option<&str>) -> Result<Option<Email>, AppError> {
    match raw.map(str::trim) {
        Some(s) if !s.is_empty() => Email::parse(s)
            .map(Some)
            .map_err(|e| validation_err("email", &e)),
        _ => Ok(None),
    }
}

fn parse_optional_phone(
    field: &'static str,
    raw: Option<&str>,
) -> Result<Option<PhoneNumber>, AppError> {
    match raw.map(str::trim) {
        Some(s) if !s.is_empty() => PhoneNumber::parse(s)
            .map(Some)
            .map_err(|e| validation_err(field, &e)),
        _ => Ok(None),
    }
}

fn normalize_optional_text(
    field: &'static str,
    raw: Option<&str>,
    max_chars: usize,
) -> Result<Option<String>, AppError> {
    match raw.map(str::trim) {
        Some(s) if !s.is_empty() => {
            if s.chars().count() > max_chars {
                return Err(AppError::Validation {
                    field,
                    message: format!("longueur maximale dépassée ({max_chars} caractères)"),
                });
            }
            Ok(Some(s.to_owned()))
        }
        _ => Ok(None),
    }
}

fn parse_order_lines(
    raw_lines: &[PurchaseOrderLineInput],
) -> Result<(Vec<NewOrderLineCommand>, Vec<OrderLine>), AppError> {
    let mut seen = HashSet::with_capacity(raw_lines.len());
    let mut cmds = Vec::with_capacity(raw_lines.len());
    let mut domain_lines = Vec::with_capacity(raw_lines.len());

    for raw in raw_lines {
        let product_id = ProductId::from_uuid(raw.product_id);
        if !seen.insert(product_id) {
            return Err(AppError::Validation {
                field: "lines",
                message: format!("le produit {product_id} est présent plusieurs fois"),
            });
        }
        let ordered_quantity = Quantity::from_positive_millis(raw.ordered_quantity_millis)
            .map_err(|e| validation_err("ordered_quantity_millis", &e))?;
        let unit_cost = Money::from_centimes(raw.unit_cost_centimes)
            .map_err(|e| validation_err("unit_cost_centimes", &e))?;
        let tax_rate =
            TaxRate::from_bps(raw.vat_rate_bps).map_err(|e| validation_err("vat_rate_bps", &e))?;
        let line_id = PurchaseOrderLineId::new();

        let domain_line = OrderLine::new(
            line_id,
            product_id,
            ordered_quantity,
            Quantity::ZERO,
            unit_cost,
            tax_rate,
        )
        .map_err(|e| validation_err("lines", &e))?;

        cmds.push(NewOrderLineCommand {
            id: line_id,
            product_id,
            ordered_quantity,
            unit_cost,
            tax_rate,
        });
        domain_lines.push(domain_line);
    }

    Ok((cmds, domain_lines))
}

fn supplier_audit_snapshot(supplier: &Supplier) -> Value {
    json!({
        "code": supplier.code.as_str(),
        "name": supplier.name.as_str(),
        "phone": supplier.phone.as_str(),
        "email": supplier.email.as_ref().map(Email::as_str),
        "wave_phone": supplier.wave_phone.as_ref().map(PhoneNumber::as_str),
        "wave_phone_changed_at": supplier.wave_phone_changed_at,
        "payment_terms_days": supplier.payment_terms_days,
        "lead_time_days": supplier.lead_time_days,
        "is_active": supplier.is_active,
        "deleted_at": supplier.deleted_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::purchasing_ports::{
        PurchaseOrderPage, SupplierPage, UnavailablePaymentStatusProvider,
    };
    use chrono::TimeZone;
    use std::sync::Mutex;
    use sunustock_domain::{BoxFuture, UserId};
    use sunustock_shared::{PurchaseOrderLineDto, PurchaseOrderSummaryDto};

    struct FixedClock(DateTime<Utc>);
    impl Clock for FixedClock {
        fn now(&self) -> DateTime<Utc> {
            self.0
        }
    }

    struct InMemorySuppliers {
        items: Mutex<Vec<Supplier>>,
        has_history: Mutex<bool>,
    }

    impl InMemorySuppliers {
        fn new(has_history: bool) -> Self {
            Self {
                items: Mutex::new(Vec::new()),
                has_history: Mutex::new(has_history),
            }
        }
    }

    impl SupplierRepository for InMemorySuppliers {
        fn find_by_id(&self, id: SupplierId) -> BoxFuture<'_, Result<Option<Supplier>, AppError>> {
            let found = self
                .items
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .find(|s| s.id == id)
                .cloned();
            Box::pin(async move { Ok(found) })
        }

        fn list(
            &self,
            _query: &SupplierListQuery,
        ) -> BoxFuture<'_, Result<SupplierPage, AppError>> {
            let items = self
                .items
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            Box::pin(async move {
                Ok(SupplierPage {
                    items,
                    next_cursor: None,
                    has_more: false,
                })
            })
        }

        fn create(
            &self,
            supplier: &Supplier,
            _audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<Supplier, AppError>> {
            let mut guard = self
                .items
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.iter().any(|s| s.code == supplier.code) {
                return Box::pin(async { Err(AppError::Conflict("code dupliqué".to_owned())) });
            }
            guard.push(supplier.clone());
            let cloned = supplier.clone();
            Box::pin(async move { Ok(cloned) })
        }

        fn update(
            &self,
            supplier: &Supplier,
            _audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<Supplier, AppError>> {
            let mut guard = self
                .items
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(slot) = guard.iter_mut().find(|s| s.id == supplier.id) {
                *slot = supplier.clone();
                let cloned = supplier.clone();
                return Box::pin(async move { Ok(cloned) });
            }
            Box::pin(async {
                Err(AppError::NotFound {
                    resource: "supplier",
                })
            })
        }

        fn has_history(&self, _id: SupplierId) -> BoxFuture<'_, Result<bool, AppError>> {
            let flag = *self
                .has_history
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            Box::pin(async move { Ok(flag) })
        }

        fn archive(
            &self,
            id: SupplierId,
            deleted_at: DateTime<Utc>,
            _audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            let mut guard = self
                .items
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(slot) = guard.iter_mut().find(|s| s.id == id) {
                slot.is_active = false;
                slot.deleted_at = Some(deleted_at);
            }
            Box::pin(async { Ok(()) })
        }

        fn delete_physically(
            &self,
            id: SupplierId,
            _audit: &sunustock_domain::AuditEvent,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            let mut guard = self
                .items
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.retain(|s| s.id != id);
            Box::pin(async { Ok(()) })
        }
    }

    struct StubPoRepo {
        detail: Mutex<Option<PurchaseOrderDto>>,
    }

    impl StubPoRepo {
        fn with_detail(dto: Option<PurchaseOrderDto>) -> Self {
            Self {
                detail: Mutex::new(dto),
            }
        }
    }

    impl PurchaseOrderRepository for StubPoRepo {
        fn find_detail_by_id(
            &self,
            _id: PurchaseOrderId,
        ) -> BoxFuture<'_, Result<Option<PurchaseOrderDto>, AppError>> {
            let item = self
                .detail
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            Box::pin(async move { Ok(item) })
        }

        fn list(
            &self,
            _query: &PurchaseOrderListQuery,
        ) -> BoxFuture<'_, Result<PurchaseOrderPage, AppError>> {
            let summary = self
                .detail
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .map(|d| PurchaseOrderSummaryDto {
                    id: d.id,
                    order_number: d.order_number.clone(),
                    status: d.status.clone(),
                    version: d.version,
                    supplier_id: d.supplier_id,
                    supplier_name: d.supplier_name.clone(),
                    warehouse_id: d.warehouse_id,
                    warehouse_name: d.warehouse_name.clone(),
                    line_count: i64::try_from(d.lines.len()).unwrap_or(0),
                    subtotal_centimes: d.subtotal_centimes,
                    vat_centimes: d.vat_centimes,
                    total_centimes: d.total_centimes,
                    created_at: d.created_at,
                    updated_at: d.updated_at,
                });
            let items = summary.into_iter().collect();
            Box::pin(async move {
                Ok(PurchaseOrderPage {
                    items,
                    next_cursor: None,
                    has_more: false,
                })
            })
        }

        fn list_history(
            &self,
            id: PurchaseOrderId,
        ) -> BoxFuture<'_, Result<Option<PurchaseOrderHistoryResponse>, AppError>> {
            Box::pin(async move {
                Ok(Some(PurchaseOrderHistoryResponse {
                    purchase_order_id: id.as_uuid(),
                    order_number: "BC-2026-0001".to_owned(),
                    items: vec![],
                }))
            })
        }
    }

    struct StubUow {
        result: Mutex<PurchaseOrderDto>,
        fail_receive: bool,
    }

    impl PurchasingUnitOfWork for StubUow {
        fn create_purchase_order(
            &self,
            _cmd: CreatePurchaseOrderCommand,
        ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
            let dto = self
                .result
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            Box::pin(async move { Ok(dto) })
        }

        fn update_purchase_order(
            &self,
            _cmd: UpdatePurchaseOrderCommand,
        ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
            let dto = self
                .result
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            Box::pin(async move { Ok(dto) })
        }

        fn validate_purchase_order(
            &self,
            _cmd: ValidatePurchaseOrderCommand,
        ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
            let mut dto = self
                .result
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            dto.status = "validated".to_owned();
            dto.version += 1;
            Box::pin(async move { Ok(dto) })
        }

        fn cancel_purchase_order(
            &self,
            cmd: CancelPurchaseOrderCommand,
        ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
            let mut dto = self
                .result
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            dto.status = "cancelled".to_owned();
            dto.cancellation_reason = Some(cmd.reason);
            dto.version += 1;
            Box::pin(async move { Ok(dto) })
        }

        fn receive_purchase_order(
            &self,
            _cmd: ReceivePurchaseOrderCommand,
        ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
            if self.fail_receive {
                return Box::pin(async {
                    Err(AppError::Internal(
                        "panne injectée en transaction".to_owned(),
                    ))
                });
            }
            let mut dto = self
                .result
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            dto.status = "received".to_owned();
            dto.version += 1;
            Box::pin(async move { Ok(dto) })
        }

        fn settle_purchase_order(
            &self,
            _cmd: SettlePurchaseOrderCommand,
        ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
            let mut dto = self
                .result
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            dto.status = "settled".to_owned();
            dto.version += 1;
            Box::pin(async move { Ok(dto) })
        }
    }

    struct AlwaysPaidProvider;
    impl PaymentStatusProvider for AlwaysPaidProvider {
        fn is_purchase_order_paid(
            &self,
            _id: PurchaseOrderId,
        ) -> BoxFuture<'_, Result<bool, AppError>> {
            Box::pin(async { Ok(true) })
        }
    }

    fn principal(role: Role) -> Result<AuthenticatedPrincipal, DomainError> {
        Ok(AuthenticatedPrincipal {
            user_id: UserId::new(),
            email: Email::parse("test@sunustock.sn")?,
            role,
        })
    }

    fn sample_po_dto(status: &str, version: i64) -> PurchaseOrderDto {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 6, 10, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        PurchaseOrderDto {
            id: Uuid::now_v7(),
            order_number: "BC-2026-0001".to_owned(),
            status: status.to_owned(),
            version,
            supplier_id: Uuid::now_v7(),
            supplier_code: "SUP-SOCO".to_owned(),
            supplier_name: "SOCOCIM".to_owned(),
            supplier_phone: "+221771234567".to_owned(),
            supplier_address: None,
            warehouse_id: Uuid::now_v7(),
            warehouse_code: "WH-MAIN".to_owned(),
            warehouse_name: "Magasin Principal".to_owned(),
            subtotal_centimes: 410_000,
            vat_centimes: 73_800,
            total_centimes: 483_800,
            lines: vec![PurchaseOrderLineDto {
                id: Uuid::now_v7(),
                product_id: Uuid::now_v7(),
                product_sku: "SUNU-01-001".to_owned(),
                product_name: "Ciment 50kg".to_owned(),
                product_unit: "bag".to_owned(),
                is_perishable: false,
                ordered_quantity_millis: 1_000,
                received_quantity_millis: 0,
                remaining_quantity_millis: 1_000,
                unit_cost_centimes: 410_000,
                vat_rate_bps: 1800,
                line_subtotal_centimes: 410_000,
                line_vat_centimes: 73_800,
                line_total_centimes: 483_800,
            }],
            receipts: vec![],
            created_by: Uuid::now_v7(),
            created_by_name: "Fatou".to_owned(),
            validated_by: None,
            validated_by_name: None,
            validated_at: None,
            received_at: None,
            settled_at: None,
            cancelled_at: None,
            cancellation_reason: None,
            created_at: now,
            updated_at: now,
        }
    }

    fn build_service(
        po: PurchaseOrderDto,
        has_supplier_history: bool,
        paid: bool,
        fail_receive: bool,
    ) -> PurchasingService {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 6, 10, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let payment: Arc<dyn PaymentStatusProvider> = if paid {
            Arc::new(AlwaysPaidProvider)
        } else {
            Arc::new(UnavailablePaymentStatusProvider)
        };
        PurchasingService::new(
            Arc::new(InMemorySuppliers::new(has_supplier_history)),
            Arc::new(StubPoRepo::with_detail(Some(po.clone()))),
            Arc::new(StubUow {
                result: Mutex::new(po),
                fail_receive,
            }),
            payment,
            Arc::new(FixedClock(now)),
        )
    }

    #[tokio::test]
    async fn supplier_crud_delete_vs_archive_and_seller_forbidden()
    -> Result<(), Box<dyn std::error::Error>> {
        let svc = build_service(sample_po_dto("draft", 1), true, false, false);
        let ctx = RequestContext::default();
        let manager = principal(Role::StockManager)?;
        let seller = principal(Role::Seller)?;

        let create_req = CreateSupplierRequest {
            code: "sup-zig".to_owned(),
            name: "Casamance Matériaux".to_owned(),
            contact_name: Some("Ibrahima".to_owned()),
            phone: "+221 77 555 11 22".to_owned(),
            email: Some("Contact@Casamance.SN".to_owned()),
            address: Some("Ziguinchor".to_owned()),
            wave_phone: Some("+221775551122".to_owned()),
            payment_terms_days: 30,
            lead_time_days: 5,
        };

        // Seller interdit partout en approvisionnement
        assert_eq!(
            svc.create_supplier(&seller, &create_req, &ctx).await,
            Err(AppError::Forbidden)
        );
        assert_eq!(
            svc.list_suppliers(&seller, &ListSuppliersParams::default())
                .await,
            Err(AppError::Forbidden)
        );

        let created = svc.create_supplier(&manager, &create_req, &ctx).await?;
        assert_eq!(created.code, "SUP-ZIG");
        assert_eq!(created.phone, "+221775551122");
        assert_eq!(created.email.as_deref(), Some("contact@casamance.sn"));

        // Mise à jour
        let updated = svc
            .update_supplier(
                &manager,
                SupplierId::from_uuid(created.id),
                &UpdateSupplierRequest {
                    clear_email: true,
                    payment_terms_days: Some(45),
                    ..UpdateSupplierRequest::default()
                },
                &ctx,
            )
            .await?;
        assert!(updated.email.is_none());
        assert_eq!(updated.payment_terms_days, 45);

        // Suppression avec historique -> archived
        let del_res = svc
            .delete_supplier(&manager, SupplierId::from_uuid(created.id), &ctx)
            .await?;
        assert_eq!(del_res.mode, "archived");
        assert!(del_res.deleted_at.is_some());

        // Suppression sans historique -> deleted
        let svc_no_hist = build_service(sample_po_dto("draft", 1), false, false, false);
        let created2 = svc_no_hist
            .create_supplier(&manager, &create_req, &ctx)
            .await?;
        let del_phys = svc_no_hist
            .delete_supplier(&manager, SupplierId::from_uuid(created2.id), &ctx)
            .await?;
        assert_eq!(del_phys.mode, "deleted");
        assert!(del_phys.deleted_at.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn close_remainder_is_admin_only_and_requires_reason()
    -> Result<(), Box<dyn std::error::Error>> {
        let po = sample_po_dto("partially_received", 3);
        let po_id = PurchaseOrderId::from_uuid(po.id);
        let svc = build_service(po, false, false, false);
        let ctx = RequestContext::default();
        let manager = principal(Role::StockManager)?;
        let admin = principal(Role::Admin)?;

        let close_req = ReceivePurchaseOrderRequest {
            expected_version: 3,
            warehouse_id: None,
            delivery_note_ref: None,
            notes: None,
            lines: vec![],
            close_remainder: true,
            close_remainder_reason: Some("Reliquat abandonné par le fournisseur".to_owned()),
        };

        // Gestionnaire interdit (P4)
        assert_eq!(
            svc.receive_purchase_order(&manager, po_id, &close_req, &ctx)
                .await,
            Err(AppError::Forbidden)
        );

        // Admin avec motif trop court -> 422
        let short_req = ReceivePurchaseOrderRequest {
            close_remainder_reason: Some("non".to_owned()),
            ..close_req.clone()
        };
        assert!(matches!(
            svc.receive_purchase_order(&admin, po_id, &short_req, &ctx)
                .await,
            Err(AppError::Validation {
                field: "close_remainder_reason",
                ..
            })
        ));

        // Admin avec motif valide -> OK
        let res = svc
            .receive_purchase_order(&admin, po_id, &close_req, &ctx)
            .await?;
        assert_eq!(res.status, "received");
        Ok(())
    }

    #[tokio::test]
    async fn settle_requires_admin_received_status_version_and_paid_payment()
    -> Result<(), Box<dyn std::error::Error>> {
        let po_received = sample_po_dto("received", 4);
        let po_id = PurchaseOrderId::from_uuid(po_received.id);
        let ctx = RequestContext::default();
        let admin = principal(Role::Admin)?;
        let manager = principal(Role::StockManager)?;
        let req = SettlePurchaseOrderRequest {
            expected_version: 4,
        };

        // 1. Gestionnaire interdit sur /settle (SoD P8 / permissions-matrix.md)
        let svc_unpaid = build_service(po_received.clone(), false, false, false);
        assert_eq!(
            svc_unpaid
                .settle_purchase_order(&manager, po_id, &req, &ctx)
                .await,
            Err(AppError::Forbidden)
        );

        // 2. Admin mais paiement non payé -> 409 Conflict
        assert!(matches!(
            svc_unpaid
                .settle_purchase_order(&admin, po_id, &req, &ctx)
                .await,
            Err(AppError::Conflict(_))
        ));

        // 3. Conflit de version -> 409 Conflict
        let svc_paid = build_service(po_received, false, true, false);
        assert!(matches!(
            svc_paid
                .settle_purchase_order(
                    &admin,
                    po_id,
                    &SettlePurchaseOrderRequest {
                        expected_version: 2,
                    },
                    &ctx,
                )
                .await,
            Err(AppError::Conflict(_))
        ));

        // 4. Statut non reçu (validated) même si paid == true -> 409 Conflict
        let po_val = sample_po_dto("validated", 2);
        let svc_val_paid = build_service(po_val.clone(), false, true, false);
        assert!(matches!(
            svc_val_paid
                .settle_purchase_order(
                    &admin,
                    PurchaseOrderId::from_uuid(po_val.id),
                    &SettlePurchaseOrderRequest {
                        expected_version: 2,
                    },
                    &ctx,
                )
                .await,
            Err(AppError::Conflict(_))
        ));

        // 5. Admin + reçu + version OK + paiement paid -> 200 settled
        let settled = svc_paid
            .settle_purchase_order(&admin, po_id, &req, &ctx)
            .await?;
        assert_eq!(settled.status, "settled");
        Ok(())
    }

    #[tokio::test]
    async fn validates_purchase_order_inputs_and_propagates_uow_errors()
    -> Result<(), Box<dyn std::error::Error>> {
        let po = sample_po_dto("validated", 2);
        let po_id = PurchaseOrderId::from_uuid(po.id);
        let svc = build_service(po, false, false, true);
        let admin = principal(Role::Admin)?;
        let ctx = RequestContext::default();

        // Doublon produit dans les lignes -> 422
        let dup_pid = Uuid::now_v7();
        let bad_create = CreatePurchaseOrderRequest {
            supplier_id: Uuid::now_v7(),
            warehouse_id: Uuid::now_v7(),
            lines: vec![
                PurchaseOrderLineInput {
                    product_id: dup_pid,
                    ordered_quantity_millis: 5_000,
                    unit_cost_centimes: 100_000,
                    vat_rate_bps: 1800,
                },
                PurchaseOrderLineInput {
                    product_id: dup_pid,
                    ordered_quantity_millis: 3_000,
                    unit_cost_centimes: 100_000,
                    vat_rate_bps: 1800,
                },
            ],
        };
        assert!(matches!(
            svc.create_purchase_order(&admin, &bad_create, &ctx).await,
            Err(AppError::Validation { field: "lines", .. })
        ));

        // Motif d'annulation trop court -> 422
        assert!(matches!(
            svc.cancel_purchase_order(
                &admin,
                po_id,
                &CancelPurchaseOrderRequest {
                    expected_version: 2,
                    reason: "non".to_owned(),
                },
                &ctx,
            )
            .await,
            Err(AppError::Validation {
                field: "reason",
                ..
            })
        ));

        // Panne UoW propagée proprement
        let receive_req = ReceivePurchaseOrderRequest {
            expected_version: 2,
            warehouse_id: None,
            delivery_note_ref: Some("BL-01".to_owned()),
            notes: None,
            lines: vec![sunustock_shared::ReceiveLineInput {
                product_id: Uuid::now_v7(),
                received_quantity_millis: 1_000,
                batch_number: None,
                expiry_date: None,
            }],
            close_remainder: false,
            close_remainder_reason: None,
        };
        assert!(matches!(
            svc.receive_purchase_order(&admin, po_id, &receive_req, &ctx)
                .await,
            Err(AppError::Internal(_))
        ));
        Ok(())
    }

    #[tokio::test]
    async fn covers_list_detail_history_update_and_validate_purchase_orders()
    -> Result<(), Box<dyn std::error::Error>> {
        let po = sample_po_dto("draft", 1);
        let po_id = PurchaseOrderId::from_uuid(po.id);
        let svc = build_service(po, false, false, false);
        let manager = principal(Role::StockManager)?;
        let seller = principal(Role::Seller)?;
        let ctx = RequestContext::default();

        // Lecture & historique OK pour Gestionnaire, 403 pour Vendeur
        assert_eq!(
            svc.get_purchase_order(&seller, po_id).await,
            Err(AppError::Forbidden)
        );
        let detail = svc.get_purchase_order(&manager, po_id).await?;
        assert_eq!(detail.order_number, "BC-2026-0001");
        let hist = svc.get_purchase_order_history(&manager, po_id).await?;
        assert_eq!(hist.order_number, "BC-2026-0001");

        // Liste avec filtre statut + validation bornes temporelles / limit
        let list = svc
            .list_purchase_orders(
                &manager,
                &ListPurchaseOrdersParams {
                    status: Some("draft".to_owned()),
                    limit: Some(10),
                    ..ListPurchaseOrdersParams::default()
                },
            )
            .await?;
        assert_eq!(list.items.len(), 1);

        let now = Utc::now();
        assert!(matches!(
            svc.list_purchase_orders(
                &manager,
                &ListPurchaseOrdersParams {
                    from: Some(now + chrono::Duration::days(2)),
                    to: Some(now),
                    ..ListPurchaseOrdersParams::default()
                },
            )
            .await,
            Err(AppError::Validation { field: "from", .. })
        ));
        assert!(matches!(
            svc.list_purchase_orders(
                &manager,
                &ListPurchaseOrdersParams {
                    limit: Some(0),
                    ..ListPurchaseOrdersParams::default()
                },
            )
            .await,
            Err(AppError::Validation { field: "limit", .. })
        ));

        // Mise à jour brouillon & validation
        let updated = svc
            .update_purchase_order(
                &manager,
                po_id,
                &UpdatePurchaseOrderRequest {
                    expected_version: 1,
                    supplier_id: None,
                    warehouse_id: None,
                    lines: Some(vec![PurchaseOrderLineInput {
                        product_id: Uuid::now_v7(),
                        ordered_quantity_millis: 5_000,
                        unit_cost_centimes: 410_000,
                        vat_rate_bps: 1800,
                    }]),
                },
                &ctx,
            )
            .await?;
        assert_eq!(updated.order_number, "BC-2026-0001");

        let validated = svc
            .validate_purchase_order(
                &manager,
                po_id,
                &ValidatePurchaseOrderRequest {
                    expected_version: 1,
                },
                &ctx,
            )
            .await?;
        assert_eq!(validated.status, "validated");

        // expected_version == 0 -> 422
        assert!(matches!(
            svc.validate_purchase_order(
                &manager,
                po_id,
                &ValidatePurchaseOrderRequest {
                    expected_version: 0,
                },
                &ctx,
            )
            .await,
            Err(AppError::Validation {
                field: "expected_version",
                ..
            })
        ));
        Ok(())
    }
}
