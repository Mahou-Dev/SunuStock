# Performance & Budget Frontend WASM (`Lots A, B, C, P16A, P16B, P16C, P16D & P16E`)

Ce document consigne les mesures réelles du bundle client `SunuStock` (`frontend/app`, cible `wasm32-unknown-unknown`, profil `release`).

## 1. Objectifs et garde-fous CI

| Indicateur | Valeur / Seuil | Source de contrôle |
|---|---|---|
| Cible WASM compressé (premier chargement) | **<= 350 KiB** (`358 400 o`) | `frontend/wasm-budget.json` |
| Plafond dur CI (gzip -9) | **<= 500 KiB** (`512 000 o`) | `scripts/check-wasm-budget.py` |
| Tolérance de régression par PR | **<= +10 %** par rapport à la baseline | `scripts/check-wasm-budget.py` |
| Lighthouse mobile (3G, `/login`) | **>= 90** (mesure CDP 3G simulée au **Lot C** ; CLI `lighthouse` absente localement) | Critère FE6 |

## 2. Mesures réelles observées (`trunk build --release`)

### Évolution du binaire `.wasm` et projection `sunustock-ui` (Amendement B1-7)

| Étape / Configuration | Brut | `gzip -9` | `brotli q=11` | Part de la cible `350 KiB` | Statut |
|---|---:|---:|---:|---:|---|
| **A1** (coquille vide + `sunustock-shared`) | `54 444 o` (`53.2 KiB`) | `22 992 o` (`22.5 KiB`) | `19 544 o` (`19.1 KiB`) | `6.4 %` | Historique |
| **A5/A6** (client `gloo-net`, session RAM, Web Locks / `BroadcastChannel`, harnais Lot A) | `293 087 o` (`286.2 KiB`) | `121 770 o` (`118.9 KiB`) | `102 048 o` (`99.7 KiB`) | `34.0 %` | Baseline `wasm-budget.json` |
| **B1/B2 Production actuelle** (sans feature `design-system`, avec `SkipLink`, `routes.rs`, `LogoutCleanupFn` et `sunustock-shared::money`) | **`293 737 o` (`286.9 KiB`)** | **`122 325 o` (`119.5 KiB`)** | **`102 626 o` (`100.2 KiB`)** | **`34.1 %`** (`23.9 %` du plafond `500 KiB`) | **Vert en CI** (`+0.46 %` vs baseline) |
| **B1 Projection (tous composants `sunustock-ui` liés)** via build `--features design-system` *(hors prod)* | `519 514 o` (`507.3 KiB`) | `211 454 o` (`206.5 KiB`) | `170 940 o` (`166.9 KiB`) | `59.0 %` (`41.3 %` du plafond `500 KiB`) | Historique |
| **B2a Projection (B1 + `Dialog`, `Drawer`, `Toast`, `Tooltip` liés)** via build `--features design-system` *(hors prod)* | `600 686 o` (`586.6 KiB`) | `245 536 o` (`239.8 KiB`) | `197 403 o` (`192.8 KiB`) | `68.5 %` (`48.0 %` du plafond `500 KiB`) | Historique |
| **B2b Projection (B1 + B2a + `KpiCard`, `LineAreaChart`, `DataTable` liés)** via build `--features design-system` *(hors prod)* | `757 281 o` (`739.5 KiB`) | `311 805 o` (`304.5 KiB`) | `246 718 o` (`240.9 KiB`) | `87.0 %` (`60.9 %` du plafond `500 KiB`) | Historique |
| **B2c Projection (B1 + B2a + B2b + `AppShell` liés)** via build `--features design-system` *(hors prod)* | `875 602 o` (`855.1 KiB`) | `356 949 o` (`348.6 KiB`) | `279 731 o` (`273.2 KiB`) | `99.6 %` (`69.7 %` du plafond `500 KiB`) | Historique |
| **Lot C Production (`sunustock-app` complet : `LoginPage`, `ChangePasswordDialog`, `AppShell`, `WorkspaceRouteView`, pages `403`/`404`/`500`, routeur History zéro dépendance)** | `631 148 o` (`616.4 KiB`) | `256 554 o` (`250.5 KiB`) | `206 292 o` (`201.5 KiB`) | `71.6 %` (`50.1 %` du plafond `500 KiB`) | Historique |
| **P16A initial (avant démonomorphisation `ApiClient`)** | `944 051 o` (`921.9 KiB`) | `381 277 o` (`372.3 KiB`) | `299 026 o` (`292.0 KiB`) | `106.4 %` (`74.5 %` du plafond `500 KiB`) | Mesure intermédiaire |
| **P16A Production (`DashboardPage` connecté : `KpiCard`, `LineAreaChart`, `DataTable`, `Tabs`, `Dialog` export PDF/XLSX, `ApiClient` non-générique)** | `922 051 o` (`900.4 KiB`) | `374 261 o` (`365.5 KiB`) | `295 464 o` (`288.5 KiB`) | `104.4 %` (`73.1 %` du plafond `500 KiB`) | Historique |
| **P16B initial (avant regroupement des signaux `PosPage`)** | `1 119 027 o` (`1 092.8 KiB`) | `453 333 o` (`442.7 KiB`) | `354 031 o` (`345.7 KiB`) | `126.5 %` (`88.5 %` du plafond `500 KiB`) | Mesure intermédiaire |
| **P16B Production (`PosPage` connecté : recherche/scan EAN-13, `CategoryTree`, `ProductDto`, `SaleDto` + idempotence, signaux regroupés sans `Memo`/`HashMap`)** | `1 097 956 o` (`1 072.2 KiB`) | `445 877 o` (`435.4 KiB`) | `348 742 o` (`340.6 KiB`) | `124.4 %` (`87.1 %` du plafond `500 KiB`) | Historique |
| **P16C Production (`ProductsPage` connecté : CRUD, `DataTable` tri/pagination curseur, tiroir fiche + `Drawer`, modale `Dialog` + `ConfirmDialog`, photo `Blob`/`FormData`)** | `1 233 366 o` (`1 204.5 KiB`) | `499 575 o` (`487.9 KiB`) | `387 686 o` (`378.6 KiB`) | `139.4 %` (`97.6 %` du plafond `500 KiB`) | **Baseline `wasm-budget.json`** |
| **Passe Refactorisation UX/UI (`refactor/frontend-ux-ui` : regroupement FCFA visible, `BrandMark` unifié, densité utilisateur, correction pic `LineAreaChart`, suppression CSS mort `.lot-a-*`, microcopie)** | `1 248 326 o` (`1 219.1 KiB`) | `506 131 o` (`494.3 KiB`) | `392 740 o` (`383.5 KiB`) | `141.2 %` (`98.9 %` du plafond `500 KiB`) | Historique |
| **P16D initial (avant démonomorphisation `DataTable`, avec `MovementsPage` sans `erase_components`)** | `1 458 364 o` (`1 424.2 KiB`) | `586 048 o` (`572.3 KiB`) | `448 287 o` (`437.8 KiB`) | `163.5 %` (`114.5 %` du plafond `500 KiB`) | Mesure intermédiaire |
| **P16D Production (`MovementsPage` complet + démonomorphisation `DataTable` + `--cfg=erase_components`)** | **`1 230 931 o` (`1 202.1 KiB`)** | **`471 491 o` (`460.4 KiB`)** | **`362 612 o` (`354.1 KiB`)** | **`131.6 %`** (`92.1 %` du plafond `500 KiB`, `-5.6 %` vs baseline P16C) | Historique |
| **P16E initial (avant factorisation sélecteurs, dégénérification `ApiClient` et unification `Icon`)** | `1 367 000+ o` | `519 913 o` (`507.7 KiB`) | `—` | `145.1 %` (`101.5 %` du plafond `500 KiB`) | Mesure intermédiaire |
| **P16E Production (`AlertsPage` 3 niveaux RBAC + factorisation `<select>`/`<input>`/pagination + `ApiClient` non-générique + `Icon` chemin unique + `wasm-opt --converge`)** | **`1 326 467 o` (`1 295.4 KiB`)** | **`511 027 o` (`499.0 KiB`)** | **`389 276 o` (`380.2 KiB`)** | **`142.6 %`** (`99.8 %` du plafond `500 KiB`, `+8.4 %` vs P16D) | **Nouvelle baseline `wasm-budget.json`** |

