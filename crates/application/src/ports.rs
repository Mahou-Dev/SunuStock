//! Ports (traits) hexagonaux de la couche applicative.

use crate::error::AppError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sunustock_domain::{
    AuditEvent, BoxFuture, Email, RefreshTokenRecord, Role, UserAccount, UserId,
};
use uuid::Uuid;

pub use crate::alert_ports::{
    AlertCursor, AlertEvaluationEngine, AlertListQuery, AlertPage, AlertRepository,
    AlertRuleRepository, ClaimedNotification, DEFAULT_ALERTS_LIMIT, DEFAULT_PROCESSING_LEASE_SECS,
    DEFAULT_SMS_DAILY_LIMIT, DispatchSummary, EmailMessage, EmailSender, MAX_ALERTS_LIMIT,
    NewOutboxNotification, NotificationListQuery, NotificationOutboxRepository, NotificationPage,
    OutboxProcessSummary, RecipientResolver, ResolvedRecipient, SmsMessage, SmsSender,
    SweepSummary,
};
pub use crate::analytics_ports::{
    AnalyticsRepository, AnalyticsScope, DormantProductsQuery, MarginQuery, RawCategoryMarginRow,
    RawDailyProductMovement, RawDormantProductRow, RawMarginBucketRow, RawMarginProjection,
    RawReorderCandidate, RawReorderDataset, RawSalesBucketRow, RawStockValueProjection,
    RawSummaryMetrics, RawTopProductRow, ReorderForecastQuery, SalesSeriesQuery, StockValueQuery,
    SummaryMetricsQuery, TopProductsQuery,
};
pub use crate::audit_ports::{
    AuditCursor, AuditExportFilter, AuditListQuery, AuditLogRepository, AuditPage,
    AuditQueryRepository, AuditRecordView, CSV_EXPORT_BATCH_SIZE, DEFAULT_AUDIT_LIMIT,
    DEFAULT_VERIFY_BATCH_SIZE, DEFAULT_VERIFY_MAX_ROWS, MAX_AUDIT_LIMIT, MAX_VERIFY_BATCH_SIZE,
    MAX_VERIFY_ROWS, MIN_VERIFY_BATCH_SIZE,
};

pub use crate::catalog_ports::{
    ArchivedFilter, CategoryRepository, DEFAULT_PRODUCTS_LIMIT, FileStorage, LoadedFile,
    MAX_PRODUCTS_LIMIT, PhotoProcessor, ProcessedPhoto, ProductCursor, ProductListQuery,
    ProductPage, ProductRepository, ProductSortField, ProductWithStock, SortOrder, StockScope,
    WarehouseAccessRepository, WarehouseSummary,
};
pub use crate::payment_ports::{
    ApplyReconciliationCommand, ApplyReconciliationOutcome, ApplyWaveWebhookCommand,
    ApplyWaveWebhookOutcome, DEFAULT_GATEWAY_ATTEMPT_LEASE_SECS, DEFAULT_RECONCILE_BATCH_SIZE,
    DEFAULT_RECONCILE_MIN_AGE_SECS, FailGatewayInitiationCommand, FinalizeGatewayInitiationCommand,
    GatewayInitiateRequest, GatewayInitiateResponse, GatewayPaymentStatus,
    GatewayPaymentStatusReport, OpenPaymentDisputeCommand, PaymentGateway, PaymentGatewayError,
    PaymentReconcileSweepSummary, PurchaseOrderPaymentsSnapshot, ReservePaymentCommand,
    ReservePaymentOutcome, ResolvePaymentDisputeCommand, SupplierPaymentRecord,
    SupplierPaymentRepository, SupplierPaymentUnitOfWork, VerifiedWaveWebhookEvent,
    WebhookVerificationError,
};
pub use crate::purchasing_ports::{
    CancelPurchaseOrderCommand, CreatePurchaseOrderCommand, DEFAULT_PURCHASING_LIMIT,
    MAX_PURCHASING_LIMIT, NewOrderLineCommand, PaymentStatusProvider, PurchaseOrderCursor,
    PurchaseOrderListQuery, PurchaseOrderPage, PurchaseOrderRepository, PurchasingUnitOfWork,
    ReceiveLineCommand, ReceivePurchaseOrderCommand, SettlePurchaseOrderCommand, SupplierCursor,
    SupplierListQuery, SupplierPage, SupplierRepository, UnavailablePaymentStatusProvider,
    UpdatePurchaseOrderCommand, ValidatePurchaseOrderCommand,
};
pub use crate::report_ports::{
    AnalyticsExportModel, InventorySnapshotQuery, ProductsExportQuery, PurchaseOrderSnapshot,
    PurchaseOrdersExportQuery, RenderedReport, ReportQueryRepository, ReportRenderer,
    StockMovementsExportQuery,
};
pub use crate::stock_ports::{
    CancelInventoryCommand, CancelTransferCommand, CreateSaleCommand, CreateTransferCommand,
    DEFAULT_STOCK_MOVEMENTS_LIMIT, DomainEventOutboxConsumer, DomainEventPublisher,
    IDEMPOTENCY_TTL_HOURS, InventoryCountLineCommand, InventoryRepository,
    MAX_STOCK_MOVEMENTS_LIMIT, OpenInventoryCommand, OutboxEventRecord, ReceiveTransferCommand,
    RecordAdjustmentCommand, RecordInventoryCountsCommand, RecordOutputCommand, SaleLineCommand,
    StockLevelFilter, StockMovementCursor, StockMovementPage, StockMovementQuery, StockRepository,
    StockUnitOfWork, TransferLineCommand, TransferListFilter, TransferRepository,
    ValidateInventoryCommand,
};

