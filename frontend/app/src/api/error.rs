//! Mapping strict des réponses RFC 7807 (`application/problem+json`) en erreurs métier françaises.

use sunustock_shared::{FieldValidationError, ProblemDetails};
use thiserror::Error;

/// Erreur typée exposée par le client HTTP `ApiClient`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApiClientError {
    /// Rejet 403 émis par le contrôle anti-CSRF (`X-Requested-With` ou `Origin`).
    #[error("Contrôle de sécurité anti-CSRF refusé : {0}")]
    CsrfRejected(String),

    /// Session absente, expirée ou jeton rejeté (`401`).
    #[error("Authentification requise : {0}")]
    Unauthorized(String),

    /// Permission RBAC insuffisante (`403` hors CSRF).
    #[error("Accès refusé : {0}")]
    Forbidden(String),

    /// Compte temporairement verrouillé après échecs répétés (`423`).
    #[error("Compte verrouillé : {0}")]
    AccountLocked(String),

    /// Erreur de requête ou de validation métier (`400` / `422`).
    #[error("Données invalides : {detail}")]
    Validation {
        detail: String,
        fields: Vec<FieldValidationError>,
    },

    /// Ressource introuvable (`404`).
    #[error("Ressource introuvable : {0}")]
    NotFound(String),

    /// Conflit d'état ou de version optimiste (`409`).
    #[error("Conflit : {0}")]
    Conflict(String),

    /// Corps trop volumineux (`413`).
    #[error("Requête trop volumineuse : {0}")]
    PayloadTooLarge(String),

    /// Format `Content-Type` refusé (`415`).
    #[error("Format de requête non supporté : {0}")]
    UnsupportedMediaType(String),

    /// Trop de requêtes (`429`).
    #[error("Trop de tentatives : {detail}")]
    RateLimited {
        detail: String,
        retry_after_seconds: Option<u64>,
    },

    /// Service temporairement surchargé ou indisponible (`502` / `503` / `504`).
    #[error("Service temporairement indisponible : {detail}")]
    ServiceUnavailable {
        detail: String,
        retry_after_seconds: Option<u64>,
    },

    /// Erreur interne serveur (`5xx`).
    #[error("Erreur serveur ({status}) : {detail}")]
    ServerError { status: u16, detail: String },

    /// Autre statut HTTP inattendu.
    #[error("Réponse inattendue ({status}) : {detail}")]
    UnexpectedStatus { status: u16, detail: String },

    /// Requête annulée via `AbortSignal` (navigation ou saisie suivante).
    #[error("Requête annulée.")]
    Aborted,

    /// Erreur réseau ou navigateur (`fetch`).
    #[error("Connexion au serveur impossible : {0}")]
    Network(String),

    /// Réponse JSON invalide ou incompatible avec le contrat `sunustock-shared`.
    #[error("Réponse serveur illisible : {0}")]
    Deserialization(String),
}

impl ApiClientError {
    /// Retourne un message français clair et actionnable pour l'utilisateur.
    #[must_use]
    pub fn user_message(&self) -> String {
        match self {
            Self::CsrfRejected(_) => {
                "Vérification de sécurité refusée (protection anti-CSRF). Rechargez la page puis reconnectez-vous.".to_owned()
            }
            Self::Unauthorized(detail) => {
                if detail.is_empty() {
                    "Votre session a expiré. Veuillez vous reconnecter.".to_owned()
                } else {
                    detail.clone()
                }
            }
            Self::Forbidden(detail) => {
                if detail.is_empty() {
                    "Vous n'avez pas l'autorisation d'effectuer cette action.".to_owned()
                } else {
                    detail.clone()
                }
            }
            Self::AccountLocked(detail) => format!(
                "{detail} Patientez 15 minutes ou contactez l'administrateur."
            ),
            Self::Validation { detail, fields } => {
                if let Some(first) = fields.first() {
                    format!("{detail} ({}: {})", first.field, first.message)
                } else {
                    detail.clone()
                }
            }
            Self::NotFound(detail)
            | Self::Conflict(detail)
            | Self::PayloadTooLarge(detail)
            | Self::UnsupportedMediaType(detail) => detail.clone(),
            Self::RateLimited {
                detail,
                retry_after_seconds,
            } => match retry_after_seconds {
                Some(sec) => format!("{detail} Réessayez dans {sec} s."),
                None => format!("{detail} Veuillez patienter avant de réessayer."),
            },
            Self::ServiceUnavailable {
                detail,
                retry_after_seconds,
            } => match retry_after_seconds {
                Some(sec) => format!("{detail} Réessayez dans {sec} s."),
                None => detail.clone(),
            },
            Self::ServerError { .. } => {
                "Une erreur interne est survenue sur le serveur. Veuillez réessayer.".to_owned()
            }
            Self::UnexpectedStatus { status, detail } => {
                format!("Réponse inattendue du serveur ({status}) : {detail}")
            }
            Self::Aborted => "Requête annulée.".to_owned(),
            Self::Network(_) => {
                "Impossible de joindre le serveur SunuStock. Vérifiez votre connexion.".to_owned()
            }
            Self::Deserialization(_) => {
                "Réponse serveur incompatible avec l'application. Rechargez la page.".to_owned()
            }
        }
    }
}

