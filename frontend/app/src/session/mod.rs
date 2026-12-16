//! Gestion de session en mémoire RAM uniquement, renouvellement silencieux et coordination inter-onglets.

pub mod coordinator;
pub mod store;

pub use coordinator::{
    AUTH_BROADCAST_CHANNEL, AUTH_WEB_LOCK_NAME, CrossTabMessage, LogoutCleanupFn, SessionManager,
    compute_proactive_delay_ms, is_token_fresh_enough,
};
pub use store::{AccessToken, SessionSnapshot, SessionState};
