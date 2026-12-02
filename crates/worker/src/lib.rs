//! Logique du worker asynchrone `SunuStock` (alertes seuils, péremption J-30/J-7).

use sunustock_application::HealthService;

/// Nom du service worker.
pub const WORKER_NAME: &str = "sunustock-worker";

/// Version issue de `Cargo.toml`.
pub const WORKER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Résultat d'une itération de vérification du worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerTickSummary {
    /// Indique si les dépendances du worker (PostgreSQL) sont prêtes.
    pub dependencies_ready: bool,
}

/// Exécute un cycle de vérification de santé du worker (socle prêt pour les jobs d'alertes).
pub async fn run_health_tick(health: &HealthService) -> WorkerTickSummary {
    let report = health.readiness().await;
    WorkerTickSummary {
        dependencies_ready: report.is_ready(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use sunustock_domain::{BoxFuture, DomainError, ReadinessProbe};

    struct OkProbe;
    impl ReadinessProbe for OkProbe {
        fn name(&self) -> &'static str {
            "postgres"
        }

        fn check(&self) -> BoxFuture<'_, Result<(), DomainError>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn worker_tick_reports_ready() {
        let health = HealthService::new(WORKER_NAME, WORKER_VERSION, vec![Arc::new(OkProbe)]);
        let summary = run_health_tick(&health).await;
        assert!(summary.dependencies_ready);
    }
}
