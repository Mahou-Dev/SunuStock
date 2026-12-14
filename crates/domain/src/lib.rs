//! Cœur métier pur de `SunuStock`.
//!
//! Ce crate ne possède aucune dépendance vers un framework HTTP, une base de données
//! ou un runtime asynchrone particulier (architecture hexagonale stricte).

pub mod alerts;
pub mod analytics;
pub mod audit;
pub mod auth;
pub mod catalog;
pub mod payments;
pub mod purchasing;
pub mod reports;
pub mod stock;

pub use alerts::{
    Alert, AlertChannel, AlertId, AlertRule, AlertRuleId, AlertRuleType, AlertSeverity,
    AlertStatus, AlertType, DEFAULT_EXPIRY_CRITICAL_DAYS, DEFAULT_EXPIRY_WARNING_DAYS,
    DEFAULT_NOTIFICATION_MAX_ATTEMPTS, DEFAULT_RETRY_BASE_SECONDS, DEFAULT_RETRY_MAX_SECONDS,
    DedupKey, ExpiryEvaluation, ExpiryThreshold, MAX_EXPIRY_THRESHOLD_DAYS, MAX_RETRY_JITTER_BPS,
    NotificationId, NotificationStatus, PhoneNumberE164, classify_batch_expiry,
    compute_retry_delay_seconds, dakar_date, dakar_day_start_utc, escape_html,
    evaluate_stock_alert, format_expiry_alert_message, format_quantity_millis_fr,
    format_stock_alert_message,
};
pub use analytics::{
    CsvCell, DEFAULT_DORMANT_DAYS, DEFAULT_FORECAST_WINDOW_DAYS, DEFAULT_SAFETY_DAYS,
    DEFAULT_TOP_PRODUCTS_LIMIT, DailyStockObservation, DakarDateRange, LeadTimeSource,
    LineMarginHt, MAX_DAILY_RANGE_DAYS, MAX_DORMANT_DAYS, MAX_FORECAST_WINDOW_DAYS,
    MAX_MONTHLY_RANGE_DAYS, MAX_SAFETY_DAYS, MAX_TOP_PRODUCTS_LIMIT, ReorderForecastComputation,
    ReorderForecastInput, ReorderPriority, SeriesSummaryStats, TimeGranularity, TopProductsSortBy,
    compute_line_margin_ht, compute_margin_rate_bps, compute_moving_average,
    compute_moving_average_with_warmup, compute_reorder_forecast, compute_series_summary,
    compute_variation_bps, dakar_naive_date_start_utc, format_typed_csv_row, is_full_day_stockout,
    round_half_away_from_zero_i128_to_i64,
};

