//! Coordination de session : file unique intra-onglet, `navigator.locks`, repli `BroadcastChannel`,
//! renouvellement silencieux au chargement, minuterie anticipée et propagation déconnexion.

use crate::api::client::{ApiClient, AuthBridge};
use crate::api::error::ApiClientError;
use crate::api::time::now_epoch_ms;
use crate::session::store::{AccessToken, SessionSnapshot, SessionState};
use futures_channel::oneshot;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use sunustock_shared::{AuthTokensResponse, LoginRequest, UserDto};

/// Nom du canal inter-onglets pour la synchronisation session/déconnexion.
pub const AUTH_BROADCAST_CHANNEL: &str = "sunustock-auth-v1";
/// Nom du verrou Web Locks acquis lors de la rotation du refresh token.
pub const AUTH_WEB_LOCK_NAME: &str = "sunustock-auth-refresh";
/// Marge par défaut avant expiration pour considérer un jeton à renouveler (60 s).
pub const TOKEN_REFRESH_MARGIN_MS: f64 = 60_000.0;
/// Anticipation en secondes pour la planification du renouvellement automatique.
pub const PROACTIVE_REFRESH_LEAD_SECS: u64 = 60;

/// Callback de nettoyage exécuté lors de toute déconnexion ou perte de session (préparation P17).
pub type LogoutCleanupFn = Rc<dyn Fn()>;

/// Messages échangés entre onglets via `BroadcastChannel`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CrossTabMessage {
    TokenUpdated {
        access_token: String,
        expires_in_secs: u64,
        expires_at_ms: f64,
        received_at_ms: f64,
        user: UserDto,
    },
    LoggedOut {
        reason: Option<String>,
    },
    SessionSyncRequest,
}

impl CrossTabMessage {
    /// Sérialise le message au format JSON compact.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Désérialise un message reçu sur `BroadcastChannel`.
    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }
}

/// Règle pure (`Amendement 4`) : détermine si l'instantané en RAM satisfait la requête
/// (non expiré au-delà de `margin_ms` et différent d'un éventuel jeton déjà rejeté en `401`).
#[must_use]
pub fn is_token_fresh_enough(
    snapshot: Option<&SessionSnapshot>,
    now_ms: f64,
    margin_ms: f64,
    rejected_token: Option<&str>,
) -> bool {
    let Some(snap) = snapshot else {
        return false;
    };
    if snap.expires_at_ms <= now_ms + margin_ms {
        return false;
    }
    if let Some(bad) = rejected_token
        && snap.access_token.as_str() == bad
    {
        return false;
    }
    true
}

/// Calcule le délai en millisecondes avant déclenchement du renouvellement anticipé.
#[must_use]
pub fn compute_proactive_delay_ms(expires_in_secs: u64, lead_secs: u64) -> Option<u32> {
    if expires_in_secs == 0 {
        return None;
    }
    let delay_secs = if expires_in_secs > lead_secs {
        expires_in_secs - lead_secs
    } else {
        (expires_in_secs / 2).max(1)
    };
    let delay_ms = delay_secs.saturating_mul(1000).min(2_000_000_000);
    u32::try_from(delay_ms).ok()
}

struct SessionInner {
    snapshot: Option<SessionSnapshot>,
    in_flight_waiters: Option<Vec<oneshot::Sender<Result<String, ApiClientError>>>>,
    timer_generation: u64,
    logout_cleanup_hooks: Vec<LogoutCleanupFn>,
    #[cfg(target_arch = "wasm32")]
    channel: Option<web_sys::BroadcastChannel>,
    #[cfg(target_arch = "wasm32")]
    // Conserve le closure JS `onmessage` vivant tant que `SessionManager` existe.
    channel_listener: Option<wasm_bindgen::closure::Closure<dyn FnMut(web_sys::MessageEvent)>>,
}

