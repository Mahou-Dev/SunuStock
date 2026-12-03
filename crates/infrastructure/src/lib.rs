//! Couche infrastructure de `SunuStock` : configuration typée, télémétrie JSON, crypto/JWT et dépôts `SQLx`.

pub mod auth_repos;
pub mod config;
pub mod db;
pub mod security;
pub mod telemetry;

pub use auth_repos::{PgAuditLogRepository, PgRefreshTokenRepository, PgUserRepository};
pub use config::{AppConfig, AppEnv, ConfigError, LogFormat};
pub use db::{PostgresReadinessProbe, create_pool_lazy};
pub use security::{Argon2PasswordHasher, JwtTokenService, SystemClock};
pub use sqlx::PgPool;
pub use telemetry::init_tracing;
