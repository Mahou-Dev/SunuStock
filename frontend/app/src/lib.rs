//! Point d'entrée de l'application Leptos CSR `SunuStock` (socle Lot A).

pub mod api;

use leptos::prelude::*;
use sunustock_shared::HealthResponse;
use sunustock_ui::UI_CRATE_VERSION;

/// Vérifie la disponibilité du DTO `HealthResponse` de `sunustock-shared` sans feature `openapi`.
#[must_use]
pub fn empty_health_probe() -> HealthResponse {
    HealthResponse {
        status: "pending".to_owned(),
        service: "sunustock-frontend".to_owned(),
        version: UI_CRATE_VERSION.to_owned(),
    }
}

/// Composant racine minimal du socle (Lot A).
#[component]
#[must_use]
pub fn App() -> impl IntoView {
    let probe = empty_health_probe();
    view! {
        <main class="lot-a-shell" data-app-mounted="true">
            <h1>"SunuStock"</h1>
            <p class="text-sm text-ink-secondary">
                {format!("Socle WASM v{} prêt ({})", probe.version, probe.service)}
            </p>
        </main>
    }
}

/// Monte l'application Leptos dans `<body>` avec hook de panic console.
pub fn mount_app() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_probe_uses_shared_dto_and_ui_crate() {
        let probe = empty_health_probe();
        assert_eq!(probe.service, "sunustock-frontend");
        assert_ne!(probe.version, "");
    }
}
