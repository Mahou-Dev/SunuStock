//! Indicateur chiffré unitaire (`KpiCard`) conforme à la hiérarchie Variante A.
//!
//! Conçu comme un indicateur isolé paramétré par `KpiHierarchy` (`Hero`, `Standard`, `Compact`)
//! sans jamais imposer de grille symétrique de cartes identiques.
//! Les montants utilisent `Option<i64>` en centimes via `MoneyDisplay` (`None` => masqué RBAC,
//! jamais `0 FCFA`).

use crate::money::{MoneyDisplay, NARROW_NO_BREAK_SPACE, format_grouped_i128};
use crate::surface::{Skeleton, SkeletonKind};
use leptos::prelude::*;

/// Niveau hiérarchique visuel d'un indicateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KpiHierarchy {
    /// Chiffre dominant (`--text-hero`, filet latérite signature 24 px).
    Hero,
    /// Indicateur secondaire (`--text-kpi`).
    #[default]
    Standard,
    /// Variante dense pour rails ou tiroirs (`--text-h2`).
    Compact,
}

impl KpiHierarchy {
    const fn css_class(self) -> &'static str {
        match self {
            Self::Hero => "ui-kpi--hero",
            Self::Standard => "ui-kpi--standard",
            Self::Compact => "ui-kpi--compact",
        }
    }

    const fn data_attr(self) -> &'static str {
        match self {
            Self::Hero => "hero",
            Self::Standard => "standard",
            Self::Compact => "compact",
        }
    }
}

/// Direction vectorielle d'une variation entre périodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeltaTrend {
    Up,
    Down,
    Flat,
}

/// Variation chiffrée en points de base (`100 bps = 1 %`) accompagnée d'un libellé factuel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KpiDelta {
    /// Variation en points de base depuis l'API (ex. `+1420` -> `+14,2 %`).
    pub bps: i32,
    /// Libellé de comparaison (ex. `"vs dimanche"`).
    pub comparison_label: String,
    /// Direction vectorielle affichée en plus du signe et du texte.
    pub trend: DeltaTrend,
    /// Sémantique métier optionnelle (`None` = variation neutre).
    pub favorable: Option<bool>,
}

impl KpiDelta {
    /// Construit une variation chiffrée sans ambiguïté de couleur.
    #[must_use]
    pub fn new(
        bps: i32,
        comparison_label: impl Into<String>,
        trend: DeltaTrend,
        favorable: Option<bool>,
    ) -> Self {
        Self {
            bps,
            comparison_label: comparison_label.into(),
            trend,
            favorable,
        }
    }

    const fn tone_class(&self) -> &'static str {
        match self.favorable {
            Some(true) => "ui-kpi-delta--positive",
            Some(false) => "ui-kpi-delta--negative",
            None => "ui-kpi-delta--neutral",
        }
    }
}

/// Valeur typée d'un indicateur (jamais de flottant).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KpiValue {
    /// Montant en centimes (`None` => masqué selon les permissions RBAC, jamais `0 FCFA`).
    Money(Option<i64>),
    /// Compteur entier accompagné de son unité (ex. `34` + `"ventes"`).
    Count { value: i64, unit: &'static str },
    /// Taux ou pourcentage en points de base (`2340` -> `23,4 %`).
    PercentBps(i32),
}

/// Flèche directionnelle associée à `DeltaTrend`.
#[must_use]
pub const fn delta_trend_arrow(trend: DeltaTrend) -> &'static str {
    match trend {
        DeltaTrend::Up => "↑",
        DeltaTrend::Down => "↓",
        DeltaTrend::Flat => "→",
    }
}

fn format_bps_tenths(bps: i32, explicit_plus: bool) -> String {
    let abs_bps = i64::from(bps).unsigned_abs();
    let rounded_tenths = (abs_bps + 5) / 10;
    let whole = rounded_tenths / 10;
    let tenth = rounded_tenths % 10;

    let prefix = if rounded_tenths == 0 {
        ""
    } else if bps < 0 {
        "−"
    } else if explicit_plus {
        "+"
    } else {
        ""
    };

    let grouped_whole = format_grouped_i128(i128::from(whole), NARROW_NO_BREAK_SPACE);
    format!("{prefix}{grouped_whole},{tenth}{NARROW_NO_BREAK_SPACE}%")
}

/// Formate un pourcentage en points de base vers le format français (ex. `2340` -> `23,4 %`).
#[must_use]
pub fn format_bps_percent_fr(bps: i32) -> String {
    format_bps_tenths(bps, false)
}

/// Formate une variation en points de base avec signe explicite (ex. `1420` -> `+14,2 %`).
#[must_use]
pub fn format_bps_delta_fr(bps: i32) -> String {
    format_bps_tenths(bps, true)
}

