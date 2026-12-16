# SunuStock — Plan d'implémentation Lot B2 (`sunustock-ui` & `AppShell`)

> **Statut : PLAN VALIDATION REQUISE — ZÉRO CODE B2 À CE STADE.**  
> Branche cible : `feature/frontend-foundation` (après validation des amendements B1).  
> Sources de vérité : [api-coverage.md](../design/api-coverage.md), [permissions-matrix.md](../permissions-matrix.md), [review-checklist.md](../design/review-checklist.md), [components.md](../design/components.md), [dashboard.html](../design/prototype/dashboard.html), [pos.html](../design/prototype/pos.html), [tokens.css](../design/prototype/tokens.css).

---

## Principes directeurs issus de l'audit P01 et du skill `frontend-design`

1. **Aucune dépendance JS tierce** pour les modales, infobulles, tableaux ou graphiques : tout est écrit en Rust/Leptos + SVG inline + CSS basé exclusivement sur [tokens.css](../design/prototype/tokens.css).
2. **Zéro attribut `style="..."` inline** (garde CI `check-frontend-inline-styles.py`) : les largeurs/positions dynamiques des barres, graphiques ou tooltips passent par SVG (`viewBox`, attributs géométriques `x`, `y`, `d`) ou par classes CSS / variables CSS pilotées proprement via DOM (`setProperty`) ou classes utilitaires discrètes.
3. **Budget WASM maîtrisé :** chaque livraison (`B2a`, `B2b`, `B2c`) mesure l'impact réel sur un build `--features design-system` hors production ; la baseline de `frontend/wasm-budget.json` reste protégée en production et sera révisée explicitement uniquement lors du branchement des pages au Lot C (cible toujours `<= 350 KiB` gzip).
4. **Règle typographique & copie :** casse phrase, zéro flèche `→` décorative sur les liens/boutons, montants formatés via `sunustock_shared::money` (`RG-01`, séparateur `\u{202F}`, `FCFA` atténué, `Option<i64>` pour masquer les coûts au `Seller`).

---

## Livraison B2a — Superpositions & retours (`Dialog` / `Drawer`, `Toast`, `Tooltip`)

### Porte de qualité B2a (bloquante avant passage à B2b)
- `just lint-frontend` vert (avec et sans `design-system`).
- Tests navigateur `wasm_browser.rs` + Playwright `verify-b2a.mjs` verts : piège à focus (`Tab` / `Shift+Tab`), fermeture `Escape`, fond `inert`, retour du focus au déclencheur, `Toast` erreur persistant (`aria-live="assertive"`), `Tooltip` clavier `focusin` + `Escape`.
- 6 captures vérifiées (`360×800`, `768×1024`, `1440×900`, clair & sombre) avec `0` débordement horizontal, `0` erreur console et `0` violation CSP.

### 1. `Dialog`, `ConfirmDialog` et `Drawer` (`frontend/ui/src/overlay.rs`)