/// Indique si une réponse RFC 7807 `403` provient du garde anti-CSRF de l'API.
#[must_use]
pub fn is_csrf_problem(problem: &ProblemDetails) -> bool {
    let ptype = problem.problem_type.to_ascii_lowercase();
    let detail = problem.detail.to_ascii_lowercase();
    ptype.contains("csrf")
        || detail.contains("anti-csrf")
        || detail.contains("x-requested-with")
        || detail.contains("en-tête origin")
        || detail.contains("origine non autoris")
        || detail.contains("origine nulle")
}

/// Convertit un statut HTTP non-2xx et un éventuel corps RFC 7807 en `ApiClientError`.
#[must_use]
pub fn map_problem_details(
    status: u16,
    problem: Option<ProblemDetails>,
    fallback_text: &str,
    retry_after_seconds: Option<u64>,
) -> ApiClientError {
    let default_detail = |default: &str| -> String {
        if let Some(ref p) = problem
            && !p.detail.trim().is_empty()
        {
            return p.detail.trim().to_owned();
        }
        let trimmed = fallback_text.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
        default.to_owned()
    };

    match status {
        400 => ApiClientError::Validation {
            detail: default_detail("Requête mal formée."),
            fields: problem.map_or_default(|p| p.errors),
        },
        401 => ApiClientError::Unauthorized(default_detail(
            "Jeton d'authentification manquant, invalide ou expiré.",
        )),
        403 => {
            if let Some(ref p) = problem
                && is_csrf_problem(p)
            {
                return ApiClientError::CsrfRejected(default_detail(
                    "Protection anti-CSRF : en-tête ou origine refusé.",
                ));
            }
            if fallback_text.to_ascii_lowercase().contains("anti-csrf") {
                return ApiClientError::CsrfRejected(default_detail(
                    "Protection anti-CSRF : en-tête ou origine refusé.",
                ));
            }
            ApiClientError::Forbidden(default_detail(
                "Droits insuffisants pour accéder à cette ressource.",
            ))
        }
        404 => ApiClientError::NotFound(default_detail("Ressource introuvable.")),
        409 => ApiClientError::Conflict(default_detail(
            "Conflit d'état ou modification concurrente détectée.",
        )),
        413 => ApiClientError::PayloadTooLarge(default_detail(
            "Le contenu envoyé dépasse la taille maximale autorisée.",
        )),
        415 => ApiClientError::UnsupportedMediaType(default_detail(
            "Type de contenu non pris en charge par le serveur.",
        )),
        422 => {
            let detail = default_detail("Certains champs saisis sont invalides.");
            let fields = problem.map_or_default(|p| p.errors);
            ApiClientError::Validation { detail, fields }
        }
        423 => ApiClientError::AccountLocked(default_detail(
            "Compte temporairement verrouillé après plusieurs tentatives infructueuses.",
        )),
        429 => ApiClientError::RateLimited {
            detail: default_detail("Trop de requêtes envoyées."),
            retry_after_seconds,
        },
        502..=504 => ApiClientError::ServiceUnavailable {
            detail: default_detail("Le serveur est momentanément surchargé ou indisponible."),
            retry_after_seconds,
        },
        500..=599 => ApiClientError::ServerError {
            status,
            detail: default_detail("Erreur interne du serveur."),
        },
        _ => ApiClientError::UnexpectedStatus {
            status,
            detail: default_detail("Erreur HTTP inattendue."),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_403_csrf_distinctly_from_rbac_forbidden() {
        let csrf_problem = ProblemDetails::new(
            "https://sunustock.sn/problems/forbidden",
            "Forbidden",
            403,
            "Protection anti-CSRF : en-tête X-Requested-With requis.",
        );
        let csrf_err = map_problem_details(403, Some(csrf_problem), "", None);
        assert!(matches!(csrf_err, ApiClientError::CsrfRejected(_)));
        assert!(csrf_err.user_message().contains("anti-CSRF"));

        let rbac_problem = ProblemDetails::new(
            "https://sunustock.sn/problems/forbidden",
            "Forbidden",
            403,
            "Droits insuffisants pour accéder à cette ressource.",
        );
        let rbac_err = map_problem_details(403, Some(rbac_problem), "", None);
        assert!(matches!(rbac_err, ApiClientError::Forbidden(_)));
        assert!(!rbac_err.user_message().contains("anti-CSRF"));
    }

    #[test]
    fn maps_422_fields_423_lockout_and_429_retry_after() {
        let p422 = ProblemDetails::new(
            "https://sunustock.sn/problems/validation",
            "Unprocessable Entity",
            422,
            "Validation échouée.",
        )
        .with_errors(vec![FieldValidationError {
            field: "email".to_owned(),
            message: "Format d'email invalide.".to_owned(),
        }]);
        let err422 = map_problem_details(422, Some(p422), "", None);
        assert!(
            err422
                .user_message()
                .contains("email: Format d'email invalide.")
        );

        let p423 = ProblemDetails::new(
            "https://sunustock.sn/problems/locked",
            "Locked",
            423,
            "Compte temporairement verrouillé.",
        );
        let err423 = map_problem_details(423, Some(p423), "", None);
        assert!(matches!(err423, ApiClientError::AccountLocked(_)));
        assert!(err423.user_message().contains("15 minutes"));

        let err429 = map_problem_details(429, None, "Trop de tentatives.", Some(45));
        assert!(matches!(
            err429,
            ApiClientError::RateLimited {
                retry_after_seconds: Some(45),
                ..
            }
        ));
        assert!(err429.user_message().contains("45 s"));
    }
}
