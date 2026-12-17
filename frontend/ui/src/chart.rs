//! Graphique linéaire SVG pur (`LineAreaChart`) sans dépendance JS ni dégradé.
//!
//! Conforme aux règles de direction artistique :
//! - Zéro `<linearGradient>`, zéro légende séparée flottante : étiquettes directes en bout de courbe
//!   et graduations de l'axe Y alignées à droite dans un couloir dégagé.
//! - Jamais de couleur seule : trait plein (`2.75 px`) pour la série principale, trait pointillé
//!   (`5 4`, `1.75 px`) pour la comparaison.
//! - Valeurs strictement fournies en centimes (`i64`), converties via `RG-01`.
//! - Alternative accessible complète : tableau HTML `.ui-sr-only` + points focalisables au clavier.

use crate::feedback::{EmptyIllustration, EmptyState};
use crate::money::{
    NARROW_NO_BREAK_SPACE, format_fcfa, format_grouped_i128, round_centimes_to_fcfa,
};
use crate::surface::{Skeleton, SkeletonKind};
use leptos::ev;
use leptos::prelude::*;
use std::fmt::Write as _;

const VIEWBOX_WIDTH: f64 = 780.0;
const VIEWBOX_HEIGHT: f64 = 176.0;
const GRID_LEFT: f64 = 12.0;
const GRID_RIGHT: f64 = 720.0;
const PLOT_LEFT: f64 = 24.0;
const PLOT_RIGHT: f64 = 556.0;
const PLOT_TOP: f64 = 28.0;
const PLOT_BOTTOM: f64 = 138.0;
const DIRECT_LABEL_X: f64 = 568.0;
const Y_AXIS_LABEL_X: f64 = 774.0;
const X_AXIS_LABEL_Y: f64 = 164.0;
const MIN_DIRECT_LABEL_GAP: f64 = 22.0;

/// Point journalier ou périodique d'une série financière.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartPoint {
    /// Libellé court affiché sur l'axe X (ex. `"Mar 8"`).
    pub label: String,
    /// Date complète lue par les lecteurs d'écran et le détail clavier (ex. `"Mardi 8 déc."`).
    pub accessible_date: String,
    /// Montant exact en centimes (`i64`, jamais de flottant).
    pub value_centimes: i64,
}

impl ChartPoint {
    /// Crée un point de série graphique à partir d'un montant exact en centimes.
    #[must_use]
    pub fn new(
        label: impl Into<String>,
        accessible_date: impl Into<String>,
        value_centimes: i64,
    ) -> Self {
        Self {
            label: label.into(),
            accessible_date: accessible_date.into(),
            value_centimes,
        }
    }
}

/// Série nommée tracée sur `LineAreaChart`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartSeries {
    /// Libellé court de la série (ex. `"Cette sem."`).
    pub name: String,
    /// Liste ordonnée de points.
    pub points: Vec<ChartPoint>,
}

impl ChartSeries {
    /// Crée une série graphique nommée.
    #[must_use]
    pub fn new(name: impl Into<String>, points: Vec<ChartPoint>) -> Self {
        Self {
            name: name.into(),
            points,
        }
    }
}

/// Point projeté dans l'espace SVG `780 × 176`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlottedPoint {
    pub index: usize,
    pub x: f64,
    pub y: f64,
    pub x_label: String,
    pub accessible_date: String,
    pub value_centimes: i64,
    pub formatted_fcfa: String,
    pub compact_fcfa: String,
    pub aria_label: String,
}

/// Étiquette directe positionnée juste après le dernier point de série.
#[derive(Debug, Clone, PartialEq)]
pub struct DirectLabel {
    pub x: f64,
    pub y: f64,
    pub text: String,
}

/// Graduation horizontale de l'axe Y aligné à droite.
#[derive(Debug, Clone, PartialEq)]
pub struct YAxisTick {
    pub y: f64,
    pub label_y: f64,
    pub value_fcfa: i64,
    pub label: String,
}

