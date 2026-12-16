//! Notifications non bloquantes (`ToastProvider`, `Toast`, `ToastContext`) accessibles.
//!
//! - Deux régions ARIA live distinctes : `aria-live="polite"` (`Info` / `Success`) et
//!   `aria-live="assertive"` (`Warning` / `Danger`).
//! - Les erreurs (`Tone::Danger`) ne disparaissent **jamais** automatiquement.
//! - Pile bornée à `MAX_VISIBLE_TOASTS` (`4`) en évitant d'évincer les erreurs actives.
//! - Support d'une action réversible optionnelle (ex. « Annuler »).

use crate::button::{Button, ButtonVariant, IconButton};
use crate::icons::{Icon, IconKind};
use crate::tokens::{Size, Tone};
use leptos::leptos_dom::helpers::TimeoutHandle;
use leptos::portal::Portal;
use leptos::prelude::*;
use std::time::Duration;

/// Nombre maximal de notifications simultanément visibles.
pub const MAX_VISIBLE_TOASTS: usize = 4;

/// Durée par défaut d'auto-fermeture (ms) pour les notifications non critiques.
pub const DEFAULT_TOAST_DURATION_MS: u32 = 4_500;

/// Action optionnelle affichée dans un toast (ex. « Annuler »).
#[derive(Debug, Clone)]
pub struct ToastAction {
    pub label: String,
    pub on_click: Callback<()>,
}

impl ToastAction {
    /// Crée une action de toast (ex. `ToastAction::new("Annuler", cb)`).
    #[must_use]
    pub fn new(label: impl Into<String>, on_click: Callback<()>) -> Self {
        Self {
            label: label.into(),
            on_click,
        }
    }
}

/// Paramètres de création d'une notification `Toast`.
#[derive(Debug, Clone)]
pub struct ToastOptions {
    pub tone: Tone,
    pub title: Option<String>,
    pub message: String,
    /// `None` => défaut (`DEFAULT_TOAST_DURATION_MS`) ; `Some(0)` => persistant.
    /// Toujours ignoré et forcé à `None` si `tone == Tone::Danger`.
    pub duration_ms: Option<u32>,
    pub action: Option<ToastAction>,
}

impl ToastOptions {
    /// Crée une notification simple.
    #[must_use]
    pub fn new(tone: Tone, message: impl Into<String>) -> Self {
        Self {
            tone,
            title: None,
            message: message.into(),
            duration_ms: None,
            action: None,
        }
    }

    /// Ajoute un titre court.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Ajoute un bouton d'action (ex. « Annuler »).
    #[must_use]
    pub fn with_action(mut self, action: ToastAction) -> Self {
        self.action = Some(action);
        self
    }

    /// Surcharge la durée d'affichage (sans effet pour `Tone::Danger`).
    #[must_use]
    pub fn with_duration_ms(mut self, ms: u32) -> Self {
        self.duration_ms = Some(ms);
        self
    }
}

/// Entrée stockée dans la pile de notifications.
#[derive(Debug, Clone)]
pub struct ToastEntry {
    pub id: u64,
    pub options: ToastOptions,
}

/// Résout la durée effective d'auto-fermeture : `Tone::Danger` reste toujours persistant (`None`).
#[must_use]
pub const fn effective_duration_ms(tone: Tone, requested: Option<u32>) -> Option<u32> {
    if matches!(tone, Tone::Danger) {
        return None;
    }
    match requested {
        Some(0) => None,
        Some(ms) => Some(ms),
        None => Some(DEFAULT_TOAST_DURATION_MS),
    }
}

/// Indique si la tonalité doit annoncer la notification en mode assertif (`Warning` / `Danger`).
#[must_use]
pub const fn is_assertive_tone(tone: Tone) -> bool {
    matches!(tone, Tone::Danger | Tone::Warning)
}

/// Insère une notification dans la pile bornée à `max_len`, en évitant d'évincer `Tone::Danger`
/// tant que des notifications non critiques plus anciennes existent.
pub fn insert_toast_bounded(queue: &mut Vec<ToastEntry>, entry: ToastEntry, max_len: usize) {
    if max_len == 0 {
        queue.clear();
        return;
    }
    while queue.len() >= max_len {
        let evict_idx = queue
            .iter()
            .position(|item| item.options.tone != Tone::Danger)
            .unwrap_or(0);
        queue.remove(evict_idx);
    }
    queue.push(entry);
}