/// Gestionnaire centralisé de la session en mémoire RAM (partagé via `Clone`).
#[derive(Clone)]
pub struct SessionManager {
    state: RwSignal<SessionState>,
    inner: Rc<RefCell<SessionInner>>,
    auth_http: ApiClient,
}

impl SessionManager {
    /// Initialise le gestionnaire, ouvre le `BroadcastChannel` inter-onglets
    /// sans jamais accéder à `localStorage`/`sessionStorage`.
    #[must_use]
    pub fn new() -> Self {
        let mgr = Self {
            state: RwSignal::new(SessionState::Bootstrapping),
            inner: Rc::new(RefCell::new(SessionInner {
                snapshot: None,
                in_flight_waiters: None,
                timer_generation: 0,
                logout_cleanup_hooks: Vec::new(),
                #[cfg(target_arch = "wasm32")]
                channel: None,
                #[cfg(target_arch = "wasm32")]
                channel_listener: None,
            })),
            auth_http: ApiClient::new(None),
        };
        mgr.attach_broadcast_channel();
        mgr
    }

    /// Signal réactif reflétant `Bootstrapping | Authenticated(UserDto) | Unauthenticated`.
    #[must_use]
    pub fn state(&self) -> ReadSignal<SessionState> {
        self.state.read_only()
    }

    /// Enregistre un hook de purge déclenché lors de toute déconnexion locale,
    /// propagation inter-onglets ou perte de session `401` (préparation file hors ligne P17).
    pub fn register_logout_cleanup(&self, hook: LogoutCleanupFn) {
        self.inner.borrow_mut().logout_cleanup_hooks.push(hook);
    }

    /// Construit un client HTTP typé authentifié relié à ce `SessionManager`.
    #[must_use]
    pub fn api_client(&self) -> ApiClient {
        ApiClient::new(Some(Rc::new(self.clone())))
    }

    /// Retourne le jeton d'accès actuellement en mémoire (uniquement pour en-tête `Bearer`).
    #[must_use]
    pub fn access_token(&self) -> Option<String> {
        self.inner
            .borrow()
            .snapshot
            .as_ref()
            .map(|s| s.access_token.as_str().to_owned())
    }

    /// Renouvellement silencieux initial au chargement de la page via le cookie `HttpOnly`.
    pub async fn bootstrap(&self) {
        if let Some(tok) = self.access_token() {
            let _ = tok;
            return;
        }
        match self.refresh_access_token_coordinated(None).await {
            Ok(_) => {}
            Err(ApiClientError::Unauthorized(_)) => {
                // Absence de cookie valide au premier chargement : retour propre à l'écran de connexion sans alerte.
                self.clear_local_session(None);
            }
            Err(err) => {
                self.clear_local_session(Some(err.user_message()));
            }
        }
    }

    /// Connexion interactive email/mot de passe (`POST /api/v1/auth/login`).
    pub async fn login(&self, email: &str, password: &str) -> Result<UserDto, ApiClientError> {
        let req = LoginRequest {
            email: email.trim().to_owned(),
            password: password.to_owned(),
        };
        let tokens = self.auth_http.login(&req).await?;
        let user = tokens.user.clone();
        self.commit_tokens(tokens, true);
        Ok(user)
    }

    /// Déconnexion explicite (`POST /api/v1/auth/logout`), purge RAM et diffusion inter-onglets.
    pub async fn logout(&self) {
        let bearer = self.access_token();
        let _ = self.auth_http.logout_session(bearer.as_deref()).await;
        self.clear_local_session(None);
        self.broadcast(&CrossTabMessage::LoggedOut { reason: None });
    }

    /// Purge la session locale et notifie les autres onglets après un changement de mot de passe
    /// réussi (le serveur vient de révoquer la famille de jetons refresh).
    pub fn complete_password_change_logout(&self) {
        let reason = String::from(
            "Mot de passe modifié. Connectez-vous à nouveau avec votre nouveau mot de passe.",
        );
        self.clear_local_session(Some(reason.clone()));
        self.broadcast(&CrossTabMessage::LoggedOut {
            reason: Some(reason),
        });
    }

