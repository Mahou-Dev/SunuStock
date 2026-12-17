//! Coquille applicative `SunuStock` (`AppShell`) : `Sidebar`, `Topbar`, `BottomTabBar`, tiroir mobile et fail-closed dépôts.
//!
//! Structure conforme à `docs/frontend/lot-b2-plan.md` :
//! - Lien d'évitement `SkipLink` en premier enfant vers `#main-content`.
//! - Navigation latérale Mangrove (`>= 1024 px`), menu tiroir tablette (`768–1023 px`) et barre d'onglets
//!   basse (`< 768 px`, `<= 4` primaires + « Plus ») masquable sur vue ticket active (`MobileDockContext`).
//! - Intégration d'`OfflineBanner` et d'un bandeau fail-closed `RG-23` lorsqu'aucun dépôt n'est affecté.

use crate::a11y::{APP_SHELL_ROOT_ATTR, MAIN_CONTENT_ID, SkipLink};
use crate::badge::Badge;
use crate::button::{Button, ButtonVariant};
use crate::feedback::{AlertBanner, OfflineBanner, OfflineState};
use crate::icons::{Icon, IconKind};
use crate::overlay::{Drawer, DrawerPlacement};
use crate::tokens::{DensityMode, Size, ThemeMode, Tone};
use leptos::ev;
use leptos::prelude::*;

/// Entrée de navigation filtrée côté application selon `api-coverage.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavEntry {
    pub id: String,
    pub href: String,
    pub label: String,
    pub mobile_label: Option<String>,
    pub icon: IconKind,
    pub badge_count: Option<u32>,
    /// Maximum 4 entrées affichées directement dans la barre mobile basse (`BottomTabBar`).
    pub mobile_primary: bool,
}

impl NavEntry {
    /// Crée une entrée de navigation standard.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        href: impl Into<String>,
        label: impl Into<String>,
        icon: IconKind,
    ) -> Self {
        Self {
            id: id.into(),
            href: href.into(),
            label: label.into(),
            mobile_label: None,
            icon,
            badge_count: None,
            mobile_primary: false,
        }
    }

    /// Définit un libellé court optionnel pour `BottomTabBar` (`< 768 px`).
    #[must_use]
    pub fn with_mobile_label(mut self, mobile_label: impl Into<String>) -> Self {
        self.mobile_label = Some(mobile_label.into());
        self
    }

    /// Ajoute un compteur numérique (réservé aux alertes ouvertes).
    #[must_use]
    pub const fn with_badge_count(mut self, count: Option<u32>) -> Self {
        self.badge_count = count;
        self
    }

    /// Marque l'entrée comme prioritaire dans la barre d'onglets mobile.
    #[must_use]
    pub const fn mobile_primary(mut self, primary: bool) -> Self {
        self.mobile_primary = primary;
        self
    }
}

/// Dépôt sélectionnable dans la barre supérieure (`Topbar`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarehouseChoice {
    pub id: String,
    pub label: String,
}

impl WarehouseChoice {
    /// Crée une option de dépôt pour le sélecteur de l'en-tête.
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// Contexte permettant à une vue enfant (ex. onglet Ticket de caisse) de masquer la barre mobile basse.
#[derive(Clone, Copy)]
pub struct MobileDockContext {
    hidden: RwSignal<bool>,
}

impl MobileDockContext {
    /// Crée un contexte avec barre mobile visible par défaut.
    #[must_use]
    pub fn new() -> Self {
        Self {
            hidden: RwSignal::new(false),
        }
    }

    /// Masque ou réaffiche la barre d'onglets mobile (sans paniquer si démontée).
    pub fn set_hidden(&self, hidden: bool) {
        let _ = self.hidden.try_update(|val| *val = hidden);
    }