> **Décision & optimisation au Lot P16E :** l'ajout de l'écran Alertes, règles de seuils et file de notifications (`AlertsPage` : 3 onglets RBAC, 3 `DataTable`, formulaire de règles complet AL5, supervision `notification_outbox` et 3 nouveaux DTO `sunustock-shared`) a initialement porté le bundle à `519 913 o` (`507.7 KiB`) `gzip-9`, au-dessus du plafond dur `512 000 o`. Quatre optimisations sans aucun impact fonctionnel ni modification du plafond CI ont ramené le binaire sous les `500 KiB` :
> 1. **`console_error_panic_hook`** restreint à `#[cfg(debug_assertions)]` (`frontend/app/src/lib.rs`).
> 2. **Mutualisation des sélecteurs, champs texte, pieds de modales et pagination curseur** entre `alerts.rs`, `movements.rs` et `products.rs`.
> 3. **Dégénérification des futures internes de `ApiClient`** (`get_auth_text`, `get_text_with_opts`, `post_auth_no_body_text`, `post_serialized_text`) + `--converge` dans `frontend/app/index.html` (`-3 999 o` `gzip-9`).
> 4. **Unification d'`Icon` (`frontend/ui/src/icons.rs`)** via `const fn icon_path_data` sur un unique `<path>` SVG (`-1 454 o` `gzip-9` supplémentaires), portant la taille finale à **`511 027 o` (`499.0 KiB`) `gzip-9`** et **`389 276 o` (`380.2 KiB`) `brotli-11`**. Note de vigilance avant `P16F` (Approvisionnements & Paiements) : la marge sous `512 000 o` n'étant plus que de `973 o` `gzip-9`, le prochain lot nécessitera un découpage/mutualisation supplémentaire (ou révision architecturale planifiée).