    /// Remplace volontairement le jeton en RAM par une valeur invalide (diagnostic E2E `401 + rejeu`).
    pub fn overwrite_access_token_for_diagnostic(&self, fake_token: &str) {
        let mut guard = self.inner.borrow_mut();
        if let Some(ref mut snap) = guard.snapshot {
            snap.access_token = AccessToken::new(fake_token);
        }
    }

    /// Retourne un jeton s'il est valide au regard des règles de fraîcheur et d'exclusion `401`.
    fn fresh_token_if_valid(&self, rejected_token: Option<&str>) -> Option<String> {
        let guard = self.inner.borrow();
        let now = now_epoch_ms();
        if is_token_fresh_enough(
            guard.snapshot.as_ref(),
            now,
            TOKEN_REFRESH_MARGIN_MS,
            rejected_token,
        ) {
            return guard
                .snapshot
                .as_ref()
                .map(|s| s.access_token.as_str().to_owned());
        }
        None
    }

    fn commit_tokens(&self, tokens: AuthTokensResponse, broadcast_to_peers: bool) -> String {
        let now_ms = now_epoch_ms();
        let expires_in_secs = tokens.expires_in;
        let capped_secs = u32::try_from(expires_in_secs).unwrap_or(u32::MAX);
        let expires_at_ms = now_ms + f64::from(capped_secs) * 1000.0;
        let access_raw = tokens.access_token.clone();
        let user = tokens.user.clone();
        // `tokens.refresh_token` est volontairement ignoré côté JS : seul le cookie HttpOnly fait foi.

        let snapshot = SessionSnapshot {
            access_token: AccessToken::new(tokens.access_token),
            expires_at_ms,
            received_at_ms: now_ms,
            user: user.clone(),
        };

        let next_gen = {
            let mut guard = self.inner.borrow_mut();
            guard.snapshot = Some(snapshot);
            guard.timer_generation = guard.timer_generation.saturating_add(1);
            guard.timer_generation
        };

        self.state.set(SessionState::Authenticated(user.clone()));
        self.schedule_proactive_renewal(expires_in_secs, next_gen);

        if broadcast_to_peers {
            self.broadcast(&CrossTabMessage::TokenUpdated {
                access_token: access_raw.clone(),
                expires_in_secs,
                expires_at_ms,
                received_at_ms: now_ms,
                user,
            });
        }

        access_raw
    }

    fn clear_local_session(&self, reason: Option<String>) {
        let hooks = {
            let mut guard = self.inner.borrow_mut();
            guard.snapshot = None;
            guard.timer_generation = guard.timer_generation.saturating_add(1);
            guard.logout_cleanup_hooks.clone()
        };
        for hook in hooks {
            hook();
        }
        self.state.set(SessionState::Unauthenticated(reason));
    }

    /// Coordination complète d'un refresh (file intra-onglet + verrou Web Locks + repli `BroadcastChannel`).
    pub async fn refresh_access_token_coordinated(
        &self,
        rejected_token: Option<String>,
    ) -> Result<String, ApiClientError> {
        if let Some(fresh) = self.fresh_token_if_valid(rejected_token.as_deref()) {
            return Ok(fresh);
        }

        // File unique intra-onglet : si un refresh est déjà en vol dans cet onglet, s'y rattacher.
        let maybe_rx = {
            let mut guard = self.inner.borrow_mut();
            if let Some(ref mut waiters) = guard.in_flight_waiters {
                let (tx, rx) = oneshot::channel();
                waiters.push(tx);
                Some(rx)
            } else {
                guard.in_flight_waiters = Some(Vec::new());
                None
            }
        };

        if let Some(rx) = maybe_rx {
            return match rx.await {
                Ok(res) => res,
                Err(_) => Err(ApiClientError::Network(
                    "Renouvellement de session interrompu.".to_owned(),
                )),
            };
        }

        // Nous sommes l'appelant leader de cet onglet : exécuter la coordination inter-onglets.
        let outcome = self.coordinate_cross_tab_refresh(rejected_token).await;

        let waiters = self
            .inner
            .borrow_mut()
            .in_flight_waiters
            .take()
            .unwrap_or_default();
        for tx in waiters {
            let _ = tx.send(outcome.clone());
        }

        outcome
    }