pub use audit::{
    AuditAction, AuditAnomalyKind, AuditChainAnomaly, AuditChainRow, AuditDiffKind, AuditEvent,
    AuditEventId, AuditFieldDiff, AuditOutcome, AuditResourceType, ChainVerifyCursor,
    GENESIS_PREV_HASH, MAX_CORRELATION_ID_LEN, MAX_USER_AGENT_LEN, NewAuditEvent, REDACTED_VALUE,
    SENSITIVE_KEY_TOKENS, canonical_audit_json_v2, canonicalize_json_value, compute_audit_hash_v2,
    compute_json_diff, escape_csv_cell, format_canonical_utc, format_csv_row, is_sensitive_key,
    redact_json_value, sanitize_spreadsheet_text,
};
pub use auth::{
    Email, LOCKOUT_DURATION_MINUTES, MAX_FAILED_LOGIN_ATTEMPTS, PasswordPolicy, Permission,
    RefreshTokenRecord, Role, UserAccount, UserId, role_has_permission,
};
pub use catalog::{
    Category, CategoryCode, CategoryDeletionMode, CategoryId, CategoryName, CategoryUsageCounts,
    MAX_CATEGORY_DEPTH, PackagingConversion, Product, ProductId, ProductName, Sku, StockStatus,
    UnitOfMeasure, VatRate, WarehouseId, evaluate_stock_status,
};
pub use payments::{
    DisputeReason, DisputeResolutionOutcome, MAX_PAYMENT_REASON_LEN, MAX_PAYMENT_REFERENCE_LEN,
    MIN_PAYMENT_REASON_LEN, PaymentAmount, PaymentId, PaymentIdempotencyKey, PaymentLedgerItem,
    PaymentReference, PaymentState, PaymentStatus, PaymentStatusHistoryEntry, PaymentSubStatus,
    PurchaseOrderPaymentSummary, RECENT_WAVE_PHONE_CHANGE_WINDOW_HOURS, SupplierPayment,
    WavePhoneNumber, ensure_can_initiate_payment, ensure_po_payable,
    ensure_po_ready_for_settlement, is_recent_wave_phone_change,
};
pub use purchasing::{
    BatchNumber, DEFAULT_SUPPLIER_LEAD_TIME_DAYS, MAX_SUPPLIER_LEAD_TIME_DAYS,
    MIN_PURCHASING_REASON_LEN, OrderLine, PhoneNumber, PurchaseOrder, PurchaseOrderId,
    PurchaseOrderLineId, PurchaseOrderNumber, PurchaseOrderStatus, PurchaseOrderStatusHistoryEntry,
    PurchaseOrderTotals, Supplier, SupplierCode, SupplierDeletionMode, SupplierId, SupplierName,
    TaxRate, compute_purchase_order_totals, recalculate_cump, validate_mandatory_reason,
    validate_receipt_batch,
};
pub use reports::{
    BRAND_BORDER_GRAY_RGB, BRAND_LIGHT_MINT_RGB, BRAND_MANGROVE_GREEN_RGB, BRAND_MUTED_GRAY_RGB,
    BRAND_OCHRE_RGB, BRAND_SLATE_DARK_RGB, CompanyProfile, DEFAULT_MAX_CONCURRENT_REPORTS,
    DEFAULT_MAX_PDF_ROWS, DEFAULT_MAX_XLSX_ROWS, DEFAULT_REPORT_RETRY_AFTER_SECONDS,
    InventoryCategoryGroup, InventoryReportLine, InventoryReportModel, InventoryWarehouseGroup,
    MAX_REPORT_DATE_RANGE_DAYS, ProductExportRow, ProductsExportModel, PurchaseOrderDocLine,
    PurchaseOrderDocReceipt, PurchaseOrderDocumentModel, PurchaseOrderExportRow,
    PurchaseOrderWatermark, PurchaseOrdersExportModel, ROUNDING_NOTE_RG01, ReportFormat,
    ReportMetadata, StockMovementExportRow, StockMovementsExportModel, VALUATION_CUMP_NOTE,
    build_safe_report_filename, format_bps_percent_fr, format_date_fr, format_datetime_dakar_fr,
    format_fcfa, format_integer_with_nbsp, format_po_status_fr, format_quantity_fr,
    round_centimes_to_fcfa,
};
pub use stock::{
    BatchId, ComputedSaleLine, ComputedSaleTotals, DiscountRate, DomainEvent, EXPIRY_CRITICAL_DAYS,
    EXPIRY_WARNING_DAYS, InventoryLineVariance, InventoryReference, InventorySessionId,
    InventorySessionStatus, Lot, LotAllocation, MIN_MOVEMENT_REASON_LEN, MovementReason,
    MovementType, OutputKind, PaymentMethod, SELLER_MAX_DISCOUNT_BPS, SaleId, SaleReceiptNumber,
    SignedQuantity, StockLevel, StockMovementId, TransferId, TransferReference, TransferStatus,
    allocate_fefo, compute_inventory_line_variance, compute_sale_line, compute_sale_totals,
    ensure_distinct_warehouses, evaluate_lot_near_expiry,
};

use std::future::Future;
use std::pin::Pin;
use thiserror::Error;

