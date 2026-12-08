//! Ports hexagonaux du sous-domaine **Paiements fournisseurs Wave** (`EP-06` — P13).
//!
//! Définit le port sortant [`PaymentGateway`] (implémenté par `MockGateway` et
//! `WaveSandboxGateway`) ainsi que les ports de lecture et d'unité de travail
//! transactionnelle [`SupplierPaymentRepository`] / [`SupplierPaymentUnitOfWork`].

use chrono::{DateTime, Utc};
use sunustock_domain::{
    AuditEvent, BoxFuture, DisputeReason, DisputeResolutionOutcome, PaymentAmount, PaymentId,
    PaymentIdempotencyKey, PaymentReference, PaymentStatusHistoryEntry, PurchaseOrderId,
    PurchaseOrderStatus, SupplierPayment, UserId, WarehouseId, WavePhoneNumber,
};

use crate::auth_service::RequestContext;
use crate::error::AppError;

/// Durée par défaut du bail d'appel passerelle (`gateway_attempt_locked_until`) — Amendement 7.
pub const DEFAULT_GATEWAY_ATTEMPT_LEASE_SECS: i64 = 45;

/// Âge minimal par défaut (en secondes) avant qu'un paiement `initiated` soit réconcilié par le worker.
pub const DEFAULT_RECONCILE_MIN_AGE_SECS: i64 = 120;

/// Taille maximale d'un lot de réconciliation côté worker.
pub const DEFAULT_RECONCILE_BATCH_SIZE: usize = 50;

/// Statut normalisé retourné par une passerelle de règlement (Wave / Mock).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayPaymentStatus {
    /// Paiement accepté et en cours de traitement asynchrone (`processing`).
    Processing,
    /// Paiement confirmé définitivement (`succeeded`).
    Succeeded,
    /// Paiement rejeté définitivement (`failed`).
    Failed {
        /// Motif synthétique sans secret.
        reason: String,
    },
    /// Paiement introuvable côté passerelle lors d'une réconciliation orpheline (`not_found`).
    NotFound,
}

impl GatewayPaymentStatus {
    /// Représentation textuelle canonique.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Processing => "processing",
            Self::Succeeded => "succeeded",
            Self::Failed { .. } => "failed",
            Self::NotFound => "not_found",
        }
    }
}

/// Requête d'initiation transmise à [`PaymentGateway::initiate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayInitiateRequest {
    /// Identifiant interne `SunuStock` transmis en `client_reference` à Wave.
    pub payment_id: PaymentId,
    /// Clé d'idempotence UUID transmise dans l'en-tête HTTP `Idempotency-Key`.
    pub idempotency_key: PaymentIdempotencyKey,
    /// Montant exact en centimes de FCFA (entier FCFA strict).
    pub amount: PaymentAmount,
    /// Numéro Mobile Money Wave issu exclusivement de `suppliers.wave_phone`.
    pub recipient_phone: WavePhoneNumber,
    /// Raison sociale du fournisseur bénéficiaire.
    pub recipient_name: String,
    /// Libellé métier du règlement (ex. `Règlement BC-2026-0002 — SunuStock`).
    pub payment_reason: String,
}

/// Réponse d'initiation retournée par [`PaymentGateway::initiate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayInitiateResponse {
    /// Référence unique attribuée par Wave (ou le mock).
    pub wave_reference: PaymentReference,
    /// URL optionnelle de suivi / checkout sandbox.
    pub checkout_url: Option<String>,
    /// Statut initial rapporté par la passerelle.
    pub status: GatewayPaymentStatus,
}

/// Rapport d'état retourné par [`PaymentGateway::get_status`] (réconciliation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayPaymentStatusReport {
    /// Référence Wave découverte ou confirmée (utile pour les orphelins `wave_reference = NULL`).
    pub wave_reference: Option<PaymentReference>,
    /// Statut courant côté passerelle.
    pub status: GatewayPaymentStatus,
    /// Montant en centimes rapporté par la passerelle (si disponible).
    pub amount_centimes: Option<i64>,
}