/// Géométrie SVG pré-calculée (testable sur hôte sans navigateur).
#[derive(Debug, Clone, PartialEq)]
pub struct ChartGeometry {
    pub is_empty: bool,
    pub primary_points: Vec<PlottedPoint>,
    pub comparison_points: Vec<PlottedPoint>,
    pub primary_polyline: String,
    pub comparison_polyline: String,
    pub y_ticks: Vec<YAxisTick>,
    pub peak: Option<PlottedPoint>,
    pub peak_anchor: &'static str,
    pub peak_label_y: f64,
    pub primary_direct_label: Option<DirectLabel>,
    pub comparison_direct_label: Option<DirectLabel>,
    pub zero_line_y: Option<f64>,
    pub aria_summary: String,
}

#[allow(clippy::cast_precision_loss)]
const fn i64_to_f64(value: i64) -> f64 {
    value as f64
}

#[allow(clippy::cast_precision_loss)]
const fn usize_to_f64(value: usize) -> f64 {
    value as f64
}

/// Formate un montant en centimes (`i64`) vers un libellé compact lisible sur axe SVG (`1,3 M`, `500 k`, `0`).
///
/// L'arrondi `RG-01` est appliqué en entiers avant tout regroupement.
#[must_use]
pub fn format_compact_fcfa_from_centimes(centimes: i64) -> String {
    let fcfa = round_centimes_to_fcfa(centimes);
    format_compact_fcfa(fcfa)
}

#[must_use]
fn format_compact_fcfa(fcfa: i64) -> String {
    let abs = i128::from(fcfa).unsigned_abs();
    let sign = if fcfa < 0 { "−" } else { "" };

    if abs >= 1_000_000 {
        let tenths = (abs + 50_000) / 100_000;
        let whole = tenths / 10;
        let dec = tenths % 10;
        if dec == 0 {
            return format!("{sign}{whole}{NARROW_NO_BREAK_SPACE}M");
        }
        return format!("{sign}{whole},{dec}{NARROW_NO_BREAK_SPACE}M");
    }

    if abs >= 10_000 {
        let rounded_k = (abs + 500) / 1_000;
        if rounded_k >= 1_000 {
            return format!("{sign}1{NARROW_NO_BREAK_SPACE}M");
        }
        return format!("{sign}{rounded_k}{NARROW_NO_BREAK_SPACE}k");
    }

    if fcfa < 0 {
        format!(
            "{sign}{}",
            format_grouped_i128(abs.cast_signed(), NARROW_NO_BREAK_SPACE)
        )
    } else {
        format_grouped_i128(i128::from(fcfa), NARROW_NO_BREAK_SPACE)
    }
}

fn truncate_series_name(name: &str, max_chars: usize) -> String {
    let count = name.chars().count();
    if count <= max_chars {
        return name.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let prefix: String = name.chars().take(keep).collect();
    format!("{prefix}…")
}

fn compute_nice_ticks(min_fcfa: i64, max_fcfa: i64) -> (i64, i64, Vec<i64>) {
    let lo_raw = min_fcfa.min(0);
    let hi_raw = max_fcfa.max(0);
    if lo_raw == 0 && hi_raw == 0 {
        return (0, 100, vec![0, 50, 100]);
    }

    let span = i128::from(hi_raw) - i128::from(lo_raw);
    let raw_step = (span + 2) / 3;
    let raw_step_u128 = u128::try_from(raw_step.max(1)).unwrap_or(1);

    let mut pow = 1_u128;
    while pow.saturating_mul(10) <= raw_step_u128 {
        pow = pow.saturating_mul(10);
    }

    let mut nice_step_u128 = pow.saturating_mul(10);
    for mult in [1_u128, 2, 5, 10] {
        let candidate = pow.saturating_mul(mult);
        if candidate >= raw_step_u128 {
            nice_step_u128 = candidate;
            break;
        }
    }

    let step = i64::try_from(nice_step_u128).unwrap_or(1_000_000);
    let nice_min = if lo_raw < 0 {
        // Plancher multiple de step <= lo_raw
        let neg_steps = (-i128::from(lo_raw) + i128::from(step) - 1) / i128::from(step);
        i64::try_from(-neg_steps * i128::from(step)).unwrap_or(lo_raw)
    } else {
        0
    };

    let mut ticks = Vec::with_capacity(5);
    let mut cur = nice_min;
    ticks.push(cur);
    while cur < hi_raw || ticks.len() < 3 {
        cur = cur.saturating_add(step);
        ticks.push(cur);
        if ticks.len() >= 5 {
            break;
        }
    }
    let nice_max = *ticks.last().unwrap_or(&hi_raw);
    (nice_min, nice_max, ticks)
}

fn project_x(index: usize, total: usize) -> f64 {
    if total <= 1 {
        return f64::midpoint(PLOT_LEFT, PLOT_RIGHT);
    }
    let ratio = usize_to_f64(index) / usize_to_f64(total - 1);
    PLOT_LEFT + ratio * (PLOT_RIGHT - PLOT_LEFT)
}

fn project_y(value_fcfa: i64, y_min: i64, y_max: i64) -> f64 {
    let span = i64_to_f64(y_max.saturating_sub(y_min));
    if span <= 0.0 {
        return PLOT_BOTTOM;
    }
    let norm = i64_to_f64(value_fcfa.saturating_sub(y_min)) / span;
    PLOT_BOTTOM - norm.clamp(0.0, 1.0) * (PLOT_BOTTOM - PLOT_TOP)
}

fn build_polyline(points: &[PlottedPoint]) -> String {
    let mut out = String::new();
    for (idx, pt) in points.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let _ = write!(out, "{:.1},{:.1}", pt.x, pt.y);
    }
    out
}