- **API Leptos proposée :**
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
  pub enum DialogSize { Sm, #[default] Md, Lg } // 420 px / 560 px / 720 px

  #[component]
  pub fn Dialog(
      #[prop(into)] open: Signal<bool>,
      on_close: Callback<()>,
      #[prop(into)] title: Signal<String>,
      #[prop(default = DialogSize::Md)] size: DialogSize,
      #[prop(optional, into)] description: Signal<Option<String>>,
      #[prop(optional, into)] close_on_backdrop: Signal<bool>, // défaut true sauf submitting
      children: ChildrenFn,
  ) -> impl IntoView

  #[component]
  pub fn ConfirmDialog(
      #[prop(into)] open: Signal<bool>,
      on_confirm: Callback<()>,
      on_cancel: Callback<()>,
      #[prop(into)] title: Signal<String>,
      #[prop(into)] message: Signal<String>,
      #[prop(default = "Confirmer")] confirm_label: &'static str,
      #[prop(default = "Annuler")] cancel_label: &'static str,
      #[prop(default = ButtonVariant::Primary)] confirm_variant: ButtonVariant,
      #[prop(optional, into)] submitting: Signal<bool>,
  ) -> impl IntoView

  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
  pub enum DrawerPlacement { #[default] Right, BottomSheetMobile }

  #[component]
  pub fn Drawer(
      #[prop(into)] open: Signal<bool>,
      on_close: Callback<()>,
      #[prop(into)] title: Signal<String>,
      #[prop(default = DrawerPlacement::BottomSheetMobile)] placement: DrawerPlacement,
      children: ChildrenFn,
  ) -> impl IntoView
  ```
- **Helper fond inerte & focus trap (`frontend/ui/src/a11y.rs` étendu) :**
  - À l'ouverture (`open == true`), capture `document().active_element()` dans un `StoredValue<Option<web_sys::HtmlElement>, LocalStorage>`.
  - Applique `inert = true` (attribut `inert`) sur le conteneur principal `<div data-app-shell-root>` (en dehors du portail/couche `overlay-root` placée en fin de `<body>`), empêchant tout clic ou focus en arrière-plan y compris via lecteur d'écran.
  - Place le focus sur le premier élément focalisable du dialogue (ou sur le conteneur `[role="dialog"]` en `tabindex="-1"`).
  - Intercepte `Tab` / `Shift+Tab` pour boucler strictement entre le premier et le dernier élément focalisable non désactivé du dialogue.
  - Sur fermeture (`open` passe à `false`, bouton `×`, `Escape` ou clic fond), retire `inert` et restitue `.focus()` à l'élément déclencheur mémorisé (s'il est toujours connecté au DOM).
- **États :** `closed`, `open`, `submitting` (sur `ConfirmDialog` : `Button` en `loading=true`, fermeture `Escape` et clic fond suspendus pendant soumission réseau).
- **ARIA :** `role="dialog"`, `aria-modal="true"`, `aria-labelledby="<id-titre>"`, `aria-describedby` optionnel si `description` présent ; bouton fermer avec `aria-label="Fermer la fenêtre"`.
- **Clavier :** `Escape` ferme ; `Tab`/`Shift+Tab` piégés ; `Enter` active le bouton focalisé.
- **Renvoi prototype :** [pos.html](../design/prototype/pos.html) (feuille basse/modale d'encaissement `#checkout-sheet` et confirmation de vente) et future confirmation d'annulation de bon de commande / acquittement.

### 2. `ToastProvider`, `ToastService` et `Toast` (`frontend/ui/src/toast.rs`)

- **API Leptos proposée :**
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ToastAction {
      pub label: String, // ex. "Annuler"
      pub on_click: Callback<()>,
  }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ToastOptions {
      pub tone: Tone, // Info, Success, Warning, Danger
      pub title: Option<String>,
      pub message: String,
      pub duration_ms: Option<u32>, // ignoré et forcé à None si tone == Tone::Danger
      pub action: Option<ToastAction>,
  }

  #[derive(Clone, Copy)]
  pub struct ToastContext { /* RwSignal<Vec<ToastEntry>> (plafonné à 4 entrées) */ }

  impl ToastContext {
      pub fn push(&self, opts: ToastOptions) -> u64;
      pub fn dismiss(&self, id: u64);
      pub fn info(&self, msg: impl Into<String>);
      pub fn success(&self, msg: impl Into<String>);
      pub fn error(&self, title: impl Into<String>, msg: impl Into<String>);
  }

  #[component]
  pub fn ToastProvider(children: Children) -> impl IntoView
  ```
- **Comportement strict des erreurs & action « Annuler » :**
  - Si `tone == Tone::Danger`, le timer d'auto-fermeture est **désactivé de force** (`duration_ms` toujours ignoré) : une erreur ne disparaît jamais toute seule.
  - Pour `Info`/`Success`/`Warning`, durée par défaut `4 500 ms` (suspendue au survol / focus clavier dans le toast).
  - Si `ToastAction` est fourni (ex. « Annuler » lors d'un retrait panier ou d'un archivage), le clic déclenche l'action puis ferme le toast ; la pile conserve au plus `4` notifications visibles (éviction FIFO des toasts non critiques en premier).
- **États :** `visible` (max 4, bas-droite `>= 768 px`, haut centré `< 768 px`), `paused` (survol/focus), `dismissed`.
- **ARIA :** deux régions dédiées toujours montées dans le DOM :
  - `<div class="ui-toast-region" aria-live="polite" aria-relevant="additions">` pour `Info` / `Success` (`role="status"`).
  - `<div class="ui-toast-region" aria-live="assertive" aria-relevant="additions">` pour `Warning` / `Danger` (`role="alert"`).
- **Clavier :** bouton d'action et bouton « Fermer » focalisables (`44×44 px` minimum sur mobile) ; `Escape` lorsque le focus est dans un toast le ferme.
- **Renvoi prototype :** [pos.html](../design/prototype/pos.html#L120) (`#pos-feedback` « Vente enregistrée · Wave », retour ajout article) et futurs retours d'actions API.

### 3. `Tooltip` simple (`frontend/ui/src/tooltip.rs`)

- **API Leptos proposée :**
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
  pub enum TooltipPlacement { #[default] Top, Bottom }

  #[component]
  pub fn Tooltip(
      #[prop(into)] text: Signal<String>, // texte court non interactif uniquement
      #[prop(default = TooltipPlacement::Top)] placement: TooltipPlacement,
      children: Children,
  ) -> impl IntoView
  ```
- **Contraintes de sobriété & accessibilité :**
  - Contenu textuel bref uniquement (**jamais de boutons, liens ni données critiques** à l'intérieur : sur écran tactile sans survol, l'information critique reste dans le libellé ou l'aide du composant).
  - Rendu déclaratif via classes CSS et `data-open` (zéro `style=` inline).
- **États :** `closed`, `open` (sur `mouseenter`/`focusin` et fermé sur `mouseleave`/`focusout`/`Escape`).
- **ARIA & Clavier :** conteneur déclencheur portant `aria-describedby="<tip-id>"` ; bulle portant `id="<tip-id>"` et `role="tooltip"` ; `Escape` ferme immédiatement la bulle sans consommer le focus.
- **Renvoi prototype :** libellés complets des icônes de barre latérale repliée (`.sidebar-collapsed`) et boutons icône seule (cloche, thème).

### Tests & Captures B2a prévus
- **Tests (`wasm_browser.rs` + `frontend/e2e/verify-b2a.mjs`) :** piège `Tab`/`Shift+Tab`, `Escape`, attribut `inert` appliqué/retiré sur l'arrière-plan, retour exact du focus au bouton déclencheur, `Toast` `Danger` toujours présent après `6 s` alors que `Success` se ferme, action « Annuler » appelée, `aria-live="polite"` vs `"assertive"`, `Tooltip` ouvert au `Tab` et fermé sur `Escape`.
- **Captures :** `docs/design/screenshots/lot-b2a/b2a-{light,dark}-{360,768,1440}.png` (Dialog ouvert + Drawer feuille basse à `360 px` + Toast empilés + Tooltip actif).

### Risques B2a (max 5)
1. **Conflit z-index / empilement** entre `Dialog`, `Drawer` et `Toast` -> *Recommandation :* couches CSS fixes en variables (`--z-drawer: 40`, `--z-dialog: 50`, `--z-toast: 60`) et gestion d'une pile de modales ouvertes (seule la modale de plus haut niveau répond à `Escape`).
2. **Focus perdu si le déclencheur est démonté** pendant que le `ConfirmDialog` est ouvert -> *Recommandation :* vérifier `el.is_connected()` avant `.focus()`, sinon fallback sur `#main-content`.
3. **Scroll du `<body>` derrière un `Dialog`/`Drawer` mobile** -> *Recommandation :* classe CSS `.is-scroll-locked` (`overflow: hidden`) sur `<body>` quand le compteur de superpositions ouvertes > 0.
4. **Auto-dismiss d'un `Toast` sur erreur réseau transitoire** -> *Recommandation :* forcer `duration_ms = None` dans le constructeur même si l'appelant passe un délai pour `Tone::Danger`.
5. **Coût WASM des closures `EventListener` Web** -> *Recommandation :* factoriser un helper unique `on_keydown_escape` / focus-trap dans `a11y.rs` plutôt que de dupliquer dans `Dialog` et `Drawer`.

---

## Livraison B2b — Données & Visualisation (`DataTable`, `KpiCard`, `LineAreaChart`)

### Porte de qualité B2b (bloquante avant passage à B2c)
- `just lint-frontend` vert.
- Tests prouvant : zéro tri local sur données paginées (seul `on_sort` est émis vers l'API), formatage FCFA par `MoneyDisplay` (`Option<i64>`), transformation sous `768 px` sans `scrollWidth > innerWidth`, `KpiCard` conforme à la Variante A (sans rangée de 4 cartes identiques), `LineAreaChart` avec tableau `.ui-sr-only`, valeurs en centimes (`i64`) et étiquettes lisibles sans collision.
- 6 captures vérifiées (`360×800`, `768×1024`, `1440×900`, clair & sombre) avec flou `8 px` et niveaux de gris consignés dans `docs/design/review-log.md`.

### 1. `DataTable` (`frontend/ui/src/table.rs`)

- **API Leptos proposée :**
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum SortDirection { Asc, Desc }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct SortState {
      pub column_key: String,
      pub direction: SortDirection,
  }

  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
  pub enum ColumnAlign { #[default] Left, Right, Center }

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum TableDensity { Comfortable, Compact }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct TableColumn {
      pub key: String,
      pub label: String, // casse phrase obligatoire
      pub align: ColumnAlign,
      pub sortable: bool,
      pub mobile_priority: bool, // conservé en en-tête de carte < 768 px
  }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct CursorPagination {
      pub has_prev: bool,
      pub has_next: bool,
      pub prev_cursor: Option<String>,
      pub next_cursor: Option<String>,
      pub page_summary: Option<String>, // ex. "5 derniers mouvements"
  }

  #[derive(Debug, Clone)]
  pub enum TableState<T: Clone + 'static> {
      Loading { expected_rows: usize },
      Error { title: String, message: String, on_retry: Option<Callback<()>> },
      Empty { title: String, description: String, illustration: EmptyIllustration },
      Ready(Vec<T>),
  }

  #[component]
  pub fn DataTable<T, RowFn, KeyFn>(
      #[prop(into)] caption: String,
      columns: Vec<TableColumn>,
      #[prop(into)] state: Signal<TableState<T>>,
      key_fn: KeyFn,
      row_cells: RowFn, // rend les cellules (ex. MoneyDisplay pour les colonnes argent alignées à droite)
      #[prop(optional, into)] sort: Signal<Option<SortState>>,
      #[prop(optional)] on_sort: Option<Callback<SortState>>,
      #[prop(optional, into)] pagination: Signal<Option<CursorPagination>>,
      #[prop(optional)] on_page: Option<Callback<String>>,
      #[prop(optional)] sticky_header: bool,
      #[prop(optional)] row_action: Option<Callback<T>>,
  ) -> impl IntoView
  where
      T: Clone + 'static,
      KeyFn: Fn(&T) -> String + Copy + 'static,
      RowFn: Fn(&T) -> Vec<AnyView> + Copy + 'static
  ```
- **Garanties métier & ergonomiques :**
  - **Tri et pagination API uniquement :** `DataTable` ne trie jamais le `Vec<T>` en mémoire ; cliquer un `<th scope="col">` triable invoque `on_sort.run(...)` pour relancer la requête API avec les nouveaux paramètres, et les boutons Précédent/Suivant émettent le curseur (`on_page`).
  - **En-tête fixe (`sticky_header`):** `position: sticky; top: 0` sur `<thead> th` dans un conteneur borné `.ui-table-scroll`.
  - **Colonnes d'argent :** alignées à droite (`ColumnAlign::Right`), utilisant `MoneyDisplay` (`Option<i64>`).
  - **Responsive `< 768 px` :** transformation purement CSS du `<table>` sémantique (les `<tr>` deviennent des cartes empilées `display: block` séparées par un filet, chaque `<td>` portant `data-label="<col.label>"` affiché via `::before` — zéro duplication de DOM et zéro scroll horizontal du corps de page).
- **États :** `Loading` (`SkeletonKind::TableRows`), `Error` (`AlertBanner` + bouton « Réessayer »), `Empty` (`EmptyState` filtré ou initial), `Ready`.
- **ARIA & Clavier :** `<table>`, `<caption>` (`.ui-sr-only` si titre visuel externe), `<th scope="col">` + `aria-sort="ascending|descending|none"` avec `<button>` natif dans `<th>` ; pagination avec `aria-label="Pagination du tableau"`.
- **Renvoi prototype :** [dashboard.html](../design/prototype/dashboard.html) (tableau des 5 derniers mouvements avec onglets `Tout | Ventes | Réceptions | Ajustements` et lien « Voir tout »), [prototype.css](../design/prototype/prototype.css).

### 2. `KpiCard` (`frontend/ui/src/kpi.rs`)

- **API Leptos proposée :**
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
  pub enum KpiHierarchy {
      /// Chiffre dominant (Variante A : filet latérite 24 px, taille --text-hero).
      Hero,
      /// Indicateur secondaire (taille --text-kpi).
      #[default]
      Standard,
      /// Variante dense pour rails ou tiroirs.
      Compact,
  }

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum DeltaTrend { Up, Down, Flat }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct KpiDelta {
      pub bps: i32, // variation en points de base depuis l'API (ex. +1420 -> "+14,2 %")
      pub comparison_label: String, // ex. "vs dimanche"
      pub trend: DeltaTrend,
      pub favorable: Option<bool>, // sémantique optionnelle (None = neutre)
  }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum KpiValue {
      Money(Option<i64>), // centimes (None => non rendu / masqué RBAC, jamais 0 FCFA)
      Count { value: i64, unit: &'static str },
      PercentBps(i32),
  }

  #[component]
  pub fn KpiCard(
      #[prop(into)] label: String,
      #[prop(into)] value: Signal<KpiValue>,
      #[prop(default = KpiHierarchy::Standard)] hierarchy: KpiHierarchy,
      #[prop(optional, into)] delta: Signal<Option<KpiDelta>>,
      #[prop(optional, into)] subtitle: Signal<Option<String>>,
      #[prop(optional, into)] loading: Signal<bool>,
  ) -> impl IntoView
  ```
- **Contraintes anti-générique :**
  - `KpiCard` représente **un indicateur isolé** paramétré par `hierarchy` (`Hero`, `Standard`, `Compact`). Aucun composant `KpiRow` / grille de 4 cartes égales n'est créé.
  - Si `KpiValue::Money(None)`, aucun `"0 FCFA"` n'est rendu (mention neutre ou section masquée côté parent selon le rôle `Seller`).
  - La variation (`KpiDelta`) affiche toujours une flèche vectorielle (`↑`/`↓`/`→`) + signe (`+`/`−`) + texte de comparaison (`vs dimanche`) pour ne jamais reposer sur le vert/rouge seuls.
- **États :** `ready`, `loading` (`Skeleton`), `masked` (`Money(None)`).
- **ARIA :** `<article class="ui-kpi ...">` avec libellé textuel normal (`casse phrase`), icône flèche `aria-hidden="true"` doublée du texte explicite (`+14,2 % vs dimanche`).
- **Renvoi prototype :** [dashboard.html#L125-L155](../design/prototype/dashboard.html#L125-L155) (bloc `hero-sales` + sous-métriques `Valeur du stock disponible` et `Marge estimée 30 j` séparées par filets `1 px` dans une unique `SurfacePanel`).

### 3. `LineAreaChart` (`frontend/ui/src/chart.rs`)

- **API Leptos proposée :**
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ChartPoint {
      pub label: String,         // ex. "Mar 8", "Mer 9", ..., "Lun 14"
      pub accessible_date: String,
      pub value_centimes: i64,   // fourni strictement en centimes exacts
  }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ChartSeries {
      pub name: String, // ex. "Cette semaine", "Semaine précédente"
      pub points: Vec<ChartPoint>,
  }

  #[component]
  pub fn LineAreaChart(
      #[prop(into)] title: String,         // titre-conclusion ou intitulé factuel
      #[prop(into)] primary: Signal<ChartSeries>,
      #[prop(optional, into)] comparison: Signal<Option<ChartSeries>>,
      #[prop(optional, into)] loading: Signal<bool>,
      #[prop(default = "Aucune vente sur cette période")] empty_message: &'static str,
  ) -> impl IntoView
  ```
- **Règles graphiques strictes (Arbitrage prototype + `review-checklist.md`) :**
  - **SVG pur** (`viewBox="0 0 760 170"`, calcul géométrique en arithmétique `i128`/`f64` uniquement pour coordonnées SVG finales après arrondi `RG-01` sur les libellés).
  - **Zéro dégradé (`<linearGradient>`)**, zéro légende séparée : étiquettes directes en bout de courbe (`Cette sem. · ...` / `Sem. préc. · ...`) à la taille du texte courant (`--text-sm` / `--text-body`), dans un couloir droit dégagé avant les graduations de l'axe Y alignées à droite (`x = 756`, `text-anchor="end"`) pour empêcher tout chevauchement.
  - **Jamais de couleur seule :** courbe principale trait plein `stroke-width="2.75"`, courbe de comparaison trait pointillé `stroke-width="1.75" stroke-dasharray="5 4"`, points de sommet avec étiquette directe et état `:focus-visible` clavier pour lire le détail d'un jour (`aria-label`).
  - **Alternative accessible :** `<svg role="img" aria-label=summary>` accompagné d'un `<table>` HTML complet en `.ui-sr-only` listant chaque jour (`Date`, `Série courante (FCFA)`, `Série précédente (FCFA)`) pour les lecteurs d'écran.
- **États :** `ready`, `loading` (`Skeleton`), `empty` (`EmptyState` compact).
- **Clavier :** chaque marqueur de jour peut être tabulé (`tabindex="0"`, `role="graphics-symbol"` ou bouton SVG transparent) pour afficher l'annotation du point au focus clavier et la fermer sur `Escape`.
- **Renvoi prototype :** [dashboard.html](../design/prototype/dashboard.html) (graphique `Mar 8 – Lun 14`, pic `Sam 12`, sans dégradé ni collision axe Y).

### Tests & Captures B2b prévus
- **Tests (`ui/src/*` + `wasm_browser.rs` + `verify-b2b.mjs`) :** calcul géométrique SVG (série vide, série plate à 0 FCFA, valeurs négatives/nulles, absence de chevauchement étiquettes/axe Y), parité FCFA centimes → libellé SVG, `DataTable` vérifiant que `on_sort`/`on_page` sont appelés sans réordonner le vecteur localement, `MoneyDisplay(None)` n'affiche jamais `0 FCFA`, `<table>` transformé en cartes sans scroll horizontal à `360 px`, présence du tableau `.ui-sr-only` dans `LineAreaChart`.
- **Captures :** `docs/design/screenshots/lot-b2b/b2b-{light,dark}-{360,768,1440}.png` (tableau de bord Variante A assemblé avec `KpiCard` + `LineAreaChart` + `DataTable` + états vide/chargement).

### Risques B2b (max 5)
1. **Collision des étiquettes directes de `LineAreaChart`** quand les deux fins de courbe sont proches -> *Recommandation :* algorithme d'espacement vertical minimal (`>= 18 px` entre étiquettes) + couloir horizontal fixe avant l'axe Y (`x <= 540` sur `760`).
2. **Largeur des montants FCFA dans `DataTable` sur tablette (`768 px`)** -> *Recommandation :* `white-space: nowrap` sur `.ui-ledger-amount`, troncature propre uniquement sur le libellé produit long avec texte complet en carte `< 768 px`.
3. **Recalcul fréquent du SVG sur signaux** -> *Recommandation :* `Memo::new` sur la géométrie SVG pour ne recalculer que quand la série change.
4. **Incohérence entre tri serveur et flèche `aria-sort`** -> *Recommandation :* l'état `SortState` est une prop contrôlée par le parent (source unique issue de la requête API réussie).
5. **Contraste insuffisant de la courbe pointillée en mode sombre** -> *Recommandation :* utiliser `--text-secondary` (`#BCC7C2`, contraste `> 8:1` sur `#131E1B`) et valider via `check-design-tokens-contrast.py` / capture niveaux de gris.

---

## Livraison B2c — Coquille applicative (`AppShell` : `Sidebar`, `Topbar`, menu mobile, rôles & hook P17)

### Porte de qualité B2c (bloquante avant Lot C)
- `just lint-frontend` et `check-prod-no-design-system.py` verts.
- Tests prouvant : filtrage strict des liens de navigation pour `Admin`, `StockManager` et `Seller` (aucune route coûts/fournisseurs/audit exposée au `Seller`), sélecteur de dépôt fail-closed, `OfflineBanner` réactif à `online`/`offline`, déclenchement du `LogoutCleanupHook` lors de `SessionManager::logout()` / perte de session, ordre mobile `< 768 px` pour `StockManager` (urgences avant KPI), zéro débordement à `360 px` et zoom `200 %`.
- 6 captures vérifiées (`360×800`, `768×1024`, `1440×900`, clair & sombre).

### 1. Navigation filtrée par rôle & contrat `api-coverage.md` (`frontend/app/src/routes.rs`)

Table unique dérivée directement de [api-coverage.md](../design/api-coverage.md) et [permissions-matrix.md](../permissions-matrix.md) :

| Entrée `NavItem` | Route cible | `Admin` | `StockManager` | `Seller` | Note API / cloisonnement |
| :--- | :--- | :---: | :---: | :---: | :--- |
| **Activité du jour** | `/` | Oui | Oui | Oui | `/analytics/summary` (sans coûts pour `Seller`) |
| **Caisse comptoir** | `/pos` | Oui | Oui | Oui | `/products`, `/stock/sales` (option a : `cash`, `wave`, `orange_money`) |
| **Catalogue** | `/products` | Oui | Oui | Lecture | Prix d'achat CUMP masqué au `Seller` (`None`) |
| **Stock & Mouvements** | `/movements` | Oui | Oui | Lecture dépôt | `/stock/movements`, `/stock/levels` cloisonnés par `user_warehouses` |
| **Alertes** | `/alerts` | Oui | Oui | Bandeau dépôt | `SellerAlertBannerDto` uniquement pour `Seller` (`GET /alerts`) |
| **Approvisionnements** | `/purchase-orders` | Oui | Oui | **Non** | `403` Vendeur (`po:read`) |
| **Exports & Rapports** | `/reports` | Oui | Oui | **Non** | `403` Vendeur (`reports:export`) |
| **Audit & Admin** | `/admin` | Oui | **Non** | **Non** | Utilisateurs, règles d'alertes, notifications, audit (`Admin` uniquement) |

> **Point d'attention `api-coverage.md` :** aucune entrée globale « Paiements Wave » n'apparaît dans le menu principal tant qu'il n'existe pas d'endpoint `GET /api/v1/payments` global (les paiements restent accessibles dans la fiche d'un bon de commande).

### 2. Composants `AppShell` (`frontend/ui/src/shell.rs` + câblage `frontend/app/src/layouts/`)

- **API Leptos proposée (`sunustock-ui`) :**
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct NavEntry {
      pub id: String,
      pub href: String,
      pub label: String,
      pub icon: IconKind,
      pub badge_count: Option<u32>, // utilisé uniquement pour alertes critiques ouvertes
      pub mobile_primary: bool,     // max 4 entrées en BottomTabBar (+ bouton "Plus")
  }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct WarehouseChoice {
      pub id: String, // "all" uniquement si Admin (ou >1 dépôts autorisés)
      pub label: String,
  }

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
      #[prop(into)] offline_state: Signal<OfflineState>,
      on_logout: Callback<()>,
      #[prop(optional)] page_actions: Option<Children>, // ex. bouton menu mobile ou recherche catalogue
      children: Children,
  ) -> impl IntoView
  ```
- **Sous-structures internes :**
  - `SkipLink` en premier enfant du `<body>` / shell (`href="#main-content"`).
  - `Sidebar` (`>= 1024 px`) : colonne Mangrove `#134E4A` rétractable (`232 px` ↔ `64 px`), préférence locale mémorisée en RAM ou liste blanche `sunustock.sidebar`, active via barre latérite `3 px` + `aria-current="page"`.
  - `Topbar` (`56 px`) : bouton menu tablette (`768–1023 px` ouvrant un `Drawer`), lien rapide recherche catalogue `/products` (sans `CommandPalette` hors périmètre), sélecteur de dépôt (`Select`), cloche d'alertes (ouvrant le `Drawer` d'alertes), bascule thème `ThemeMode`, menu utilisateur (rôle + changement de mot de passe + déconnexion).
  - `BottomTabBar` (`< 768 px`) : `<= 4` onglets primaires (`Accueil`, `Caisse`, `Stock`, `Alertes`) + bouton « Plus » ouvrant le `Drawer` de navigation complète. Masquable sur la vue `Ticket` active de la caisse (`hide_mobile_dock` via contexte) conformément à la checklist.
  - `OfflineBanner` placé juste sous la `Topbar`, branché sur `window` (`online` / `offline`) et `navigator.onLine`.
  - `<main id="main-content" tabindex="-1">` recevant le focus sur changement de route majeur ou clic sur `SkipLink`.
- **Point d'accroche de purge à la déconnexion (préparation P17 — ADR de session) :**
  - Définir dans `frontend/app/src/session/` :
    ```rust
    pub type LogoutCleanupFn = std::rc::Rc<dyn Fn()>;
    ```
    et une méthode `SessionManager::register_logout_cleanup(&self, hook: LogoutCleanupFn)` (ou trait `SessionCleanupHook`).
  - Exécuter tous les hooks enregistrés dans un seul endroit central lors de `SessionManager::logout()` **et** lors de la réception de `CrossTabMessage::LoggedOut` ou d'une perte de session `401` définitive.
  - En B2c/Lot C, le shell enregistre un hook qui réinitialise les caches d'état en mémoire (dépôt sélectionné, alertes mises en cache) ; en **P17**, la file hors ligne IndexedDB liée à l'utilisateur connecté s'y branchera sans modifier `AppShell` ni `SessionManager`.
- **États :** `sidebar_expanded` / `sidebar_collapsed`, `mobile_drawer_open`, `warehouse_unassigned` (message fail-closed `RG-23` si `warehouses.is_empty()` pour `StockManager`/`Seller`), `OfflineState::Online | Offline | Syncing`.
- **ARIA & Clavier :** `<aside aria-label="Navigation principale">`, `<nav aria-label="Navigation secondaire">` (mobile), `aria-current="page"`, `aria-expanded` sur le bouton replier la barre latérale et sur le menu utilisateur/mobile, `Escape` referme les menus/tiroirs, `Tab` suit l'ordre `SkipLink → Topbar → Sidebar → Main`.
- **Renvoi prototype :** [dashboard.html#L21-L112](../design/prototype/dashboard.html#L21-L112) et [pos.html#L21-L88](../design/prototype/pos.html#L21-L88).

### Tests & Captures B2c prévus
- **Tests (`app/src/routes.rs`, `wasm_browser.rs`, Playwright) :** filtrage exhaustif des 8 entrées pour `Role::Admin`, `Role::StockManager`, `Role::Seller` ; gestionnaire sans dépôt affecté → message fail-closed ; bascule `offline` / `online` → apparition/disparition d'`OfflineBanner` ; appel effectif des `LogoutCleanupFn` à la déconnexion et sur propagation inter-onglets ; `AppShell` à `360×800`, `768×1024`, `1440×900` et zoom `200 %` (`0` overflow horizontal, cible tactile `>= 44 px`).
- **Captures :** `docs/design/screenshots/lot-b2c/b2c-{light,dark}-{360,768,1440}.png` (vue `Admin` desktop `1440`, tablette `768` avec drawer, mobile `360` avec barre d'onglets basse et bandeau hors ligne).

### Risques B2c (max 5)
1. **Désynchronisation du harnais Lot A avec `AppShell`** lors du passage de `lib.rs` au routeur -> *Recommandation :* ne remplacer le harnais Lot A qu'au Lot C ou conserver les `data-testid` de session jusqu'à la migration complète de `run-lot-a-e2e.mjs`.
2. **Coût en octets WASM de `leptos_router`** vs petit routeur maison -> *Recommandation :* mesurer l'écart gzip sur une branche test avant de figer `leptos_router` en B2c/Lot C.
3. **Fuite visuelle d'entrées de menu ou d'appels API non autorisés au `Seller`** -> *Recommandation :* source unique de vérité par rôle dans `routes.rs` (utilisée à la fois pour afficher les liens et pour bloquer la route par garde UI en `403`, en plus du contrôle API réel).
4. **Doubles boutons sur mobile en caisse (`BottomTabBar` + dock panier)** -> *Recommandation :* propriété/signal `hide_bottom_tabs` activé quand l'écran caisse affiche sa barre d'encaissement ou l'onglet `Ticket`.
5. **Hook de purge P17 bloquant ou synchrone si IndexedDB asynchrone** -> *Recommandation :* le hook déclenche le nettoyage immédiat de la RAM et lance la purge asynchrone de la file locale avant d'afficher l'écran de connexion (ou attend la promesse si P17 exige une barrière stricte avant changement d'utilisateur).

---

## `CommandPalette` — HORS PÉRIMÈTRE (proposé « après P16 »)

La palette de commandes `Ctrl+K` / `⌘K` reste **explicitement hors périmètre du Lot B2 et du P16** :
- **Justification :**
  1. Sur mobile d'entrée de gamme à Ziguinchor (`360 px`), `Ctrl+K` n'a pas d'usage clavier et la recherche directe dans le catalogue (`SearchField` sur `/products` et `/pos`) répond déjà au besoin terrain.
  2. Comme relevé dans [api-coverage.md](../design/api-coverage.md#L32), l'API actuelle permet de chercher les produits (`GET /api/v1/products?q=...`, `GET /api/v1/products/by-barcode/{code}`), mais **ne supporte pas `q` sur `GET /api/v1/purchase-orders`**.
- **Estimation de coût si ajoutée après P16 :**
  - **Poids WASM :** ~`6 à 12 KiB` gzip estimés (composant combobox `role="combobox"`, `aria-activedescendant`, debounce `gloo-timers`, raccourci global clavier `keydown` sur `document`, plus éventuelle requête `PurchaseOrderSummary` si étendue). *(Estimation à confirmer par mesure au moment de l'implémentation.)*
  - **Backend / API :** 0 jour si limitée aux routes + produits (`GET /api/v1/products?q=...`), +`1 à 2 jours` si étendue à la recherche textuelle de bons de commande (`q` + index trigramme `pg_trgm` + OpenAPI).
  - **Développement frontend & QA :** ~`2 à 3 jours` (gestion complète ARIA 1.2 `combobox` + `listbox`, surlignage clavier `↑`/`↓`/`Enter`/`Escape`, tests navigateur clavier et cloisonnement des résultats par rôle).
  - **Maintenance :** moyenne (synchronisation des raccourcis et des routes à chaque nouvelle page).
