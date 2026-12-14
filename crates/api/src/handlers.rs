//! Handlers HTTP Axum pour l'authentification (`/api/v1/auth/*`) et le CRUD `/api/v1/users`.

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    AdminOnly, ApiJson, ApiPath, AuthUser, ClientContext, OptionalApiJson, PermUsersManage,
    REFRESH_COOKIE_NAME, RequirePermission, RequireRole, extract_bearer_token,
    extract_refresh_cookie,
};
use axum::Json;
use axum::extract::State;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sunustock_domain::UserId;
use sunustock_shared::{
    AuthTokensResponse, ChangePasswordRequest, CreateUserRequest, LoginRequest, LogoutRequest,
    MeResponse, ProblemDetails, RefreshRequest, ResetPasswordRequest, UpdateUserRoleRequest,
    UpdateUserStatusRequest, UserDto, UserListResponse,
};
use uuid::Uuid;

fn build_refresh_cookie(token: &str, max_age_seconds: u64, secure: bool) -> Option<HeaderValue> {
    let secure_attr = if secure { "; Secure" } else { "" };
    let value = format!(
        "{REFRESH_COOKIE_NAME}={token}; HttpOnly; SameSite=Strict; Path=/api/v1/auth; Max-Age={max_age_seconds}{secure_attr}"
    );
    HeaderValue::from_str(&value).ok()
}

fn build_clear_refresh_cookie(secure: bool) -> Option<HeaderValue> {
    build_refresh_cookie("", 0, secure)
}

fn attach_auth_headers(mut response: Response, refresh_cookie: Option<HeaderValue>) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
        .headers_mut()
        .insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    if let Some(cookie) = refresh_cookie {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    response
}

/// Authentification email + mot de passe (`POST /api/v1/auth/login`).
#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    tag = "auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Authentification réussie", body = AuthTokensResponse),
        (status = 401, description = "Identifiants invalides (message uniforme)", body = ProblemDetails),
        (status = 423, description = "Compte temporairement verrouillé (5 échecs -> 15 min)", body = ProblemDetails),
        (status = 429, description = "Limite de débit atteinte", body = ProblemDetails)
    )
)]
pub async fn login_handler(
    State(state): State<AppState>,
    ClientContext(ctx): ClientContext,
    ApiJson(payload): ApiJson<LoginRequest>,
) -> Result<Response, ApiError> {
    let tokens = state
        .auth()
        .login(&payload.email, &payload.password, &ctx)
        .await?;
    let cookie = build_refresh_cookie(
        &tokens.refresh_token,
        state.refresh_ttl_seconds(),
        state.secure_cookies(),
    );
    Ok(attach_auth_headers(
        (StatusCode::OK, Json(tokens)).into_response(),
        cookie,
    ))
}

/// Rotation stricte du refresh token (`POST /api/v1/auth/refresh`).
///
/// Lit le refresh token depuis le cookie `HttpOnly` `sunustock_refresh_token` ou le corps JSON.
#[utoipa::path(
    post,
    path = "/api/v1/auth/refresh",
    tag = "auth",
    request_body(content = RefreshRequest, description = "Optionnel si le cookie HttpOnly est envoyé"),
    responses(
        (status = 200, description = "Nouveau couple de jetons émis après rotation", body = AuthTokensResponse),
        (status = 401, description = "Refresh token invalide, expiré ou réutilisé (famille révoquée)", body = ProblemDetails),
        (status = 423, description = "Compte verrouillé", body = ProblemDetails),
        (status = 429, description = "Limite de débit atteinte", body = ProblemDetails)
    )
)]
pub async fn refresh_handler(
    State(state): State<AppState>,
    ClientContext(ctx): ClientContext,
    headers: HeaderMap,
    OptionalApiJson(payload): OptionalApiJson<RefreshRequest>,
) -> Result<Response, ApiError> {
    let cookie_token = extract_refresh_cookie_from_headers(&headers);
    let body_token = payload.and_then(|req| req.refresh_token);
    let raw_token = cookie_token
        .or(body_token)
        .ok_or_else(|| ApiError::unauthorized("Refresh token manquant."))?;

    let tokens = state.auth().refresh(&raw_token, &ctx).await?;
    let cookie = build_refresh_cookie(
        &tokens.refresh_token,
        state.refresh_ttl_seconds(),
        state.secure_cookies(),
    );
    Ok(attach_auth_headers(
        (StatusCode::OK, Json(tokens)).into_response(),
        cookie,
    ))
}

