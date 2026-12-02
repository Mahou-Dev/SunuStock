//! Tests d'intégration HTTP sur `/health`, `/ready` et `/api-docs/openapi.json`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use std::sync::Arc;
use sunustock_api::{AppState, SERVICE_NAME, SERVICE_VERSION, build_router, run_healthcheck};
use sunustock_application::HealthService;
use sunustock_domain::{BoxFuture, DomainError, ReadinessProbe};
use sunustock_shared::{HealthResponse, ReadinessResponse};
use tokio::net::TcpListener;
use tower::ServiceExt;

struct StubProbe {
    healthy: bool,
}

impl ReadinessProbe for StubProbe {
    fn name(&self) -> &'static str {
        "postgres"
    }

    fn check(&self) -> BoxFuture<'_, Result<(), DomainError>> {
        let healthy = self.healthy;
        Box::pin(async move {
            if healthy {
                Ok(())
            } else {
                Err(DomainError::DependencyUnavailable {
                    dependency: "postgres",
                    reason: "database unreachable".to_owned(),
                })
            }
        })
    }
}

fn test_router(db_healthy: bool) -> axum::Router {
    let probe = Arc::new(StubProbe {
        healthy: db_healthy,
    });
    let health = HealthService::new(SERVICE_NAME, SERVICE_VERSION, vec![probe]);
    build_router(AppState::new(health))
}

#[tokio::test]
async fn health_endpoint_returns_200_json() -> Result<(), Box<dyn std::error::Error>> {
    let app = test_router(true);
    let response = app
        .oneshot(Request::builder().uri("/health").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let content_type = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(content_type.starts_with("application/json"));

    let body = response.into_body().collect().await?.to_bytes();
    let payload: HealthResponse = serde_json::from_slice(&body)?;
    assert_eq!(payload.status, "ok");
    assert_eq!(payload.service, SERVICE_NAME);
    assert_eq!(payload.version, SERVICE_VERSION);
    Ok(())
}

#[tokio::test]
async fn ready_endpoint_returns_200_when_dependencies_are_up()
-> Result<(), Box<dyn std::error::Error>> {
    let app = test_router(true);
    let response = app
        .oneshot(Request::builder().uri("/ready").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await?.to_bytes();
    let payload: ReadinessResponse = serde_json::from_slice(&body)?;
    assert!(payload.is_ready());
    assert_eq!(payload.checks.len(), 1);
    assert_eq!(payload.checks[0].name, "postgres");
    assert_eq!(payload.checks[0].status, "up");
    Ok(())
}

#[tokio::test]
async fn ready_endpoint_returns_503_when_dependency_is_down()
-> Result<(), Box<dyn std::error::Error>> {
    let app = test_router(false);
    let response = app
        .oneshot(Request::builder().uri("/ready").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response.into_body().collect().await?.to_bytes();
    let payload: ReadinessResponse = serde_json::from_slice(&body)?;
    assert!(!payload.is_ready());
    assert_eq!(payload.status, "degraded");
    assert_eq!(payload.checks[0].status, "down");
    Ok(())
}

#[tokio::test]
async fn openapi_endpoint_documents_health_and_ready() -> Result<(), Box<dyn std::error::Error>> {
    let app = test_router(true);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api-docs/openapi.json")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await?.to_bytes();
    let doc: serde_json::Value = serde_json::from_slice(&body)?;
    assert!(doc["paths"]["/health"].is_object());
    assert!(doc["paths"]["/ready"].is_object());
    Ok(())
}

#[tokio::test]
async fn builtin_healthcheck_succeeds_against_live_listener()
-> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let app = test_router(true);

    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let result = tokio::task::spawn_blocking(move || run_healthcheck(port)).await?;
    server_task.abort();

    assert!(result.is_ok(), "healthcheck devrait réussir: {result:?}");
    Ok(())
}
