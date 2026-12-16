//! Surfaces continues (`SurfacePanel`), séparateurs, squelettes sans saut et ligne calme d'urgences.

use leptos::prelude::*;

/// Marges intérieures d'une surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SurfacePadding {
    None,
    Compact,
    #[default]
    Normal,
}

/// Surface principale unifiée (bordure `1 px` et élévation maîtrisée unique — jamais imbriquée dans une autre carte).
#[component]
pub fn SurfacePanel(
    #[prop(default = SurfacePadding::Normal)] padding: SurfacePadding,
    #[prop(optional)] elevated: bool,
    #[prop(optional, into)] aria_label: Option<String>,
    children: Children,
) -> impl IntoView {
    let pad_cls = match padding {
        SurfacePadding::None => "ui-surface--pad-none",
        SurfacePadding::Compact => "ui-surface--pad-compact",
        SurfacePadding::Normal => "ui-surface--pad-normal",
    };
    let cls = if elevated {
        format!("ui-surface {pad_cls} ui-surface--elevated")
    } else {
        format!("ui-surface {pad_cls}")
    };

    view! {
        <section class=cls aria-label=aria_label>
            {children()}
        </section>
    }
}

/// Filet séparateur discret horizontal ou vertical (`1 px`).
#[component]
pub fn Divider(#[prop(optional)] vertical: bool) -> impl IntoView {
    let cls = if vertical {
        "ui-divider ui-divider--vertical"
    } else {
        "ui-divider"
    };
    view! { <div class=cls role="separator" aria-orientation=if vertical { "vertical" } else { "horizontal" }></div> }
}

/// Formes de chargement squelette respectant `prefers-reduced-motion`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkeletonKind {
    Line,
    Circle,
    Card,
    TableRows(usize),
}

/// Espace réservé animé pendant le chargement asynchrone (`aria-busy="true"`).
#[component]
pub fn Skeleton(
    #[prop(default = SkeletonKind::Line)] kind: SkeletonKind,
    #[prop(default = "Chargement en cours")] aria_label: &'static str,
) -> impl IntoView {
    let body = match kind {
        SkeletonKind::Line => view! { <div class="ui-skel ui-skel--line"></div> }.into_any(),
        SkeletonKind::Circle => view! { <div class="ui-skel ui-skel--circle"></div> }.into_any(),
        SkeletonKind::Card => view! {
            <div class="ui-skel-card">
                <div class="ui-skel ui-skel--line ui-skel--short"></div>
                <div class="ui-skel ui-skel--hero"></div>
                <div class="ui-skel ui-skel--line"></div>
            </div>
        }
        .into_any(),
        SkeletonKind::TableRows(rows) => {
            let count = rows.clamp(1, 10);
            view! {
                <div class="ui-skel-table">
                    {(0..count).map(|_| view! { <div class="ui-skel ui-skel--row"></div> }).collect_view()}
                </div>
            }
            .into_any()
        }
    };

    view! {
        <div class="ui-skel-wrap" role="status" aria-busy="true">
            <span class="ui-sr-only">{aria_label}</span>
            <div aria-hidden="true">{body}</div>
        </div>
    }
}

/// Ligne calme unique lorsque le bloc « À traiter maintenant » ne compte aucune action urgente (Arbitrage 2).
#[component]
pub fn UrgencyEmptyLine(#[prop(default = "Rien à traiter")] label: &'static str) -> impl IntoView {
    view! {
        <p class="ui-urgency-empty" role="status">
            <span class="ui-urgency-empty-dot" aria-hidden="true"></span>
            <span>{label}</span>
        </p>
    }
}