/// Erreurs métier du domaine `SunuStock`.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum DomainError {
    /// Dépassement arithmétique sur une valeur monétaire ou quantitative.
    #[error("dépassement arithmétique détecté")]
    ArithmeticOverflow,
    /// Montant monétaire négatif interdit.
    #[error("un montant ne peut pas être négatif: {0}")]
    NegativeMoney(i64),
    /// Quantité négative interdite (invariant RG-06).
    #[error("le stock ne peut jamais être négatif: {0}")]
    NegativeQuantity(i64),
    /// Quantité strictement positive requise (ex. facteur de conditionnement, mouvement).
    #[error("une quantité strictement positive est requise: {0}")]
    NonPositiveQuantity(i64),
    /// Code-barres EAN-13 invalide (invariant RG-03).
    #[error("code-barres EAN-13 invalide: {0}")]
    InvalidBarcode(String),
    /// SKU produit invalide.
    #[error("SKU produit invalide: {0}")]
    InvalidSku(String),
    /// Nom produit invalide.
    #[error("nom de produit invalide: {0}")]
    InvalidProductName(String),
    /// Code catégorie invalide.
    #[error("code catégorie invalide: {0}")]
    InvalidCategoryCode(String),
    /// Nom catégorie invalide.
    #[error("nom de catégorie invalide: {0}")]
    InvalidCategoryName(String),
    /// Unité de mesure inconnue (`RG-05`).
    #[error("unité de mesure invalide: {0}")]
    InvalidUnitOfMeasure(String),
    /// Taux de TVA non supporté (`RG-02` : 0 ou 1800 bps).
    #[error("taux de TVA invalide (attendu 0 ou 1800 bps): {0}")]
    InvalidVatRate(i16),
    /// Conditionnement fournisseur invalide.
    #[error("conditionnement fournisseur invalide: {0}")]
    InvalidPackaging(String),
    /// Statut de stock inconnu (`ok`, `low`, `out_of_stock`).
    #[error("statut de stock invalide: {0}")]
    InvalidStockStatus(String),
    /// Cycle détecté dans la hiérarchie des catégories (`RG-04`).
    #[error("cycle détecté dans la hiérarchie des catégories")]
    CategoryCycle,
    /// Profondeur de catégorie supérieure à 2 niveaux (`RG-04`).
    #[error("profondeur maximale de catégorie dépassée (2 niveaux : Famille -> Sous-famille)")]
    CategoryMaxDepthExceeded,
    /// Rattachement à une catégorie archivée interdit.
    #[error("impossible de rattacher un élément à une catégorie archivée")]
    ArchivedCategory,
    /// Suppression de catégorie refusée car elle contient des sous-catégories actives.
    #[error("impossible de supprimer une catégorie qui contient des sous-catégories actives")]
    CategoryHasChildren,
    /// Suppression de catégorie refusée car elle contient des produits actifs.
    #[error("impossible de supprimer une catégorie qui contient des produits actifs")]
    CategoryHasProducts,
    /// Mouvement de stock interdit sur un produit archivé (`RG-25`).
    #[error("un produit archivé ({0}) ne peut plus recevoir de mouvements de stock")]
    ArchivedProductMovementForbidden(ProductId),
    /// Code fournisseur invalide.
    #[error("code fournisseur invalide: {0}")]
    InvalidSupplierCode(String),
    /// Nom fournisseur invalide.
    #[error("nom fournisseur invalide: {0}")]
    InvalidSupplierName(String),
    /// Numéro de téléphone invalide.
    #[error("numéro de téléphone invalide: {0}")]
    InvalidPhoneNumber(String),
    /// Fournisseur inactif ou archivé.
    #[error("le fournisseur {0} est inactif ou archivé")]
    InactiveSupplier(SupplierId),
    /// Numéro de lot invalide.
    #[error("numéro de lot invalide: {0}")]
    InvalidBatchNumber(String),
    /// Numéro de bon de commande invalide (`BC-AAAA-NNNN`).
    #[error("numéro de bon de commande invalide (attendu BC-AAAA-NNNN): {0}")]
    InvalidPurchaseOrderNumber(String),
    /// Statut de bon de commande inconnu.
    #[error("statut de bon de commande invalide: {0}")]
    InvalidPurchaseOrderStatus(String),
    /// Transition de statut illégale sur un bon de commande (`RG-14`).
    #[error("transition de statut interdite sur le bon de commande : {from} -> {to}")]
    InvalidPurchaseOrderTransition {
        from: PurchaseOrderStatus,
        to: PurchaseOrderStatus,
    },
    /// Modification interdite sur un bon de commande non brouillon (`RG-14`).
    #[error("le bon de commande au statut '{0}' est verrouillé et ne peut plus être modifié")]
    PurchaseOrderLocked(PurchaseOrderStatus),
    /// Validation d'un bon de commande sans ligne interdite (`RG-14`).
    #[error("un bon de commande doit contenir au moins une ligne pour être validé")]
    EmptyPurchaseOrder,
    /// Doublon de produit dans les lignes d'un bon de commande.
    #[error("le produit {0} apparaît plusieurs fois dans le bon de commande")]
    DuplicatePurchaseOrderLine(ProductId),
    /// Dépassement de la quantité commandée lors d'une réception (`RG-15`).
    #[error(
        "sur-réception interdite pour le produit {product_id} : cumul demandé {attempted_total_millis} > commandé {ordered_millis}"
    )]
    OverReceipt {
        product_id: ProductId,
        ordered_millis: i64,
        attempted_total_millis: i64,
    },
    /// Annulation interdite après qu'une réception a déjà crédité le stock (`RG-14`).
    #[error("impossible d'annuler un bon de commande ayant déjà reçu des marchandises")]
    CannotCancelAfterReceipt,
    /// Clôture manuelle de reliquat impossible sans aucune réception préalable.
    #[error(
        "impossible de clôturer le reliquat sans aucune marchandise réceptionnée (utilisez l'annulation)"
    )]
    CannotCloseRemainderWithoutReceipt,
    /// Passage au statut `soldé` impossible sans paiement fournisseur confirmé `paid` (`RG-20`).
    #[error(
        "impossible de solder le bon de commande sans règlement fournisseur confirmé au statut 'paid'"
    )]
    PaymentNotSettled,
    /// Montant de règlement nul ou négatif interdit (`RG-01`).
    #[error("le montant d'un règlement fournisseur doit être strictement positif: {0}")]
    NonPositivePaymentAmount(i64),
    /// Montant de règlement non multiple de 100 centimes (Wave XOF entier FCFA — `RG-01`).
    #[error(
        "le montant d'un règlement Wave doit être un entier FCFA (multiple de 100 centimes): {0}"
    )]
    NonIntegerFcfaPaymentAmount(i64),
    /// Clé d'idempotence de paiement invalide (`RG-21`).
    #[error("clé d'idempotence UUID invalide: {0}")]
    InvalidPaymentIdempotencyKey(String),
    /// Statut métier de paiement inconnu (`pending`, `paid`, `dispute`).
    #[error("statut de paiement invalide: {0}")]
    InvalidPaymentStatus(String),
    /// Sous-état interne de paiement inconnu.
    #[error("sous-état de paiement invalide: {0}")]
    InvalidPaymentSubStatus(String),
    /// Issue de résolution de litige inconnue (`pay_supplier` ou `refund_cancel`).
    #[error("issue de résolution de litige invalide (attendu pay_supplier ou refund_cancel): {0}")]
    InvalidDisputeResolution(String),
    /// Référence passerelle Wave invalide.
    #[error("référence passerelle Wave invalide: {0}")]
    InvalidPaymentReference(String),
    /// Motif de litige invalide.
    #[error("motif de litige invalide: {0}")]
    InvalidDisputeReason(String),
    /// Numéro Mobile Money Wave Sénégal invalide (`+2217[05678][0-9]{7}`).
    #[error("numéro Mobile Money Wave Sénégal invalide (attendu +22170/75/76/77/78xxxxxxx): {0}")]
    InvalidWavePhoneNumber(String),
    /// Numéro Mobile Money Wave manquant sur la fiche fournisseur (Amendement 4).
    #[error(
        "aucun numéro Mobile Money Wave configuré sur la fiche du fournisseur (suppliers.wave_phone)"
    )]
    MissingSupplierWavePhone,
    /// Combinaison incohérente `(status, sub_status)` sur un paiement.
    #[error("état de paiement incohérent : status='{status}', sub_status='{sub_status}'")]
    InconsistentPaymentState {
        status: PaymentStatus,
        sub_status: PaymentSubStatus,
    },
    /// Transition d'état illégale sur un règlement fournisseur.
    #[error(
        "transition de règlement interdite : ({from_status}/{from_sub_status}) -> ({to_status}/{to_sub_status})"
    )]
    InvalidPaymentTransition {
        from_status: PaymentStatus,
        from_sub_status: PaymentSubStatus,
        to_status: PaymentStatus,
        to_sub_status: PaymentSubStatus,
    },
    /// Bon de commande non éligible au paiement (`received` requis — `RG-20`).
    #[error(
        "le bon de commande au statut '{0}' ne peut pas recevoir de règlement (statut 'received' requis)"
    )]
    PurchaseOrderNotPayable(PurchaseOrderStatus),
    /// Montant demandé dépassant le solde initiable du bon de commande.
    #[error(
        "le montant demandé ({requested_centimes} centimes) dépasse le reste payable ({remaining_centimes} centimes sur un total de {order_total_centimes} centimes)"
    )]
    PaymentAmountExceedsPurchaseOrder {
        requested_centimes: i64,
        remaining_centimes: i64,
        order_total_centimes: i64,
    },
    /// Un litige ouvert bloque toute nouvelle initiation ou le passage à `settled`.
    #[error("un litige ouvert sur ce bon de commande bloque l'opération jusqu'à arbitrage")]
    PurchaseOrderHasOpenDispute,
    /// Un règlement en cours (`initiated`) bloque le passage du BC à `settled`.
    #[error(
        "un règlement en attente de confirmation Wave bloque le passage du bon de commande au statut 'settled'"
    )]
    PaymentPendingBlocksSettlement,
    /// Ouverture de litige interdite sur un bon de commande déjà soldé (`RG-14`, Amendement 9).
    #[error(
        "impossible d'ouvrir un litige sur un règlement rattaché à un bon de commande déjà soldé ('settled')"
    )]
    DisputeForbiddenOnSettledPurchaseOrder,
    /// Motif obligatoire manquant ou trop court.
    #[error("un motif d'au moins {min_len} caractères est obligatoire")]
    ReasonTooShort { min_len: usize },
    /// Numéro de lot manquant pour un produit périssable (`RG-08`).
    #[error("un numéro de lot est obligatoire pour le produit périssable {0}")]
    MissingBatchForPerishable(ProductId),
    /// Date de péremption manquante pour un produit périssable (`RG-08`).
    #[error("une date de péremption est obligatoire pour le produit périssable {0}")]
    MissingExpiryForPerishable(ProductId),
    /// Date de péremption dépassée ou égale au jour courant (`RG-08`).
    #[error(
        "date de péremption ({expiry_date}) invalide pour le produit {product_id} : doit être strictement postérieure à {today}"
    )]
    ExpiredBatchNotAllowed {
        product_id: ProductId,
        expiry_date: chrono::NaiveDate,
        today: chrono::NaiveDate,
    },
    /// Date de péremption fournie pour un produit non périssable (`RG-08`).
    #[error("un produit non périssable ({0}) ne peut pas avoir de date de péremption")]
    UnexpectedExpiryForNonPerishable(ProductId),
    /// Type de mouvement inconnu.
    #[error("type de mouvement de stock invalide: {0}")]
    InvalidMovementType(String),
    /// Signe de quantité incohérent avec le type de mouvement (`RG-07`).
    #[error(
        "quantité signée ({signed_millis}) incohérente avec le type de mouvement '{movement_type}'"
    )]
    InvalidSignedQuantityForMovement {
        movement_type: MovementType,
        signed_millis: i64,
    },
    /// Quantité fractionnaire interdite sur un produit non fractionnable (`RG-05`).
    #[error("les quantités fractionnaires sont interdites pour le produit {0}")]
    FractionalQuantityNotAllowed(ProductId),
    /// Stock disponible (non périmé) insuffisant (`RG-06`, `RG-09`).
    #[error(
        "stock insuffisant pour le produit {product_id} : demandé {requested_millis} millièmes, disponible valide {available_millis} millièmes (périmé exclu : {expired_millis} millièmes)"
    )]
    InsufficientStock {
        product_id: ProductId,
        requested_millis: i64,
        available_millis: i64,
        expired_millis: i64,
    },
    /// Transfert entre un dépôt et lui-même interdit (`RG-16`).
    #[error("un transfert inter-dépôts exige deux dépôts différents ({0})")]
    TransferSameWarehouse(WarehouseId),
    /// Statut de transfert inconnu.
    #[error("statut de transfert invalide: {0}")]
    InvalidTransferStatus(String),
    /// Transition de statut illégale sur un transfert (`RG-16`).
    #[error("transition de statut interdite sur le transfert : {from} -> {to}")]
    InvalidTransferTransition {
        from: TransferStatus,
        to: TransferStatus,
    },
    /// Statut de session d'inventaire inconnu.
    #[error("statut de session d'inventaire invalide: {0}")]
    InvalidInventorySessionStatus(String),
    /// Transition de statut illégale sur une session d'inventaire.
    #[error("transition de statut interdite sur la session d'inventaire : {from} -> {to}")]
    InvalidInventoryTransition {
        from: InventorySessionStatus,
        to: InventorySessionStatus,
    },
    /// Validation d'une session d'inventaire sans aucune ligne de comptage.
    #[error("impossible de valider une session d'inventaire sans aucun comptage enregistré")]
    EmptyInventorySession,
    /// Moyen de paiement comptant invalide (`RG-12`).
    #[error("moyen de paiement invalide: {0}")]
    InvalidPaymentMethod(String),
    /// Taux de remise hors bornes `0..=10000` bps (`RG-11`).
    #[error("taux de remise invalide (attendu 0..=10000 bps): {0}")]
    InvalidDiscountRate(i16),
    /// Plafond de remise dépassé pour le rôle Vendeur (`RG-11` : max 10 %).
    #[error(
        "remise de {requested_bps} bps refusée pour un Vendeur (plafond maximal : {max_bps} bps)"
    )]
    DiscountExceedsSellerLimit { requested_bps: i16, max_bps: i16 },
    /// Vente ou transfert sans aucune ligne.
    #[error("l'opération doit contenir au moins une ligne")]
    EmptyStockOperationLines,
    /// Référence documentaire invalide (`VNT-`/`TRF-`/`INV-`).
    #[error("référence documentaire invalide: {0}")]
    InvalidDocumentReference(String),
    /// Adresse email invalide.
    #[error("adresse email invalide: {0}")]
    InvalidEmail(String),
    /// Rôle RBAC inconnu.
    #[error("rôle utilisateur invalide: {0}")]
    InvalidRole(String),
    /// Action d'audit inconnue (hors catalogue typé `AuditAction`).
    #[error("action d'audit invalide: {0}")]
    InvalidAuditAction(String),
    /// Type de ressource d'audit inconnu (`AuditResourceType`).
    #[error("type de ressource d'audit invalide: {0}")]
    InvalidAuditResourceType(String),
    /// Résultat d'audit inconnu (`success` ou `failure`).
    #[error("résultat d'audit invalide (attendu success ou failure): {0}")]
    InvalidAuditOutcome(String),
    /// Type de règle d'alerte inconnu (`low_stock` ou `expiry`).
    #[error("type de règle d'alerte invalide: {0}")]
    InvalidAlertRuleType(String),
    /// Type d'alerte inconnu.
    #[error("type d'alerte invalide: {0}")]
    InvalidAlertType(String),
    /// Sévérité d'alerte inconnue.
    #[error("sévérité d'alerte invalide: {0}")]
    InvalidAlertSeverity(String),
    /// Statut d'alerte inconnu.
    #[error("statut d'alerte invalide: {0}")]
    InvalidAlertStatus(String),
    /// Transition de statut illégale sur une alerte (`open -> acknowledged -> resolved`).
    #[error("transition de statut interdite sur l'alerte : {from} -> {to}")]
    InvalidAlertTransition { from: AlertStatus, to: AlertStatus },
    /// Canal d'alerte inconnu (`email`, `sms`, `in_app`).
    #[error("canal d'alerte invalide: {0}")]
    InvalidAlertChannel(String),
    /// Statut de notification outbox inconnu.
    #[error("statut de notification invalide: {0}")]
    InvalidNotificationStatus(String),
    /// Seuils de péremption invalides (`warning_days > critical_days >= 1`).
    #[error(
        "seuils de péremption invalides (warning={warning_days} j, critical={critical_days} j ; requis 1 <= critical < warning <= {MAX_EXPIRY_THRESHOLD_DAYS})"
    )]
    InvalidExpiryThreshold {
        warning_days: u16,
        critical_days: u16,
    },
    /// Règle d'alerte incohérente.
    #[error("règle d'alerte invalide: {0}")]
    InvalidAlertRule(String),
    /// Granularité analytique inconnue (`daily` ou `monthly`).
    #[error("granularité analytique invalide (attendu daily ou monthly): {0}")]
    InvalidAnalyticsGranularity(String),
    /// Critère de tri analytique inconnu (`revenue` ou `quantity`).
    #[error("critère de tri analytique invalide (attendu revenue ou quantity): {0}")]
    InvalidAnalyticsSort(String),
    /// Plage de dates analytique invalide.
    #[error("période analytique invalide: {0}")]
    InvalidAnalyticsDateRange(String),
    /// Paramètre analytique hors bornes.
    #[error("paramètre analytique invalide: {0}")]
    InvalidAnalyticsParameter(String),
    /// Mot de passe non conforme à `PasswordPolicy`.
    #[error("mot de passe non conforme: {0}")]
    WeakPassword(String),
    /// Dépendance technique indisponible vue au travers d'un port.
    #[error("dépendance indisponible ({dependency}): {reason}")]
    DependencyUnavailable {
        /// Nom logique de la dépendance (ex. `postgres`).
        dependency: &'static str,
        /// Motif technique synthétique.
        reason: String,
    },
}

