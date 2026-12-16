//! État de session en mémoire RAM uniquement (aucune persistance dans `localStorage`/`sessionStorage`).

use serde::{Deserialize, Serialize};
use sunustock_shared::UserDto;

/// Jeton d'accès JWT conservé strictement en mémoire (masqué dans `Debug`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessToken(String);

impl AccessToken {
    /// Enveloppe un jeton JWT reçu de l'API.
    #[must_use]
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    /// Expose le jeton brut uniquement pour l'en-tête `Authorization: Bearer ...`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccessToken([REDACTED])")
    }
}

/// Instantané en RAM d'une session active (le refresh token reste exclusivement dans le cookie `HttpOnly`).
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSnapshot {
    pub access_token: AccessToken,
    pub expires_at_ms: f64,
    pub received_at_ms: f64,
    pub user: UserDto,
}

/// État réactif global de la session utilisateur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    /// Renouvellement silencieux initial en cours au chargement de la page.
    Bootstrapping,
    /// Session active authentifiée (avec utilisateur public `UserDto`, sans secret).
    Authenticated(UserDto),
    /// Aucune session active (avec motif éventuel en français).
    Unauthenticated(Option<String>),
}

impl SessionState {
    /// Libellé machine stable utilisé sur `data-session-state` pour les tests et sélecteurs CSS.
    #[must_use]
    pub const fn as_data_attr(&self) -> &'static str {
        match self {
            Self::Bootstrapping => "bootstrapping",
            Self::Authenticated(_) => "authenticated",
            Self::Unauthenticated(_) => "unauthenticated",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_token_debug_is_redacted() {
        let token = AccessToken::new("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.secret");
        let dbg = format!("{token:?}");
        assert!(!dbg.contains("eyJhbGci"));
        assert!(dbg.contains("[REDACTED]"));
    }
}
