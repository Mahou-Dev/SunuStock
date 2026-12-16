//! Utilitaires de mise en page et écoute navigateur de connectivité pour `AppShell`.

#[cfg(target_arch = "wasm32")]
use leptos::ev;
use leptos::prelude::*;
use sunustock_ui::OfflineState;

/// Lit l'état initial `navigator.onLine` du navigateur.
#[must_use]
pub fn current_browser_online() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(win) = web_sys::window() {
            return win.navigator().on_line();
        }
    }
    true
}

/// Abonne un signal `OfflineState` aux événements `window.online` et `window.offline`.
pub fn use_browser_offline_state() -> (ReadSignal<OfflineState>, WriteSignal<OfflineState>) {
    let initial = if current_browser_online() {
        OfflineState::Online
    } else {
        OfflineState::Offline { pending_count: 0 }
    };
    let (offline_state, set_offline_state) = signal(initial);

    #[cfg(target_arch = "wasm32")]
    {
        let on_online = window_event_listener(ev::online, move |_| {
            set_offline_state.set(OfflineState::Online);
        });
        let on_offline = window_event_listener(ev::offline, move |_| {
            set_offline_state.set(OfflineState::Offline { pending_count: 0 });
        });
        on_cleanup(move || {
            on_online.remove();
            on_offline.remove();
        });
    }

    (offline_state, set_offline_state)
}
