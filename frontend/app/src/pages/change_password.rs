//! Dialogue de changement de mot de passe (`POST /api/v1/auth/change-password`).
//!
//! Affiche la jauge indicative (`PasswordPurpose::NewPassword`) + mention serveur,
//! puis déclenche `complete_password_change_logout` après succès.

use crate::i18n::password_change as txt;
use crate::session::SessionManager;
use leptos::ev;
use leptos::prelude::*;
use sunustock_shared::ChangePasswordRequest;
use sunustock_ui::{
    AlertBanner, Button, ButtonVariant, Dialog, DialogSize, PasswordField, PasswordPurpose, Tone,
    use_toast,
};

fn dispatch_password_change(
    session_sv: StoredValue<SessionManager, LocalStorage>,
    req: ChangePasswordRequest,
    set_submitting: WriteSignal<bool>,
    set_form_error: WriteSignal<Option<String>>,
    reset_and_close: Callback<()>,
    toast: Option<sunustock_ui::ToastContext>,
) {
    let mgr = session_sv.get_value();
    let client = mgr.api_client();
    crate::spawn_client_task(async move {
        match client.change_password(&req).await {
            Ok(()) => {
                set_submitting.set(false);
                reset_and_close.run(());
                if let Some(t) = toast {
                    t.info("Mot de passe enregistré. Reconnexion requise.");
                }
                mgr.complete_password_change_logout();
            }
            Err(err) => {
                set_submitting.set(false);
                set_form_error.set(Some(err.user_message()));
            }
        }
    });
}

/// Fenêtre modale accessible de modification du mot de passe utilisateur.
#[component]
pub fn ChangePasswordDialog(
    #[prop(into)] open: Signal<bool>,
    on_close: Callback<()>,
    session_sv: StoredValue<SessionManager, LocalStorage>,
    #[prop(into)] user_email: Signal<Option<String>>,
) -> impl IntoView {
    let (current_password, set_current_password) = signal(String::new());
    let (new_password, set_new_password) = signal(String::new());
    let (confirm_password, set_confirm_password) = signal(String::new());
    let (submitting, set_submitting) = signal(false);
    let (form_error, set_form_error) = signal(Option::<String>::None);
    let toast = use_toast();

    let close_and_reset = Callback::new(move |()| {
        set_current_password.set(String::new());
        set_new_password.set(String::new());
        set_confirm_password.set(String::new());
        set_form_error.set(None);
        on_close.run(());
    });

    let close_guard = Callback::new(move |()| {
        if !submitting.get_untracked() {
            close_and_reset.run(());
        }
    });

    let on_submit = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        if submitting.get_untracked() {
            return;
        }
        let cur = current_password.get_untracked();
        let next = new_password.get_untracked();
        let conf = confirm_password.get_untracked();
        if cur.is_empty() || next.is_empty() {
            set_form_error.set(Some(txt::EMPTY_ERR.to_owned()));
            return;
        }
        if next != conf {
            set_form_error.set(Some(txt::MISMATCH_ERR.to_owned()));
            return;
        }

        set_form_error.set(None);
        set_submitting.set(true);
        dispatch_password_change(
            session_sv,
            ChangePasswordRequest {
                current_password: cur,
                new_password: next,
            },
            set_submitting,
            set_form_error,
            close_and_reset,
            toast,
        );
    };

    let can_dismiss = Signal::derive(move || !submitting.get());

    view! {
        <Dialog
            open=open
            on_close=close_guard
            title=txt::DIALOG_TITLE
            description=Some(txt::DIALOG_DESC.to_owned())
            size=DialogSize::Sm
            close_on_backdrop=can_dismiss
            close_on_escape=can_dismiss
        >
            <form class="ui-confirm-stack" novalidate=true on:submit=on_submit>
                <ChangePasswordFormBody
                    form_error=form_error
                    current_password=current_password
                    set_current_password=set_current_password
                    new_password=new_password
                    set_new_password=set_new_password
                    confirm_password=confirm_password
                    set_confirm_password=set_confirm_password
                    user_email=user_email
                    submitting=submitting
                    on_cancel=close_guard
                />
            </form>
        </Dialog>
    }
}

#[component]
#[allow(clippy::too_many_arguments)]
fn ChangePasswordFormBody(
    form_error: ReadSignal<Option<String>>,
    current_password: ReadSignal<String>,
    set_current_password: WriteSignal<String>,
    new_password: ReadSignal<String>,
    set_new_password: WriteSignal<String>,
    confirm_password: ReadSignal<String>,
    set_confirm_password: WriteSignal<String>,
    user_email: Signal<Option<String>>,
    submitting: ReadSignal<bool>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    view! {
        {move || form_error.get().map(|msg| view! {
            <AlertBanner tone=Tone::Danger message=Signal::stored(msg) />
        })}

        <PasswordField
            label=txt::CURRENT_LABEL
            value=current_password
            on_input=Callback::new(move |v| set_current_password.set(v))
            purpose=PasswordPurpose::SignIn
            disabled=submitting
            required=true
        />

        <PasswordField
            label=txt::NEW_LABEL
            value=new_password
            on_input=Callback::new(move |v| set_new_password.set(v))
            purpose=PasswordPurpose::NewPassword
            email_for_policy=user_email
            disabled=submitting
            required=true
        />

        <PasswordField
            label=txt::CONFIRM_LABEL
            value=confirm_password
            on_input=Callback::new(move |v| set_confirm_password.set(v))
            purpose=PasswordPurpose::SignIn
            disabled=submitting
            required=true
        />

        <div class="ui-dialog-footer">
            <Button
                variant=ButtonVariant::Secondary
                disabled=submitting
                on_click=Callback::new(move |_| on_cancel.run(()))
            >
                {txt::CANCEL_LABEL}
            </Button>
            <Button
                variant=ButtonVariant::Primary
                button_type="submit"
                loading=submitting
            >
                {txt::SUBMIT_LABEL}
            </Button>
        </div>
    }
}