/// Déconnexion et révocation de la famille de refresh tokens (`POST /api/v1/auth/logout`).
#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    tag = "auth",
    security((), ("bearer_auth" = [])),
    request_body(content = LogoutRequest, description = "Refresh token à révoquer (optionnel si cookie ou Bearer)"),
    responses(
        (status = 204, description = "Session révoquée"),
        (status = 401, description = "Aucun jeton valide fourni", body = ProblemDetails),
        (status = 429, description = "Limite de débit atteinte", body = ProblemDetails)
    )
)]
pub async fn logout_handler(
    State(state): State<AppState>,
    ClientContext(ctx): ClientContext,
    parts: Parts,
    OptionalApiJson(payload): OptionalApiJson<LogoutRequest>,
) -> Result<Response, ApiError> {
    let cookie_token = extract_refresh_cookie(&parts);
    let body_token = payload.and_then(|req| req.refresh_token);
    let raw_refresh = cookie_token.or(body_token);

    let actor_id = if let Some(bearer) = extract_bearer_token(&parts) {
        state
            .auth()
            .authenticate_bearer(bearer)
            .await
            .ok()
            .map(|p| p.user_id)
    } else {
        None
    };

    state
        .auth()
        .logout(actor_id, raw_refresh.as_deref(), &ctx)
        .await?;

    let clear_cookie = build_clear_refresh_cookie(state.secure_cookies());
    Ok(attach_auth_headers(
        StatusCode::NO_CONTENT.into_response(),
        clear_cookie,
    ))
}

/// Retourne l'utilisateur authentifié et ses permissions RBAC (`GET /api/v1/auth/me`).
#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    tag = "auth",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Profil et permissions effectives", body = MeResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails)
    )
)]
pub async fn me_handler(
    State(state): State<AppState>,
    AuthUser(principal): AuthUser,
) -> Result<Json<MeResponse>, ApiError> {
    let me = state.auth().me(principal.user_id).await?;
    Ok(Json(me))
}

/// Change le mot de passe du compte connecté et révoque ses sessions (`POST /api/v1/auth/change-password`).
#[utoipa::path(
    post,
    path = "/api/v1/auth/change-password",
    tag = "auth",
    security(("bearer_auth" = [])),
    request_body = ChangePasswordRequest,
    responses(
        (status = 204, description = "Mot de passe modifié et sessions révoquées"),
        (status = 401, description = "Mot de passe actuel erroné ou jeton invalide", body = ProblemDetails),
        (status = 422, description = "Nouveau mot de passe non conforme à la politique", body = ProblemDetails)
    )
)]
pub async fn change_password_handler(
    State(state): State<AppState>,
    AuthUser(principal): AuthUser,
    ClientContext(ctx): ClientContext,
    ApiJson(payload): ApiJson<ChangePasswordRequest>,
) -> Result<Response, ApiError> {
    state
        .auth()
        .change_password(
            principal.user_id,
            &payload.current_password,
            &payload.new_password,
            &ctx,
        )
        .await?;
    let clear_cookie = build_clear_refresh_cookie(state.secure_cookies());
    Ok(attach_auth_headers(
        StatusCode::NO_CONTENT.into_response(),
        clear_cookie,
    ))
}

// =============================================================================
// CRUD /api/v1/users — Strictement réservé au rôle Administrateur
// =============================================================================

/// Liste tous les utilisateurs (`GET /api/v1/users` — Admin).
#[utoipa::path(
    get,
    path = "/api/v1/users",
    tag = "users",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Liste des comptes utilisateurs", body = UserListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails)
    )
)]
pub async fn list_users_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermUsersManage>,
) -> Result<Json<UserListResponse>, ApiError> {
    let list = state.auth().list_users(&actor).await?;
    Ok(Json(list))
}

/// Crée un compte utilisateur (`POST /api/v1/users` — Admin).
#[utoipa::path(
    post,
    path = "/api/v1/users",
    tag = "users",
    security(("bearer_auth" = [])),
    request_body = CreateUserRequest,
    responses(
        (status = 201, description = "Utilisateur créé", body = UserDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails),
        (status = 409, description = "Email déjà utilisé", body = ProblemDetails),
        (status = 422, description = "Erreur de validation", body = ProblemDetails)
    )
)]
pub async fn create_user_handler(
    State(state): State<AppState>,
    RequireRole(actor, _): RequireRole<AdminOnly>,
    ClientContext(ctx): ClientContext,
    ApiJson(payload): ApiJson<CreateUserRequest>,
) -> Result<(StatusCode, Json<UserDto>), ApiError> {
    let user = state.auth().create_user(&actor, &payload, &ctx).await?;
    Ok((StatusCode::CREATED, Json(user)))
}