/// Écarte verticalement deux étiquettes directes tout en restant dans la zone SVG sûre.
#[must_use]
pub fn separate_vertical_labels(
    y_a: f64,
    y_b: f64,
    min_gap: f64,
    min_y: f64,
    max_y: f64,
) -> (f64, f64) {
    let a = y_a.clamp(min_y, max_y);
    let b = y_b.clamp(min_y, max_y);
    let diff = a - b;
    if diff.abs() >= min_gap {
        return (a, b);
    }

    // Garder l'ordre haut/bas naturel (en cas d'égalité, `a` est au-dessus de `b`).
    let a_above = a <= b;
    let mid = f64::midpoint(a, b);
    let half = min_gap / 2.0;

    let (mut top, mut bottom) = (mid - half, mid + half);
    if top < min_y {
        let shift = min_y - top;
        top = min_y;
        bottom = (bottom + shift).min(max_y);
    } else if bottom > max_y {
        let shift = bottom - max_y;
        bottom = max_y;
        top = (top - shift).max(min_y);
    }

    if a_above {
        (top, bottom)
    } else {
        (bottom, top)
    }
}

fn project_series_points(series: &ChartSeries, y_min: i64, y_max: i64) -> Vec<PlottedPoint> {
    let total = series.points.len();
    series
        .points
        .iter()
        .enumerate()
        .map(|(idx, pt)| {
            let fcfa = round_centimes_to_fcfa(pt.value_centimes);
            let formatted = format_fcfa(pt.value_centimes);
            let compact = format_compact_fcfa(fcfa);
            PlottedPoint {
                index: idx,
                x: project_x(idx, total),
                y: project_y(fcfa, y_min, y_max),
                x_label: pt.label.clone(),
                accessible_date: pt.accessible_date.clone(),
                value_centimes: pt.value_centimes,
                aria_label: format!("{} : {formatted}", pt.accessible_date),
                formatted_fcfa: formatted,
                compact_fcfa: compact,
            }
        })
        .collect()
}

fn compute_peak_info(
    primary_points: &[PlottedPoint],
    max_fcfa: i64,
) -> (Option<PlottedPoint>, &'static str, f64) {
    if max_fcfa <= 0 || primary_points.len() <= 1 {
        return (None, "middle", PLOT_TOP);
    }
    let Some(pk) = primary_points
        .iter()
        .max_by_key(|p| p.value_centimes)
        .cloned()
    else {
        return (None, "middle", PLOT_TOP);
    };
    let anchor = if pk.index == 0 {
        "start"
    } else if pk.index + 1 == primary_points.len() {
        "end"
    } else {
        "middle"
    };
    let label_y = (pk.y - 10.0).clamp(14.0, PLOT_BOTTOM - 16.0);
    (Some(pk), anchor, label_y)
}