/// Indicateur chiffré individuel sans grille imposée.
#[component]
pub fn KpiCard(
    #[prop(into)] label: String,
    #[prop(into)] value: Signal<KpiValue>,
    #[prop(default = KpiHierarchy::Standard)] hierarchy: KpiHierarchy,
    #[prop(optional, into)] delta: Signal<Option<KpiDelta>>,
    #[prop(optional, into)] subtitle: Signal<Option<String>>,
    #[prop(optional, into)] loading: Signal<bool>,
    #[prop(optional)] class: &'static str,
) -> impl IntoView {
    let base_class = if class.trim().is_empty() {
        format!("ui-kpi {}", hierarchy.css_class())
    } else {
        format!("ui-kpi {} {}", hierarchy.css_class(), class.trim())
    };
    let hierarchy_attr = hierarchy.data_attr();

    view! {
        {move || {
            if loading.get() {
                return Some(
                    view! {
                        <article class=base_class.clone() data-kpi-hierarchy=hierarchy_attr>
                            <Skeleton kind=SkeletonKind::Card aria_label="Chargement de l'indicateur" />
                        </article>
                    }
                    .into_any(),
                );
            }

            let val = value.get();
            if matches!(val, KpiValue::Money(None)) {
                // Donnée financière masquée pour ce rôle : ne jamais afficher "0 FCFA".
                return None;
            }

            let value_view = match val {
                KpiValue::Money(Some(centimes)) => view! {
                    <MoneyDisplay centimes=Signal::stored(Some(centimes)) />
                }
                .into_any(),
                KpiValue::Money(None) => return None,
                KpiValue::Count { value: count, unit } => {
                    let formatted = format_grouped_i128(i128::from(count), NARROW_NO_BREAK_SPACE);
                    let trimmed_unit = unit.trim();
                    view! {
                        <span class="ui-kpi-count tnum">
                            <span>{formatted}</span>
                            {(!trimmed_unit.is_empty()).then(|| view! {
                                <span class="ui-kpi-unit">{trimmed_unit}</span>
                            })}
                        </span>
                    }
                    .into_any()
                }
                KpiValue::PercentBps(bps) => {
                    let formatted = format_bps_percent_fr(bps);
                    view! {
                        <span class="ui-kpi-count tnum">{formatted}</span>
                    }
                    .into_any()
                }
            };

            let delta_view = delta.get().map(|d| {
                let arrow = delta_trend_arrow(d.trend);
                let delta_txt = format_bps_delta_fr(d.bps);
                let cls = format!("ui-kpi-delta {}", d.tone_class());
                let cmp = d.comparison_label;
                view! {
                    <p class=cls>
                        <span class="ui-kpi-delta-badge">
                            <span class="ui-kpi-delta-arrow" aria-hidden="true">{arrow}</span>
                            <span class="tnum">{delta_txt}</span>
                        </span>
                        {(!cmp.trim().is_empty()).then(|| view! {
                            <span class="ui-kpi-delta-cmp">{cmp}</span>
                        })}
                    </p>
                }
            });

            let sub_view = subtitle
                .get()
                .filter(|s| !s.trim().is_empty())
                .map(|sub| view! { <p class="ui-kpi-subtitle tnum">{sub}</p> });

            Some(
                view! {
                    <article class=base_class.clone() data-kpi-hierarchy=hierarchy_attr>
                        {(hierarchy == KpiHierarchy::Hero).then(|| view! {
                            <span class="ui-kpi-accent-bar" aria-hidden="true"></span>
                        })}
                        <span class="ui-kpi-label">{label.clone()}</span>
                        <div class="ui-kpi-value">{value_view}</div>
                        {delta_view}
                        {sub_view}
                    </article>
                }
                .into_any(),
            )
        }}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_basis_points_percent_and_deltas_without_floats() {
        let s = NARROW_NO_BREAK_SPACE;
        assert_eq!(format_bps_percent_fr(2340), format!("23,4{s}%"));
        assert_eq!(format_bps_percent_fr(0), format!("0,0{s}%"));
        assert_eq!(format_bps_percent_fr(-450), format!("−4,5{s}%"));
        // Arrondi avec retenue sur l'entier : 14,95 % -> 15,0 %
        assert_eq!(format_bps_delta_fr(1495), format!("+15,0{s}%"));
        assert_eq!(format_bps_delta_fr(1420), format!("+14,2{s}%"));
        assert_eq!(format_bps_delta_fr(-350), format!("−3,5{s}%"));
        assert_eq!(format_bps_delta_fr(0), format!("0,0{s}%"));
        // Valeurs microscopiques arrondies à 0 ne doivent pas porter "-"
        assert_eq!(format_bps_delta_fr(-2), format!("0,0{s}%"));
        // Bornes i32 sans panique ni overflow
        assert_ne!(format_bps_delta_fr(i32::MIN), "");
        assert_ne!(format_bps_delta_fr(i32::MAX), "");
    }

    #[test]
    fn delta_trend_arrows_are_explicit() {
        assert_eq!(delta_trend_arrow(DeltaTrend::Up), "↑");
        assert_eq!(delta_trend_arrow(DeltaTrend::Down), "↓");
        assert_eq!(delta_trend_arrow(DeltaTrend::Flat), "→");
    }
}
