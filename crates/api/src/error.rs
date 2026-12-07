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
        Self::boxed(
            StatusCode::FORBIDDEN,
            ProblemDetails::new(
                "https://sunustock.sn/problems/forbidden",
                "Forbidden",
                StatusCode::FORBIDDEN.as_u16(),
                "Droits insuffisants pour accéder à cette ressource.",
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

    /// Crée une erreur `429 Too Many Requests`.
    #[must_use]
    pub fn too_many_requests() -> Self {
        Self::boxed(
            StatusCode::TOO_MANY_REQUESTS,
            ProblemDetails::new(
                "https://sunustock.sn/problems/rate-limit-exceeded",
                "Too Many Requests",
                StatusCode::TOO_MANY_REQUESTS.as_u16(),
                "Trop de tentatives depuis cette adresse IP. Veuillez réessayer ultérieurement.",
            ),
        )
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
            AppError::AccountLocked { locked_until } => Self::boxed(
                StatusCode::LOCKED,
                ProblemDetails::new(
                    "https://sunustock.sn/problems/account-locked",
                    "Locked",
                    StatusCode::LOCKED.as_u16(),
                    format!(
                        "Compte temporairement verrouillé suite à plusieurs tentatives échouées. Réessayez après {}.",
                        locked_until.to_rfc3339()
                    ),
                ),
            ),
            AppError::Forbidden => Self::forbidden(),
            AppError::NotFound { resource } => Self::boxed(
                StatusCode::NOT_FOUND,
                ProblemDetails::new(
                    "https://sunustock.sn/problems/not-found",
                    "Not Found",
                    StatusCode::NOT_FOUND.as_u16(),
                    format!("Ressource introuvable ({resource})."),
                ),
            ),
            AppError::Conflict(msg) => Self::boxed(
                StatusCode::CONFLICT,
                ProblemDetails::new(
                    "https://sunustock.sn/problems/conflict",
                    "Conflict",
                    StatusCode::CONFLICT.as_u16(),
                    msg,
                ),
            ),
            AppError::PayloadTooLarge(msg) => Self::boxed(
                StatusCode::PAYLOAD_TOO_LARGE,
                ProblemDetails::new(
                    "https://sunustock.sn/problems/payload-too-large",
                    "Payload Too Large",
                    StatusCode::PAYLOAD_TOO_LARGE.as_u16(),
                    msg,
                ),
            ),
            AppError::UnsupportedMediaType(msg) => Self::boxed(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                ProblemDetails::new(
                    "https://sunustock.sn/problems/unsupported-media-type",
                    "Unsupported Media Type",
                    StatusCode::UNSUPPORTED_MEDIA_TYPE.as_u16(),
                    msg,
                ),
            ),
            AppError::Validation { field, message } => Self::validation(field, message),
            AppError::ServiceOverloaded {
                retry_after_seconds,
            } => Self::service_overloaded(retry_after_seconds),
            AppError::Internal(internal_detail) => {
                tracing::error!(error = %internal_detail, "Erreur interne API SunuStock");
                Self::boxed(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ProblemDetails::new(
                        "https://sunustock.sn/problems/internal-error",
                        "Internal Server Error",
                        StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
                        "Une erreur interne inattendue s'est produite.",
                    ),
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