/// Montant monétaire exprimé en centimes de FCFA (XOF, 1 FCFA = 100 centimes — RG-01).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Money(i64);

impl Money {
    /// Construit un montant non négatif en centimes de FCFA.
    pub fn from_centimes(centimes: i64) -> Result<Self, DomainError> {
        if centimes < 0 {
            return Err(DomainError::NegativeMoney(centimes));
        }
        Ok(Self(centimes))
    }

    /// Construit un montant à partir d'un entier FCFA (multiplié par 100).
    pub fn from_fcfa(fcfa: i64) -> Result<Self, DomainError> {
        let centimes = fcfa
            .checked_mul(100)
            .ok_or(DomainError::ArithmeticOverflow)?;
        Self::from_centimes(centimes)
    }

    /// Retourne la valeur interne en centimes de FCFA.
    #[must_use]
    pub const fn centimes(self) -> i64 {
        self.0
    }

    /// Additionne deux montants en vérifiant l'absence d'overflow.
    pub fn checked_add(self, rhs: Self) -> Result<Self, DomainError> {
        self.0
            .checked_add(rhs.0)
            .map(Self)
            .ok_or(DomainError::ArithmeticOverflow)
    }

    /// Arrondit au FCFA entier le plus proche (multiple de 100 centimes — RG-01).
    pub fn round_fcfa(self) -> Result<Self, DomainError> {
        let remainder = self.0 % 100;
        let base = self.0 - remainder;
        if remainder >= 50 {
            base.checked_add(100)
                .map(Self)
                .ok_or(DomainError::ArithmeticOverflow)
        } else {
            Ok(Self(base))
        }
    }
}

