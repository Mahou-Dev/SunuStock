//! Handlers HTTP Axum pour l'authentification (`/api/v1/auth/*`) et le CRUD `/api/v1/users`.

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    ApiJson, ApiPath, AuthUser, ClientContext, OptionalApiJson, PermUsersManage,
    REFRESH_COOKIE_NAME, RequirePermission, extract_bearer_token, extract_refresh_cookie,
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

/// En-tête HTTP anti-CSRF exigé sur `/api/v1/auth/refresh` et `/api/v1/auth/logout`.
pub const CSRF_HEADER_NAME: &str = "x-requested-with";

/// Valide la protection anti-CSRF sur les opérations basées sur le cookie `HttpOnly`
/// (`POST /api/v1/auth/refresh` et `POST /api/v1/auth/logout`).
///
/// 1. Exige un en-tête personnalisé `X-Requested-With` non vide (ASCII imprimable, `<= 64` car.).
/// 2. Si l'en-tête `Origin` est présent (tout appel navigateur cross- ou same-origin), vérifie
///    qu'il correspond à une origine configurée (`CORS_ALLOWED_ORIGINS`) ou à la même origine
///    que l'en-tête `Host` (en `https` obligatoire lorsque `secure_cookies == true`).
fn validate_auth_csrf(
    headers: &HeaderMap,
    allowed_origins: &[String],
    secure_cookies: bool,
) -> Result<(), ApiError> {
    let custom_header = headers
        .get(CSRF_HEADER_NAME)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_graphic()));

    if custom_header.is_none() {
        return Err(ApiError::forbidden_with_detail(
            "Protection anti-CSRF : en-tête X-Requested-With requis.",
        ));
    }

    let Some(origin_header) = headers.get(header::ORIGIN) else {
        return Ok(());
    };

    let Ok(origin_raw) = origin_header.to_str() else {
        return Err(ApiError::forbidden_with_detail(
            "Protection anti-CSRF : en-tête Origin invalide.",
        ));
    };

    let origin = origin_raw.trim().trim_end_matches('/');
    if origin.is_empty() || origin.eq_ignore_ascii_case("null") {
        return Err(ApiError::forbidden_with_detail(
            "Protection anti-CSRF : origine nulle ou vide refusée.",
        ));
    }

    let in_allowlist = allowed_origins
        .iter()
        .map(|entry| entry.trim().trim_end_matches('/'))
        .any(|allowed| !allowed.is_empty() && allowed.eq_ignore_ascii_case(origin));
    if in_allowlist {
        return Ok(());
    }

    if is_same_origin_host(origin, headers, secure_cookies) {
        return Ok(());
    }

    Err(ApiError::forbidden_with_detail(
        "Protection anti-CSRF : origine non autorisée.",
    ))
}

fn is_same_origin_host(origin: &str, headers: &HeaderMap, secure_cookies: bool) -> bool {
    let Some((scheme, authority)) = origin.split_once("://") else {
        return false;
    };
    let scheme_ok = if secure_cookies {
        scheme.eq_ignore_ascii_case("https")
    } else {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    };
    if !scheme_ok
        || authority.is_empty()
        || authority.contains(['/', '?', '#'])
        || authority.chars().any(char::is_whitespace)
    {
        return false;
    }

    headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .is_some_and(|host| authority.eq_ignore_ascii_case(host))
}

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
    tag = "Auth",
    summary = "Authentification utilisateur",
    description = "Authentifie un compte actif par email et mot de passe, émet un JWT d'accès \
                   et pose un refresh token en cookie `HttpOnly`. Route publique limitée par IP.",
    security(()),
    request_body(
        content = LoginRequest,
        example = json!({
            "email": "admin@exemple.sn",
            "password": "ChangeMe2026!Demo"
        })
    ),
    responses(
        (
            status = 200,
            description = "Authentification réussie",
            body = AuthTokensResponse,
            headers(
                ("Set-Cookie" = String, description = "Cookie HttpOnly `sunustock_refresh_token`"),
                ("Cache-Control" = String, description = "Directive `no-store`")
            )
        ),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Identifiants invalides (message uniforme)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Données JSON ou format email invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 423, description = "Compte temporairement verrouillé (5 échecs -> 15 min)", body = ProblemDetails, content_type = "application/problem+json"),
        (
            status = 429,
            description = "Limite de débit atteinte",
            body = ProblemDetails,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Délai minimal avant nouvelle tentative (secondes)"))
        )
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