fn compute_direct_labels(
    primary_name: &str,
    primary_points: &[PlottedPoint],
    comparison: Option<&ChartSeries>,
    comp_points: &[PlottedPoint],
) -> (Option<DirectLabel>, Option<DirectLabel>) {
    match (primary_points.last(), comp_points.last(), comparison) {
        (Some(p_last), Some(c_last), Some(comp)) => {
            let (py, cy) = separate_vertical_labels(
                p_last.y + 4.0,
                c_last.y + 4.0,
                MIN_DIRECT_LABEL_GAP,
                PLOT_TOP + 2.0,
                PLOT_BOTTOM + 4.0,
            );
            let p_name = truncate_series_name(primary_name, 14);
            let c_name = truncate_series_name(&comp.name, 14);
            (
                Some(DirectLabel {
                    x: DIRECT_LABEL_X,
                    y: py,
                    text: format!("{p_name} · {}", p_last.compact_fcfa),
                }),
                Some(DirectLabel {
                    x: DIRECT_LABEL_X,
                    y: cy,
                    text: format!("{c_name} · {}", c_last.compact_fcfa),
                }),
            )
        }
        (Some(p_last), _, _) => {
            let p_name = truncate_series_name(primary_name, 14);
            (
                Some(DirectLabel {
                    x: DIRECT_LABEL_X,
                    y: (p_last.y + 4.0).clamp(PLOT_TOP + 2.0, PLOT_BOTTOM + 4.0),
                    text: format!("{p_name} · {}", p_last.compact_fcfa),
                }),
                None,
            )
        }
        _ => (None, None),
    }
}

/// Calcule toute la géométrie SVG de `LineAreaChart` à partir de séries en centimes (`i64`).
#[must_use]
pub fn build_chart_geometry(
    primary: &ChartSeries,
    comparison: Option<&ChartSeries>,
) -> ChartGeometry {
    if primary.points.is_empty() {
        return ChartGeometry {
            is_empty: true,
            primary_points: Vec::new(),
            comparison_points: Vec::new(),
            primary_polyline: String::new(),
            comparison_polyline: String::new(),
            y_ticks: Vec::new(),
            peak: None,
            peak_anchor: "middle",
            peak_label_y: PLOT_TOP,
            primary_direct_label: None,
            comparison_direct_label: None,
            zero_line_y: None,
            aria_summary: format!("{} : aucune donnée sur la période.", primary.name),
        };
    }

    let mut min_fcfa = 0_i64;
    let mut max_fcfa = 0_i64;
    for pt in primary
        .points
        .iter()
        .chain(comparison.iter().flat_map(|c| c.points.iter()))
    {
        let fcfa = round_centimes_to_fcfa(pt.value_centimes);
        min_fcfa = min_fcfa.min(fcfa);
        max_fcfa = max_fcfa.max(fcfa);
    }

    let max_primary_fcfa = primary
        .points
        .iter()
        .map(|pt| round_centimes_to_fcfa(pt.value_centimes))
        .max()
        .unwrap_or(0);

    let (y_min, y_max, raw_ticks) = compute_nice_ticks(min_fcfa, max_fcfa);
    let y_ticks = raw_ticks
        .into_iter()
        .map(|val| {
            let y = project_y(val, y_min, y_max);
            YAxisTick {
                y,
                label_y: y + 4.0,
                value_fcfa: val,
                label: format_compact_fcfa(val),
            }
        })
        .collect();

    let primary_points = project_series_points(primary, y_min, y_max);
    let comp_points = comparison.map_or_default(|c| project_series_points(c, y_min, y_max));

    let primary_polyline = build_polyline(&primary_points);
    let comparison_polyline = build_polyline(&comp_points);
    let (peak, peak_anchor, peak_label_y) = compute_peak_info(&primary_points, max_primary_fcfa);
    let (primary_direct_label, comparison_direct_label) =
        compute_direct_labels(&primary.name, &primary_points, comparison, &comp_points);

    let zero_line_y = (y_min < 0).then(|| project_y(0, y_min, y_max));
    let last_summary = primary_points
        .last()
        .map_or_else(String::new, |p| p.formatted_fcfa.clone());
    let aria_summary = format!(
        "{} ({} points). Dernier point : {}. Un tableau détaillé est disponible ci-dessous pour les lecteurs d'écran.",
        primary.name,
        primary_points.len(),
        last_summary
    );

    ChartGeometry {
        is_empty: false,
        primary_points,
        comparison_points: comp_points,
        primary_polyline,
        comparison_polyline,
        y_ticks,
        peak,
        peak_anchor,
        peak_label_y,
        primary_direct_label,
        comparison_direct_label,
        zero_line_y,
        aria_summary,
    }
}

