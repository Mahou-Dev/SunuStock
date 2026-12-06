//! Ports (traits) hexagonaux de la couche applicative.

use crate::error::AppError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sunustock_domain::{
    AuditEntry, BoxFuture, Email, RefreshTokenRecord, Role, UserAccount, UserId,
};
use uuid::Uuid;

pub use crate::catalog_ports::{
    ArchivedFilter, CategoryRepository, DEFAULT_PRODUCTS_LIMIT, FileStorage, LoadedFile,
    MAX_PRODUCTS_LIMIT, PhotoProcessor, ProcessedPhoto, ProductCursor, ProductListQuery,
    ProductPage, ProductRepository, ProductSortField, ProductWithStock, SortOrder, StockScope,
    WarehouseAccessRepository,
};
pub use crate::purchasing_ports::{
    CancelPurchaseOrderCommand, CreatePurchaseOrderCommand, DEFAULT_PURCHASING_LIMIT,
    MAX_PURCHASING_LIMIT, NewOrderLineCommand, PaymentStatusProvider, PurchaseOrderCursor,
    PurchaseOrderListQuery, PurchaseOrderPage, PurchaseOrderRepository, PurchasingUnitOfWork,
    ReceiveLineCommand, ReceivePurchaseOrderCommand, SettlePurchaseOrderCommand, SupplierCursor,
    SupplierListQuery, SupplierPage, SupplierRepository, UnavailablePaymentStatusProvider,
    UpdatePurchaseOrderCommand, ValidatePurchaseOrderCommand,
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
pub trait UserRepository: Send + Sync {
    fn find_by_id(&self, id: UserId) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>>;
    fn find_by_email(&self, email: &Email) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>>;
    fn list_all(&self) -> BoxFuture<'_, Result<Vec<UserAccount>, AppError>>;
    fn count_active_admins(&self) -> BoxFuture<'_, Result<i64, AppError>>;
    fn create(&self, new_user: NewUserRecord) -> BoxFuture<'_, Result<UserAccount, AppError>>;
    fn update_login_state(
        &self,
        id: UserId,
        failed_attempts: i16,
        locked_until: Option<DateTime<Utc>>,
        last_login_at: Option<DateTime<Utc>>,
    ) -> BoxFuture<'_, Result<(), AppError>>;
    fn update_password(
        &self,
        id: UserId,
        new_password_hash: &str,
        clear_lockout: bool,
    ) -> BoxFuture<'_, Result<(), AppError>>;
    fn update_role(&self, id: UserId, role: Role) -> BoxFuture<'_, Result<UserAccount, AppError>>;
    fn update_active(
        &self,
        id: UserId,
        is_active: bool,
    ) -> BoxFuture<'_, Result<UserAccount, AppError>>;
}

/// Port de persistance des refresh tokens (`refresh_tokens`).
pub trait RefreshTokenRepository: Send + Sync {
    fn insert(&self, record: RefreshTokenRecord) -> BoxFuture<'_, Result<(), AppError>>;
    fn find_by_hash(
        &self,
        token_hash: &str,
    ) -> BoxFuture<'_, Result<Option<RefreshTokenRecord>, AppError>>;
    /// Révoque l'ancien jeton et insère le nouveau jeton dans une même transaction atomique.
    fn rotate(
        &self,
        old_token_id: Uuid,
        new_record: RefreshTokenRecord,
        revoked_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<(), AppError>>;
    /// Révoque toute la famille de jetons (en cas de logout ou réutilisation détectée).
    fn revoke_family(
        &self,
        family_id: Uuid,
        revoked_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<u64, AppError>>;
    /// Révoque tous les jetons actifs d'un utilisateur (changement/reset mot de passe, désactivation).
    fn revoke_all_for_user(
        &self,
        user_id: UserId,
        revoked_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<u64, AppError>>;
}

/// Port d'écriture dans la piste d'audit immuable et chaînée (`audit_log`).
pub trait AuditLogRepository: Send + Sync {
    fn append(&self, entry: AuditEntry) -> BoxFuture<'_, Result<(), AppError>>;
}