    async fn coordinate_cross_tab_refresh(
        &self,
        rejected_token: Option<String>,
    ) -> Result<String, ApiClientError> {
        #[cfg(target_arch = "wasm32")]
        {
            if has_navigator_locks() {
                return self.refresh_with_web_lock(rejected_token).await;
            }
            return self.refresh_without_web_lock(rejected_token).await;
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = rejected_token;
            Err(ApiClientError::Network(
                "Coordination navigateur indisponible hors WASM.".to_owned(),
            ))
        }
    }

    #[cfg(target_arch = "wasm32")]
    async fn refresh_with_web_lock(
        &self,
        rejected_token: Option<String>,
    ) -> Result<String, ApiClientError> {
        use wasm_bindgen::JsCast;
        use wasm_bindgen::JsValue;
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen_futures::{JsFuture, future_to_promise};

        let Some(win) = web_sys::window() else {
            return self.refresh_without_web_lock(rejected_token).await;
        };
        let nav = win.navigator();
        let Ok(locks) = js_sys::Reflect::get(&nav, &JsValue::from_str("locks")) else {
            return self.refresh_without_web_lock(rejected_token).await;
        };
        if locks.is_undefined() || locks.is_null() {
            return self.refresh_without_web_lock(rejected_token).await;
        }
        let Ok(req_prop) = js_sys::Reflect::get(&locks, &JsValue::from_str("request")) else {
            return self.refresh_without_web_lock(rejected_token).await;
        };
        let Ok(req_fn) = req_prop.dyn_into::<js_sys::Function>() else {
            return self.refresh_without_web_lock(rejected_token).await;
        };

        let result_slot: Rc<RefCell<Option<Result<String, ApiClientError>>>> =
            Rc::new(RefCell::new(None));
        let slot_for_cb = Rc::clone(&result_slot);
        let mgr_for_cb = self.clone();

        let cb = Closure::once(move |_lock: JsValue| -> js_sys::Promise {
            future_to_promise(async move {
                // Céder un tour de boucle pour laisser traiter tout BroadcastChannel déjà livré.
                gloo_timers::future::TimeoutFuture::new(0).await;

                // Amendement 4 : vérifier après acquisition du verrou si un autre onglet a déjà fourni un jeton frais.
                if let Some(fresh) = mgr_for_cb.fresh_token_if_valid(rejected_token.as_deref()) {
                    *slot_for_cb.borrow_mut() = Some(Ok(fresh));
                    return Ok(JsValue::UNDEFINED);
                }

                let res = mgr_for_cb.execute_network_refresh_and_broadcast().await;
                if res.is_ok() {
                    // Court répit avant libération du verrou afin que BroadcastChannel diffuse aux pairs.
                    gloo_timers::future::TimeoutFuture::new(35).await;
                }
                *slot_for_cb.borrow_mut() = Some(res);
                Ok(JsValue::UNDEFINED)
            })
        });

        let promise_val = req_fn
            .call2(
                &locks,
                &JsValue::from_str(AUTH_WEB_LOCK_NAME),
                cb.as_ref().unchecked_ref(),
            )
            .map_err(|err| ApiClientError::Network(format!("Verrou session refusé : {err:?}")))?;

        let promise: js_sys::Promise = promise_val
            .dyn_into()
            .map_err(|_| ApiClientError::Network("Réponse Web Locks inattendue.".to_owned()))?;
        let await_res = JsFuture::from(promise).await;
        drop(cb);
        await_res.map_err(|err| ApiClientError::Network(format!("Erreur Web Locks : {err:?}")))?;

        let taken = result_slot.borrow_mut().take();
        taken.unwrap_or_else(|| {
            Err(ApiClientError::Network(
                "Résultat du renouvellement sous verrou manquant.".to_owned(),
            ))
        })
    }