/// Rotation du refresh token avec fenêtre de grâce concurrente (`POST /api/v1/auth/refresh`).
///
/// Lit le refresh token depuis le cookie `HttpOnly` `sunustock_refresh_token` ou le corps JSON.
#[utoipa::path(
    post,
    path = "/api/v1/auth/refresh",
    tag = "Auth",
    summary = "Renouvellement des jetons JWT",
    description = "Effectue une rotation du refresh token (cookie `HttpOnly` ou corps JSON) avec \
                   protection anti-CSRF (`X-Requested-With` obligatoire et contrôle `Origin`) et \
                   fenêtre de grâce concurrente configurable (`AUTH_REFRESH_GRACE_SECONDS`, 10 à 30 s). \
                   Route publique avec détection de réutilisation tardive révoquant toute la famille.",
    security(()),
    params(
        ("X-Requested-With" = String, Header, description = "En-tête anti-CSRF obligatoire (ex. `SunuStock`). Requis pour protéger les opérations basées sur le cookie `HttpOnly`.", example = "SunuStock")
    ),
    request_body(
        content = RefreshRequest,
        description = "Optionnel si le cookie HttpOnly `sunustock_refresh_token` est envoyé",
        example = json!({
            "refresh_token": "exemple-refresh-token-rotation-non-secret"
        })
    ),
    responses(
        (
            status = 200,
            description = "Nouveau couple de jetons émis après rotation",
            body = AuthTokensResponse,
            headers(
                ("Set-Cookie" = String, description = "Nouveau cookie HttpOnly `sunustock_refresh_token`"),
                ("Cache-Control" = String, description = "Directive `no-store`")
            )
        ),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Refresh token invalide, expiré ou réutilisé hors fenêtre de grâce (famille révoquée)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Protection anti-CSRF : en-tête X-Requested-With manquant ou Origin non autorisé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis si corps non vide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Données JSON invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 423, description = "Compte verrouillé", body = ProblemDetails, content_type = "application/problem+json"),
        (
            status = 429,
            description = "Limite de débit atteinte",
            body = ProblemDetails,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Délai minimal avant nouvelle tentative (secondes)"))
        )
    )
)]
pub async fn refresh_handler(
    State(state): State<AppState>,
    ClientContext(ctx): ClientContext,
    headers: HeaderMap,
    OptionalApiJson(payload): OptionalApiJson<RefreshRequest>,
) -> Result<Response, ApiError> {
    validate_auth_csrf(
        &headers,
        state.cors_allowed_origins(),
        state.secure_cookies(),
    )?;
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
    tag = "Auth",
    summary = "Déconnexion et révocation de session",
    description = "Révoque la famille de refresh tokens via jeton Bearer, cookie `HttpOnly` ou corps JSON \
                   avec protection anti-CSRF (`X-Requested-With` obligatoire et contrôle `Origin`), \
                   et supprime le cookie client.",
    security((), ("bearer_auth" = [])),
    params(
        ("X-Requested-With" = String, Header, description = "En-tête anti-CSRF obligatoire (ex. `SunuStock`). Requis pour protéger les opérations basées sur le cookie `HttpOnly`.", example = "SunuStock")
    ),
    request_body(
        content = LogoutRequest,
        description = "Refresh token à révoquer (optionnel si cookie ou Bearer)",
        example = json!({
            "refresh_token": "exemple-refresh-token-revocation-non-secret"
        })
    ),
    responses(
        (
            status = 204,
            description = "Session révoquée",
            headers(
                ("Set-Cookie" = String, description = "Effacement du cookie `sunustock_refresh_token` (`Max-Age=0`)"),
                ("Cache-Control" = String, description = "Directive `no-store`")
            )
        ),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Aucun jeton valide fourni", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Protection anti-CSRF : en-tête X-Requested-With manquant ou Origin non autorisé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis si corps non vide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Données JSON invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (
            status = 429,
            description = "Limite de débit atteinte",
            body = ProblemDetails,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Délai minimal avant nouvelle tentative (secondes)"))
        )
    )
)]
pub async fn logout_handler(
    State(state): State<AppState>,
    ClientContext(ctx): ClientContext,
    parts: Parts,
    OptionalApiJson(payload): OptionalApiJson<LogoutRequest>,
) -> Result<Response, ApiError> {
    validate_auth_csrf(
        &parts.headers,
        state.cors_allowed_origins(),
        state.secure_cookies(),
    )?;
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
    tag = "Auth",
    summary = "Profil et permissions connectées",
    description = "Retourne l'identité, le rôle, les dépôts affectés (`user_warehouses`) et les permissions effectives de l'utilisateur authentifié.",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Profil et permissions effectives", body = MeResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (
            status = 429,
            description = "Limite de débit atteinte",
            body = ProblemDetails,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Délai minimal avant nouvelle tentative (secondes)"))
        )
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
    tag = "Auth",
    summary = "Changement du mot de passe personnel",
    description = "Vérifie le mot de passe actuel, applique la politique de complexité (`Argon2id`) et révoque toutes les sessions actives.",
    security(("bearer_auth" = [])),
    request_body = ChangePasswordRequest,
    responses(
        (
            status = 204,
            description = "Mot de passe modifié et sessions révoquées",
            headers(
                ("Set-Cookie" = String, description = "Effacement du cookie `sunustock_refresh_token`"),
                ("Cache-Control" = String, description = "Directive `no-store`")
            )
        ),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Mot de passe actuel erroné ou jeton invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Nouveau mot de passe non conforme à la politique", body = ProblemDetails, content_type = "application/problem+json"),
        (
            status = 429,
            description = "Limite de débit atteinte",
            body = ProblemDetails,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Délai minimal avant nouvelle tentative (secondes)"))
        )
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
    tag = "Administration",
    summary = "Liste des comptes utilisateurs",
    description = "Retourne l'annuaire des comptes internes et leurs affectations dépôts. Exige `users.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Liste des comptes utilisateurs", body = UserListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json")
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
    tag = "Administration",
    summary = "Création d'un compte utilisateur",
    description = "Crée un compte avec rôle RBAC (`admin`, `stock_manager`, `seller`) et dépôts affectés, avec journalisation dans `audit_log`. Exige `users.manage`.",
    security(("bearer_auth" = [])),
    request_body = CreateUserRequest,
    responses(
        (status = 201, description = "Utilisateur créé", body = UserDto),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Email déjà utilisé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Erreur de validation", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn create_user_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermUsersManage>,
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
    tag = "Administration",
    summary = "Fiche détaillée d'un utilisateur",
    description = "Consulte un compte utilisateur par son identifiant UUID. Exige `users.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'utilisateur")),
    responses(
        (status = 200, description = "Fiche utilisateur", body = UserDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Utilisateur introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_user_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermUsersManage>,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<UserDto>, ApiError> {
    let user = state.auth().get_user(&actor, UserId::from_uuid(id)).await?;
    Ok(Json(user))
}

/// Modifie le rôle d'un utilisateur (`PATCH /api/v1/users/{id}/role` — Admin).
#[utoipa::path(
    patch,
    path = "/api/v1/users/{id}/role",
    tag = "Administration",
    summary = "Modification du rôle RBAC",
    description = "Met à jour le rôle d'un utilisateur et écrit l'événement dans `audit_log`. Protège le dernier Administrateur actif. Exige `users.manage`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'utilisateur")),
    request_body = UpdateUserRoleRequest,
    responses(
        (status = 200, description = "Rôle mis à jour", body = UserDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Utilisateur introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Impossible de rétrograder le dernier Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Rôle invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn update_user_role_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermUsersManage>,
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
    tag = "Administration",
    summary = "Activation ou désactivation d'un compte",
    description = "Active ou désactive un compte et révoque ses sessions à la désactivation. Exige `users.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'utilisateur")),
    request_body = UpdateUserStatusRequest,
    responses(
        (status = 200, description = "Statut mis à jour", body = UserDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Utilisateur introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Impossible de désactiver le dernier Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Données JSON invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn update_user_status_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermUsersManage>,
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
    tag = "Administration",
    summary = "Réinitialisation du mot de passe d'un compte",
    description = "Définit un nouveau mot de passe conforme à la politique (`Argon2id`) et révoque toutes les sessions de l'utilisateur. Exige `users.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de l'utilisateur")),
    request_body = ResetPasswordRequest,
    responses(
        (status = 204, description = "Mot de passe réinitialisé et sessions révoquées"),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Utilisateur introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Mot de passe non conforme à la politique", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn reset_user_password_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermUsersManage>,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_cookie_attributes_respect_secure_flag() {
        let dev = build_refresh_cookie("tok_123", 604_800, false);
        let dev_str = dev.as_ref().and_then(|v| v.to_str().ok()).unwrap_or("");
        assert_eq!(
            dev_str,
            "sunustock_refresh_token=tok_123; HttpOnly; SameSite=Strict; Path=/api/v1/auth; Max-Age=604800"
        );

        let prod = build_refresh_cookie("tok_123", 604_800, true);
        let prod_str = prod.as_ref().and_then(|v| v.to_str().ok()).unwrap_or("");
        assert_eq!(
            prod_str,
            "sunustock_refresh_token=tok_123; HttpOnly; SameSite=Strict; Path=/api/v1/auth; Max-Age=604800; Secure"
        );
    }

    #[test]
    fn csrf_guard_requires_custom_header_and_validates_origin() {
        let allowed = vec!["http://localhost:8081".to_owned()];

        // 1. En-tête manquant ou blanc -> 403
        let empty = HeaderMap::new();
        assert!(validate_auth_csrf(&empty, &allowed, false).is_err());

        let mut blank_hdr = HeaderMap::new();
        if let Ok(v) = HeaderValue::from_str("   ") {
            blank_hdr.insert(CSRF_HEADER_NAME, v);
        }
        assert!(validate_auth_csrf(&blank_hdr, &allowed, false).is_err());

        // 2. En-tête valide sans Origin (client API / CLI) -> OK
        let mut cli = HeaderMap::new();
        cli.insert(CSRF_HEADER_NAME, HeaderValue::from_static("SunuStock"));
        assert!(validate_auth_csrf(&cli, &allowed, false).is_ok());

        // 3. Origine autorisée -> OK
        let mut allowed_orig = cli.clone();
        allowed_orig.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://localhost:8081/"),
        );
        assert!(validate_auth_csrf(&allowed_orig, &allowed, false).is_ok());

        // 4. Même origine que Host (dev http et prod https) -> OK ; prod http refusé
        let mut same_http = cli.clone();
        same_http.insert(header::HOST, HeaderValue::from_static("localhost:3000"));
        same_http.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://localhost:3000"),
        );
        assert!(validate_auth_csrf(&same_http, &allowed, false).is_ok());
        assert!(validate_auth_csrf(&same_http, &allowed, true).is_err());

        let mut same_https = cli.clone();
        same_https.insert(header::HOST, HeaderValue::from_static("app.exemple.sn"));
        same_https.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://app.exemple.sn"),
        );
        assert!(validate_auth_csrf(&same_https, &allowed, true).is_ok());

        // 5. Origine malveillante ou nulle -> 403
        let mut evil = cli.clone();
        evil.insert(header::HOST, HeaderValue::from_static("app.exemple.sn"));
        evil.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        assert!(validate_auth_csrf(&evil, &allowed, false).is_err());

        let mut null_orig = cli;
        null_orig.insert(header::ORIGIN, HeaderValue::from_static("null"));
        assert!(validate_auth_csrf(&null_orig, &allowed, false).is_err());
    }
}
