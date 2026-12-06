//! Couche infrastructure de `SunuStock` : configuration typée, télémétrie JSON, crypto/JWT et dépôts `SQLx`.

pub mod auth_repos;
pub mod catalog_repos;
pub mod config;
pub mod db;
pub mod media;
pub mod purchasing_repos;
pub mod security;
pub mod telemetry;

pub use auth_repos::{PgAuditLogRepository, PgRefreshTokenRepository, PgUserRepository};
pub use catalog_repos::{PgCategoryRepository, PgProductRepository, PgWarehouseAccessRepository};
pub use config::{AppConfig, AppEnv, ConfigError, LogFormat};
pub use db::{PostgresReadinessProbe, create_pool_lazy};
pub use media::{
    ImagePhotoProcessor, LocalDiskFileStorage, MAX_DECODE_ALLOC_BYTES, MAX_DECODE_HEIGHT,
    MAX_DECODE_PIXELS, MAX_DECODE_WIDTH, MAX_PHOTO_UPLOAD_BYTES, MAX_STORED_DIMENSION,
};
pub use purchasing_repos::{
    PgPurchaseOrderRepository, PgPurchasingUnitOfWork, PgSupplierRepository, ReceiveMidTxHook,
};
pub use security::{Argon2PasswordHasher, JwtTokenService, SystemClock};
pub use sqlx::PgPool;
pub use telemetry::init_tracing;
