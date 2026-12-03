//! Contrats DTO d'authentification et de gestion des utilisateurs.
//!
//! Invariant sécurité : aucune structure `*Response` ou `UserDto` ne contient de mot de passe
//! ni de hash.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Requête d'authentification (`POST /api/v1/auth/login`).
#[derive(Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LoginRequest {
    /// Adresse email du compte.
    #[cfg_attr(feature = "openapi", schema(example = "admin@sunustock.sn"))]
    pub email: String,
    /// Mot de passe en clair (jamais loggé ni retourné).
    #[cfg_attr(feature = "openapi", schema(example = "AdminSunuStock#2026"))]
    pub password: String,
}

impl std::fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginRequest")
            .field("email", &self.email)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Réponse contenant le couple de jetons JWT + refresh opaque.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuthTokensResponse {
    /// Jeton d'accès JWT (`HS256`, 15 min).
    pub access_token: String,
    /// Type d'en-tête (`Bearer`).
    #[cfg_attr(feature = "openapi", schema(example = "Bearer"))]
    pub token_type: String,
    /// Durée de validité de l'access token en secondes (`900`).
    #[cfg_attr(feature = "openapi", schema(example = 900))]
    pub expires_in: u64,
    /// Jeton de rafraîchissement opaque (également posé en cookie `HttpOnly`).
    pub refresh_token: String,
    /// Profil public de l'utilisateur connecté.
    pub user: UserDto,
}

/// Requête de rotation du refresh token (`POST /api/v1/auth/refresh`).
#[derive(Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RefreshRequest {
    /// Jeton de rafraîchissement opaque (optionnel si fourni via cookie `HttpOnly`).
    #[serde(default)]
    pub refresh_token: Option<String>,
}

/// Requête de déconnexion (`POST /api/v1/auth/logout`).
#[derive(Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LogoutRequest {
    /// Jeton de rafraîchissement opaque à révoquer (optionnel si fourni via cookie `HttpOnly`).
    #[serde(default)]
    pub refresh_token: Option<String>,
}

/// Requête de changement de son propre mot de passe (`POST /api/v1/auth/change-password`).
#[derive(Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ChangePasswordRequest {
    /// Mot de passe actuel.
    pub current_password: String,
    /// Nouveau mot de passe conforme à la politique (≥ 10 car., complexité).
    pub new_password: String,
}

impl std::fmt::Debug for ChangePasswordRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChangePasswordRequest")
            .field("current_password", &"[REDACTED]")
            .field("new_password", &"[REDACTED]")
            .finish()
    }
}

/// Vue publique sécurisée d'un utilisateur (zéro secret / hash).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UserDto {
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "Mamadou Diatta"))]
    pub full_name: String,
    #[cfg_attr(feature = "openapi", schema(example = "admin@sunustock.sn"))]
    pub email: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "+221771001001"))]
    pub phone: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "admin"))]
    pub role: String,
    pub is_active: bool,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Réponse de `GET /api/v1/auth/me`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MeResponse {
    pub user: UserDto,
    /// Permissions RBAC effectives du rôle courant.
    pub permissions: Vec<String>,
}

/// Liste d'utilisateurs (`GET /api/v1/users`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UserListResponse {
    pub items: Vec<UserDto>,
    pub total: usize,
}

/// Création d'un compte utilisateur par l'Administrateur (`POST /api/v1/users`).
#[derive(Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreateUserRequest {
    #[cfg_attr(feature = "openapi", schema(example = "Fatou Diallo"))]
    pub full_name: String,
    #[cfg_attr(feature = "openapi", schema(example = "fatou.vendeur@sunustock.sn"))]
    pub email: String,
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = "+221771009999"))]
    pub phone: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "VendeurZig#2026"))]
    pub password: String,
    #[cfg_attr(feature = "openapi", schema(example = "seller"))]
    pub role: String,
}

impl std::fmt::Debug for CreateUserRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreateUserRequest")
            .field("full_name", &self.full_name)
            .field("email", &self.email)
            .field("role", &self.role)
            .field("password", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

/// Modification du rôle d'un utilisateur (`PATCH /api/v1/users/{id}/role`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UpdateUserRoleRequest {
    #[cfg_attr(feature = "openapi", schema(example = "stock_manager"))]
    pub role: String,
}

/// Activation / désactivation d'un utilisateur (`PATCH /api/v1/users/{id}/status`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UpdateUserStatusRequest {
    pub is_active: bool,
}

/// Réinitialisation de mot de passe par l'Administrateur (`POST /api/v1/users/{id}/reset-password`).
#[derive(Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ResetPasswordRequest {
    #[cfg_attr(feature = "openapi", schema(example = "NouveauPass#2026"))]
    pub new_password: String,
}

impl std::fmt::Debug for ResetPasswordRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResetPasswordRequest")
            .field("new_password", &"[REDACTED]")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_formatting_redacts_all_passwords() {
        let login = LoginRequest {
            email: "a@sunustock.sn".to_owned(),
            password: "TopSecretPassword#99".to_owned(),
        };
        assert!(!format!("{login:?}").contains("TopSecretPassword"));

        let change = ChangePasswordRequest {
            current_password: "OldSecret#11".to_owned(),
            new_password: "NewSecret#22".to_owned(),
        };
        let change_dbg = format!("{change:?}");
        assert!(!change_dbg.contains("OldSecret"));
        assert!(!change_dbg.contains("NewSecret"));

        let create = CreateUserRequest {
            full_name: "Test".to_owned(),
            email: "t@sunustock.sn".to_owned(),
            phone: None,
            password: "CreateSecret#33".to_owned(),
            role: "seller".to_owned(),
        };
        assert!(!format!("{create:?}").contains("CreateSecret"));

        let reset = ResetPasswordRequest {
            new_password: "ResetSecret#44".to_owned(),
        };
        assert!(!format!("{reset:?}").contains("ResetSecret"));
    }
}