/// Horloge injectable pour tester le verrouillage et l'expiration de manière déterministe.
pub trait Clock: Send + Sync {
    /// Retourne l'instant UTC courant.
    fn now(&self) -> DateTime<Utc>;
}

/// Port de hachage et vérification sécurisée des mots de passe (`Argon2id` versionné agile).
pub trait PasswordHasher: Send + Sync {
    /// Identifiant versionné de l'algorithme / profil actif (ex. `v1:argon2id-owasp2024`).
    fn active_algorithm_id(&self) -> &'static str {
        "v1:argon2id-owasp2024"
    }

    /// Extrait l'identifiant d'algorithme d'un hash persisté (pour journalisation d'audit sans secret).
    fn identify_algorithm<'a>(&self, password_hash: &'a str) -> &'a str {
        if let Some(rest) = password_hash.strip_prefix("v1:")
            && let Some((alg, _)) = rest.split_once(':')
        {
            return alg;
        }
        if password_hash.starts_with("$argon2id$") {
            return "legacy:argon2id-phc";
        }
        "unknown"
    }

    /// Indique si le hash stocké doit être migré de façon transparente vers le profil actif.
    fn needs_rehash(&self, _password_hash: &str) -> bool {
        false
    }

    /// Hache un mot de passe en clair avec sel aléatoire et identifiant d'algorithme versionné.
    fn hash(&self, password: &str) -> Result<String, AppError>;

    /// Vérifie un mot de passe en clair contre un hash persisté (versionné ou PHC legacy).
    fn verify(&self, password: &str, password_hash: &str) -> Result<bool, AppError>;

    /// Exécute une vérification factice en temps comparable pour éviter l'énumération d'emails.
    fn verify_dummy(&self, password: &str);
}

/// Enveloppe chiffrée auto-descriptive et versionnée garantissant l'agilité cryptographique.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionedCiphertext {
    /// Version du format d'enveloppe (`1`).
    pub version: u8,
    /// Identifiant canonique de la suite cryptographique
    /// (ex. `v1:aes-256-gcm` ou `v1:x25519-mlkem768-hkdf-sha256-aes256gcm`).
    pub algorithm: String,
    /// Identifiant de la clé (`kid`) utilisée pour le chiffrement / encapsulation.
    pub key_id: String,
    /// En-tête KEM optionnel (ex. clés publiques / encapsulations hybrides encodées en base64url).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kem_header: Option<String>,
    /// Nonce AEAD encodé en base64url sans padding.
    pub nonce_b64: String,
    /// Texte chiffré authentifié (ciphertext + tag) encodé en base64url sans padding.
    pub ciphertext_b64: String,
}

