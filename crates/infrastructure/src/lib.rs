//! Couche infrastructure de `SunuStock` : configuration typée, télémétrie JSON et adaptateurs PostgreSQL.

pub mod config;
pub mod db;
pub mod telemetry;

pub use config::{AppConfig, AppEnv, ConfigError, LogFormat};
pub use db::{PostgresReadinessProbe, create_pool_lazy};
pub use telemetry::init_tracing;
