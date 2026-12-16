//! Routeur SPA léger (`History API` + gardes par rôle côté client) sans dépendance lourde.

use crate::routes::{AppRoute, UserRole, is_route_allowed};
#[cfg(target_arch = "wasm32")]
use leptos::ev;
use leptos::prelude::*;

/// Résultat pur de résolution d'une URL pour un utilisateur authentifié ou anonyme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedView {
    Login,
    Authorized(AppRoute),
    Forbidden { attempted_path: String },
    NotFound { attempted_path: String },
    ServerError,
}

fn normalize_path(raw: &str) -> &str {
    let without_query = raw.split(['?', '#']).next().unwrap_or(raw).trim();
    if without_query.len() > 1 {
        without_query.trim_end_matches('/')
    } else if without_query.is_empty() {
        "/"
    } else {
        without_query
    }
}

/// Résout la vue à afficher selon le chemin courant et le rôle utilisateur (la sécurité réelle reste côté API).
#[must_use]
pub fn resolve_view(path: &str, role: Option<UserRole>) -> ResolvedView {
    let clean = normalize_path(path);
    let Some(user_role) = role else {
        return ResolvedView::Login;
    };

    if clean == "/login" {
        return ResolvedView::Authorized(AppRoute::Dashboard);
    }
    if clean == "/403" {
        return ResolvedView::Forbidden {
            attempted_path: clean.to_owned(),
        };
    }
    if clean == "/error" {
        return ResolvedView::ServerError;
    }

    match AppRoute::from_path(clean) {
        Some(route) if is_route_allowed(user_role, route) => ResolvedView::Authorized(route),
        Some(_) => ResolvedView::Forbidden {
            attempted_path: clean.to_owned(),
        },
        None => ResolvedView::NotFound {
            attempted_path: clean.to_owned(),
        },
    }
}

/// Retourne le `location.pathname` courant côté navigateur (`"/"` hors WASM).
#[must_use]
pub fn current_pathname() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(win) = web_sys::window()
            && let Ok(path) = win.location().pathname()
        {
            return normalize_path(&path).to_owned();
        }
    }
    String::from("/")
}

/// Met à jour l'historique navigateur (`pushState` ou `replaceState`).
pub fn sync_browser_history(path: &str, replace: bool) {
    #[cfg(target_arch = "wasm32")]
    {
        let normalized = normalize_path(path);
        if let Some(win) = web_sys::window()
            && let Ok(history) = win.history()
        {
            let res = if replace {
                history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(normalized))
            } else {
                history.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(normalized))
            };
            let _ = res;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    let _ = (path, replace);
}

/// Signal réactif du chemin SPA synchronisé avec `History API` (`pushState` + `popstate`).
pub fn use_spa_path() -> (ReadSignal<String>, Callback<String>) {
    let (path, set_path) = signal(current_pathname());

    #[cfg(target_arch = "wasm32")]
    {
        let listener = window_event_listener(ev::popstate, move |_| {
            set_path.set(current_pathname());
        });
        on_cleanup(move || listener.remove());
    }

    let navigate = Callback::new(move |target: String| {
        let normalized = normalize_path(&target).to_owned();
        if path.get_untracked() != normalized {
            sync_browser_history(&normalized, false);
            set_path.set(normalized);
        }
    });

    (path, navigate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_anonymous_to_login() {
        assert_eq!(resolve_view("/", None), ResolvedView::Login);
        assert_eq!(resolve_view("/products", None), ResolvedView::Login);
        assert_eq!(resolve_view("/admin", None), ResolvedView::Login);
    }

    #[test]
    fn enforces_role_guards_and_error_routes() {
        assert_eq!(
            resolve_view("/login", Some(UserRole::Seller)),
            ResolvedView::Authorized(AppRoute::Dashboard)
        );
        assert_eq!(
            resolve_view("/pos/", Some(UserRole::Seller)),
            ResolvedView::Authorized(AppRoute::Pos)
        );
        assert_eq!(
            resolve_view("/admin", Some(UserRole::Seller)),
            ResolvedView::Forbidden {
                attempted_path: "/admin".to_owned()
            }
        );
        assert_eq!(
            resolve_view("/reports", Some(UserRole::Seller)),
            ResolvedView::Forbidden {
                attempted_path: "/reports".to_owned()
            }
        );
        assert_eq!(
            resolve_view("/admin", Some(UserRole::StockManager)),
            ResolvedView::Forbidden {
                attempted_path: "/admin".to_owned()
            }
        );
        assert_eq!(
            resolve_view("/admin", Some(UserRole::Admin)),
            ResolvedView::Authorized(AppRoute::Admin)
        );
        assert_eq!(
            resolve_view("/403", Some(UserRole::Admin)),
            ResolvedView::Forbidden {
                attempted_path: "/403".to_owned()
            }
        );
        assert_eq!(
            resolve_view("/error", Some(UserRole::Admin)),
            ResolvedView::ServerError
        );
        assert_eq!(
            resolve_view("/inconnu", Some(UserRole::Admin)),
            ResolvedView::NotFound {
                attempted_path: "/inconnu".to_owned()
            }
        );
    }
}
