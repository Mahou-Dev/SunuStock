//! Client HTTP typé (`gloo-net`), annulation par `AbortSignal`, `Idempotency-Key`,
//! protection anti-CSRF `X-Requested-With` et rejeu unique sur `401`.

use crate::api::error::ApiClientError;
#[cfg(target_arch = "wasm32")]
use crate::api::error::map_problem_details;
use crate::api::idempotency::generate_idempotency_key;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
#[cfg(target_arch = "wasm32")]
use sunustock_shared::ProblemDetails;
use sunustock_shared::{
    AuthTokensResponse, HealthResponse, LoginRequest, MeResponse, WarehouseListResponse,
};

#[cfg(target_arch = "wasm32")]
use gloo_net::http::{Method, RequestBuilder};
#[cfg(target_arch = "wasm32")]
use web_sys::{AbortSignal, RequestCredentials};

/// En-tête anti-CSRF exigé par `crates/api/src/handlers.rs` sur `/auth/refresh` et `/auth/logout`.
pub const CSRF_HEADER_NAME: &str = "X-Requested-With";
/// Valeur fixe de l'en-tête anti-CSRF émise par le client officiel `SunuStock`.
pub const CSRF_HEADER_VALUE: &str = "SunuStock";
/// Nom de l'en-tête d'idempotence propagé en cas de rejeu.
pub const IDEMPOTENCY_HEADER_NAME: &str = "Idempotency-Key";

/// Type de signal d'annulation côté navigateur (`web_sys::AbortSignal`) ou substitut sur hôte.
#[cfg(target_arch = "wasm32")]
pub type CancelSignal = AbortSignal;
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Default)]
pub struct CancelSignal;

/// Pont abstrait vers le gestionnaire de session en mémoire (implémenté en A4).
pub trait AuthBridge {
    /// Retourne le jeton d'accès courant en RAM (`None` si déconnecté).
    fn current_access_token(&self) -> Option<String>;

    /// Tente un renouvellement unique via le cookie `HttpOnly` (coordonné inter-onglets),
    /// en excluant un éventuel jeton déjà rejeté en `401`.
    fn refresh_access_token(
        &self,
        rejected_token: Option<String>,
    ) -> Pin<Box<dyn Future<Output = Result<String, ApiClientError>> + '_>>;

    /// Notifie la perte de session définitive après échec de renouvellement ou second `401`.
    fn notify_unauthenticated(&self, reason: Option<String>);
}

/// Options par requête HTTP.
#[derive(Clone, Default)]
pub struct RequestOptions {
    /// Signal d'annulation (`AbortController::signal()`).
    pub abort_signal: Option<CancelSignal>,
    /// Clé d'idempotence explicite (sinon générée automatiquement pour les mutations idempotentes).
    pub idempotency_key: Option<String>,
    /// Ajoute le jeton Bearer en RAM et autorise un rejeu unique après refresh sur `401`.
    pub with_auth: bool,
}

impl RequestOptions {
    /// Options standard pour une route protégée authentifiée.
    #[must_use]
    pub fn authenticated() -> Self {
        Self {
            abort_signal: None,
            idempotency_key: None,
            with_auth: true,
        }
    }

    /// Options pour une route publique (sans Bearer ni rejeu automatique).
    #[must_use]
    pub fn public() -> Self {
        Self::default()
    }

    /// Attache un `AbortSignal` pour annuler la requête en vol.
    #[must_use]
    pub fn with_signal(mut self, signal: CancelSignal) -> Self {
        self.abort_signal = Some(signal);
        self
    }

    /// Génère ou conserve une `Idempotency-Key` stable entre tentative initiale et rejeu `401`.
    #[must_use]
    pub fn ensure_idempotency_key(mut self) -> Self {
        if self.idempotency_key.is_none() {
            self.idempotency_key = Some(generate_idempotency_key());
        }
        self
    }
}

/// Indique si le chemin cible un endpoint d'authentification (`/api/v1/auth/*` ou `/auth/*`).
#[must_use]
pub fn is_auth_path(path: &str) -> bool {
    let clean = path.split('?').next().unwrap_or(path);
    clean == "/api/v1/auth"
        || clean.starts_with("/api/v1/auth/")
        || clean == "/auth"
        || clean.starts_with("/auth/")
}

