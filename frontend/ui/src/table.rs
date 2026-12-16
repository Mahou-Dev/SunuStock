//! Tableau de données sémantique (`DataTable`) piloté par l'API (tri & pagination curseur).
//!
//! Garanties :
//! - Aucun tri local : cliquer un en-tête triable émet `on_sort` avec le prochain `SortState`
//!   sans jamais modifier l'ordre du `Vec<T>` en mémoire.
//! - Colonnes monétaires alignées à droite (`ColumnAlign::Right`, `tabular-nums`, `MoneyDisplay`).
//! - Transformation purement CSS en cartes empilées sous `768 px` (`data-label`) sans
//!   duplication DOM ni défilement horizontal du corps de page.
//! - États explicites `Loading`, `Error`, `Empty`, `Ready`.

use crate::button::{Button, ButtonVariant};
use crate::feedback::{AlertBanner, EmptyIllustration, EmptyState};
use crate::icons::{Icon, IconKind};
use crate::surface::{Skeleton, SkeletonKind};
use crate::tokens::{Size, Tone};
use leptos::ev;
use leptos::prelude::*;
use std::sync::Arc;

/// Sens du tri côté API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

impl SortDirection {
    const fn toggle(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }

    const fn aria_sort(self) -> &'static str {
        match self {
            Self::Asc => "ascending",
            Self::Desc => "descending",
        }
    }
}

/// État courant du tri contrôlé par l'API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortState {
    pub column_key: String,
    pub direction: SortDirection,
}

impl SortState {
    /// Crée un état de tri initial.
    #[must_use]
    pub fn new(column_key: impl Into<String>, direction: SortDirection) -> Self {
        Self {
            column_key: column_key.into(),
            direction,
        }
    }
}

/// Alignement horizontal d'une colonne de tableau.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColumnAlign {
    #[default]
    Left,
    Right,
    Center,
}

impl ColumnAlign {
    const fn cell_class(self) -> &'static str {
        match self {
            Self::Left => "ui-table-cell--left",
            Self::Right => "ui-table-cell--right",
            Self::Center => "ui-table-cell--center",
        }
    }
}

/// Densité verticale d'affichage du tableau.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TableDensity {
    #[default]
    Comfortable,
    Compact,
}

impl TableDensity {
    const fn css_class(self) -> &'static str {
        match self {
            Self::Comfortable => "ui-table--comfortable",
            Self::Compact => "ui-table--compact",
        }
    }
}

/// Définition d'une colonne de `DataTable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumn {
    pub key: String,
    /// Libellé en casse phrase obligatoire.
    pub label: String,
    pub align: ColumnAlign,
    pub sortable: bool,
    /// Conservé en tête visuelle sur carte mobile (`< 768 px`).
    pub mobile_priority: bool,
}

impl TableColumn {
    /// Crée une colonne alignée à gauche, non triable par défaut.
    #[must_use]
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            align: ColumnAlign::Left,
            sortable: false,
            mobile_priority: false,
        }
    }

    /// Définit l'alignement de la colonne (`Right` pour quantités et montants FCFA).
    #[must_use]
    pub const fn with_align(mut self, align: ColumnAlign) -> Self {
        self.align = align;
        self
    }

    /// Active l'en-tête triable piloté par l'API.
    #[must_use]
    pub const fn sortable(mut self) -> Self {
        self.sortable = true;
        self
    }

    /// Marque la colonne comme prioritaire en rendu carte mobile.
    #[must_use]
    pub const fn mobile_priority(mut self) -> Self {
        self.mobile_priority = true;
        self
    }
}

/// Métadonnées de pagination par curseur retournées par l'API.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CursorPagination {
    pub has_prev: bool,
    pub has_next: bool,
    pub prev_cursor: Option<String>,
    pub next_cursor: Option<String>,
    pub page_summary: Option<String>,
}