    /// Indique si la barre mobile est actuellement masquée.
    #[must_use]
    pub fn is_hidden(&self) -> bool {
        self.hidden.get()
    }
}

impl Default for MobileDockContext {
    fn default() -> Self {
        Self::new()
    }
}

/// Récupère le `MobileDockContext` fourni par `AppShell`.
#[must_use]
pub fn use_mobile_dock() -> Option<MobileDockContext> {
    use_context::<MobileDockContext>()
}

/// Calcule les initiales lisibles (max 2 caractères majuscules) d'un nom affiché.
#[must_use]
pub fn compute_user_initials(display_name: &str) -> String {
    let mut chars = Vec::with_capacity(2);
    for word in display_name.split_whitespace() {
        if let Some(ch) = word.chars().next() {
            for upper in ch.to_uppercase() {
                chars.push(upper);
                if chars.len() == 2 {
                    return chars.into_iter().collect();
                }
            }
        }
    }
    if chars.is_empty() {
        return String::from("SS");
    }
    chars.into_iter().collect()
}

/// Retient au plus 4 entrées `mobile_primary` pour `BottomTabBar`.
#[must_use]
pub fn select_mobile_primary_entries(entries: &[NavEntry]) -> Vec<NavEntry> {
    entries
        .iter()
        .filter(|entry| entry.mobile_primary)
        .take(4)
        .cloned()
        .collect()
}

fn focus_main_content() {
    #[cfg(target_arch = "wasm32")]
    {
        use leptos::wasm_bindgen::JsCast;
        if let Some(el) = document()
            .get_element_by_id(MAIN_CONTENT_ID)
            .and_then(|e| e.dyn_into::<leptos::web_sys::HtmlElement>().ok())
        {
            let _ = el.focus();
        }
    }
}

/// Emblème vectoriel géométrique unique `SunuStock` (Vert Mangrove + Ocre Latérite).
#[component]
pub fn BrandMark(#[prop(default = 28)] size: u32) -> impl IntoView {
    view! {
        <svg
            class="ui-brand-logo"
            width=size
            height=size
            viewBox="0 0 32 32"
            fill="none"
            aria-hidden="true"
        >
            <rect width="32" height="32" rx="8" class="ui-brand-logo-bg" />
            <path
                d="M9 21V13L16 8L23 13V21"
                class="ui-brand-logo-roof"
                stroke-width="2"
                stroke-linecap="round"
                stroke-linejoin="round"
            />
            <rect x="13" y="15" width="6" height="6" rx="1" class="ui-brand-logo-core" />
        </svg>
    }
}

#[component]
fn BrandLogoMark() -> impl IntoView {
    view! { <BrandMark size=28 /> }
}

#[component]
fn ShellSidebar(
    nav_items: Signal<Vec<NavEntry>>,
    active_route: Signal<String>,
    on_navigate: Callback<String>,
    on_logout: Callback<()>,
    collapsed: ReadSignal<bool>,
    set_collapsed: WriteSignal<bool>,
) -> impl IntoView {
    let toggle_label = move || {
        if collapsed.get() {
            "Déplier la barre latérale"
        } else {
            "Replier la barre latérale"
        }
    };

    view! {
        <aside class="ui-sidebar" aria-label="Navigation principale">
            <div class="ui-sidebar-top">
                <div class="ui-sidebar-brand">
                    <BrandLogoMark />
                    <span class="ui-sidebar-brand-name">"SunuStock"</span>
                </div>
                <button
                    type="button"
                    class="ui-sidebar-collapse-btn"
                    aria-label=toggle_label
                    aria-expanded=move || if collapsed.get() { "false" } else { "true" }
                    on:click=move |_| set_collapsed.update(|v| *v = !*v)
                >
                    {move || if collapsed.get() {
                        view! { <Icon kind=IconKind::PanelLeftOpen size=Size::Sm /> }.into_any()
                    } else {
                        view! { <Icon kind=IconKind::PanelLeftClose size=Size::Sm /> }.into_any()
                    }}
                </button>
            </div>

            <nav class="ui-sidebar-nav">
                {move || nav_items.get().into_iter().map(|entry| {
                    let href = entry.href.clone();
                    let href_active = entry.href.clone();
                    let href_click = entry.href.clone();
                    let is_active = move || active_route.get() == href_active;
                    let is_active_aria = is_active.clone();
                    let item_title = entry.label.clone();
                    let item_aria = entry.label.clone();

                    view! {
                        <a
                            href=href
                            class="ui-sidebar-link"
                            class:is-active=is_active
                            aria-current=move || is_active_aria().then_some("page")
                            aria-label=item_aria
                            title=item_title
                            on:click=move |ev: ev::MouseEvent| {
                                ev.prevent_default();
                                on_navigate.run(href_click.clone());
                                focus_main_content();
                            }
                        >
                            <Icon kind=entry.icon size=Size::Md />
                            <span class="ui-sidebar-link-label">{entry.label}</span>
                            {entry.badge_count.filter(|&n| n > 0).map(|n| view! {
                                <span class="ui-sidebar-badge tnum">{n}</span>
                            })}
                        </a>
                    }
                }).collect_view()}
            </nav>

            <div class="ui-sidebar-footer">
                <button
                    type="button"
                    class="ui-sidebar-link ui-sidebar-logout"
                    data-testid="btn-logout"
                    aria-label="Se déconnecter"
                    title="Se déconnecter"
                    on:click=move |_| on_logout.run(())
                >
                    <Icon kind=IconKind::Logout size=Size::Sm />
                    <span class="ui-sidebar-link-label">"Déconnexion"</span>
                </button>
            </div>
        </aside>
    }
}

#[allow(clippy::too_many_arguments)]
#[component]
fn ShellTopbar(
    warehouses: Signal<Vec<WarehouseChoice>>,
    active_warehouse: Signal<String>,
    on_warehouse_change: Callback<String>,
    unread_alerts: Signal<u32>,
    on_open_alerts: Callback<()>,
    on_navigate: Callback<String>,
    user_display_name: Signal<String>,
    user_role_label: Signal<String>,
    theme: Signal<ThemeMode>,
    on_toggle_theme: Callback<()>,
    density: Signal<Option<DensityMode>>,
    on_toggle_density: Option<Callback<()>>,
    on_logout: Callback<()>,
    on_change_password: Option<Callback<()>>,
    drawer_open: ReadSignal<bool>,
    set_drawer_open: WriteSignal<bool>,
) -> impl IntoView {
    let (user_menu_open, set_user_menu_open) = signal(false);
    let user_btn_ref: NodeRef<leptos::html::Button> = NodeRef::new();

    let on_menu_keydown = move |ev: ev::KeyboardEvent| {
        if ev.key() == "Escape" && user_menu_open.get_untracked() {
            ev.prevent_default();
            set_user_menu_open.set(false);
            if let Some(btn) = user_btn_ref.get_untracked() {
                let _ = btn.focus();
            }
        }
    };

    view! {
        <header class="ui-topbar">
            <div class="ui-topbar-left">
                <button
                    type="button"
                    class="ui-topbar-menu-btn"
                    aria-label="Ouvrir le menu de navigation"
                    aria-expanded=move || if drawer_open.get() { "true" } else { "false" }
                    on:click=move |_| set_drawer_open.set(true)
                >
                    <Icon kind=IconKind::Menu size=Size::Md />
                </button>
                <div class="ui-topbar-brand-compact">
                    <BrandLogoMark />
                    <span class="ui-topbar-brand-name">"SunuStock"</span>
                </div>
                <button
                    type="button"
                    class="ui-topbar-search-btn"
                    aria-label="Rechercher un article dans le catalogue"
                    on:click=move |_| {
                        on_navigate.run(String::from("/products"));
                        focus_main_content();
                    }
                >
                    <Icon kind=IconKind::Search size=Size::Sm />
                    <span class="ui-topbar-search-text">"Catalogue..."</span>
                </button>
            </div>

            <div class="ui-topbar-actions">
                {move || {
                    let list = warehouses.get();
                    if list.is_empty() {
                        view! {
                            <Badge tone=Tone::Warning dot=true>"Aucun dépôt"</Badge>
                        }
                        .into_any()
                    } else {
                        view! {
                            <select
                                class="ui-topbar-select"
                                aria-label="Dépôt actif"
                                prop:value=move || active_warehouse.get()
                                on:change=move |ev| {
                                    on_warehouse_change.run(event_target_value(&ev));
                                }
                            >
                                {list.into_iter().map(|wh| {
                                    let id = wh.id.clone();
                                    let selected = move || active_warehouse.get() == id;
                                    view! {
                                        <option value=wh.id selected=selected>{wh.label}</option>
                                    }
                                }).collect_view()}
                            </select>
                        }
                        .into_any()
                    }
                }}

                <button
                    type="button"
                    class="ui-topbar-icon-btn"
                    aria-label=move || {
                        let count = unread_alerts.get();
                        if count == 0 {
                            "Aucune alerte ouverte".to_owned()
                        } else {
                            format!("{count} alerte(s) ouverte(s)")
                        }
                    }
                    on:click=move |_| on_open_alerts.run(())
                >
                    <Icon kind=IconKind::Bell size=Size::Md />
                    {move || {
                        let count = unread_alerts.get();
                        (count > 0).then(|| view! {
                            <span class="ui-topbar-bell-count tnum" aria-hidden="true">{count}</span>
                        })
                    }}
                </button>

                <button
                    type="button"
                    class="ui-topbar-icon-btn"
                    data-testid="btn-toggle-theme"
                    aria-pressed=move || if theme.get() == ThemeMode::Dark { "true" } else { "false" }
                    aria-label=move || match theme.get() {
                        ThemeMode::Light => "Mode clair actif — passer en mode sombre",
                        ThemeMode::Dark => "Mode sombre actif — passer en mode clair",
                    }
                    on:click=move |_| on_toggle_theme.run(())
                >
                    {move || match theme.get() {
                        ThemeMode::Light => view! { <Icon kind=IconKind::Moon size=Size::Md /> }.into_any(),
                        ThemeMode::Dark => view! { <Icon kind=IconKind::Sun size=Size::Md /> }.into_any(),
                    }}
                </button>

                <div class="ui-user-menu-wrap" on:keydown=on_menu_keydown>
                    <button
                        node_ref=user_btn_ref
                        type="button"
                        class="ui-user-chip"
                        aria-haspopup="menu"
                        aria-expanded=move || if user_menu_open.get() { "true" } else { "false" }
                        on:click=move |_| set_user_menu_open.update(|v| *v = !*v)
                    >
                        <span class="ui-user-avatar" aria-hidden="true">
                            {move || compute_user_initials(&user_display_name.get())}
                        </span>
                        <span class="ui-user-meta">
                            <span class="ui-user-name">{move || user_display_name.get()}</span>
                            <span class="ui-user-role">{move || user_role_label.get()}</span>
                        </span>
                        <Icon kind=IconKind::ChevronDown size=Size::Sm />
                    </button>

                    {move || user_menu_open.get().then(|| view! {
                        <div class="ui-user-dropdown" role="menu" aria-label="Menu utilisateur">
                            <div class="ui-user-dropdown-head">
                                <strong>{move || user_display_name.get()}</strong>
                                <span>{move || user_role_label.get()}</span>
                            </div>
                            {on_toggle_density.map(|cb| {
                                let label = move || match density.get() {
                                    Some(DensityMode::Compact) => "Densité : Compact",
                                    _ => "Densité : Confort",
                                };
                                view! {
                                    <button
                                        type="button"
                                        class="ui-user-dropdown-item ui-user-dropdown-desktop-only"
                                        data-testid="btn-toggle-density"
                                        role="menuitem"
                                        on:click=move |_| cb.run(())
                                    >
                                        <span>{label}</span>
                                    </button>
                                }
                            })}
                            {on_change_password.map(|cb| view! {
                                <button
                                    type="button"
                                    class="ui-user-dropdown-item"
                                    role="menuitem"
                                    on:click=move |_| {
                                        set_user_menu_open.set(false);
                                        cb.run(());
                                    }
                                >
                                    "Changer le mot de passe"
                                </button>
                            })}
                            <button
                                type="button"
                                class="ui-user-dropdown-item ui-user-dropdown-item--danger"
                                role="menuitem"
                                on:click=move |_| {
                                    set_user_menu_open.set(false);
                                    on_logout.run(());
                                }
                            >
                                <Icon kind=IconKind::Logout size=Size::Sm />
                                <span>"Se déconnecter"</span>
                            </button>
                        </div>
                    })}
                </div>
            </div>
        </header>
    }
}

#[component]
fn ShellBottomTabBar(
    nav_items: Signal<Vec<NavEntry>>,
    active_route: Signal<String>,
    on_navigate: Callback<String>,
    drawer_open: ReadSignal<bool>,
    set_drawer_open: WriteSignal<bool>,
    dock_ctx: MobileDockContext,
) -> impl IntoView {
    view! {
        {move || (!dock_ctx.is_hidden()).then(|| {
            let items = select_mobile_primary_entries(&nav_items.get());
            view! {
                <nav class="ui-bottom-nav" aria-label="Navigation secondaire">
                    {items.into_iter().map(|entry| {
                        let href = entry.href.clone();
                        let href_active = entry.href.clone();
                        let href_click = entry.href.clone();
                        let is_active = move || active_route.get() == href_active;
                        let is_active_aria = is_active.clone();
                        let tab_label = entry.mobile_label.unwrap_or_else(|| entry.label.clone());

                        view! {
                            <a
                                href=href
                                class="ui-bottom-link"
                                class:is-active=is_active
                                aria-current=move || is_active_aria().then_some("page")
                                aria-label=entry.label.clone()
                                on:click=move |ev: ev::MouseEvent| {
                                    ev.prevent_default();
                                    on_navigate.run(href_click.clone());
                                    focus_main_content();
                                }
                            >
                                <span class="ui-bottom-icon-wrap">
                                    <Icon kind=entry.icon size=Size::Sm />
                                    {entry.badge_count.filter(|&n| n > 0).map(|n| view! {
                                        <span class="ui-bottom-badge tnum" aria-hidden="true">{n}</span>
                                    })}
                                </span>
                                <span class="ui-bottom-label">{tab_label}</span>
                            </a>
                        }
                    }).collect_view()}
                    <button
                        type="button"
                        class="ui-bottom-link ui-bottom-more-btn"
                        aria-label="Plus d'écrans et options"
                        aria-expanded=move || if drawer_open.get() { "true" } else { "false" }
                        on:click=move |_| set_drawer_open.set(true)
                    >
                        <Icon kind=IconKind::MoreHorizontal size=Size::Sm />
                        <span class="ui-bottom-label">"Plus"</span>
                    </button>
                </nav>
            }
        })}
    }
}

#[component]
fn ShellNavDrawer(
    drawer_open: ReadSignal<bool>,
    set_drawer_open: WriteSignal<bool>,
    nav_items: Signal<Vec<NavEntry>>,
    active_route: Signal<String>,
    on_navigate: Callback<String>,
    on_logout: Callback<()>,
) -> impl IntoView {
    view! {
        <Drawer
            open=drawer_open
            on_close=Callback::new(move |()| set_drawer_open.set(false))
            title="Navigation SunuStock"
            description=Some("Écrans autorisés pour votre rôle.".to_owned())
            placement=DrawerPlacement::BottomSheetMobile
        >
            <nav class="ui-drawer-nav" aria-label="Menu complet">
                {move || nav_items.get().into_iter().map(|entry| {
                    let href = entry.href.clone();
                    let href_active = entry.href.clone();
                    let href_click = entry.href.clone();
                    let is_active = move || active_route.get() == href_active;
                    let is_active_aria = is_active.clone();

                    view! {
                        <a
                            href=href
                            class="ui-drawer-nav-link"
                            class:is-active=is_active
                            aria-current=move || is_active_aria().then_some("page")
                            on:click=move |ev: ev::MouseEvent| {
                                ev.prevent_default();
                                set_drawer_open.set(false);
                                on_navigate.run(href_click.clone());
                                focus_main_content();
                            }
                        >
                            <Icon kind=entry.icon size=Size::Md />
                            <span class="ui-drawer-nav-label">{entry.label}</span>
                            {entry.badge_count.filter(|&n| n > 0).map(|n| view! {
                                <Badge tone=Tone::Danger>{format!("{n}")}</Badge>
                            })}
                        </a>
                    }
                }).collect_view()}
                <div class="ui-drawer-nav-footer">
                    <Button
                        variant=ButtonVariant::Secondary
                        on_click=Callback::new(move |_| {
                            set_drawer_open.set(false);
                            on_logout.run(());
                        })
                    >
                        <Icon kind=IconKind::Logout size=Size::Sm />
                        <span>"Se déconnecter"</span>
                    </Button>
                </div>
            </nav>
        </Drawer>
    }
}

/// Coquille applicative complète (`Sidebar`, `Topbar`, `OfflineBanner`, `BottomTabBar`, `Drawer` et `SkipLink`).
#[component]
pub fn AppShell(
    #[prop(into)] nav_items: Signal<Vec<NavEntry>>,
    #[prop(into)] active_route: Signal<String>,
    on_navigate: Callback<String>,
    #[prop(into)] warehouses: Signal<Vec<WarehouseChoice>>,
    #[prop(into)] active_warehouse: Signal<String>,
    on_warehouse_change: Callback<String>,
    #[prop(into)] unread_alerts: Signal<u32>,
    on_open_alerts: Callback<()>,
    #[prop(into)] user_display_name: Signal<String>,
    #[prop(into)] user_role_label: Signal<String>,
    #[prop(into)] theme: Signal<ThemeMode>,
    on_toggle_theme: Callback<()>,
    #[prop(optional, into)] density: Signal<Option<DensityMode>>,
    #[prop(optional)] on_toggle_density: Option<Callback<()>>,
    #[prop(into)] offline_state: Signal<OfflineState>,
    on_logout: Callback<()>,
    #[prop(optional)] on_change_password: Option<Callback<()>>,
    #[prop(optional, into)] main_session_state: Signal<Option<&'static str>>,
    #[prop(optional, into)] main_user_email: Signal<Option<String>>,
    #[prop(optional)] page_actions: Option<Children>,
    children: Children,
) -> impl IntoView {
    let dock_ctx = MobileDockContext::new();
    provide_context(dock_ctx);

    let (sidebar_collapsed, set_sidebar_collapsed) = signal(false);
    let (drawer_open, set_drawer_open) = signal(false);
    let rendered_page_actions = page_actions.map(|actions| actions());

    view! {
        <SkipLink />
        <div
            class="ui-shell"
            class:is-sidebar-collapsed=move || sidebar_collapsed.get()
            data-app-shell-root=move || (APP_SHELL_ROOT_ATTR == "data-app-shell-root").then_some("true")
        >
            <ShellSidebar
                nav_items=nav_items
                active_route=active_route
                on_navigate=on_navigate
                on_logout=on_logout
                collapsed=sidebar_collapsed
                set_collapsed=set_sidebar_collapsed
            />

            <div class="ui-shell-body">
                <ShellTopbar
                    warehouses=warehouses
                    active_warehouse=active_warehouse
                    on_warehouse_change=on_warehouse_change
                    unread_alerts=unread_alerts
                    on_open_alerts=on_open_alerts
                    on_navigate=on_navigate
                    user_display_name=user_display_name
                    user_role_label=user_role_label
                    theme=theme
                    on_toggle_theme=on_toggle_theme
                    density=density
                    on_toggle_density=on_toggle_density
                    on_logout=on_logout
                    on_change_password=on_change_password
                    drawer_open=drawer_open
                    set_drawer_open=set_drawer_open
                />

                <OfflineBanner state=offline_state />

                {move || warehouses.get().is_empty().then(|| view! {
                    <div class="ui-shell-rg23" data-testid="shell-no-warehouse-banner">
                        <AlertBanner
                            tone=Tone::Warning
                            title="Aucun dépôt affecté"
                            message="Votre compte n'est affecté à aucun dépôt actif. Contactez l'administrateur pour activer l'accès au stock."
                        />
                    </div>
                })}

                <main
                    id=MAIN_CONTENT_ID
                    tabindex="-1"
                    class="ui-shell-main"
                    data-app-mounted="true"
                    data-session-state=move || main_session_state.get()
                    data-user-email=move || main_user_email.get()
                >
                    {rendered_page_actions.map(|actions| view! {
                        <div class="ui-shell-page-actions">{actions}</div>
                    })}
                    {children()}
                </main>
            </div>

            <ShellBottomTabBar
                nav_items=nav_items
                active_route=active_route
                on_navigate=on_navigate
                drawer_open=drawer_open
                set_drawer_open=set_drawer_open
                dock_ctx=dock_ctx
            />
        </div>

        <ShellNavDrawer
            drawer_open=drawer_open
            set_drawer_open=set_drawer_open
            nav_items=nav_items
            active_route=active_route
            on_navigate=on_navigate
            on_logout=on_logout
        />
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_initials_handle_multiword_and_blank_names() {
        assert_eq!(compute_user_initials("Mamadou Diatta"), "MD");
        assert_eq!(compute_user_initials("fatou"), "F");
        assert_eq!(compute_user_initials("   "), "SS");
    }

    #[test]
    fn mobile_primary_selection_caps_at_four_entries() {
        let entries: Vec<NavEntry> = (0..6)
            .map(|idx| {
                NavEntry::new(
                    format!("id-{idx}"),
                    format!("/r-{idx}"),
                    format!("Écran {idx}"),
                    IconKind::Package,
                )
                .mobile_primary(true)
            })
            .collect();
        let selected = select_mobile_primary_entries(&entries);
        assert_eq!(selected.len(), 4);
    }
}
