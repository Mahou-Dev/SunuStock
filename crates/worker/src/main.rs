//! Point d'entrée binaire du worker asynchrone `SunuStock`.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use sunustock_application::HealthService;
use sunustock_infrastructure::{
    AppConfig, PostgresReadinessProbe, create_pool_lazy, init_tracing, install_pq_crypto_provider,
};
use sunustock_worker::{WORKER_NAME, WORKER_VERSION, run_health_tick};

#[tokio::main]
async fn main() -> ExitCode {
    match run_worker().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("sunustock-worker error: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run_worker() -> Result<(), Box<dyn std::error::Error>> {
    install_pq_crypto_provider();
    let config = AppConfig::from_env()?;
    init_tracing(&config);

    let pool = create_pool_lazy(&config)?;
    let probe = Arc::new(PostgresReadinessProbe::new(pool));
    let health = HealthService::new(WORKER_NAME, WORKER_VERSION, vec![probe]);

    tracing::info!(
        service = WORKER_NAME,
        version = WORKER_VERSION,
        "Worker SunuStock démarré"
    );

    let mut interval = tokio::time::interval(Duration::from_secs(60));
    loop {
        tokio::select! {
            _ = interval.tick() => {
                let summary = run_health_tick(&health).await;
                tracing::info!(
                    dependencies_ready = summary.dependencies_ready,
                    "Tick de supervision worker exécuté"
                );
            }
            _ = tokio::signal::ctrl_c() => {
                tracing::info!(service = WORKER_NAME, "Arrêt propre du worker SunuStock");
                break;
            }
        }
    }

    Ok(())
}