/// Règle pure du rejeu sur `401` (`Amendement 5`) :
/// jamais sur `/auth/*`, au maximum un seul rejeu, et uniquement si `with_auth == true`.
#[must_use]
pub fn should_attempt_refresh_on_401(path: &str, already_retried: bool, with_auth: bool) -> bool {
    with_auth && !already_retried && !is_auth_path(path)
}

/// Exécute une opération HTTP générique avec la politique stricte de rejeu `401`.
pub async fn execute_with_401_policy<T, Exec, Refresh>(
    path: &str,
    with_auth: bool,
    initial_token: Option<String>,
    mut exec: Exec,
    mut refresh: Refresh,
) -> Result<T, ApiClientError>
where
    Exec: FnMut(Option<String>) -> Pin<Box<dyn Future<Output = Result<T, ApiClientError>>>>,
    Refresh: FnMut() -> Pin<Box<dyn Future<Output = Result<String, ApiClientError>>>>,
{
    match exec(initial_token).await {
        Err(ApiClientError::Unauthorized(reason))
            if should_attempt_refresh_on_401(path, false, with_auth) =>
        {
            let Ok(fresh_token) = refresh().await else {
                return Err(ApiClientError::Unauthorized(reason));
            };
            exec(Some(fresh_token)).await
        }
        other => other,
    }
}

/// Client HTTP typé consommé par l'application WASM `SunuStock`.
#[derive(Clone, Default)]
pub struct ApiClient {
    base_prefix: &'static str,
    auth: Option<Rc<dyn AuthBridge>>,
}

impl ApiClient {
    /// Crée un client HTTP sur la même origine (proxy Trunk `/api/v1/` ou Axum `FRONTEND_DIST_DIR`).
    #[must_use]
    pub fn new(auth: Option<Rc<dyn AuthBridge>>) -> Self {
        Self {
            base_prefix: "/api/v1",
            auth,
        }
    }

    /// Crée un client sur préfixe personnalisé.
    #[must_use]
    pub fn with_base_prefix(base_prefix: &'static str, auth: Option<Rc<dyn AuthBridge>>) -> Self {
        Self { base_prefix, auth }
    }

    fn url(&self, route: &str) -> String {
        if route.starts_with('/') {
            if route == "/health" || route == "/ready" || route.starts_with("/api/") {
                return route.to_owned();
            }
            return format!("{}{}", self.base_prefix, route);
        }
        format!("{}/{}", self.base_prefix, route)
    }

    /// Vérifie la vivacité de l'API (`GET /health`).
    pub async fn health(
        &self,
        signal: Option<CancelSignal>,
    ) -> Result<HealthResponse, ApiClientError> {
        let mut opts = RequestOptions::public();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        self.get_json("/health", opts).await
    }

    /// Authentification email/mot de passe (`POST /api/v1/auth/login`).
    pub async fn login(&self, req: &LoginRequest) -> Result<AuthTokensResponse, ApiClientError> {
        self.post_json("/auth/login", req, RequestOptions::public())
            .await
    }

    /// Rotation du refresh token via cookie `HttpOnly` (`POST /api/v1/auth/refresh`).
    ///
    /// Note : envoie obligatoirement `X-Requested-With` et un corps `{}` JSON valide (`OptionalApiJson`).
    pub async fn refresh_session(&self) -> Result<AuthTokensResponse, ApiClientError> {
        let empty = sunustock_shared::RefreshRequest::default();
        self.post_json("/auth/refresh", &empty, RequestOptions::public())
            .await
    }

    /// Déconnexion et révocation du cookie `HttpOnly` (`POST /api/v1/auth/logout`).
    pub async fn logout_session(&self, bearer: Option<&str>) -> Result<(), ApiClientError> {
        let empty = sunustock_shared::LogoutRequest::default();
        self.post_empty_with_bearer("/auth/logout", &empty, bearer)
            .await
    }

