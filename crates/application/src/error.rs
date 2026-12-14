//! Erreurs applicatives traduites en réponses RFC 7807 par la couche API.

use chrono::{DateTime, Utc};
use thiserror::Error;

/// Erreurs des cas d'usage `SunuStock`.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AppError {
    /// Identifiants invalides (401 uniforme, sans révéler si l'email existe).
    #[error("identifiants invalides")]
    InvalidCredentials,
    /// Jeton d'accès ou de rafraîchissement invalide, expiré ou révoqué (401).
    #[error("jeton invalide ou expiré")]
    InvalidToken,
    /// Authentification refusée avec motif neutre (ex. signature webhook HMAC invalide — 401).
    #[error("{0}")]
    Unauthorized(String),
    /// Requête mal formée (ex. JSON webhook invalide après signature valide — 400).
    #[error("{0}")]
    BadRequest(String),
    /// Compte verrouillé temporairement après trop d'échecs consécutifs (423).
    #[error("compte temporairement verrouillé jusqu'à {locked_until}")]
    AccountLocked {
        /// Date UTC de déverrouillage automatique.
        locked_until: DateTime<Utc>,
    },
    /// Droits insuffisants (403).
    #[error("accès refusé: droits insuffisants")]
    Forbidden,
    /// Ressource introuvable (404).
    #[error("{resource} introuvable")]
    NotFound {
        /// Type de ressource concernée.
        resource: &'static str,
    },
    /// Conflit métier (email déjà utilisé, dernier Admin, etc.) (409).
    #[error("{0}")]
    Conflict(String),
    /// Charge utile trop volumineuse (ex. photo > 2 Mo) (413).
    #[error("{0}")]
    PayloadTooLarge(String),
    /// Type de média non supporté (ex. fichier non image / faux JPEG) (415).
    #[error("{0}")]
    UnsupportedMediaType(String),
    /// Erreur de validation d'un champ d'entrée (422).
    #[error("validation échouée sur '{field}': {message}")]
    Validation {
        /// Nom du champ concerné.
        field: &'static str,
        /// Motif explicite.
        message: String,
    },
    /// Service temporairement saturé (ex. concurrence d'exports PDF/XLSX) (503).
    #[error(
        "service temporairement surchargé, veuillez réessayer dans {retry_after_seconds} secondes"
    )]
    ServiceOverloaded {
        /// Délai conseillé avant réessai (`Retry-After` en secondes).
        retry_after_seconds: u32,
    },
    /// Passerelle externe indisponible ou réponse invalide (502).
    #[error("passerelle externe indisponible: {0}")]
    BadGateway(String),
    /// Délai dépassé lors de l'appel à une passerelle externe (504).
    #[error("délai dépassé auprès de la passerelle externe: {0}")]
    GatewayTimeout(String),
    /// Erreur technique interne (500 — détail jamais exposé tel quel au client).
    #[error("erreur interne: {0}")]
    Internal(String),
}