/// Contexte applicatif pour émettre et fermer des notifications `Toast`.
#[derive(Clone, Copy)]
pub struct ToastContext {
    entries: RwSignal<Vec<ToastEntry>>,
    next_id: RwSignal<u64>,
}

impl ToastContext {
    fn new() -> Self {
        Self {
            entries: RwSignal::new(Vec::new()),
            next_id: RwSignal::new(1),
        }
    }

    /// Ajoute un toast et retourne son identifiant.
    pub fn push(&self, options: ToastOptions) -> u64 {
        let id = self.next_id.get_untracked();
        self.next_id.set(id + 1);
        let entry = ToastEntry { id, options };
        self.entries
            .update(|list| insert_toast_bounded(list, entry, MAX_VISIBLE_TOASTS));
        id
    }

    /// Ferme immédiatement un toast par identifiant.
    pub fn dismiss(&self, id: u64) {
        let _ = self.entries.try_update(|list| list.retain(|t| t.id != id));
    }

    /// Émet un toast informatif (`aria-live="polite"`).
    pub fn info(&self, message: impl Into<String>) -> u64 {
        self.push(ToastOptions::new(Tone::Info, message))
    }

    /// Émet un toast de confirmation (`aria-live="polite"`).
    pub fn success(&self, message: impl Into<String>) -> u64 {
        self.push(ToastOptions::new(Tone::Success, message))
    }

    /// Émet un avertissement (`aria-live="assertive"`).
    pub fn warning(&self, message: impl Into<String>) -> u64 {
        self.push(ToastOptions::new(Tone::Warning, message))
    }

    /// Émet un toast d'erreur persistant (`aria-live="assertive"`, sans auto-fermeture).
    pub fn error(&self, title: impl Into<String>, message: impl Into<String>) -> u64 {
        self.push(ToastOptions::new(Tone::Danger, message).with_title(title))
    }

    /// Signal en lecture seule des toasts actifs.
    #[must_use]
    pub fn entries(&self) -> ReadSignal<Vec<ToastEntry>> {
        self.entries.read_only()
    }
}

/// Récupère le contexte [`ToastContext`] fourni par [`ToastProvider`].
#[must_use]
pub fn use_toast() -> Option<ToastContext> {
    use_context::<ToastContext>()
}

#[component]
fn ToastItemView(entry: ToastEntry, ctx: ToastContext) -> impl IntoView {
    let id = entry.id;
    let opts = entry.options;
    let tone = opts.tone;
    let duration = effective_duration_ms(tone, opts.duration_ms);
    let assertive = is_assertive_tone(tone);
    let timer_sv: StoredValue<Option<TimeoutHandle>, LocalStorage> = StoredValue::new_local(None);

    let clear_timer = move || {
        let _ = timer_sv.try_update_value(|slot| {
            if let Some(handle) = slot.take() {
                handle.clear();
            }
        });
    };

    let arm_timer = move || {
        clear_timer();
        if timer_sv.is_disposed() {
            return;
        }
        if let Some(ms) = duration
            && cfg!(target_arch = "wasm32")
            && let Ok(handle) = set_timeout_with_handle(
                move || ctx.dismiss(id),
                Duration::from_millis(u64::from(ms)),
            )
        {
            let _ = timer_sv.try_update_value(|slot| {
                *slot = Some(handle);
            });
        }
    };

    arm_timer();
    on_cleanup(clear_timer);

    let icon = match tone {
        Tone::Success => IconKind::Check,
        Tone::Warning => IconKind::AlertTriangle,
        Tone::Danger => IconKind::AlertCircle,
        _ => IconKind::Info,
    };
    let cls = format!("ui-toast ui-toast--{}", tone.css_suffix());
    let role_attr = if assertive { "alert" } else { "status" };

    view! {
        <div
            class=cls
            role=role_attr
            data-toast-id=id.to_string()
            data-toast-tone=tone.css_suffix()
            on:mouseenter=move |_| clear_timer()
            on:mouseleave=move |_| arm_timer()
            on:focusin=move |_| clear_timer()
            on:focusout=move |_| arm_timer()
            on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                if ev.key() == "Escape" {
                    ev.prevent_default();
                    ctx.dismiss(id);
                }
            }
        >
            <span class="ui-toast-icon" aria-hidden="true">
                <Icon kind=icon size=Size::Md />
            </span>
            <div class="ui-toast-body">
                {opts.title.map(|t| view! { <strong class="ui-toast-title">{t}</strong> })}
                <p class="ui-toast-msg">{opts.message}</p>
            </div>
            <div class="ui-toast-actions">
                {opts.action.map(|act| view! {
                    <Button
                        variant=ButtonVariant::Ghost
                        size=Size::Sm
                        on_click=Callback::new(move |_| {
                            act.on_click.run(());
                            ctx.dismiss(id);
                        })
                    >
                        {act.label}
                    </Button>
                })}
                <IconButton
                    icon=IconKind::Close
                    aria_label="Fermer la notification"
                    variant=ButtonVariant::Ghost
                    size=Size::Sm
                    on_click=Callback::new(move |_| ctx.dismiss(id))
                />
            </div>
        </div>
    }
}