/// Quantité physique en millièmes d'unité de base (précision 3 décimales — `RG-05`).
///
/// Plafonnée à [`Quantity::MAX_MILLIS`] (`99_999_999_999.999`) pour rester strictement
/// isomorphe aux colonnes PostgreSQL `NUMERIC(14, 3)` des migrations P4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Quantity(i64);

impl Quantity {
    /// Quantité nulle (`0.000`).
    pub const ZERO: Self = Self(0);

    /// Valeur maximale en millièmes compatible avec PostgreSQL `NUMERIC(14, 3)` (`99_999_999_999.999`).
    pub const MAX_MILLIS: i64 = 99_999_999_999_999;

    /// Construit une quantité non négative en millièmes (ex. `1500` = `1.500`).
    pub fn from_millis(millis: i64) -> Result<Self, DomainError> {
        if millis < 0 {
            return Err(DomainError::NegativeQuantity(millis));
        }
        if millis > Self::MAX_MILLIS {
            return Err(DomainError::ArithmeticOverflow);
        }
        Ok(Self(millis))
    }

    /// Construit une quantité strictement positive en millièmes (`> 0`).
    pub fn from_positive_millis(millis: i64) -> Result<Self, DomainError> {
        if millis <= 0 {
            return Err(DomainError::NonPositiveQuantity(millis));
        }
        Self::from_millis(millis)
    }

