//! Client HTTP typé (`gloo-net`), erreurs RFC 7807, idempotence, stockage local restreint et date Dakar.

pub mod client;
pub mod error;
pub mod idempotency;
pub mod storage;
pub mod time;

pub use client::{
    ApiClient, AuthBridge, CSRF_HEADER_NAME, CSRF_HEADER_VALUE, RequestOptions, is_auth_path,
    should_attempt_refresh_on_401,
};
pub use error::ApiClientError;
pub use idempotency::{format_uuid_v4, generate_idempotency_key};
pub use storage::{
    ALLOWED_STORAGE_KEYS, STORAGE_KEY_DENSITY, STORAGE_KEY_THEME, audit_local_storage_whitelist,
    get_preference, is_allowed_storage_key, set_preference,
};
pub use time::current_dakar_timestamp;