    #[cfg(target_arch = "wasm32")]
    async fn refresh_without_web_lock(
        &self,
        rejected_token: Option<String>,
    ) -> Result<String, ApiClientError> {
        use crate::api::idempotency::fill_random_bytes;

        // Amendement 3 : repli sur contexte HTTP non sécurisé sans `navigator.locks`.
        self.broadcast(&CrossTabMessage::SessionSyncRequest);

        let mut rnd = [0u8; 1];
        let jitter_ms = if fill_random_bytes(&mut rnd) {
            60 + u32::from(rnd[0] % 101)
        } else {
            95
        };
        gloo_timers::future::TimeoutFuture::new(jitter_ms).await;

        if let Some(fresh) = self.fresh_token_if_valid(rejected_token.as_deref()) {
            return Ok(fresh);
        }

        self.execute_network_refresh_and_broadcast().await
    }

    #[cfg(target_arch = "wasm32")]
    async fn execute_network_refresh_and_broadcast(&self) -> Result<String, ApiClientError> {
        match self.auth_http.refresh_session().await {
            Ok(tokens) => Ok(self.commit_tokens(tokens, true)),
            Err(err) => {
                let was_authenticated =
                    matches!(self.state.get_untracked(), SessionState::Authenticated(_));
                let reason = if was_authenticated {
                    Some(err.user_message())
                } else {
                    None
                };
                self.clear_local_session(reason);
                Err(err)
            }
        }
    }

