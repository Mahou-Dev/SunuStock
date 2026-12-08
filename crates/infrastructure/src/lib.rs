//! Couche infrastructure de `SunuStock` : configuration typée, télémétrie JSON, crypto/JWT et dépôts `SQLx`.

pub mod alerts;
pub mod analytics_repos;
pub mod audit_repos;
pub mod auth_repos;
pub mod catalog_repos;
pub mod config;
pub mod db;
pub mod media;
pub mod payments;
#[cfg(feature = "pq-experimental")]
pub mod pq_experimental;
pub mod purchasing_repos;
pub mod reports;
pub mod security;
pub mod stock;
pub mod telemetry;
pub mod tls;

pub use alerts::{
    ConsoleSmsSender, LettreEmailSender, PgAlertEvaluationEngine, PgAlertRepository,
    PgAlertRuleRepository, PgNotificationOutboxRepository, PgRecipientResolver, SendFlashSmsSender,
    SmtpEmailConfig, SweepHoldHook, TwilioSmsSender, build_sms_sender_from_config,
};
pub use analytics_repos::PgAnalyticsRepository;

pub use audit_repos::{AuditWriteFaultHook, AuditedTx, PgAuditLogRepository};
pub use auth_repos::{PgRefreshTokenRepository, PgUserRepository};
pub use catalog_repos::{PgCategoryRepository, PgProductRepository, PgWarehouseAccessRepository};
pub use config::{AppConfig, AppEnv, ConfigError, LogFormat, TokenSigningMode, WaveGatewayMode};
pub use db::{PostgresReadinessProbe, create_pool_lazy};
pub use media::{
    ImagePhotoProcessor, LocalDiskFileStorage, MAX_DECODE_ALLOC_BYTES, MAX_DECODE_HEIGHT,
    MAX_DECODE_PIXELS, MAX_DECODE_WIDTH, MAX_PHOTO_UPLOAD_BYTES, MAX_STORED_DIMENSION,
};
pub use payments::{
    MockGateway, MockGatewayBehavior, PAYMENT_RECONCILE_ADVISORY_LOCK_KEY, PgPaymentReconciler,
    PgPaymentStatusProvider, PgSupplierPaymentRepository, PgSupplierPaymentUnitOfWork,
    WaveSandboxConfig, WaveSandboxGateway, build_payment_gateway_from_config,
    compute_wave_hmac_hex, compute_wave_signature_header, verify_po_settled_payments_in_tx,
    verify_wave_webhook_signature_and_parse,
};
#[cfg(feature = "pq-experimental")]
pub use pq_experimental::{
    HYBRID_PQ_BACKUP_ALG_ID, HybridPqBackupCipher, HybridPqKeypair, ML_DSA_65_JWS_ALG,
    ML_DSA_65_SIGNATURE_BYTES, MlDsa65TokenService,
};
pub use purchasing_repos::{
    PgPurchaseOrderRepository, PgPurchasingUnitOfWork, PgSupplierRepository, ReceiveMidTxHook,
};
pub use reports::{
    CompositeReportRenderer, PgReportQueryRepository, PrintpdfRenderer, XlsxRenderer,
};
pub use security::{
    AES256_GCM_ALGORITHM_ID, Aes256GcmDataCipher, Argon2PasswordHasher, DEFAULT_ARGON2_PROFILE_ID,
    DEFAULT_JWT_KID, DEFAULT_PASSWORD_ALGORITHM_ID, JwtTokenService, SystemClock,
};
pub use sqlx::PgPool;
pub use stock::{
    PgInventoryRepository, PgOutboxConsumer, PgStockRepository, PgStockUnitOfWork,
    PgTransferRepository, StockMidTxHook,
};
pub use telemetry::init_tracing;
pub use tls::{
    build_pq_tls_client_config, build_pq_tls_server_config_from_files,
    build_pq_tls_server_config_from_pem, install_pq_crypto_provider, pq_aws_lc_crypto_provider,
};
