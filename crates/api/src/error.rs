//! Traduction des erreurs applicatives en réponses **RFC 7807** (`application/problem+json`).

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sunustock_application::AppError;
use sunustock_shared::{FieldValidationError, ProblemDetails};

/// Type MIME normalisé RFC 7807.
pub const PROBLEM_JSON_CONTENT_TYPE: &str = "application/problem+json";

/// Erreur HTTP RFC 7807 retournée par tous les handlers Axum.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    problem: Box<ProblemDetails>,
    retry_after_seconds: Option<u32>,
}

impl ApiError {
    fn boxed(status: StatusCode, problem: ProblemDetails) -> Self {
        Self {
            status,
            problem: Box::new(problem),
            retry_after_seconds: None,
        }
    }

    fn simple(status: StatusCode, slug: &str, title: &str, detail: impl Into<String>) -> Self {
        Self::boxed(
            status,
            ProblemDetails::new(
                format!("https://sunustock.sn/problems/{slug}"),
                title,
                status.as_u16(),
                detail,
            ),
        )
    }

    /// Crée une erreur `400 Bad Request`.
    #[must_use]
    pub fn bad_request(detail: impl Into<String>) -> Self {
        Self::simple(
            StatusCode::BAD_REQUEST,
            "bad-request",
            "Bad Request",
            detail,
        )
    }

    /// Crée une erreur `404 Not Found`.
    #[must_use]
    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::simple(StatusCode::NOT_FOUND, "not-found", "Not Found", detail)
    }

    /// Crée une erreur `405 Method Not Allowed`.
    #[must_use]
    pub fn method_not_allowed() -> Self {
        Self::simple(
            StatusCode::METHOD_NOT_ALLOWED,
            "method-not-allowed",
            "Method Not Allowed",
            "Méthode HTTP non autorisée pour cette ressource.",
        )
    }

    /// Crée une erreur `413 Payload Too Large`.
    #[must_use]
    pub fn payload_too_large(detail: impl Into<String>) -> Self {
        Self::simple(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload-too-large",
            "Payload Too Large",
            detail,
        )
    }

    /// Crée une erreur `415 Unsupported Media Type`.
    #[must_use]
    pub fn unsupported_media_type(detail: impl Into<String>) -> Self {
        Self::simple(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported-media-type",
            "Unsupported Media Type",
            detail,
        )
    }

    /// Crée une erreur `503 Service Unavailable` avec en-tête `Retry-After`.
    #[must_use]
    pub fn service_overloaded(retry_after_seconds: u32) -> Self {
        let retry = retry_after_seconds.max(1);
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            problem: Box::new(ProblemDetails::new(
                "https://sunustock.sn/problems/service-overloaded",
                "Service Unavailable",
                StatusCode::SERVICE_UNAVAILABLE.as_u16(),
                "Trop de générations de rapports simultanées. Veuillez réessayer ultérieurement.",
            )),
            retry_after_seconds: Some(retry),
        }
    }

    /// Crée une erreur `401 Unauthorized` uniforme (ne révèle jamais si l'email existe).
    #[must_use]
    pub fn unauthorized(detail: impl Into<String>) -> Self {
        Self::boxed(
            StatusCode::UNAUTHORIZED,
            ProblemDetails::new(
                "https://sunustock.sn/problems/unauthorized",
                "Unauthorized",
                StatusCode::UNAUTHORIZED.as_u16(),
                detail,
            ),
        )
    }

    /// Crée une erreur `403 Forbidden`.
    #[must_use]
    pub fn forbidden() -> Self {
        Self::forbidden_with_detail("Droits insuffisants pour accéder à cette ressource.")
    }

    /// Crée une erreur `403 Forbidden` avec un motif détaillé explicite.
    #[must_use]
    pub fn forbidden_with_detail(detail: impl Into<String>) -> Self {
        Self::boxed(
            StatusCode::FORBIDDEN,
            ProblemDetails::new(
                "https://sunustock.sn/problems/forbidden",
                "Forbidden",
                StatusCode::FORBIDDEN.as_u16(),
                detail,
            ),
        )
    }

    /// Crée une erreur `422 Unprocessable Entity` avec détails par champ.
    #[must_use]
    pub fn validation(field: impl Into<String>, message: impl Into<String>) -> Self {
        let msg = message.into();
        Self::boxed(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemDetails::new(
                "https://sunustock.sn/problems/validation-error",
                "Unprocessable Entity",
                StatusCode::UNPROCESSABLE_ENTITY.as_u16(),
                "Les données fournies ne respectent pas les règles de validation.",
            )
            .with_errors(vec![FieldValidationError {
                field: field.into(),
                message: msg,
            }]),
        )
    }

    /// Crée une erreur `429 Too Many Requests` avec en-tête `Retry-After` garanti (`>= 1`).
    #[must_use]
    pub fn too_many_requests() -> Self {
        Self::too_many_requests_with_retry_after(1)
    }

    /// Crée une erreur `429 Too Many Requests` avec un délai explicite `Retry-After`.
    #[must_use]
    pub fn too_many_requests_with_retry_after(retry_after_seconds: u32) -> Self {
        let retry = retry_after_seconds.max(1);
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            problem: Box::new(ProblemDetails::new(
                "https://sunustock.sn/problems/rate-limit-exceeded",
                "Too Many Requests",
                StatusCode::TOO_MANY_REQUESTS.as_u16(),
                "Trop de tentatives depuis cette adresse IP. Veuillez réessayer ultérieurement.",
            )),
            retry_after_seconds: Some(retry),
        }
    }
}