    /// Construit une quantité à partir d'un nombre entier d'unités (`units * 1000` millièmes).
    pub fn from_units(units: i64) -> Result<Self, DomainError> {
        let millis = units
            .checked_mul(1_000)
            .ok_or(DomainError::ArithmeticOverflow)?;
        Self::from_millis(millis)
    }

    /// Retourne la valeur interne en millièmes.
    #[must_use]
    pub const fn millis(self) -> i64 {
        self.0
    }

    /// Indique si la quantité vaut zéro.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Indique si la quantité est entière (sans fraction de millième).
    #[must_use]
    pub const fn is_whole(self) -> bool {
        self.0 % 1_000 == 0
    }

    /// Additionne deux quantités en vérifiant la borne `NUMERIC(14, 3)`.
    pub fn checked_add(self, rhs: Self) -> Result<Self, DomainError> {
        let next = self
            .0
            .checked_add(rhs.0)
            .ok_or(DomainError::ArithmeticOverflow)?;
        Self::from_millis(next)
    }

    /// Décrémente la quantité en garantissant l'invariant `stock >= 0` (RG-06).
    pub fn checked_sub(self, rhs: Self) -> Result<Self, DomainError> {
        let next = self
            .0
            .checked_sub(rhs.0)
            .ok_or(DomainError::ArithmeticOverflow)?;
        Self::from_millis(next)
    }
}