fn render_chart_sr_table(p_series: &ChartSeries, c_series: Option<&ChartSeries>) -> impl IntoView {
    view! {
        <table class="ui-sr-only">
            <caption>{format!("Données détaillées : {}", p_series.name)}</caption>
            <thead>
                <tr>
                    <th scope="col">"Date"</th>
                    <th scope="col">{p_series.name.clone()}</th>
                    {c_series.as_ref().map(|c| view! {
                        <th scope="col">{c.name.clone()}</th>
                    })}
                </tr>
            </thead>
            <tbody>
                {p_series.points.iter().enumerate().map(|(idx, pt)| {
                    let p_val = format_fcfa(pt.value_centimes);
                    let c_val = c_series
                        .as_ref()
                        .and_then(|c| c.points.get(idx))
                        .map(|cp| format_fcfa(cp.value_centimes));
                    view! {
                        <tr>
                            <td>{pt.accessible_date.clone()}</td>
                            <td>{p_val}</td>
                            {c_series.as_ref().map(|_| view! {
                                <td>{c_val.clone().unwrap_or_else(|| "—".to_owned())}</td>
                            })}
                        </tr>
                    }
                }).collect_view()}
            </tbody>
        </table>
    }
}

fn render_chart_point(
    pt: PlottedPoint,
    x_label_y: String,
    active_index: ReadSignal<Option<usize>>,
    set_active_index: WriteSignal<Option<usize>>,
) -> impl IntoView {
    let idx = pt.index;
    let cx = format!("{:.1}", pt.x);
    let cy = format!("{:.1}", pt.y);
    let is_selected = move || active_index.get() == Some(idx);
    let on_keydown = move |ev: ev::KeyboardEvent| {
        if ev.key() == "Escape" {
            set_active_index.set(None);
        } else if ev.key() == "Enter" || ev.key() == " " {
            ev.prevent_default();
            set_active_index.set(Some(idx));
        }
    };
    view! {
        <text
            class="ui-chart-axis-text ui-chart-x-tick"
            x=cx.clone()
            y=x_label_y
            text-anchor="middle"
        >
            {pt.x_label}
        </text>
        <g
            class="ui-chart-point"
            class:is-active=is_selected
            tabindex="0"
            role="button"
            aria-label=pt.aria_label
            on:focus=move |_| set_active_index.set(Some(idx))
            on:mouseenter=move |_| set_active_index.set(Some(idx))
            on:blur=move |_| {
                if active_index.get_untracked() == Some(idx) {
                    set_active_index.set(None);
                }
            }
            on:mouseleave=move |_| {
                if active_index.get_untracked() == Some(idx) {
                    set_active_index.set(None);
                }
            }
            on:keydown=on_keydown
        >
            <circle class="ui-chart-point-hit" cx=cx.clone() cy=cy.clone() r="10" />
            <circle class="ui-chart-point-dot" cx=cx cy=cy r="3.5" />
        </g>
    }
}