> **Décision & optimisation au Lot P16D :** l'ajout complet de l'écran Stock & Mouvements (`MovementsPage` : 3 onglets, 3 `DataTable`, tiroir lots `Drawer`, 4 modales unifiées dans `Dialog`, `ConfirmDialog`, pagination curseur et export XLSX) a initialement porté le binaire à `586 048 o` (`572.3 KiB`) `gzip-9`, dépassant le plafond dur CI de `512 000 o`. Deux optimisations structurelles ont résolu ce dépassement sans toucher au plafond CI :
> 1. **Démonomorphisation de `DataTable`** (`frontend/ui/src/table.rs`) via `render_data_table_inner` (`-2 149 o` `gzip-9` avant même `MovementsPage`).
> 2. **Activation de `--cfg=erase_components`** dans `frontend/.cargo/config.toml` (support officiel Leptos 0.8 réduisant l'explosion de types de vues génériques `Tachys`), ramenant l'ensemble du bundle à **`471 491 o` (`460.4 KiB`) `gzip-9`** (`-114 557 o` vs P16D initial, soit `-27.5 KiB` sous la baseline P16C) et **`362 612 o` (`354.1 KiB`) `brotli-11`**. Parallèlement, `strip = true` a été retiré de `[profile.release]` au profit de `wasm-opt --strip-debug --strip-producers` pour préserver la section `target_features` attendue par `wasm-bindgen`. La baseline de `frontend/wasm-budget.json` est mise à jour pour `P16D`.

> **Décision & vigilance au Lot P16C :** l'ajout du module Catalogue (`ProductsPage`, formulaires `CreateProductRequest`/`UpdateProductRequest`, `Drawer` de fiche détaillée, `Dialog`/`ConfirmDialog`, prévisualisation photo par `Blob` URL et upload `FormData`) augmente le binaire de `+53 698 o` `gzip-9` (`+12.04 %` vs `P16B`) tout en restant sous le plafond dur CI de `512 000 o` (`500 KiB`) à **`499 575 o` `gzip-9` (`487.9 KiB`)** et **`387 686 o` `brotli-11` (`378.6 KiB`)**. Avant d'ajouter `P16D` (`/movements`), une passe de factorisation/splitting (`wasm` ou mutualisation des modales/tableaux) sera nécessaire pour conserver de la marge sous `512 000 o` (`500 KiB`). La baseline de `frontend/wasm-budget.json` est mise à jour pour `P16C`.

> **Décision routeur & budget au Lot P16A :** le branchement des composants analytiques (`KpiCard`, `LineAreaChart`, `DataTable`, `Tabs`, `Dialog`) et de 5 désérialiseurs DTO `sunustock-shared` a porté le `.wasm` initial à `381 277 o` (`gzip-9`). La démonomorphisation du cœur HTTP (`send_text_with_401_retry` / `send_text_once` non génériques dans `frontend/app/src/api/client.rs`) a réduit le binaire de **`22 000 o` bruts** (`-7 016 o` `gzip-9`), amenant le binaire à **`288.5 KiB` en `brotli-11`** (servi en compression native par `sunustock-api`, sous la cible `350 KiB`) et **`365.5 KiB` en `gzip-9`**.
>
> **Décision & optimisation au Lot P16B :** l'ajout de la caisse comptoir (`PosPage`, `EmptyState`, `CategoryTreeResponse`, `ProductListResponse`, `SaleDto`, `CreateSaleRequest`) a initialement porté le `.wasm` à `1 119 027 o` (`453 333 o` `gzip-9`). Le regroupement des 24 `RwSignal` en `7` signaux (`PosCatalogState`, `PosCheckoutState`), la suppression de `HashMap` et des `Memo::new` par tuile, et la séparation des deux écrans d'encaissement en fonctions `AnyView` ont réduit le binaire de **`21 071 o` bruts** (`-7 456 o` `gzip-9`, `-5 289 o` `brotli-11`), amenant la livraison à **`340.6 KiB` en `brotli-11`** (sous la cible `350 KiB` sur le réseau via `CompressionLayer`) et **`435.4 KiB` en `gzip-9`** (sous le plafond dur CI `512 000 o` / `500 KiB` défini par `FE6`). La baseline de `frontend/wasm-budget.json` est mise à jour en conséquence pour surveiller la suite (`P16C`+).

### Détail des artefacts de production (`frontend/dist/` — `refactor/frontend-ux-ui`)

| Artefact | Rôle / Cache (`ADR-0007`) | Brut | `gzip -9` | `brotli q=11` |
|---|---|---:|---:|---:|
| `sunustock-app-522e3d39f40e9ac8_bg.wasm` | Logique applicative WASM (`immutable`) | `1 248 326 o` | `506 131 o` | `392 740 o` |
| `sunustock-app-7ca86f50985e6fba.js` | Glue JS générée par `wasm-bindgen 0.2.130` (`immutable`) | `29 450 o` | `7 513 o` | `6 440 o` |
| `app-d8216af6a881f2ab.css` | `tokens.css` + Tailwind CSS v4 + `ui.css` + `app.css` minifiés (`immutable`) | `76 974 o` | `13 305 o` | `11 710 o` |
| `index.html` | Document d'entrée (`no-cache, must-revalidate`) | `1 090 o` | `713 o` | `593 o` |
| `theme-init.js` | Pré-application thème sans `'unsafe-inline'` (`max-age=86400`) | `827 o` | `433 o` | `342 o` |
| `boot-ace862dbe06bc8df.js` | Amorçage externalisé SHA-384 (`immutable`) | `252 o` | `212 o` | `179 o` |

### Mesures réseau 3G simulé (`/login` — Lot C)

Le binaire CLI `lighthouse` n'est pas installé dans cet environnement local (seul Chromium + `playwright-core` est présent) ; aucun score Lighthouse n'est donc inventé. Les temps de chargement ci-dessous ont été relevés par `frontend/e2e/verify-lot-c.mjs` via CDP (`Network.emulateNetworkConditions` : `1,6 Mbps` descendant, `750 Kbps` montant, latence `150 ms`, cache désactivé) sur `sunustock-api` servant `frontend/dist/` en viewport mobile `360×800` :

| Métrique CDP (`/login` 3G simulée) | Valeur mesurée |
|---|---:|
| Transfert réseau total (`transferSize`) | `298 639 o` (`291.6 KiB`) |
| `domContentLoaded` | `560 ms` |
| `load` | `702 ms` |
| `First Contentful Paint` (`FCP`) | `2 004 ms` |
| Montage WASM interactif (`session-unauthenticated`) | `2 041 ms` |

### Polices auto-hébergées (2 fichiers WOFF2 — JetBrains Mono retirée)

Suite à l'audit P01 (D8), `JetBrains Mono` (qui n'était utilisée que sur le `<pre>` technique du harnais Lot A) a été retirée du bundle et remplacée par la pile monospace système : le poids des polices embarquées passe de `104 676 o` à **`49 076 o`** (`-53.1 %`, soit **`55 600 o` économisés**). Une seule police critique est préchargée via `<link rel="preload">` dans `index.html`.