    fn schedule_proactive_renewal(&self, expires_in_secs: u64, expected_gen: u64) {
        #[cfg(target_arch = "wasm32")]
        {
            let Some(delay_ms) =
                compute_proactive_delay_ms(expires_in_secs, PROACTIVE_REFRESH_LEAD_SECS)
            else {
                return;
            };
            let mgr = self.clone();
            wasm_bindgen_futures::spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(delay_ms).await;
                let still_current = mgr.inner.borrow().timer_generation == expected_gen;
                if still_current {
                    let _ = mgr.refresh_access_token_coordinated(None).await;
                }
            });
        }

        #[cfg(not(target_arch = "wasm32"))]
        let _ = (expires_in_secs, expected_gen);
    }

    fn attach_broadcast_channel(&self) {
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::JsCast;
            use wasm_bindgen::closure::Closure;

            let Ok(channel) = web_sys::BroadcastChannel::new(AUTH_BROADCAST_CHANNEL) else {
                return;
            };
            let mgr = self.clone();
            let closure = Closure::wrap(Box::new(move |event: web_sys::MessageEvent| {
                let Some(raw) = event.data().as_string() else {
                    return;
                };
                let Ok(msg) = CrossTabMessage::from_json(&raw) else {
                    return;
                };
                mgr.handle_cross_tab_message(msg);
            }) as Box<dyn FnMut(web_sys::MessageEvent)>);

            channel.set_onmessage(Some(closure.as_ref().unchecked_ref()));
            let mut guard = self.inner.borrow_mut();
            guard.channel = Some(channel);
            guard.channel_listener = Some(closure);
        }
    }

    /// Applique un message reçu d'un autre onglet via `BroadcastChannel`.
    pub fn handle_cross_tab_message(&self, msg: CrossTabMessage) {
        match msg {
            CrossTabMessage::TokenUpdated {
                access_token,
                expires_in_secs,
                expires_at_ms,
                received_at_ms,
                user,
            } => {
                let now_ms = now_epoch_ms();
                if expires_at_ms <= now_ms {
                    return;
                }
                let next_gen = {
                    let mut guard = self.inner.borrow_mut();
                    let should_apply = guard.snapshot.as_ref().is_none_or(|cur| {
                        received_at_ms >= cur.received_at_ms
                            && access_token != cur.access_token.as_str()
                    });
                    if !should_apply {
                        return;
                    }
                    guard.snapshot = Some(SessionSnapshot {
                        access_token: AccessToken::new(access_token),
                        expires_at_ms,
                        received_at_ms,
                        user: user.clone(),
                    });
                    guard.timer_generation = guard.timer_generation.saturating_add(1);
                    guard.timer_generation
                };

                self.state.set(SessionState::Authenticated(user));
                self.schedule_proactive_renewal(expires_in_secs.max(1), next_gen);
            }
            CrossTabMessage::LoggedOut { reason } => {
                self.clear_local_session(reason);
            }
            CrossTabMessage::SessionSyncRequest => {
                let snapshot = self.inner.borrow().snapshot.clone();
                if let Some(snap) = snapshot {
                    let now_ms = now_epoch_ms();
                    if is_token_fresh_enough(Some(&snap), now_ms, TOKEN_REFRESH_MARGIN_MS, None) {
                        self.broadcast(&CrossTabMessage::TokenUpdated {
                            access_token: snap.access_token.as_str().to_owned(),
                            expires_in_secs: PROACTIVE_REFRESH_LEAD_SECS.saturating_mul(2),
                            expires_at_ms: snap.expires_at_ms,
                            received_at_ms: snap.received_at_ms,
                            user: snap.user,
                        });
                    }
                }
            }
        }
    }

    fn broadcast(&self, msg: &CrossTabMessage) {
        #[cfg(target_arch = "wasm32")]
        {
            let Ok(payload) = msg.to_json() else {
                return;
            };
            if let Some(ref channel) = self.inner.borrow().channel {
                let _ = channel.post_message(&wasm_bindgen::JsValue::from_str(&payload));
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        let _ = msg;
    }
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AuthBridge for SessionManager {
    fn current_access_token(&self) -> Option<String> {
        self.access_token()
    }

    fn refresh_access_token(
        &self,
        rejected_token: Option<String>,
    ) -> Pin<Box<dyn Future<Output = Result<String, ApiClientError>> + '_>> {
        Box::pin(self.refresh_access_token_coordinated(rejected_token))
    }

    fn notify_unauthenticated(&self, reason: Option<String>) {
        self.clear_local_session(reason);
    }
}

#[cfg(target_arch = "wasm32")]
fn has_navigator_locks() -> bool {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::JsValue;

    let Some(win) = web_sys::window() else {
        return false;
    };
    let nav = win.navigator();
    let Ok(locks) = js_sys::Reflect::get(&nav, &JsValue::from_str("locks")) else {
        return false;
    };
    if locks.is_undefined() || locks.is_null() {
        return false;
    }
    js_sys::Reflect::get(&locks, &JsValue::from_str("request"))
        .is_ok_and(|prop| prop.dyn_into::<js_sys::Function>().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_user() -> Result<UserDto, serde_json::Error> {
        serde_json::from_str(
            r#"{
                "id": "01930000-0000-7000-8000-000000000001",
                "full_name": "Mamadou Diatta",
                "email": "admin@exemple.sn",
                "phone": "+221770000001",
                "role": "admin",
                "is_active": true,
                "last_login_at": null,
                "created_at": "2026-09-01T08:00:00Z"
            }"#,
        )
    }

    #[test]
    fn freshness_check_handles_missing_expiring_and_rejected_tokens()
    -> Result<(), serde_json::Error> {
        let now = 1_000_000.0;
        let snap = SessionSnapshot {
            access_token: AccessToken::new("tok-1"),
            expires_at_ms: now + 300_000.0,
            received_at_ms: now,
            user: sample_user()?,
        };

        assert!(!is_token_fresh_enough(
            None,
            now,
            TOKEN_REFRESH_MARGIN_MS,
            None
        ));
        assert!(is_token_fresh_enough(
            Some(&snap),
            now,
            TOKEN_REFRESH_MARGIN_MS,
            None
        ));
        // Exclu si identique au jeton déjà rejeté en 401
        assert!(!is_token_fresh_enough(
            Some(&snap),
            now,
            TOKEN_REFRESH_MARGIN_MS,
            Some("tok-1")
        ));
        // Accepté si différent du jeton rejeté (un autre onglet vient de renouveler)
        assert!(is_token_fresh_enough(
            Some(&snap),
            now,
            TOKEN_REFRESH_MARGIN_MS,
            Some("tok-0")
        ));
        // Exclu si dans la fenêtre de marge avant expiration
        assert!(!is_token_fresh_enough(
            Some(&snap),
            now + 250_000.0,
            TOKEN_REFRESH_MARGIN_MS,
            None
        ));
        Ok(())
    }

    #[test]
    fn proactive_delay_schedules_before_expiry() {
        assert_eq!(compute_proactive_delay_ms(900, 60), Some(840_000));
        assert_eq!(compute_proactive_delay_ms(30, 60), Some(15_000));
        assert_eq!(compute_proactive_delay_ms(1, 60), Some(1_000));
        assert_eq!(compute_proactive_delay_ms(0, 60), None);
    }

    #[test]
    fn cross_tab_message_roundtrips_json() -> Result<(), serde_json::Error> {
        let msg = CrossTabMessage::TokenUpdated {
            access_token: "tok-2".to_owned(),
            expires_in_secs: 900,
            expires_at_ms: 1_900_000.0,
            received_at_ms: 1_000_000.0,
            user: sample_user()?,
        };
        let encoded = msg.to_json()?;
        let decoded = CrossTabMessage::from_json(&encoded)?;
        assert_eq!(decoded, msg);

        let out = CrossTabMessage::LoggedOut {
            reason: Some("Déconnecté".to_owned()),
        };
        let decoded_out = CrossTabMessage::from_json(&out.to_json()?)?;
        assert_eq!(decoded_out, out);
        Ok(())
    }

    #[test]
    fn cross_tab_messages_update_and_clear_ram_session() -> Result<(), serde_json::Error> {
        let mgr = SessionManager::new();
        assert_eq!(mgr.state().get_untracked(), SessionState::Bootstrapping);
        assert!(mgr.access_token().is_none());

        mgr.handle_cross_tab_message(CrossTabMessage::TokenUpdated {
            access_token: "fresh-ram-jwt".to_owned(),
            expires_in_secs: 900,
            expires_at_ms: 900_000.0,
            received_at_ms: 100.0,
            user: sample_user()?,
        });
        assert_eq!(mgr.access_token().as_deref(), Some("fresh-ram-jwt"));
        assert_eq!(mgr.state().get_untracked().as_data_attr(), "authenticated");

        mgr.handle_cross_tab_message(CrossTabMessage::LoggedOut {
            reason: Some("Déconnecté depuis un autre onglet.".to_owned()),
        });
        assert!(mgr.access_token().is_none());
        assert_eq!(
            mgr.state().get_untracked().as_data_attr(),
            "unauthenticated"
        );
        Ok(())
    }

    #[test]
    fn logout_cleanup_hooks_run_on_cross_tab_logout_and_401_loss() {
        use std::cell::Cell;

        let mgr = SessionManager::new();
        let count = Rc::new(Cell::new(0_u32));
        let count_hook = Rc::clone(&count);
        mgr.register_logout_cleanup(Rc::new(move || {
            count_hook.set(count_hook.get() + 1);
        }));

        mgr.handle_cross_tab_message(CrossTabMessage::LoggedOut {
            reason: Some("Déconnexion onglet".to_owned()),
        });
        assert_eq!(count.get(), 1);

        AuthBridge::notify_unauthenticated(&mgr, Some("Session expirée".to_owned()));
        assert_eq!(count.get(), 2);
    }
}