    /// Changement de son propre mot de passe (`POST /api/v1/auth/change-password`).
    ///
    /// Note : aucune tentative de rejeu `401` sur cette route d'authentification.
    pub async fn change_password(
        &self,
        req: &sunustock_shared::ChangePasswordRequest,
    ) -> Result<(), ApiClientError> {
        let bearer = self.auth.as_ref().and_then(|a| a.current_access_token());
        self.post_empty_with_bearer("/auth/change-password", req, bearer.as_deref())
            .await
    }

    /// Profil et permissions effectives de l'utilisateur connecté (`GET /api/v1/auth/me`).
    pub async fn me(&self, signal: Option<CancelSignal>) -> Result<MeResponse, ApiClientError> {
        let mut opts = RequestOptions::authenticated();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        self.get_json("/auth/me", opts).await
    }

    /// Liste des dépôts accessibles à l'utilisateur courant (`GET /api/v1/warehouses`).
    ///
    /// Permet notamment de valider le rejeu unique sur `401` hors `/auth/*` (`Amendement 5`).
    pub async fn warehouses(
        &self,
        signal: Option<CancelSignal>,
    ) -> Result<WarehouseListResponse, ApiClientError> {
        let mut opts = RequestOptions::authenticated();
        if let Some(sig) = signal {
            opts = opts.with_signal(sig);
        }
        self.get_json("/warehouses", opts).await
    }

    /// Requête `GET` typée avec prise en charge `AbortSignal`, Bearer RAM et rejeu `401` unique.
    pub async fn get_json<R: DeserializeOwned>(
        &self,
        route: &str,
        opts: RequestOptions,
    ) -> Result<R, ApiClientError> {
        let full_path = self.url(route);
        self.send_json_with_401_retry::<R>(None, &full_path, opts)
            .await
    }

    /// Requête `POST` typée avec corps JSON sérialisé.
    pub async fn post_json<B: Serialize, R: DeserializeOwned>(
        &self,
        route: &str,
        body: &B,
        opts: RequestOptions,
    ) -> Result<R, ApiClientError> {
        let full_path = self.url(route);
        let serialized = serde_json::to_string(body)
            .map_err(|err| ApiClientError::Deserialization(err.to_string()))?;
        self.send_json_with_401_retry(Some(serialized), &full_path, opts)
            .await
    }

    /// Requête `POST` idempotente (génère automatiquement `Idempotency-Key` et réutilise la même clé au rejeu).
    pub async fn post_json_idempotent<B: Serialize, R: DeserializeOwned>(
        &self,
        route: &str,
        body: &B,
        opts: RequestOptions,
    ) -> Result<R, ApiClientError> {
        self.post_json(route, body, opts.ensure_idempotency_key())
            .await
    }

    async fn send_json_with_401_retry<R: DeserializeOwned>(
        &self,
        json_body: Option<String>,
        full_path: &str,
        opts: RequestOptions,
    ) -> Result<R, ApiClientError> {
        let initial_token = if opts.with_auth {
            self.auth.as_ref().and_then(|a| a.current_access_token())
        } else {
            None
        };

        let first = self
            .send_once(
                json_body.as_deref(),
                full_path,
                initial_token.as_deref(),
                &opts,
            )
            .await;

        match first {
            Err(ApiClientError::Unauthorized(reason))
                if should_attempt_refresh_on_401(full_path, false, opts.with_auth) =>
            {
                let Some(ref bridge) = self.auth else {
                    return Err(ApiClientError::Unauthorized(reason));
                };
                match bridge.refresh_access_token(initial_token.clone()).await {
                    Ok(fresh_token) => {
                        let replay = self
                            .send_once(
                                json_body.as_deref(),
                                full_path,
                                Some(fresh_token.as_str()),
                                &opts,
                            )
                            .await;
                        if matches!(replay, Err(ApiClientError::Unauthorized(_))) {
                            bridge.notify_unauthenticated(Some(
                                "Session expirée. Veuillez vous reconnecter.".to_owned(),
                            ));
                        }
                        replay
                    }
                    Err(refresh_err) => {
                        if matches!(
                            refresh_err,
                            ApiClientError::Unauthorized(_) | ApiClientError::CsrfRejected(_)
                        ) {
                            bridge.notify_unauthenticated(Some(refresh_err.user_message()));
                        }
                        Err(refresh_err)
                    }
                }
            }
            other => other,
        }
    }