/// Fournisseur de notifications montant les régions `aria-live` (`polite` et `assertive`).
#[component]
pub fn ToastProvider(children: Children) -> impl IntoView {
    let ctx = ToastContext::new();
    provide_context(ctx);
    let entries = ctx.entries();

    view! {
        {children()}
        <Portal>
            <div class="ui-toast-viewport">
                <div
                    class="ui-toast-region ui-toast-region--polite"
                    aria-live="polite"
                    aria-relevant="additions"
                >
                    <For
                        each=move || {
                            entries
                                .get()
                                .into_iter()
                                .filter(|e| !is_assertive_tone(e.options.tone))
                                .collect::<Vec<_>>()
                        }
                        key=|entry| entry.id
                        children=move |entry| view! { <ToastItemView entry=entry ctx=ctx /> }
                    />
                </div>
                <div
                    class="ui-toast-region ui-toast-region--assertive"
                    aria-live="assertive"
                    aria-relevant="additions"
                >
                    <For
                        each=move || {
                            entries
                                .get()
                                .into_iter()
                                .filter(|e| is_assertive_tone(e.options.tone))
                                .collect::<Vec<_>>()
                        }
                        key=|entry| entry.id
                        children=move |entry| view! { <ToastItemView entry=entry ctx=ctx /> }
                    />
                </div>
            </div>
        </Portal>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn danger_toasts_never_auto_dismiss_even_with_requested_duration() {
        assert_eq!(effective_duration_ms(Tone::Danger, None), None);
        assert_eq!(effective_duration_ms(Tone::Danger, Some(1_500)), None);
        assert_eq!(
            effective_duration_ms(Tone::Success, None),
            Some(DEFAULT_TOAST_DURATION_MS)
        );
        assert_eq!(effective_duration_ms(Tone::Info, Some(2_000)), Some(2_000));
        assert_eq!(effective_duration_ms(Tone::Info, Some(0)), None);

        assert!(is_assertive_tone(Tone::Danger));
        assert!(is_assertive_tone(Tone::Warning));
        assert!(!is_assertive_tone(Tone::Info));
        assert!(!is_assertive_tone(Tone::Success));
    }

    #[test]
    fn bounded_queue_keeps_max_toasts_and_preserves_danger_items() {
        let mut queue = Vec::new();
        insert_toast_bounded(
            &mut queue,
            ToastEntry {
                id: 1,
                options: ToastOptions::new(Tone::Danger, "Erreur critique"),
            },
            4,
        );
        for id in 2..=5 {
            insert_toast_bounded(
                &mut queue,
                ToastEntry {
                    id,
                    options: ToastOptions::new(Tone::Success, format!("Ok {id}")),
                },
                4,
            );
        }
        assert_eq!(queue.len(), 4);
        assert_eq!(queue[0].id, 1);
        assert_eq!(
            queue.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![1, 3, 4, 5]
        );
    }
}
