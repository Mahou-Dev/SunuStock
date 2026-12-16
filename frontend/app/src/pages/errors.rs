//! Pages d'erreur dédiées et illustrées (`403`, `404`, erreur serveur `500`).

use crate::i18n::errors as txt;
use leptos::prelude::*;
use sunustock_ui::{
    Badge, Button, ButtonVariant, EmptyIllustration, EmptyState, SurfacePanel, Tone,
};

#[component]
fn ErrorPageFrame(
    test_id: &'static str,
    code: &'static str,
    code_tone: Tone,
    illustration: EmptyIllustration,
    title: &'static str,
    description: String,
    on_go_home: Callback<()>,
    #[prop(optional)] on_retry: Option<Callback<()>>,
) -> impl IntoView {
    view! {
        <div class="error-page-wrap" data-testid=test_id>
            <SurfacePanel aria_label=format!("Erreur {code}")>
                <div class="error-page-head">
                    <Badge tone=code_tone dot=true>{format!("Erreur {code}")}</Badge>
                </div>
                <EmptyState
                    illustration=illustration
                    title=title
                    description=description
                >
                    <div class="error-page-actions">
                        {on_retry.map(|retry| view! {
                            <Button
                                variant=ButtonVariant::Secondary
                                test_id="error-retry"
                                on_click=Callback::new(move |_| retry.run(()))
                            >
                                {txt::RETRY_LABEL}
                            </Button>
                        })}
                        <Button
                            variant=ButtonVariant::Primary
                            test_id="error-go-home"
                            on_click=Callback::new(move |_| on_go_home.run(()))
                        >
                            {txt::BACK_HOME_LABEL}
                        </Button>
                    </div>
                </EmptyState>
            </SurfacePanel>
        </div>
    }
}

/// Écran `403` lorsque le rôle courant ne dispose pas des droits sur la route demandée.
#[component]
pub fn ForbiddenPage(
    #[prop(into)] attempted_path: String,
    on_go_home: Callback<()>,
) -> impl IntoView {
    let mut desc = attempted_path;
    desc.insert_str(0, " (");
    desc.insert_str(0, txt::FORBIDDEN_DESC);
    desc.push(')');
    view! {
        <ErrorPageFrame
            test_id="page-403"
            code=txt::FORBIDDEN_CODE
            code_tone=Tone::Warning
            illustration=EmptyIllustration::Forbidden
            title=txt::FORBIDDEN_TITLE
            description=desc
            on_go_home=on_go_home
        />
    }
}

/// Écran `404` pour toute route client inconnue.
#[component]
pub fn NotFoundPage(
    #[prop(into)] attempted_path: String,
    on_go_home: Callback<()>,
) -> impl IntoView {
    let mut desc = attempted_path;
    desc.insert_str(0, " (");
    desc.insert_str(0, txt::NOT_FOUND_DESC);
    desc.push(')');
    view! {
        <ErrorPageFrame
            test_id="page-404"
            code=txt::NOT_FOUND_CODE
            code_tone=Tone::Neutral
            illustration=EmptyIllustration::NotFound
            title=txt::NOT_FOUND_TITLE
            description=desc
            on_go_home=on_go_home
        />
    }
}

/// Écran erreur serveur `500` / panne API bloquante avec bouton « Réessayer ».
#[component]
pub fn ServerErrorPage(
    #[prop(default = None)] detail: Option<String>,
    on_retry: Callback<()>,
    on_go_home: Callback<()>,
) -> impl IntoView {
    let desc = detail.unwrap_or_else(|| txt::SERVER_DESC.to_owned());
    view! {
        <ErrorPageFrame
            test_id="page-500"
            code=txt::SERVER_CODE
            code_tone=Tone::Danger
            illustration=EmptyIllustration::Offline
            title=txt::SERVER_TITLE
            description=desc
            on_go_home=on_go_home
            on_retry=on_retry
        />
    }
}