    async fn post_empty_with_bearer<B: Serialize>(
        &self,
        route: &str,
        body: &B,
        bearer: Option<&str>,
    ) -> Result<(), ApiClientError> {
        #[cfg(target_arch = "wasm32")]
        {
            let full_path = self.url(route);
            let serialized = serde_json::to_string(body)
                .map_err(|err| ApiClientError::Deserialization(err.to_string()))?;

            let mut builder = RequestBuilder::new(&full_path)
                .method(Method::POST)
                .credentials(RequestCredentials::SameOrigin)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .header("Accept", "application/json")
                .header("Content-Type", "application/json");
            if let Some(tok) = bearer {
                builder = builder.header("Authorization", &format!("Bearer {tok}"));
            }
            let req = builder.body(serialized).map_err(map_gloo_error)?;
            let resp = req.send().await.map_err(map_gloo_error)?;
            if resp.ok() {
                return Ok(());
            }
            Err(extract_error_response(resp).await)
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (route, body, bearer);
            Err(ApiClientError::Network(
                "Client HTTP WASM indisponible hors navigateur.".to_owned(),
            ))
        }
    }

    async fn send_once<R: DeserializeOwned>(
        &self,
        json_body: Option<&str>,
        full_path: &str,
        bearer: Option<&str>,
        opts: &RequestOptions,
    ) -> Result<R, ApiClientError> {
        #[cfg(target_arch = "wasm32")]
        {
            let method = if json_body.is_some() {
                Method::POST
            } else {
                Method::GET
            };
            let mut builder = RequestBuilder::new(full_path)
                .method(method)
                .credentials(RequestCredentials::SameOrigin)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .header("Accept", "application/json")
                .abort_signal(opts.abort_signal.as_ref());

            if let Some(tok) = bearer {
                builder = builder.header("Authorization", &format!("Bearer {tok}"));
            }
            if let Some(ref idem) = opts.idempotency_key {
                builder = builder.header(IDEMPOTENCY_HEADER_NAME, idem);
            }
            let req = if let Some(payload) = json_body {
                builder
                    .header("Content-Type", "application/json")
                    .body(payload.to_owned())
                    .map_err(map_gloo_error)?
            } else {
                builder.build().map_err(map_gloo_error)?
            };

            let resp = req.send().await.map_err(map_gloo_error)?;
            if resp.ok() {
                let text = resp.text().await.map_err(map_gloo_error)?;
                return serde_json::from_str::<R>(&text)
                    .map_err(|err| ApiClientError::Deserialization(err.to_string()));
            }
            Err(extract_error_response(resp).await)
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (json_body, full_path, bearer, opts);
            Err(ApiClientError::Network(
                "Client HTTP WASM indisponible hors navigateur.".to_owned(),
            ))
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn map_gloo_error(err: gloo_net::Error) -> ApiClientError {
    match err {
        gloo_net::Error::JsError(ref js_err) if js_err.name == "AbortError" => {
            ApiClientError::Aborted
        }
        other => ApiClientError::Network(other.to_string()),
    }
}

#[cfg(target_arch = "wasm32")]
async fn extract_error_response(resp: gloo_net::http::Response) -> ApiClientError {
    let status = resp.status();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.trim().parse::<u64>().ok());
    let body_text = resp.text().await.unwrap_or_default();
    let problem = serde_json::from_str::<ProblemDetails>(&body_text).ok();
    map_problem_details(status, problem, &body_text, retry_after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::task::{Context, Poll, Waker};

    fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, &'static str> {
        let mut cx = Context::from_waker(Waker::noop());
        let mut pinned = std::pin::pin!(fut);
        match pinned.as_mut().poll(&mut cx) {
            Poll::Ready(val) => Ok(val),
            Poll::Pending => Err("future bloquée inattendue"),
        }
    }

    #[test]
    fn retry_401_rule_excludes_auth_paths_and_allows_single_replay() {
        assert!(is_auth_path("/api/v1/auth/login"));
        assert!(is_auth_path("/api/v1/auth/refresh"));
        assert!(is_auth_path("/api/v1/auth/logout"));
        assert!(is_auth_path("/api/v1/auth/me"));
        assert!(!is_auth_path("/api/v1/warehouses"));
        assert!(!is_auth_path("/api/v1/stock/sales"));

        assert!(!should_attempt_refresh_on_401(
            "/api/v1/auth/refresh",
            false,
            true
        ));
        assert!(!should_attempt_refresh_on_401(
            "/api/v1/auth/login",
            false,
            true
        ));
        assert!(!should_attempt_refresh_on_401(
            "/api/v1/auth/me",
            false,
            true
        ));
        assert!(!should_attempt_refresh_on_401(
            "/api/v1/warehouses",
            true,
            true
        ));
        assert!(!should_attempt_refresh_on_401(
            "/api/v1/warehouses",
            false,
            false
        ));
        assert!(should_attempt_refresh_on_401(
            "/api/v1/warehouses",
            false,
            true
        ));
    }

    #[test]
    fn execute_with_401_policy_replays_once_only_after_successful_refresh() {
        let exec_calls = Cell::new(0u32);
        let refresh_calls = Cell::new(0u32);

        let res = block_on_ready(execute_with_401_policy(
            "/api/v1/warehouses",
            true,
            Some("stale-token".to_owned()),
            |tok| {
                let n = exec_calls.get() + 1;
                exec_calls.set(n);
                Box::pin(async move {
                    if n == 1 {
                        assert_eq!(tok.as_deref(), Some("stale-token"));
                        Err(ApiClientError::Unauthorized("expiré".to_owned()))
                    } else {
                        assert_eq!(tok.as_deref(), Some("fresh-token"));
                        Ok("ok-replayed")
                    }
                })
            },
            || {
                refresh_calls.set(refresh_calls.get() + 1);
                Box::pin(async { Ok("fresh-token".to_owned()) })
            },
        ));
        assert_eq!(res, Ok(Ok("ok-replayed")));
        assert_eq!(exec_calls.get(), 2);
        assert_eq!(refresh_calls.get(), 1);
    }

    #[test]
    fn execute_with_401_policy_never_replays_when_refresh_fails_or_on_auth_routes() {
        let exec_calls = Cell::new(0u32);
        let refresh_calls = Cell::new(0u32);

        // 1. Refresh échoue => aucun rejeu
        let res_fail = block_on_ready(execute_with_401_policy(
            "/api/v1/warehouses",
            true,
            Some("stale".to_owned()),
            |_| {
                exec_calls.set(exec_calls.get() + 1);
                Box::pin(async { Err::<(), _>(ApiClientError::Unauthorized("expiré".to_owned())) })
            },
            || {
                refresh_calls.set(refresh_calls.get() + 1);
                Box::pin(async { Err(ApiClientError::Unauthorized("révoqué".to_owned())) })
            },
        ));
        assert!(matches!(res_fail, Ok(Err(ApiClientError::Unauthorized(_)))));
        assert_eq!(exec_calls.get(), 1);
        assert_eq!(refresh_calls.get(), 1);

        // 2. Route /auth/* => aucun refresh même si 401
        exec_calls.set(0);
        refresh_calls.set(0);
        let res_auth = block_on_ready(execute_with_401_policy(
            "/api/v1/auth/me",
            true,
            Some("stale".to_owned()),
            |_| {
                exec_calls.set(exec_calls.get() + 1);
                Box::pin(async { Err::<(), _>(ApiClientError::Unauthorized("401".to_owned())) })
            },
            || {
                refresh_calls.set(refresh_calls.get() + 1);
                Box::pin(async { Ok("fresh".to_owned()) })
            },
        ));
        assert!(matches!(res_auth, Ok(Err(ApiClientError::Unauthorized(_)))));
        assert_eq!(exec_calls.get(), 1);
        assert_eq!(refresh_calls.get(), 0);
    }
}