/// Événement webhook Wave cryptographiquement vérifié et parsé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedWaveWebhookEvent {
    /// Identifiant unique de déduplication (`id` du JSON ou SHA-256 hex du corps brut).
    pub event_id: String,
    /// Type d'événement Wave (ex. `payout.succeeded`, `payout.failed`).
    pub event_type: String,
    /// Empreinte SHA-256 hexadécimale (64 car.) du corps HTTP brut.
    pub payload_sha256: String,
    /// Horodatage UNIX (`t=...`) signé dans l'en-tête `Wave-Signature`.
    pub signature_timestamp: i64,
    /// Identifiant interne `SunuStock` (`client_reference`) s'il est présent et UUID valide.
    pub client_reference: Option<PaymentId>,
    /// Référence Wave du décaissement (si présente dans la charge utile).
    pub wave_reference: Option<String>,
    /// Montant en centimes de FCFA si présent dans la charge utile.
    pub amount_centimes: Option<i64>,
    /// Code devise si présent dans la charge utile (attendu `"XOF"`).
    pub currency: Option<String>,
    /// Statut métier normalisé dérivé du webhook.
    pub gateway_status: GatewayPaymentStatus,
}

/// Erreurs techniques ou métier retournées par une passerelle de paiement.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PaymentGatewayError {
    /// Délai réseau dépassé (la requête a peut-être atteint Wave -> réessai idempotent / réconciliation).
    #[error("délai dépassé auprès de la passerelle Wave: {0}")]
    Timeout(String),
    /// Indisponibilité réseau ou erreur serveur 5xx après retries bornés.
    #[error("passerelle Wave temporairement indisponible: {0}")]
    Unavailable(String),
    /// Rejet métier déterministe (4xx Wave : numéro invalide, solde insuffisant, etc.).
    #[error("règlement refusé par la passerelle Wave ({code}): {message}")]
    Rejected { code: String, message: String },
    /// Réponse passerelle non conforme au contrat attendu.
    #[error("réponse invalide de la passerelle Wave: {0}")]
    InvalidResponse(String),
}

/// Erreurs de vérification cryptographique et structurelle d'un webhook Wave.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WebhookVerificationError {
    /// En-tête `Wave-Signature` absent ou vide (`401`).
    #[error("en-tête Wave-Signature manquant")]
    MissingSignature,
    /// Format invalide ou aucune signature `v1=` valide (`401`).
    #[error("signature Wave-Signature invalide")]
    InvalidSignature,
    /// Horodatage `t=` en dehors de la fenêtre anti-rejeu autorisée (`401`).
    #[error("horodatage webhook hors fenêtre anti-rejeu (écart: {delta_seconds} s)")]
    TimestampOutOfTolerance { delta_seconds: i64 },
    /// Corps JSON mal formé après validation réussie de la signature (`400`).
    #[error("charge utile JSON webhook invalide: {0}")]
    MalformedPayload(String),
}

/// Port sortant de communication avec la passerelle de paiement Mobile Money (Wave / Mock).
pub trait PaymentGateway: Send + Sync {
    /// Nom du mode actif (`"mock"` ou `"sandbox"`).
    fn mode_name(&self) -> &'static str;

    /// Indique explicitement si la passerelle opère en simulation (`true` pour `mock` et `sandbox`).
    fn is_simulated(&self) -> bool;

    /// Initie un décaissement fournisseur (appel réseau hors transaction SQL).
    fn initiate(
        &self,
        req: &GatewayInitiateRequest,
    ) -> BoxFuture<'_, Result<GatewayInitiateResponse, PaymentGatewayError>>;

    /// Interroge le statut d'un décaissement par référence Wave ou `client_reference` (orphelins).
    fn get_status(
        &self,
        wave_reference: Option<&PaymentReference>,
        client_reference: PaymentId,
    ) -> BoxFuture<'_, Result<GatewayPaymentStatusReport, PaymentGatewayError>>;

    /// Vérifie la signature HMAC-SHA256 `Wave-Signature` (multi-`v1=`, temps constant,
    /// fenêtre anti-rejeu) **avant** tout accès base et **avant** tout parsing JSON.
    fn verify_webhook(
        &self,
        signature_header: Option<&str>,
        raw_body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<VerifiedWaveWebhookEvent, WebhookVerificationError>;
}

/// Vue enrichie d'un règlement fournisseur joint au bon de commande et au fournisseur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierPaymentRecord {
    pub payment: SupplierPayment,
    pub order_number: String,
    pub order_status: PurchaseOrderStatus,
    pub order_total_centimes: i64,
    pub warehouse_id: WarehouseId,
    pub supplier_name: String,
    pub supplier_wave_phone_changed_at: Option<DateTime<Utc>>,
}

/// Synthèse d'un bon de commande chargée avec ses règlements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseOrderPaymentsSnapshot {
    pub purchase_order_id: PurchaseOrderId,
    pub order_number: String,
    pub order_status: PurchaseOrderStatus,
    pub order_total_centimes: i64,
    pub warehouse_id: WarehouseId,
    pub payments: Vec<SupplierPaymentRecord>,
}