impl From<AppError> for ApiError {
    fn from(err: AppError) -> Self {
        match err {
            AppError::InvalidCredentials => {
                // Message strictement identique pour email inconnu et mot de passe erroné
                Self::unauthorized("Identifiants invalides.")
            }
            AppError::InvalidToken => {
                Self::unauthorized("Jeton d'authentification invalide ou expiré.")
            }
            AppError::Unauthorized(msg) => Self::unauthorized(msg),
            AppError::BadRequest(msg) => {
                Self::simple(StatusCode::BAD_REQUEST, "bad-request", "Bad Request", msg)
            }
            AppError::AccountLocked { locked_until } => Self::simple(
                StatusCode::LOCKED,
                "account-locked",
                "Locked",
                format!(
                    "Compte temporairement verrouillé suite à plusieurs tentatives échouées. Réessayez après {}.",
                    locked_until.to_rfc3339()
                ),
            ),
            AppError::Forbidden => Self::forbidden(),
            AppError::NotFound { resource } => Self::simple(
                StatusCode::NOT_FOUND,
                "not-found",
                "Not Found",
                format!("Ressource introuvable ({resource})."),
            ),
            AppError::Conflict(msg) => {
                Self::simple(StatusCode::CONFLICT, "conflict", "Conflict", msg)
            }
            AppError::PayloadTooLarge(msg) => Self::simple(
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload-too-large",
                "Payload Too Large",
                msg,
            ),
            AppError::UnsupportedMediaType(msg) => Self::simple(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported-media-type",
                "Unsupported Media Type",
                msg,
            ),
            AppError::Validation { field, message } => Self::validation(field, message),
            AppError::ServiceOverloaded {
                retry_after_seconds,
            } => Self::service_overloaded(retry_after_seconds),
            AppError::BadGateway(msg) => {
                Self::simple(StatusCode::BAD_GATEWAY, "bad-gateway", "Bad Gateway", msg)
            }
            AppError::GatewayTimeout(msg) => Self::simple(
                StatusCode::GATEWAY_TIMEOUT,
                "gateway-timeout",
                "Gateway Timeout",
                msg,
            ),
            AppError::Internal(internal_detail) => {
                tracing::error!(error = %internal_detail, "Erreur interne API SunuStock");
                Self::simple(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal-error",
                    "Internal Server Error",
                    "Une erreur interne inattendue s'est produite.",
                )
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = serde_json::to_vec(&self.problem).unwrap_or_else(|_| {
            br#"{"type":"about:blank","title":"Internal Server Error","status":500,"detail":"serialization error"}"#.to_vec()
        });
        let mut response = (self.status, body).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(PROBLEM_JSON_CONTENT_TYPE),
        );
        if let Some(seconds) = self.retry_after_seconds
            && let Ok(val) = HeaderValue::from_str(&seconds.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, val);
        }
        response
    }
}