/// État explicite du contenu de `DataTable`.
#[derive(Debug, Clone)]
pub enum TableState<T: Clone + Send + Sync + 'static> {
    Loading {
        expected_rows: usize,
    },
    Error {
        title: String,
        message: String,
        on_retry: Option<Callback<()>>,
    },
    Empty {
        title: String,
        description: String,
        illustration: EmptyIllustration,
    },
    Ready(Vec<T>),
}

/// Calcule le prochain `SortState` lors du clic sur une colonne triable.
///
/// La première activation sur une nouvelle colonne démarre en ordre descendant (`Desc`)
/// si ce n'est pas la colonne courante, sinon alterne `Asc` / `Desc`.
#[must_use]
pub fn next_sort_state(current: Option<&SortState>, clicked_key: &str) -> SortState {
    match current {
        Some(cur) if cur.column_key == clicked_key => {
            SortState::new(clicked_key, cur.direction.toggle())
        }
        _ => SortState::new(clicked_key, SortDirection::Desc),
    }
}

/// Retourne la valeur WAI-ARIA `aria-sort` d'une colonne triable.
#[must_use]
pub fn aria_sort_value(current: Option<&SortState>, column_key: &str) -> &'static str {
    match current {
        Some(cur) if cur.column_key == column_key => cur.direction.aria_sort(),
        _ => "none",
    }
}

fn sort_indicator_glyph(current: Option<&SortState>, column_key: &str) -> &'static str {
    match current {
        Some(cur) if cur.column_key == column_key => match cur.direction {
            SortDirection::Asc => "↑",
            SortDirection::Desc => "↓",
        },
        _ => "↕",
    }
}

fn render_table_header(
    cols: Vec<TableColumn>,
    sort: Signal<Option<SortState>>,
    on_sort: Option<Callback<SortState>>,
) -> impl IntoView {
    view! {
        <thead>
            <tr>
                {cols.into_iter().map(|col| {
                    let col_key = col.key.clone();
                    let col_key_aria = col_key.clone();
                    let col_key_glyph = col_key.clone();
                    let col_key_click = col_key;
                    let align_cls = col.align.cell_class();
                    let th_cls = if col.sortable {
                        format!("ui-table-th ui-table-th--sortable {align_cls}")
                    } else {
                        format!("ui-table-th {align_cls}")
                    };
                    let aria_sort = move || {
                        col.sortable.then(|| aria_sort_value(sort.get().as_ref(), &col_key_aria))
                    };

                    view! {
                        <th scope="col" class=th_cls aria-sort=aria_sort>
                            {if col.sortable {
                                view! {
                                    <button
                                        type="button"
                                        class="ui-table-sort-btn"
                                        on:click=move |_| {
                                            if let Some(cb) = on_sort {
                                                let next = next_sort_state(
                                                    sort.get_untracked().as_ref(),
                                                    &col_key_click,
                                                );
                                                cb.run(next);
                                            }
                                        }
                                    >
                                        <span>{col.label.clone()}</span>
                                        <span class="ui-table-sort-glyph" aria-hidden="true">
                                            {move || sort_indicator_glyph(sort.get().as_ref(), &col_key_glyph)}
                                        </span>
                                    </button>
                                }
                                .into_any()
                            } else {
                                view! { <span>{col.label.clone()}</span> }.into_any()
                            }}
                        </th>
                    }
                }).collect_view()}
            </tr>
        </thead>
    }
}

