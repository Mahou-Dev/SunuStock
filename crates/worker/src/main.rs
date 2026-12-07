//! Point d'entrée binaire du worker asynchrone `SunuStock`.

use std::process::ExitCode;
use std::sync::Arc;
use sunustock_application::{AlertProcessorConfig, AlertProcessorService, HealthService};
use sunustock_infrastructure::{
    AppConfig, LettreEmailSender, PgAlertEvaluationEngine, PgNotificationOutboxRepository,
    PostgresReadinessProbe, SmtpEmailConfig, SystemClock, build_sms_sender_from_config,
    create_pool_lazy, init_tracing, install_pq_crypto_provider,
};
use sunustock_worker::{WORKER_NAME, WORKER_VERSION, WorkerRuntimeConfig, run_worker_runtime};
use tokio_util::sync::CancellationToken;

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

async fn run_worker() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    install_pq_crypto_provider();
    let config = AppConfig::from_env()?;
    init_tracing(&config);

    let pool = create_pool_lazy(&config)?;
    let probe = Arc::new(PostgresReadinessProbe::new(pool.clone()));
    let health = HealthService::new(WORKER_NAME, WORKER_VERSION, vec![probe]);

    let email_sender = Arc::new(LettreEmailSender::new(&SmtpEmailConfig {
        host: config.smtp_host.clone(),
        port: config.smtp_port,
        username: config.smtp_user.clone(),
        password: config.smtp_password.clone(),
        from: config.smtp_from.clone(),
        use_tls: config.smtp_use_tls,
        timeout_secs: 10,
    })?);
    let sms_sender = build_sms_sender_from_config(&config)?;

    let processor = AlertProcessorService::new(
        Arc::new(PgAlertEvaluationEngine::new(pool.clone())),
        Arc::new(PgNotificationOutboxRepository::new(pool)),
        email_sender,
        sms_sender,
        Arc::new(SystemClock),
        AlertProcessorConfig {
            sms_daily_limit_per_recipient: config.sms_daily_limit_per_recipient,
            processing_lease_seconds: config.worker_processing_lease_secs,
            ..AlertProcessorConfig::default()
        },
    );

    let shutdown = CancellationToken::new();
    let shutdown_signal = shutdown.clone();
    tokio::spawn(async move {
        wait_for_shutdown_signal().await;
        shutdown_signal.cancel();
    });

    run_worker_runtime(
        processor,
        health,
        WorkerRuntimeConfig {
            outbox_poll_ms: config.worker_outbox_poll_ms,
            dispatch_poll_ms: config.worker_dispatch_poll_ms,
            sweep_cron: config.worker_sweep_cron.clone(),
            ..WorkerRuntimeConfig::default()
        },
        shutdown,
    )
    .await
}

async fn wait_for_shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