fn render_chart_svg(
    geom: ChartGeometry,
    active_index: ReadSignal<Option<usize>>,
    set_active_index: WriteSignal<Option<usize>>,
) -> impl IntoView {
    let viewbox = format!("0 0 {VIEWBOX_WIDTH} {VIEWBOX_HEIGHT}");
    let x_label_y = format!("{X_AXIS_LABEL_Y:.1}");
    let point_x_coords: Vec<String> = geom
        .primary_points
        .iter()
        .map(|pt| format!("{:.1}", pt.x))
        .collect();

    view! {
        <svg
            class="ui-chart-svg"
            viewBox=viewbox
            role="img"
            aria-label=geom.aria_summary
        >
            {geom.y_ticks.into_iter().map(|tick| {
                let y = format!("{:.1}", tick.y);
                let ly = format!("{:.1}", tick.label_y);
                let x1 = format!("{GRID_LEFT:.1}");
                let x2 = format!("{GRID_RIGHT:.1}");
                let lx = format!("{Y_AXIS_LABEL_X:.1}");
                let tick_lbl = tick.label.replace(NARROW_NO_BREAK_SPACE, "\u{00A0}");
                view! {
                    <line class="ui-chart-grid-line" x1=x1 y1=y.clone() x2=x2 y2=y />
                    <text class="ui-chart-axis-text ui-chart-y-tick" x=lx y=ly text-anchor="end">
                        {tick_lbl}
                    </text>
                }
            }).collect_view()}

            {move || active_index.get().and_then(|idx| point_x_coords.get(idx).cloned()).map(|gx| {
                let y1 = format!("{PLOT_TOP:.1}");
                let y2 = format!("{PLOT_BOTTOM:.1}");
                view! {
                    <line class="ui-chart-hover-guide" x1=gx.clone() y1=y1 x2=gx y2=y2 />
                }
            })}

            {geom.zero_line_y.map(|zy| {
                let y = format!("{zy:.1}");
                let x1 = format!("{GRID_LEFT:.1}");
                let x2 = format!("{GRID_RIGHT:.1}");
                view! {
                    <line class="ui-chart-zero-line" x1=x1 y1=y.clone() x2=x2 y2=y />
                }
            })}

            {(!geom.comparison_polyline.is_empty()).then(|| view! {
                <polyline
                    class="ui-chart-line-comparison"
                    points=geom.comparison_polyline
                />
            })}

            <polyline
                class="ui-chart-line-primary"
                points=geom.primary_polyline
            />

            {geom.peak.map(|pk| {
                let cx = format!("{:.1}", pk.x);
                let cy = format!("{:.1}", pk.y);
                let py = format!("{:.1}", geom.peak_label_y);
                let label = format!("Pic {}", pk.compact_fcfa.replace(NARROW_NO_BREAK_SPACE, "\u{00A0}"));
                view! {
                    <circle class="ui-chart-dot-peak" cx=cx.clone() cy=cy r="4.5" />
                    <text class="ui-chart-peak-label" x=cx y=py text-anchor=geom.peak_anchor>
                        {label}
                    </text>
                }
            })}

            {geom.primary_direct_label.map(|lbl| {
                let lx = format!("{:.1}", lbl.x);
                let ly = format!("{:.1}", lbl.y);
                let txt = lbl.text.replace(NARROW_NO_BREAK_SPACE, "\u{00A0}");
                view! {
                    <text class="ui-chart-direct-label ui-chart-direct-label--primary" x=lx y=ly>
                        {txt}
                    </text>
                }
            })}

            {geom.comparison_direct_label.map(|lbl| {
                let lx = format!("{:.1}", lbl.x);
                let ly = format!("{:.1}", lbl.y);
                let txt = lbl.text.replace(NARROW_NO_BREAK_SPACE, "\u{00A0}");
                view! {
                    <text class="ui-chart-direct-label ui-chart-direct-label--comparison" x=lx y=ly>
                        {txt}
                    </text>
                }
            })}

            {geom.primary_points.into_iter().map(|pt| {
                render_chart_point(pt, x_label_y.clone(), active_index, set_active_index)
            }).collect_view()}
        </svg>
    }
}