fn render_table_rows<T, KeyFn, RowFn>(
    rows: Vec<T>,
    col_labels: &[(String, &'static str, bool)],
    key_fn: &KeyFn,
    row_cells: &RowFn,
    row_action: Option<Callback<T>>,
) -> impl IntoView
where
    T: Clone + Send + Sync + 'static,
    KeyFn: Fn(&T) -> String,
    RowFn: Fn(&T) -> Vec<AnyView>,
{
    rows.into_iter()
        .map(|row| {
            let row_key = key_fn(&row);
            let cells = row_cells(&row);
            let row_for_click = row.clone();
            let row_for_key = row;
            let interactive = row_action.is_some();
            let tr_cls = if interactive {
                "ui-table-row ui-table-row--interactive"
            } else {
                "ui-table-row"
            };

            view! {
                <tr
                    class=tr_cls
                    data-row-key=row_key
                    tabindex=interactive.then_some("0")
                    on:click=move |_| {
                        if let Some(cb) = row_action {
                            cb.run(row_for_click.clone());
                        }
                    }
                    on:keydown=move |ev: ev::KeyboardEvent| {
                        if ev.key() == "Enter"
                            && let Some(cb) = row_action
                        {
                            ev.prevent_default();
                            cb.run(row_for_key.clone());
                        }
                    }
                >
                    {cells.into_iter().enumerate().map(|(idx, cell_view)| {
                        let (lbl, align_cls, prio) = col_labels
                            .get(idx)
                            .cloned()
                            .unwrap_or_else(|| (String::new(), "ui-table-cell--left", false));
                        let cell_cls = format!("ui-table-cell {align_cls}");
                        view! {
                            <td
                                class=cell_cls
                                data-label=lbl
                                data-mobile-priority=prio.then_some("true")
                            >
                                <div class="ui-table-cell-inner">{cell_view}</div>
                            </td>
                        }
                    }).collect_view()}
                </tr>
            }
        })
        .collect_view()
}

fn render_table_pagination(
    pag: CursorPagination,
    on_page: Option<Callback<String>>,
) -> impl IntoView {
    let prev_cursor = pag.prev_cursor;
    let next_cursor = pag.next_cursor;
    let can_prev = pag.has_prev && prev_cursor.is_some();
    let can_next = pag.has_next && next_cursor.is_some();

    view! {
        <nav class="ui-table-pagination" aria-label="Pagination du tableau">
            {pag.page_summary.map(|s| view! {
                <span class="ui-table-page-summary tnum">{s}</span>
            })}
            <div class="ui-table-page-actions">
                <Button
                    variant=ButtonVariant::Secondary
                    size=Size::Sm
                    disabled=!can_prev
                    on_click=Callback::new(move |_| {
                        if let (Some(cb), Some(cursor)) = (on_page, prev_cursor.clone()) {
                            cb.run(cursor);
                        }
                    })
                >
                    <Icon kind=IconKind::ChevronLeft size=Size::Sm />
                    <span>"Précédent"</span>
                </Button>
                <Button
                    variant=ButtonVariant::Secondary
                    size=Size::Sm
                    disabled=!can_next
                    on_click=Callback::new(move |_| {
                        if let (Some(cb), Some(cursor)) = (on_page, next_cursor.clone()) {
                            cb.run(cursor);
                        }
                    })
                >
                    <span>"Suivant"</span>
                    <Icon kind=IconKind::ChevronRight size=Size::Sm />
                </Button>
            </div>
        </nav>
    }
}

/// Tableau sémantique `<table>` avec tri/pagination délégués à l'API et cartes mobiles `< 768 px`.
#[component]
pub fn DataTable<T, RowFn, KeyFn>(
    #[prop(into)] caption: String,
    columns: Vec<TableColumn>,
    #[prop(into)] state: Signal<TableState<T>>,
    key_fn: KeyFn,
    row_cells: RowFn,
    #[prop(optional, into)] sort: Signal<Option<SortState>>,
    #[prop(optional)] on_sort: Option<Callback<SortState>>,
    #[prop(optional, into)] pagination: Signal<Option<CursorPagination>>,
    #[prop(optional)] on_page: Option<Callback<String>>,
    #[prop(optional)] sticky_header: bool,
    #[prop(default = TableDensity::Comfortable)] density: TableDensity,
    #[prop(optional)] row_action: Option<Callback<T>>,
) -> impl IntoView
where
    T: Clone + Send + Sync + 'static,
    KeyFn: Fn(&T) -> String + Send + Sync + 'static,
    RowFn: Fn(&T) -> Vec<AnyView> + Send + Sync + 'static,
{
    let key_fn = Arc::new(key_fn);
    let row_cells = Arc::new(row_cells);
    let columns = StoredValue::new(columns);

    let scroll_class = if sticky_header {
        "ui-table-scroll ui-table-scroll--sticky"
    } else {
        "ui-table-scroll"
    };
    let table_class = format!("ui-table {}", density.css_class());

    view! {
        <div class="ui-table-wrap">
            {move || {
                match state.get() {
                    TableState::Loading { expected_rows } => view! {
                        <Skeleton
                            kind=SkeletonKind::TableRows(expected_rows)
                            aria_label="Chargement des lignes du tableau"
                        />
                    }
                    .into_any(),
                    TableState::Error { title, message, on_retry } => view! {
                        <div class="ui-table-error">
                            <AlertBanner
                                tone=Tone::Danger
                                title=title
                                message=Signal::stored(message)
                            />
                            {on_retry.map(|cb| view! {
                                <div class="ui-table-error-actions">
                                    <Button
                                        variant=ButtonVariant::Secondary
                                        size=Size::Sm
                                        on_click=Callback::new(move |_| cb.run(()))
                                    >
                                        <Icon kind=IconKind::Refresh size=Size::Sm />
                                        <span>"Réessayer"</span>
                                    </Button>
                                </div>
                            })}
                        </div>
                    }
                    .into_any(),
                    TableState::Empty { title, description, illustration } => view! {
                        <EmptyState
                            illustration=illustration
                            title=title
                            description=description
                            compact=true
                        />
                    }
                    .into_any(),
                    TableState::Ready(rows) if rows.is_empty() => view! {
                        <EmptyState
                            illustration=EmptyIllustration::SearchEmpty
                            title="Aucune donnée"
                            description="Aucun enregistrement ne correspond aux critères sélectionnés."
                            compact=true
                        />
                    }
                    .into_any(),
                    TableState::Ready(rows) => {
                        let cols = columns.get_value();
                        let col_labels: Vec<(String, &'static str, bool)> = cols
                            .iter()
                            .map(|c| (c.label.clone(), c.align.cell_class(), c.mobile_priority))
                            .collect();
                        let key_fn_ref = Arc::clone(&key_fn);
                        let row_cells_ref = Arc::clone(&row_cells);

                        view! {
                            <div class=scroll_class>
                                <table class=table_class.clone()>
                                    <caption class="ui-sr-only">{caption.clone()}</caption>
                                    {render_table_header(cols, sort, on_sort)}
                                    <tbody>
                                        {render_table_rows(
                                            rows,
                                            &col_labels,
                                            key_fn_ref.as_ref(),
                                            row_cells_ref.as_ref(),
                                            row_action,
                                        )}
                                    </tbody>
                                </table>
                            </div>
                        }
                        .into_any()
                    }
                }
            }}

            {move || pagination.get().map(|pag| render_table_pagination(pag, on_page))}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_sort_state_toggles_and_switches_columns_deterministically() {
        let s1 = next_sort_state(None, "occurred_at");
        assert_eq!(s1, SortState::new("occurred_at", SortDirection::Desc));
        assert_eq!(aria_sort_value(Some(&s1), "occurred_at"), "descending");
        assert_eq!(aria_sort_value(Some(&s1), "amount"), "none");

        let s2 = next_sort_state(Some(&s1), "occurred_at");
        assert_eq!(s2, SortState::new("occurred_at", SortDirection::Asc));
        assert_eq!(aria_sort_value(Some(&s2), "occurred_at"), "ascending");

        let s3 = next_sort_state(Some(&s2), "amount");
        assert_eq!(s3, SortState::new("amount", SortDirection::Desc));
        assert_eq!(aria_sort_value(Some(&s3), "occurred_at"), "none");
        assert_eq!(aria_sort_value(Some(&s3), "amount"), "descending");
    }
}
