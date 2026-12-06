//! Adaptateur PostgreSQL (`SQLx`) et sonde de disponibilité `/ready`.

use crate::config::AppConfig;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use std::time::Duration;
use sunustock_domain::{BoxFuture, DomainError, ReadinessProbe};

/// Crée un pool `PgPool` en mode lazy afin que le serveur démarre même si PostgreSQL
/// redémarre brièvement, `/ready` reflétant l'état réel de la connexion.
pub fn create_pool_lazy(config: &AppConfig) -> Result<PgPool, sqlx::Error> {
    crate::tls::install_pq_crypto_provider();
    PgPoolOptions::new()
        .max_connections(config.database_max_connections)
        .acquire_timeout(Duration::from_secs(3))
        .connect_lazy(&config.database_url)
}

/// Implémentation PostgreSQL du port `ReadinessProbe`.
#[derive(Clone)]
pub struct PostgresReadinessProbe {
    pool: PgPool,
}

impl PostgresReadinessProbe {
    /// Instancie la sonde à partir d'un pool `SQLx` existant.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl ReadinessProbe for PostgresReadinessProbe {
    fn name(&self) -> &'static str {
        "postgres"
    }

    fn check(&self) -> BoxFuture<'_, Result<(), DomainError>> {
        Box::pin(async move {
            sqlx::query_scalar!("SELECT 1 AS \"ok!\"")
                .fetch_one(&self.pool)
                .await
                .map(|_| ())
                .map_err(|err| DomainError::DependencyUnavailable {
                    dependency: "postgres",
                    reason: err.to_string(),
                })
        })
    }
}