/// Graphique linéaire SVG pur sans dégradé avec étiquettes directes et tableau alternatif `.ui-sr-only`.
#[component]
pub fn LineAreaChart(
    #[prop(into)] title: String,
    #[prop(into)] primary: Signal<ChartSeries>,
    #[prop(optional, into)] comparison: Signal<Option<ChartSeries>>,
    #[prop(optional, into)] loading: Signal<bool>,
    #[prop(default = "Aucune vente sur cette période")] empty_message: &'static str,
) -> impl IntoView {
    let geometry = Memo::new(move |_| {
        let p = primary.get();
        let c = comparison.get();
        build_chart_geometry(&p, c.as_ref())
    });
    let (active_index, set_active_index) = signal::<Option<usize>>(None);
    let section_aria_label = title.clone();

    view! {
        <section class="ui-chart" aria-label=section_aria_label>
            <div class="ui-chart-head">
                <h3 class="ui-chart-title">{title}</h3>
                <p class="ui-chart-readout tnum" aria-live="polite">
                    {move || {
                        let g = geometry.get();
                        if loading.get() || g.is_empty {
                            return None;
                        }
                        if let Some(idx) = active_index.get()
                            && let Some(pt) = g.primary_points.get(idx)
                        {
                            let comp_part = g
                                .comparison_points
                                .get(idx)
                                .map_or_default(|c| format!(" · comparé à {}", c.formatted_fcfa));
                            return Some(format!(
                                "{} : {}{}",
                                pt.accessible_date, pt.formatted_fcfa, comp_part
                            ));
                        }
                        Some("Survolez ou tabulez un point pour lire le détail exact.".to_owned())
                    }}
                </p>
            </div>

            {move || {
                if loading.get() {
                    return view! {
                        <Skeleton kind=SkeletonKind::Card aria_label="Chargement du graphique" />
                    }
                    .into_any();
                }

                let geom = geometry.get();
                if geom.is_empty {
                    return view! {
                        <EmptyState
                            illustration=EmptyIllustration::SearchEmpty
                            title=empty_message
                            description="Sélectionnez une autre période ou un autre dépôt."
                            compact=true
                        />
                    }
                    .into_any();
                }

                let p_series = primary.get_untracked();
                let c_series = comparison.get_untracked();
                let p_last_text = geom
                    .primary_direct_label
                    .as_ref()
                    .map_or_default(|d| d.text.clone());
                let c_last_text = geom
                    .comparison_direct_label
                    .as_ref()
                    .map(|d| d.text.clone());

                view! {
                    <div class="ui-chart-body">
                        <div class="ui-chart-mobile-legend" aria-hidden="true">
                            <span class="ui-chart-mobile-item ui-chart-mobile-item--primary">
                                <span class="ui-chart-swatch ui-chart-swatch--solid"></span>
                                <span>{p_last_text}</span>
                            </span>
                            {c_last_text.map(|txt| view! {
                                <span class="ui-chart-mobile-item ui-chart-mobile-item--comparison">
                                    <span class="ui-chart-swatch ui-chart-swatch--dashed"></span>
                                    <span>{txt}</span>
                                </span>
                            })}
                        </div>
                        {render_chart_svg(geom, active_index, set_active_index)}
                        {render_chart_sr_table(&p_series, c_series.as_ref())}
                    </div>
                }
                .into_any()
            }}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(label: &str, centimes: i64) -> ChartPoint {
        ChartPoint::new(label, format!("{label} déc."), centimes)
    }

    #[test]
    fn compact_fcfa_rounding_and_units_match_rg01() {
        let s = NARROW_NO_BREAK_SPACE;
        assert_eq!(format_compact_fcfa_from_centimes(0), "0");
        assert_eq!(format_compact_fcfa_from_centimes(49), "0");
        assert_eq!(format_compact_fcfa_from_centimes(50), "1");
        assert_eq!(
            format_compact_fcfa_from_centimes(128_475_000),
            format!("1,3{s}M")
        );
        assert_eq!(
            format_compact_fcfa_from_centimes(100_000_000),
            format!("1{s}M")
        );
        assert_eq!(
            format_compact_fcfa_from_centimes(50_000_000),
            format!("500{s}k")
        );
        assert_eq!(
            format_compact_fcfa_from_centimes(99_990_000),
            format!("1{s}M")
        );
        assert_eq!(
            format_compact_fcfa_from_centimes(-558_000),
            format!("−5{s}580")
        );
        assert_eq!(
            format_compact_fcfa_from_centimes(-5_580_000),
            format!("−56{s}k")
        );
    }

    #[test]
    fn empty_series_returns_empty_geometry() {
        let primary = ChartSeries::new("Cette sem.", vec![]);
        let geom = build_chart_geometry(&primary, None);
        assert!(geom.is_empty);
        assert_eq!(geom.primary_points, Vec::<PlottedPoint>::new());
        assert_eq!(geom.primary_polyline, "");
    }

    #[test]
    fn zero_primary_with_positive_comparison_suppresses_peak_zero_label() {
        let primary = ChartSeries::new(
            "Cette sem.",
            vec![pt("Mar 8", 0), pt("Mer 9", 0), pt("Lun 14", 0)],
        );
        let comparison = ChartSeries::new(
            "Sem. préc.",
            vec![
                pt("Mar 8", 5_000_000),
                pt("Mer 9", 15_000_000),
                pt("Lun 14", 0),
            ],
        );
        let geom = build_chart_geometry(&primary, Some(&comparison));
        assert!(geom.peak.is_none());
    }

    #[test]
    fn flat_zero_series_avoids_division_by_zero_and_keeps_valid_svg() {
        let primary = ChartSeries::new(
            "Cette sem.",
            vec![pt("Mar 8", 0), pt("Mer 9", 0), pt("Jeu 10", 0)],
        );
        let geom = build_chart_geometry(&primary, None);
        assert!(!geom.is_empty);
        assert_eq!(geom.primary_points.len(), 3);
        assert!(geom.peak.is_none());
        for p in &geom.primary_points {
            assert!((p.y - PLOT_BOTTOM).abs() < 0.01);
        }
    }

    #[test]
    fn single_point_and_negative_values_stay_inside_viewbox() {
        let primary = ChartSeries::new("Ajustement", vec![pt("Lun 14", -5_000_000)]);
        let geom = build_chart_geometry(&primary, None);
        assert!(!geom.is_empty);
        assert_eq!(geom.primary_points.len(), 1);
        let p = &geom.primary_points[0];
        assert!(p.x >= PLOT_LEFT && p.x <= PLOT_RIGHT);
        assert!(p.y >= PLOT_TOP && p.y <= PLOT_BOTTOM);
        assert!(geom.zero_line_y.is_some());
    }

    #[test]
    fn direct_labels_separate_when_series_finish_at_same_value() {
        let primary = ChartSeries::new(
            "Cette sem.",
            vec![
                pt("Mar 8", 80_000_000),
                pt("Sam 12", 141_280_000),
                pt("Lun 14", 128_475_000),
            ],
        );
        let comparison = ChartSeries::new(
            "Sem. préc.",
            vec![
                pt("Mar 8", 70_000_000),
                pt("Sam 12", 105_000_000),
                pt("Lun 14", 128_475_000),
            ],
        );
        let geom = build_chart_geometry(&primary, Some(&comparison));
        assert!(!geom.is_empty);
        let p_lbl = geom.primary_direct_label.as_ref().map_or(0.0, |d| d.y);
        let c_lbl = geom.comparison_direct_label.as_ref().map_or(0.0, |d| d.y);
        assert!((p_lbl - c_lbl).abs() >= MIN_DIRECT_LABEL_GAP - 0.1);
        assert_eq!(
            geom.peak.as_ref().map(|p| p.x_label.as_str()),
            Some("Sam 12")
        );
    }

    #[test]
    fn separate_vertical_labels_respects_bounds_at_top_and_bottom() {
        let (a, b) = separate_vertical_labels(30.0, 30.0, 22.0, 30.0, 142.0);
        assert!(a >= 30.0 && b <= 142.0);
        assert!((b - a).abs() >= 22.0 - 0.01);

        let (a2, b2) = separate_vertical_labels(142.0, 140.0, 22.0, 30.0, 142.0);
        assert!(a2 >= 30.0 && b2 <= 142.0);
        assert!((b2 - a2).abs() >= 22.0 - 0.01);
    }
}
