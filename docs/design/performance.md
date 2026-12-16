# Performance & Budget Frontend WASM (`Lots A, B & C`)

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
| **Lot C Production (`sunustock-app` complet : `LoginPage`, `ChangePasswordDialog`, `AppShell`, `WorkspaceRouteView`, pages `403`/`404`/`500`, routeur History zéro dépendance)** | **`631 148 o` (`616.4 KiB`)** | **`256 554 o` (`250.5 KiB`)** | **`206 292 o` (`201.5 KiB`)** | **`71.6 %`** (`50.1 %` du plafond `500 KiB`) | **Baseline `wasm-budget.json`** |

> **Décision routeur & budget au Lot C :** le routeur SPA (`frontend/app/src/router.rs`) s'appuie directement sur `web_sys::History` + `popstate` sans dépendance externe (`leptos_router` non ajouté), ce qui évite tout surcoût de graphe de routes en WASM. Le build de production du Lot C reste à **`250.5 KiB` en `gzip -9`** (`101 846 o` sous la cible `350 KiB`), et la baseline de `frontend/wasm-budget.json` a été réévaluée en conséquence dans cette PR.

### Détail des artefacts de production (`frontend/dist/` — Lot C)

| Artefact | Rôle / Cache (`ADR-0007`) | Brut | `gzip -9` | `brotli q=11` |
|---|---|---:|---:|---:|
| `sunustock-app-bbe06e5b53c719d2_bg.wasm` | Logique applicative WASM (`immutable`) | `631 148 o` | `256 554 o` | `206 292 o` |
| `sunustock-app-6450b8d1170f3da3.js` | Glue JS générée par `wasm-bindgen 0.2.130` (`immutable`) | `26 696 o` | `6 849 o` | `5 885 o` |
| `app-1b9afd857edbb212.css` | `tokens.css` + Tailwind CSS v4 + `ui.css` + `app.css` minifiés (`immutable`) | `60 330 o` | `11 107 o` | `9 824 o` |
| `index.html` | Document d'entrée (`no-cache, must-revalidate`) | `1 090 o` | `714 o` | `592 o` |
| `theme-init.js` | Pré-application thème sans `'unsafe-inline'` (`max-age=86400`) | `827 o` | `433 o` | `342 o` |
| `boot-5eb3e68124177280.js` | Amorçage externalisé SHA-384 (`immutable`) | `252 o` | `213 o` | `179 o` |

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

1. **Profil `release` (`frontend/Cargo.toml`)** : `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true` + passe `wasm-opt -z` via `trunk`.
2. **Dépendances `sunustock-shared` sans `openapi`** : `default-features = false` exclut `utoipa` du binaire WASM tout en partageant la règle `RG-01` pure (`crates/shared/src/money.rs`).
3. **Formatage Dakar sans dépendance horaire lourde (`Amendement 9`)** : `sunustock-app` n'a aucune dépendance directe sur `chrono` ni `chrono-tz` et utilise `js_sys::Date` (`UTC+0`) ; `chrono` (`0.4.46`) n'est tiré transitivement que pour les types `DateTime<Utc>` des DTO `sunustock-shared`.
4. **Features `web-sys` minimales** : limitées au strict nécessaire en production (les features DOM de test restent isolées dans `[dev-dependencies]` de `frontend/app/Cargo.toml`).
5. **Vitrine `/design-system` isolée par feature Cargo** : exclue des builds de production (prouvé par `scripts/check-prod-no-design-system.py`).
6. **Compression statique** : `sunustock-api` négocie Brotli / Gzip sur les réponses statiques via `ServeDir`/`CompressionLayer` (`ADR-0007`).