/// Port hexagonal de chiffrement / déchiffrement agile avec données associées authentifiées (`AAD`).
pub trait DataCipher: Send + Sync {
    /// Identifiant canonique de l'algorithme actif utilisé à l'émission.
    fn algorithm_id(&self) -> &'static str;

    /// Chiffre `plaintext` en liant cryptographiquement `aad` et les métadonnées d'enveloppe.
    fn encrypt(&self, plaintext: &[u8], aad: &[u8]) -> Result<VersionedCiphertext, AppError>;

    /// Déchiffre et authentifie `envelope` en vérifiant `aad`, `algorithm` et `key_id`.
    fn decrypt(&self, envelope: &VersionedCiphertext, aad: &[u8]) -> Result<Vec<u8>, AppError>;
}

/// Claims minimaux extraits d'un access token JWT validé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessTokenClaims {
    pub sub: UserId,
    pub role: Role,
    pub exp: i64,
    pub iat: i64,
    pub jti: Uuid,
}

/// Jeton d'accès JWT émis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedAccessToken {
    pub token: String,
    pub expires_in_seconds: u64,
    pub jti: Uuid,
}

/// Jeton de rafraîchissement opaque généré (brut + hash SHA-256 à persister).
#[derive(Clone, PartialEq, Eq)]
pub struct IssuedRefreshToken {
    pub raw_token: String,
    pub token_hash: String,
    pub expires_at: DateTime<Utc>,
}

/// Port de génération et validation des jetons JWT et refresh opaques.
pub trait TokenService: Send + Sync {
    /// Émet un access token JWT signé (durée courte 15 min).
    fn issue_access_token(
        &self,
        user_id: UserId,
        role: Role,
        now: DateTime<Utc>,
    ) -> Result<IssuedAccessToken, AppError>;

    /// Vérifie la signature, l'algorithme et l'expiration d'un access token JWT.
    fn verify_access_token(
        &self,
        token: &str,
        now: DateTime<Utc>,
    ) -> Result<AccessTokenClaims, AppError>;

    /// Génère un refresh token opaque aléatoire de 256 bits et son empreinte SHA-256.
    fn generate_refresh_token(&self, now: DateTime<Utc>) -> IssuedRefreshToken;

    /// Calcule l'empreinte SHA-256 hexadécimale d'un refresh token opaque reçu.
    fn hash_refresh_token(&self, raw_token: &str) -> String;
}

/// Données de création d'un utilisateur dans le dépôt.
#[derive(Debug, Clone)]
pub struct NewUserRecord {
    pub id: UserId,
    pub full_name: String,
    pub email: Email,
    pub phone: Option<String>,
    pub password_hash: String,
    pub role: Role,
}