/// Résultat de la Phase 1 (réservation transactionnelle idempotente).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReservePaymentOutcome {
    /// Nouvelle réservation (ou reprise après expiration/libération du bail) prête pour l'appel Wave.
    ReservedForGateway {
        record: SupplierPaymentRecord,
        recent_phone_change_flagged: bool,
    },
    /// Clé d'idempotence déjà finalisée sur ce BC : rejeu idempotent sans second appel Wave.
    ReplayExisting { record: SupplierPaymentRecord },
}

/// Commande Phase 1 : réservation transactionnelle d'un règlement (`pending/initiated`).
#[derive(Debug, Clone)]
pub struct ReservePaymentCommand {
    pub purchase_order_id: PurchaseOrderId,
    pub amount: PaymentAmount,
    pub idempotency_key: PaymentIdempotencyKey,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub lease_until: DateTime<Utc>,
    pub simulated: bool,
    pub request_ctx: RequestContext,
}

/// Commande Phase 3a : finalisation après réponse de la passerelle (sans écraser un webhook précoce).
#[derive(Debug, Clone)]
pub struct FinalizeGatewayInitiationCommand {
    pub purchase_order_id: PurchaseOrderId,
    pub payment_id: PaymentId,
    pub response: GatewayInitiateResponse,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub simulated: bool,
    pub request_ctx: RequestContext,
}

/// Commande Phase 3b : marquage en échec définitif suite à rejet 4xx de la passerelle.
#[derive(Debug, Clone)]
pub struct FailGatewayInitiationCommand {
    pub purchase_order_id: PurchaseOrderId,
    pub payment_id: PaymentId,
    pub reason: String,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub simulated: bool,
    pub request_ctx: RequestContext,
}

/// Commande d'application transactionnelle d'un webhook Wave vérifié.
#[derive(Debug, Clone)]
pub struct ApplyWaveWebhookCommand {
    pub purchase_order_id: PurchaseOrderId,
    pub payment_id: PaymentId,
    pub event: VerifiedWaveWebhookEvent,
    pub now: DateTime<Utc>,
    pub simulated: bool,
    pub request_ctx: RequestContext,
}

/// Issue d'application d'un webhook Wave en base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyWaveWebhookOutcome {
    /// Transition exécutée (ou `processing` accusé).
    Processed,
    /// Événement déjà présent dans `wave_webhook_events` (rejeu idempotent `200`).
    DuplicateIgnored,
    /// Paiement déjà dans l'état cible avec un `event_id` différent (idempotent `200`, Amendement 14).
    AlreadySettled,
    /// Webhook tardif en contradiction avec un état déjà arbitré/litigieux (audit + alerte, `200`).
    StateConflictLogged,
    /// Incohérence critique (montant / devise / référence Wave) : aucun changement d'état,
    /// audit + alerte persistés, retour `422` neutre (Amendement 5).
    SecurityMismatchRejected,
}

/// Commande d'ouverture de litige (`POST /payments/{id}/dispute`).
#[derive(Debug, Clone)]
pub struct OpenPaymentDisputeCommand {
    pub purchase_order_id: PurchaseOrderId,
    pub payment_id: PaymentId,
    pub reason: DisputeReason,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub request_ctx: RequestContext,
}

/// Commande de résolution de litige (`POST /payments/{id}/resolve-dispute`).
#[derive(Debug, Clone)]
pub struct ResolvePaymentDisputeCommand {
    pub purchase_order_id: PurchaseOrderId,
    pub payment_id: PaymentId,
    pub outcome: DisputeResolutionOutcome,
    pub reason: DisputeReason,
    pub actor_id: UserId,
    pub now: DateTime<Utc>,
    pub simulated: bool,
    pub request_ctx: RequestContext,
}

/// Commande d'application d'un rapport de réconciliation passerelle (manuel ou worker).
#[derive(Debug, Clone)]
pub struct ApplyReconciliationCommand {
    pub purchase_order_id: PurchaseOrderId,
    pub payment_id: PaymentId,
    pub report: GatewayPaymentStatusReport,
    pub actor_id: Option<UserId>,
    pub now: DateTime<Utc>,
    pub simulated: bool,
    pub request_ctx: RequestContext,
}

/// Résultat d'application d'une réconciliation en base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyReconciliationOutcome {
    pub record: SupplierPaymentRecord,
    pub changed: bool,
}