/// Code-barres EAN-13 validé par sa clé de contrôle modulo 10 (RG-03).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Barcode(String);

impl Barcode {
    /// Valide et construit un code-barres EAN-13.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        if trimmed.len() != 13 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DomainError::InvalidBarcode(trimmed.to_owned()));
        }

        let sum: u32 = trimmed
            .bytes()
            .take(12)
            .enumerate()
            .map(|(idx, byte)| {
                let digit = u32::from(byte - b'0');
                if idx % 2 == 0 { digit } else { digit * 3 }
            })
            .sum();

        let expected_check = (10 - (sum % 10)) % 10;
        let actual_check = u32::from(trimmed.as_bytes()[12] - b'0');
        if expected_check != actual_check {
            return Err(DomainError::InvalidBarcode(trimmed.to_owned()));
        }

        Ok(Self(trimmed.to_owned()))
    }

    /// Retourne la chaîne EAN-13 normalisée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Future boxed pour les ports asynchrones du domaine.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Port sortant de vérification de disponibilité d'une dépendance critique (ex. PostgreSQL).
pub trait ReadinessProbe: Send + Sync {
    /// Nom logique de la dépendance vérifiée.
    fn name(&self) -> &'static str;

    /// Exécute la sonde de disponibilité.
    fn check(&self) -> BoxFuture<'_, Result<(), DomainError>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_enforces_non_negative_and_rounds_fcfa() -> Result<(), DomainError> {
        assert!(Money::from_centimes(-1).is_err());
        let price = Money::from_fcfa(1_500)?;
        assert_eq!(price.centimes(), 150_000);

        let sum = price.checked_add(Money::from_centimes(55)?)?;
        assert_eq!(sum.round_fcfa()?.centimes(), 150_100);

        let down = Money::from_centimes(150_049)?.round_fcfa()?;
        assert_eq!(down.centimes(), 150_000);
        Ok(())
    }

    #[test]
    fn quantity_never_becomes_negative() -> Result<(), DomainError> {
        let stock = Quantity::from_millis(5_000)?;
        let sold = Quantity::from_millis(3_500)?;
        assert_eq!(stock.checked_sub(sold)?.millis(), 1_500);
        assert!(matches!(
            stock.checked_sub(Quantity::from_millis(6_000)?),
            Err(DomainError::NegativeQuantity(-1_000))
        ));
        Ok(())
    }

    #[test]
    fn barcode_validates_ean13_checksum() -> Result<(), DomainError> {
        let valid = Barcode::parse("4006381333931")?;
        assert_eq!(valid.as_str(), "4006381333931");

        assert!(Barcode::parse("4006381333932").is_err());
        assert!(Barcode::parse("12345").is_err());
        assert!(Barcode::parse("400638133393A").is_err());
        Ok(())
    }
}
