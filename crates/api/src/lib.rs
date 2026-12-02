//! Adaptateur HTTP entrant (`Axum`) et contrat `OpenAPI` (`utoipa`) de `SunuStock`.

use axum::extract::State;
use axum::http::{HeaderName, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;
use sunustock_application::HealthService;
use sunustock_shared::{DependencyCheck, HealthResponse, ReadinessResponse};
use tower_http::cors::CorsLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::trace::TraceLayer;
use utoipa::OpenApi;

/// Nom du service exposé sur les endpoints de santé et dans `OpenAPI`.
pub const SERVICE_NAME: &str = "sunustock-api";

/// Version issue de `Cargo.toml`.
pub const SERVICE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Spécification `OpenAPI` générée automatiquement via `utoipa`.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "SunuStock API",
        version = "0.1.0",
        description = "API de gestion intelligente des stocks SunuStock (quincailleries, pharmacies et épiceries de Ziguinchor)."
    ),
    paths(health_handler, ready_handler),
    components(schemas(HealthResponse, ReadinessResponse, DependencyCheck)),
    tags(
        (name = "health", description = "Sondes de vivacité et de disponibilité")
    )
)]
pub struct ApiDoc;

/// État applicatif partagé par les handlers Axum.
#[derive(Clone)]
pub struct AppState {
    health: HealthService,
}

impl AppState {
    /// Construit l'état HTTP à partir du service applicatif de santé.
    #[must_use]
    pub const fn new(health: HealthService) -> Self {
        Self { health }
    }
}

/// Construit le routeur Axum complet avec middlewares d'observabilité et `OpenAPI`.
pub fn build_router(state: AppState) -> Router {
    let request_id_header = HeaderName::from_static("x-request-id");

    Router::new()
        .route("/health", get(health_handler))
        .route("/ready", get(ready_handler))
        .route("/api-docs/openapi.json", get(openapi_handler))
        .with_state(state)
        .layer(PropagateRequestIdLayer::new(request_id_header.clone()))
        .layer(SetRequestIdLayer::new(request_id_header, MakeRequestUuid))
        .layer(TraceLayer::new_for_http())
        .layer(CorsLayer::permissive())
}

/// Sonde de vivacité (`GET /health`).
#[utoipa::path(
    get,
    path = "/health",
    tag = "health",
    responses(
        (status = 200, description = "Service opérationnel", body = HealthResponse)
    )
)]
#[allow(clippy::unused_async)]
async fn health_handler(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(state.health.liveness())
}

/// Sonde de disponibilité (`GET /ready`) vérifiant les dépendances critiques (PostgreSQL).
#[utoipa::path(
    get,
    path = "/ready",
    tag = "health",
    responses(
        (status = 200, description = "Service prêt à recevoir du trafic", body = ReadinessResponse),
        (status = 503, description = "Dépendance critique indisponible", body = ReadinessResponse)
    )
)]
async fn ready_handler(State(state): State<AppState>) -> (StatusCode, Json<ReadinessResponse>) {
    let report = state.health.readiness().await;
    let status = if report.is_ready() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(report))
}

#[allow(clippy::unused_async)]
async fn openapi_handler() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

/// Exécute une sonde HTTP légère sur `127.0.0.1:<port>/health` pour le `HEALTHCHECK` Docker
/// sans nécessiter `curl` ni shell dans l'image distroless.
pub fn run_healthcheck(port: u16) -> Result<(), String> {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let timeout = Duration::from_secs(2);

    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|err| format!("connexion échouée vers {addr}: {err}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let request =
        format!("GET /health HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|err| format!("envoi requête échoué: {err}"))?;

    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|err| format!("lecture réponse échouée: {err}"))?;

    if is_http_200(&response) {
        Ok(())
    } else {
        let first_line = response.lines().next().unwrap_or("<vide>");
        Err(format!("statut HTTP inattendu: {first_line}"))
    }
}

/// Vérifie qu'une réponse HTTP brute commence par un statut `200`.
#[must_use]
pub fn is_http_200(raw_response: &str) -> bool {
    raw_response
        .lines()
        .next()
        .is_some_and(|line| line.starts_with("HTTP/1.1 200") || line.starts_with("HTTP/1.0 200"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_http_200_status_lines() {
        assert!(is_http_200(
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}"
        ));
        assert!(is_http_200("HTTP/1.0 200 OK\r\n"));
        assert!(!is_http_200("HTTP/1.1 503 Service Unavailable\r\n"));
        assert!(!is_http_200(""));
    }
}
