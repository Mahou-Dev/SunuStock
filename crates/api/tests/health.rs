//! Tests d'intégration HTTP sur `/health`, `/ready`, `/api-docs/openapi.json` et `/swagger-ui`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{DateTime, Utc};
use http_body_util::BodyExt;
use std::sync::Arc;
use sunustock_api::{
    AppState, SERVICE_NAME, SERVICE_VERSION, SecurityHttpConfig, build_router, run_healthcheck,
};
use sunustock_application::{
    AppError, AuditLogRepository, AuthService, HealthService, NewUserRecord,
    RefreshTokenRepository, UserRepository,
};
use sunustock_domain::{
    AuditEntry, BoxFuture, DomainError, Email, ReadinessProbe, RefreshTokenRecord, Role,
    UserAccount, UserId,
};
use sunustock_infrastructure::{Argon2PasswordHasher, JwtTokenService, SystemClock};
use sunustock_shared::{HealthResponse, ReadinessResponse};
use tokio::net::TcpListener;
use tower::ServiceExt;
use uuid::Uuid;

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

struct NoopUsers;
impl UserRepository for NoopUsers {
    fn find_by_id(&self, _: UserId) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn find_by_email(&self, _: &Email) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn list_all(&self) -> BoxFuture<'_, Result<Vec<UserAccount>, AppError>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn count_active_admins(&self) -> BoxFuture<'_, Result<i64, AppError>> {
        Box::pin(async { Ok(0) })
    }
    fn create(&self, _: NewUserRecord) -> BoxFuture<'_, Result<UserAccount, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn update_login_state(
        &self,
        _: UserId,
        _: i16,
        _: Option<DateTime<Utc>>,
        _: Option<DateTime<Utc>>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn update_password(&self, _: UserId, _: &str, _: bool) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn update_role(&self, _: UserId, _: Role) -> BoxFuture<'_, Result<UserAccount, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
    fn update_active(&self, _: UserId, _: bool) -> BoxFuture<'_, Result<UserAccount, AppError>> {
        Box::pin(async { Err(AppError::Internal("noop".to_owned())) })
    }
}

struct NoopTokens;
impl RefreshTokenRepository for NoopTokens {
    fn insert(&self, _: RefreshTokenRecord) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn find_by_hash(&self, _: &str) -> BoxFuture<'_, Result<Option<RefreshTokenRecord>, AppError>> {
        Box::pin(async { Ok(None) })
    }
    fn rotate(
        &self,
        _: Uuid,
        _: RefreshTokenRecord,
        _: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn revoke_family(&self, _: Uuid, _: DateTime<Utc>) -> BoxFuture<'_, Result<u64, AppError>> {
        Box::pin(async { Ok(0) })
    }
    fn revoke_all_for_user(
        &self,
        _: UserId,
        _: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<u64, AppError>> {
        Box::pin(async { Ok(0) })
    }
}

struct NoopAudit;
impl AuditLogRepository for NoopAudit {
    fn append(&self, _: AuditEntry) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
}

fn test_router(db_healthy: bool) -> Result<axum::Router, AppError> {
    let probe = Arc::new(StubProbe {
        healthy: db_healthy,
    });
    let health = HealthService::new(SERVICE_NAME, SERVICE_VERSION, vec![probe]);
    let tokens = JwtTokenService::new("sunustock-test-jwt-secret-at-least-32-chars", 900, 604_800)?;
    let auth = AuthService::new(
        Arc::new(NoopUsers),
        Arc::new(NoopTokens),
        Arc::new(NoopAudit),
        Arc::new(Argon2PasswordHasher::owasp_default()),
        Arc::new(tokens),
        Arc::new(SystemClock),
    );
    Ok(build_router(AppState::new(
        health,
        auth,
        SecurityHttpConfig::default(),
    )))
}

#[tokio::test]
async fn health_endpoint_returns_200_json_with_security_headers()
-> Result<(), Box<dyn std::error::Error>> {
    let app = test_router(true)?;
    let response = app
        .oneshot(Request::builder().uri("/health").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        response
            .headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );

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
    let app = test_router(true)?;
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
    let app = test_router(false)?;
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
async fn openapi_and_swagger_ui_document_auth_and_bearer_scheme()
-> Result<(), Box<dyn std::error::Error>> {
    let app = test_router(true)?;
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
    assert!(doc["paths"]["/api/v1/auth/login"].is_object());
    assert!(doc["paths"]["/api/v1/users"].is_object());
    assert_eq!(
        doc["components"]["securitySchemes"]["bearer_auth"]["scheme"],
        "bearer"
    );

    let swagger_resp = test_router(true)?
        .oneshot(Request::builder().uri("/swagger-ui/").body(Body::empty())?)
        .await?;
    assert_eq!(swagger_resp.status(), StatusCode::OK);
    Ok(())
}

#[tokio::test]
async fn builtin_healthcheck_succeeds_against_live_listener()
-> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let app = test_router(true)?;

    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let result = tokio::task::spawn_blocking(move || run_healthcheck(port)).await?;
    server_task.abort();

    assert!(result.is_ok(), "healthcheck devrait réussir: {result:?}");
    Ok(())
}