/// Récupère un utilisateur par identifiant (`GET /api/v1/users/{id}` — Admin).
#[utoipa::path(
    get,
    path = "/api/v1/users/{id}",
    tag = "users",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'utilisateur")),
    responses(
        (status = 200, description = "Fiche utilisateur", body = UserDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails),
        (status = 404, description = "Utilisateur introuvable", body = ProblemDetails)
    )
)]
pub async fn get_user_handler(
    State(state): State<AppState>,
    RequireRole(actor, _): RequireRole<AdminOnly>,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<UserDto>, ApiError> {
    let user = state.auth().get_user(&actor, UserId::from_uuid(id)).await?;
    Ok(Json(user))
}

/// Modifie le rôle d'un utilisateur (`PATCH /api/v1/users/{id}/role` — Admin).
#[utoipa::path(
    patch,
    path = "/api/v1/users/{id}/role",
    tag = "users",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'utilisateur")),
    request_body = UpdateUserRoleRequest,
    responses(
        (status = 200, description = "Rôle mis à jour", body = UserDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails),
        (status = 404, description = "Utilisateur introuvable", body = ProblemDetails),
        (status = 409, description = "Impossible de rétrograder le dernier Administrateur", body = ProblemDetails),
        (status = 422, description = "Rôle invalide", body = ProblemDetails)
    )
)]
pub async fn update_user_role_handler(
    State(state): State<AppState>,
    RequireRole(actor, _): RequireRole<AdminOnly>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<UpdateUserRoleRequest>,
) -> Result<Json<UserDto>, ApiError> {
    let user = state
        .auth()
        .update_user_role(&actor, UserId::from_uuid(id), &payload.role, &ctx)
        .await?;
    Ok(Json(user))
}

/// Active ou désactive un compte utilisateur (`PATCH /api/v1/users/{id}/status` — Admin).
#[utoipa::path(
    patch,
    path = "/api/v1/users/{id}/status",
    tag = "users",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'utilisateur")),
    request_body = UpdateUserStatusRequest,
    responses(
        (status = 200, description = "Statut mis à jour", body = UserDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails),
        (status = 404, description = "Utilisateur introuvable", body = ProblemDetails),
        (status = 409, description = "Impossible de désactiver le dernier Administrateur", body = ProblemDetails)
    )
)]
pub async fn update_user_status_handler(
    State(state): State<AppState>,
    RequireRole(actor, _): RequireRole<AdminOnly>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<UpdateUserStatusRequest>,
) -> Result<Json<UserDto>, ApiError> {
    let user = state
        .auth()
        .set_user_active(&actor, UserId::from_uuid(id), payload.is_active, &ctx)
        .await?;
    Ok(Json(user))
}

/// Réinitialise le mot de passe d'un utilisateur (`POST /api/v1/users/{id}/reset-password` — Admin).
#[utoipa::path(
    post,
    path = "/api/v1/users/{id}/reset-password",
    tag = "users",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'utilisateur")),
    request_body = ResetPasswordRequest,
    responses(
        (status = 204, description = "Mot de passe réinitialisé et sessions révoquées"),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails),
        (status = 404, description = "Utilisateur introuvable", body = ProblemDetails),
        (status = 422, description = "Mot de passe non conforme à la politique", body = ProblemDetails)
    )
)]
pub async fn reset_user_password_handler(
    State(state): State<AppState>,
    RequireRole(actor, _): RequireRole<AdminOnly>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<ResetPasswordRequest>,
) -> Result<StatusCode, ApiError> {
    state
        .auth()
        .reset_user_password(&actor, UserId::from_uuid(id), &payload.new_password, &ctx)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn extract_refresh_cookie_from_headers(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        let Some((name, value)) = pair.trim().split_once('=') else {
            continue;
        };
        if name.trim() == REFRESH_COOKIE_NAME && !value.trim().is_empty() {
            return Some(value.trim().to_owned());
        }
    }
    None
}
