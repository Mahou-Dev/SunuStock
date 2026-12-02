//! Point d'entrée binaire du serveur API `SunuStock`.

use std::process::ExitCode;
use std::sync::Arc;
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, build_router, run_healthcheck};
use sunustock_application::HealthService;
use sunustock_infrastructure::{AppConfig, PostgresReadinessProbe, create_pool_lazy, init_tracing};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    if std::env::args().any(|arg| arg == "--healthcheck") {
        let port = std::env::var("APP_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8080);

        return match run_healthcheck(port) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("healthcheck failed: {err}");
                ExitCode::FAILURE
            }
        };
    }

    match run_server().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("sunustock-api startup error: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run_server() -> Result<(), Box<dyn std::error::Error>> {
    let config = AppConfig::from_env()?;
    init_tracing(&config);

    let pool = create_pool_lazy(&config)?;
    let pg_probe = Arc::new(PostgresReadinessProbe::new(pool));
    let health_service = HealthService::new(SERVICE_NAME, SERVICE_VERSION, vec![pg_probe]);
    let router = build_router(AppState::new(health_service));

    let addr = config.socket_addr();
    let listener = TcpListener::bind(addr).await?;
    tracing::info!(
        service = SERVICE_NAME,
        version = SERVICE_VERSION,
        %addr,
        "Serveur SunuStock API démarré"
    );

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!(
        service = SERVICE_NAME,
        "Arrêt propre du serveur SunuStock API"
    );
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sigterm) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sigterm.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