/// Bilan d'un cycle de réconciliation exécuté par le worker.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PaymentReconcileSweepSummary {
    pub inspected: usize,
    pub confirmed: usize,
    pub failed: usize,
    pub reference_attached: usize,
    pub still_pending: usize,
    pub errors: usize,
}

/// Port de lecture des règlements fournisseurs et de leur historique.
pub trait SupplierPaymentRepository: Send + Sync {
    /// Charge un règlement enrichi par son identifiant (lecture sans verrou).
    fn find_by_id(
        &self,
        id: PaymentId,
    ) -> BoxFuture<'_, Result<Option<SupplierPaymentRecord>, AppError>>;

    /// Recherche un règlement par `client_reference` (UUID) ou `wave_reference` (lecture sans verrou).
    fn find_by_gateway_lookup(
        &self,
        client_reference: Option<PaymentId>,
        wave_reference: Option<&str>,
    ) -> BoxFuture<'_, Result<Option<SupplierPaymentRecord>, AppError>>;

    /// Charge le bon de commande et la liste complète de ses règlements.
    fn list_for_purchase_order(
        &self,
        purchase_order_id: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<Option<PurchaseOrderPaymentsSnapshot>, AppError>>;

    /// Charge l'historique chronologique (`changed_at ASC, id ASC`) d'un règlement.
    fn list_history(
        &self,
        payment_id: PaymentId,
    ) -> BoxFuture<'_, Result<Vec<PaymentStatusHistoryEntry>, AppError>>;

    /// Liste les paiements `pending/initiated` anciens dont le bail n'est pas actif (pour réconciliation worker).
    fn list_stale_initiated(
        &self,
        initiated_before: DateTime<Utc>,
        now: DateTime<Utc>,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<SupplierPaymentRecord>, AppError>>;
}

/// Unité de travail transactionnelle du sous-domaine Paiements fournisseurs.
///
/// Toutes les transactions verrouillent strictement dans l'ordre ADR-0004 :
/// `purchase_orders` → `supplier_payments` → `payment_status_history` → `wave_webhook_events`
/// → `domain_events_outbox` → `audit_log` (dernier avant `COMMIT`).
pub trait SupplierPaymentUnitOfWork: Send + Sync {
    /// Phase 1 : réserve un règlement idempotent avec bail et libère les verrous avant l'appel HTTP.
    fn reserve_payment(
        &self,
        cmd: ReservePaymentCommand,
    ) -> BoxFuture<'_, Result<ReservePaymentOutcome, AppError>>;

    /// Phase 3a : rattache la référence Wave (et applique un état synchrone éventuel) sans jamais
    /// écraser un webhook déjà arrivé.
    fn finalize_gateway_initiation(
        &self,
        cmd: FinalizeGatewayInitiationCommand,
    ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>>;

    /// Phase 3b : marque le règlement en `pending/failed` après un rejet métier 4xx de Wave.
    fn fail_gateway_initiation(
        &self,
        cmd: FailGatewayInitiationCommand,
    ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>>;

    /// Phase 3c : libère le bail `gateway_attempt_locked_until` après un timeout / 5xx afin de
    /// permettre un réessai idempotent immédiat avec la même `Idempotency-Key`.
    fn release_gateway_attempt_lease(
        &self,
        purchase_order_id: PurchaseOrderId,
        payment_id: PaymentId,
        now: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<(), AppError>>;

    /// Applique un webhook Wave vérifié dans l'ordre ADR-0004 (idempotence + cohérence montant/réf).
    fn apply_wave_webhook(
        &self,
        cmd: ApplyWaveWebhookCommand,
    ) -> BoxFuture<'_, Result<ApplyWaveWebhookOutcome, AppError>>;

    /// Enregistre un événement d'audit isolé (ex. webhook reçu pour un paiement inconnu).
    fn record_standalone_audit(&self, event: AuditEvent) -> BoxFuture<'_, Result<(), AppError>>;

    /// Ouvre un litige sur un règlement (interdit si BC déjà `settled`, Amendement 9).
    fn open_dispute(
        &self,
        cmd: OpenPaymentDisputeCommand,
    ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>>;

    /// Résout un litige ouvert (`pay_supplier` ou `refund_cancel`).
    fn resolve_dispute(
        &self,
        cmd: ResolvePaymentDisputeCommand,
    ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>>;

    /// Applique le résultat d'une réconciliation passerelle (manuelle ou worker).
    fn apply_reconciliation(
        &self,
        cmd: ApplyReconciliationCommand,
    ) -> BoxFuture<'_, Result<ApplyReconciliationOutcome, AppError>>;
}
