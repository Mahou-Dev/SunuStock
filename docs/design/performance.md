# Performance & Budget Frontend WASM (`Lots A & B1`)

Ce document consigne les mesures réelles du bundle client `SunuStock` (`frontend/app`, cible `wasm32-unknown-unknown`, profil `release`).

## 1. Objectifs et garde-fous CI

| Indicateur | Valeur / Seuil | Source de contrôle |
|---|---|---|
| Cible WASM compressé (premier chargement) | **<= 350 KiB** (`358 400 o`) | `frontend/wasm-budget.json` |
| Plafond dur CI (gzip -9) | **<= 500 KiB** (`512 000 o`) | `scripts/check-wasm-budget.py` |
| Tolérance de régression par PR | **<= +10 %** par rapport à la baseline | `scripts/check-wasm-budget.py` |
| Lighthouse mobile (3G, `/login`) | **>= 90** (prévu au **Lot C** sur l'écran complet) | Critère FE6 |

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
| **B2c Projection (B1 + B2a + B2b + `AppShell` liés)** via build `--features design-system` *(hors prod)* | **`875 602 o` (`855.1 KiB`)** | **`356 949 o` (`348.6 KiB`)** | **`279 731 o` (`273.2 KiB`)** | **`99.6 %`** (`69.7 %` du plafond `500 KiB`) | **Projection mesurée** |

> **Note importante sur le budget au Lot C :** en production actuelle, la vitrine `/design-system` est compilée uniquement avec `--features design-system` et les composants `sunustock-ui` non appelés par le harnais Lot A sont éliminés par LTO. La projection ci-dessus (`211 454 o` gzip-9, soit `+89 746 o` / `+73.7 %` par rapport à la baseline Lot A) montre la marge confortable restante sous la cible `350 KiB` (`146 946 o` disponibles). Lorsque les pages métier du Lot C lieront effectivement `sunustock-ui`, la `baseline_gzip_bytes` de `frontend/wasm-budget.json` devra être réévaluée explicitement dans cette PR (sinon le garde-fou `+10 %` déclenchera volontairement).

> **Routeur (`leptos_router`) :** son coût éventuel sera mesuré séparément avant adoption lors de la livraison B2c/Lot C ; aucune valeur n'est extrapolée ici.

### Détail des artefacts de production (`frontend/dist/` après amendements B1)

| Artefact | Rôle / Cache (`ADR-0007`) | Brut | `gzip -9` | `brotli q=11` |
|---|---|---:|---:|---:|
| `sunustock-app-48f2eb88730e8435_bg.wasm` | Logique applicative WASM (`immutable`) | `293 241 o` | `121 949 o` | `102 167 o` |
| `sunustock-app-b1dd0abe253f072f.js` | Glue JS générée par `wasm-bindgen 0.2.130` (`immutable`) | `22 776 o` | `5 988 o` | `5 189 o` |
| `app-8512b593d6318e1c.css` | `tokens.css` + Tailwind CSS v4 + `ui.css` minifiés (`immutable`) | `27 466 o` | `6 270 o` | `5 505 o` |
| `index.html` | Document d'entrée (`no-cache, must-revalidate`) | `1 090 o` | `718 o` | `593 o` |
| `theme-init.js` | Pré-application thème sans `'unsafe-inline'` (`max-age=86400`) | `827 o` | `433 o` | `342 o` |
| `boot-5e3e9b20daf6b699.js` | Amorçage externalisé SHA-384 (`immutable`) | `252 o` | `210 o` | `179 o` |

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
