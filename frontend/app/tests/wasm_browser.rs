//! Tests navigateur `wasm-bindgen-test` exécutés sous moteur V8/Chromium réel.
//!
//! Ces tests valident le comportement réel des API Web (`crypto`, `localStorage`, DOM `data-theme`,
//! `js_sys::Date`, `AbortController`) sous la cible `wasm32-unknown-unknown`.

#![cfg(target_arch = "wasm32")]

use sunustock_app::api::error::{ApiClientError, map_problem_details};
use sunustock_app::api::idempotency::generate_idempotency_key;
use sunustock_app::api::storage::{
    STORAGE_KEY_DENSITY, STORAGE_KEY_THEME, audit_local_storage_whitelist, get_preference,
    set_preference,
};
use sunustock_app::api::time::{current_dakar_timestamp, format_iso_utc_dakar};
use sunustock_app::session::{CrossTabMessage, SessionManager};
use sunustock_shared::ProblemDetails;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen_test]
fn browser_idempotency_key_generates_distinct_v4_uuids() {
    let first = generate_idempotency_key();
    let second = generate_idempotency_key();

    assert_eq!(first.len(), 36);
    assert_eq!(second.len(), 36);
    assert_ne!(first, second);
    assert_eq!(&first[14..15], "4");
}

#[wasm_bindgen_test]
fn browser_local_storage_enforces_whitelist_and_updates_dom_attribute() -> Result<(), &'static str>
{
    let Some(win) = web_sys::window() else {
        return Err("window navigateur indisponible");
    };
    if let Ok(Some(storage)) = win.local_storage() {
        let _ = storage.clear();
    }

    set_preference(STORAGE_KEY_THEME, "dark")?;
    set_preference(STORAGE_KEY_DENSITY, "compact")?;
    assert_eq!(get_preference(STORAGE_KEY_THEME).as_deref(), Some("dark"));
    assert_eq!(
        get_preference(STORAGE_KEY_DENSITY).as_deref(),
        Some("compact")
    );

    assert!(set_preference("access_token", "secret-jwt").is_err());
    assert!(get_preference("access_token").is_none());
    assert_eq!(audit_local_storage_whitelist(), Vec::<String>::new());

    let root_theme = win
        .document()
        .and_then(|d| d.document_element())
        .and_then(|el| el.get_attribute("data-theme"));
    assert_eq!(root_theme.as_deref(), Some("dark"));
    Ok(())
}

#[wasm_bindgen_test]
fn browser_dakar_time_formats_without_chrono() {
    let now_label = current_dakar_timestamp();
    assert_eq!(now_label.len(), 16);
    assert_eq!(&now_label[2..3], "/");
    assert_eq!(&now_label[5..6], "/");
    assert_eq!(&now_label[10..11], " ");
    assert_eq!(&now_label[13..14], ":");

    let converted = format_iso_utc_dakar("2026-12-15T09:05:30Z");
    assert_eq!(converted, "15/12/2026 09:05");
}

#[wasm_bindgen_test]
fn browser_abort_controller_cancels_signal() -> Result<(), &'static str> {
    let controller = web_sys::AbortController::new().map_err(|_| "AbortController indisponible")?;
    let signal = controller.signal();
    assert!(!signal.aborted());
    controller.abort();
    assert!(signal.aborted());
    Ok(())
}

#[wasm_bindgen_test]
fn browser_cross_tab_message_and_ram_session_hold_no_browser_storage()
-> Result<(), serde_json::Error> {
    let raw = r#"{
        "kind": "token_updated",
        "access_token": "jwt-ram-only",
        "expires_in_secs": 900,
        "expires_at_ms": 9999999999999.0,
        "received_at_ms": 100.0,
        "user": {
            "id": "01930000-0000-7000-8000-000000000001",
            "full_name": "Admin Ziguinchor",
            "email": "admin@sunustock.sn",
            "phone": "+221770000001",
            "role": "admin",
            "is_active": true,
            "last_login_at": null,
            "created_at": "2026-09-01T08:00:00Z"
        }
    }"#;
    let msg = CrossTabMessage::from_json(raw)?;
    let mgr = SessionManager::new();
    mgr.handle_cross_tab_message(msg);
    assert_eq!(mgr.access_token().as_deref(), Some("jwt-ram-only"));

    mgr.handle_cross_tab_message(CrossTabMessage::LoggedOut {
        reason: Some("Session fermée".to_owned()),
    });
    assert!(mgr.access_token().is_none());
    assert_eq!(audit_local_storage_whitelist(), Vec::<String>::new());
    Ok(())
}

#[wasm_bindgen_test]
fn browser_problem_details_distinguishes_csrf_from_rbac() {
    let csrf = ProblemDetails {
        problem_type: "https://sunustock.sn/problems/forbidden".to_owned(),
        title: "Accès interdit".to_owned(),
        status: 403,
        detail: "Protection anti-CSRF : en-tête X-Requested-With requis.".to_owned(),
        instance: None,
        errors: Vec::new(),
    };
    assert!(matches!(
        map_problem_details(403, Some(csrf), "", None),
        ApiClientError::CsrfRejected(_)
    ));

    let rbac = ProblemDetails {
        problem_type: "https://sunustock.sn/problems/forbidden".to_owned(),
        title: "Accès interdit".to_owned(),
        status: 403,
        detail: "Permission insuffisante.".to_owned(),
        instance: None,
        errors: Vec::new(),
    };
    assert!(matches!(
        map_problem_details(403, Some(rbac), "", None),
        ApiClientError::Forbidden(_)
    ));
}