/// Port de persistance des utilisateurs (`users`).
///
/// Toutes les opérations d'écriture prennent obligatoirement un ou plusieurs [`AuditEvent`]
/// afin que la mutation métier et l'inscription dans `audit_log` s'exécutent dans la **même
/// transaction ACID** (règle d'atomicité `RG-24`).
pub trait UserRepository: Send + Sync {
    fn find_by_id(&self, id: UserId) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>>;
    fn find_by_email(&self, email: &Email) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>>;
    fn list_all(&self) -> BoxFuture<'_, Result<Vec<UserAccount>, AppError>>;
    fn count_active_admins(&self) -> BoxFuture<'_, Result<i64, AppError>>;
    fn create(
        &self,
        new_user: NewUserRecord,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<UserAccount, AppError>>;
    fn update_login_state(
        &self,
        id: UserId,
        failed_attempts: i16,
        locked_until: Option<DateTime<Utc>>,
        last_login_at: Option<DateTime<Utc>>,
        audit_events: &[AuditEvent],
    ) -> BoxFuture<'_, Result<(), AppError>>;
    /// Finalise atomiquement une connexion réussie (mise à jour `users` + insertion `refresh_tokens`
    /// + écriture `audit_log` dans une seule transaction).
    fn complete_login_success(
        &self,
        id: UserId,
        last_login_at: DateTime<Utc>,
        refresh_record: RefreshTokenRecord,
        audit_events: &[AuditEvent],
    ) -> BoxFuture<'_, Result<(), AppError>>;
    /// Met à jour le hash mot de passe (optionnellement révoque tous les refresh tokens) et audite
    /// dans une unique transaction.
    fn update_password(
        &self,
        id: UserId,
        new_password_hash: &str,
        clear_lockout: bool,
        revoke_tokens_at: Option<DateTime<Utc>>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>>;
    fn update_role(
        &self,
        id: UserId,
        role: Role,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<UserAccount, AppError>>;
    /// Active ou désactive un compte (en révoquant tous ses refresh tokens lors d'une désactivation)
    /// et audite dans une unique transaction.
    fn update_active(
        &self,
        id: UserId,
        is_active: bool,
        revoke_tokens_at: Option<DateTime<Utc>>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<UserAccount, AppError>>;
}

/// Durée par défaut de la fenêtre de grâce lors d'une rotation concurrente de refresh token (en secondes).
pub const DEFAULT_REFRESH_GRACE_SECONDS: u64 = 15;

/// Borne minimale autorisée pour `AUTH_REFRESH_GRACE_SECONDS`.
pub const MIN_REFRESH_GRACE_SECONDS: u64 = 10;

/// Borne maximale autorisée pour `AUTH_REFRESH_GRACE_SECONDS`.
pub const MAX_REFRESH_GRACE_SECONDS: u64 = 30;

/// Paramètres atomiques pour la rotation avec fenêtre de grâce d'un refresh token.
#[derive(Debug, Clone)]
pub struct RotateOrGraceCommand {
    pub token_id: Uuid,
    pub family_id: Uuid,
    pub user_id: UserId,
    pub new_record: RefreshTokenRecord,
    pub now: DateTime<Utc>,
    pub grace_seconds: i64,
    pub rotate_audit: AuditEvent,
    pub grace_audit: AuditEvent,
    pub expired_audit: AuditEvent,
    pub reuse_audit: AuditEvent,
}

/// Issue atomique d'une demande de renouvellement par refresh token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshRotationOutcome {
    /// Jeton actif consommé et remplacé par `new_record`.
    Rotated,
    /// Ancien jeton immédiatement remplacé représenté dans la fenêtre de grâce : famille préservée.
    GraceAccepted { elapsed_seconds: i64 },
    /// Jeton expiré : famille révoquée.
    Expired,
    /// Réutilisation suspecte hors fenêtre de grâce ou sur session révoquée : révocation globale.
    ReuseDetected,
}

/// Port de persistance des refresh tokens (`refresh_tokens`).
///
/// Toutes les mutations de jetons écrivent leur [`AuditEvent`] dans la même transaction ACID.
pub trait RefreshTokenRepository: Send + Sync {
    fn find_by_hash(
        &self,
        token_hash: &str,
    ) -> BoxFuture<'_, Result<Option<RefreshTokenRecord>, AppError>>;
    /// Révoque l'ancien jeton, insère le nouveau jeton et audite dans une même transaction atomique.
    fn rotate(
        &self,
        old_token_id: Uuid,
        new_record: RefreshTokenRecord,
        revoked_at: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>>;
    /// Sérialise la rotation d'un refresh token par famille avec gestion de fenêtre de grâce concurrente.
    fn rotate_with_grace(
        &self,
        cmd: RotateOrGraceCommand,
    ) -> BoxFuture<'_, Result<RefreshRotationOutcome, AppError>>;
    /// Révoque toute la famille de jetons et audite dans une même transaction (logout / expiration).
    fn revoke_family(
        &self,
        family_id: Uuid,
        revoked_at: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<u64, AppError>>;
    /// Révoque la famille et tous les jetons actifs de l'utilisateur + audite en une transaction
    /// lors d'une détection de réutilisation suspecte.
    fn revoke_reuse_incident(
        &self,
        family_id: Uuid,
        user_id: UserId,
        revoked_at: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<u64, AppError>>;
    /// Révoque tous les jetons actifs d'un utilisateur et audite dans la même transaction (logout global).
    fn revoke_all_for_user(
        &self,
        user_id: UserId,
        revoked_at: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<u64, AppError>>;
}