| Fichier | Taille brute | Statut |
|---|---:|---|
| `plus-jakarta-sans-latin-wght-normal.woff2` (préchargée) | `27 348 o` | Embarquée |
| `plus-jakarta-sans-latin-ext-wght-normal.woff2` | `21 728 o` | Embarquée |
| **Total polices (2 WOFF2)** | **`49 076 o` (`47.9 KiB`)** | **`100 %` Plus Jakarta Sans (SIL OFL 1.1)** |

## 3. Optimisations de poids retenues

1. **Profil `release` (`frontend/Cargo.toml` + `frontend/.cargo/config.toml`)** : `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `rustflags = ["--cfg=erase_components"]` + passe `wasm-opt -z --strip-debug --strip-producers` via `trunk`.
2. **Dépendances `sunustock-shared` sans `openapi`** : `default-features = false` exclut `utoipa` du binaire WASM tout en partageant la règle `RG-01` pure (`crates/shared/src/money.rs`).
3. **Formatage Dakar sans dépendance horaire lourde (`Amendement 9`)** : `sunustock-app` n'a aucune dépendance directe sur `chrono` ni `chrono-tz` et utilise `js_sys::Date` (`UTC+0`) ; `chrono` (`0.4.46`) n'est tiré transitivement que pour les types `DateTime<Utc>` des DTO `sunustock-shared`.
4. **Features `web-sys` minimales** : limitées au strict nécessaire en production (les features DOM de test restent isolées dans `[dev-dependencies]` de `frontend/app/Cargo.toml`).
5. **Vitrine `/design-system` isolée par feature Cargo** : exclue des builds de production (prouvé par `scripts/check-prod-no-design-system.py`).
6. **Compression statique** : `sunustock-api` négocie Brotli / Gzip sur les réponses statiques via `ServeDir`/`CompressionLayer` (`ADR-0007`).
