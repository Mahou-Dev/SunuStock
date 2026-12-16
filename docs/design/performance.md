# Performance & Budget Frontend WASM (`Lot A`)

Ce document consigne les mesures réelles du bundle client `SunuStock` (`frontend/app`, cible `wasm32-unknown-unknown`, profil `release`).

## 1. Objectifs et garde-fous CI

| Indicateur | Valeur / Seuil | Source de contrôle |
|---|---|---|
| Cible WASM compressé (premier chargement) | **<= 350 KiB** (`358 400 o`) | `frontend/wasm-budget.json` |
| Plafond dur CI (gzip -9) | **<= 500 KiB** (`512 000 o`) | `scripts/check-wasm-budget.py` |
| Tolérance de régression par PR | **<= +10 %** par rapport à la baseline | `scripts/check-wasm-budget.py` |
| Lighthouse mobile (3G, `/login`) | **>= 90** (prévu au **Lot C** sur l'écran complet) | Critère FE6 |

## 2. Mesures réelles observées (`trunk build --release`)

### Évolution du binaire `.wasm`

| Étape | Brut | `gzip -9` | `brotli q=11` | Évolution |
|---|---:|---:|---:|---|
| **A1** (coquille vide + `sunustock-shared`) | `54 444 o` (`53.2 KiB`) | `22 992 o` (`22.5 KiB`) | `19 544 o` (`19.1 KiB`) | Baseline initiale |
| **A5/A6** (client `gloo-net`, gestionnaire session RAM, Web Locks / `BroadcastChannel`, harnais Lot A) | **`293 087 o` (`286.2 KiB`)** | **`121 770 o` (`118.9 KiB`)** | **`102 048 o` (`99.7 KiB`)** | **34.0 %** de la cible `350 KiB` / **23.8 %** du plafond `500 KiB` |

### Détail des artefacts `frontend/dist/`

| Artefact | Rôle / Cache (`ADR-0007`) | Brut | `gzip -9` | `brotli q=11` |
|---|---|---:|---:|---:|
| `sunustock-app-<hash>_bg.wasm` | Logique applicative WASM (`immutable`) | `293 087 o` | `121 770 o` | `102 048 o` |
| `sunustock-app-<hash>.js` | Glue JS générée par `wasm-bindgen 0.2.130` (`immutable`) | `22 776 o` | `5 917 o` | `5 203 o` |
| `app-<hash>.css` | `tokens.css` + Tailwind CSS v4 minifié (`immutable`) | `10 889 o` | `3 294 o` | `2 853 o` |
| `index.html` | Document d'entrée (`no-cache, must-revalidate`) | `1 090 o` | `717 o` | `589 o` |
| `theme-init.js` | Pré-application thème sans `'unsafe-inline'` (`max-age=86400`) | `827 o` | `432 o` | `342 o` |
| `boot-<hash16>.js` | Amorçage externalisé SHA-384 (`immutable`) | `252 o` | `212 o` | `182 o` |

### Polices auto-hébergées (4 fichiers WOFF2)

Une seule police critique est préchargée via `<link rel="preload">` dans `index.html` (`plus-jakarta-sans-latin-wght-normal.woff2`, `27 348 o`).

| Fichier | Taille brute |
|---|---:|
| `plus-jakarta-sans-latin-wght-normal.woff2` (préchargée) | `27 348 o` |
| `plus-jakarta-sans-latin-ext-wght-normal.woff2` | `21 728 o` |
| `jetbrains-mono-latin-wght-normal.woff2` | `40 404 o` |
| `jetbrains-mono-latin-ext-wght-normal.woff2` | `15 196 o` |
| **Total polices (4 WOFF2)** | **`104 676 o` (`102.2 KiB`)** |

## 3. Optimisations de poids retenues

1. **Profil `release` (`frontend/Cargo.toml`)** : `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true` + passe `wasm-opt -z` via `trunk`.
2. **Dépendances `sunustock-shared` sans `openapi`** : `default-features = false` exclut `utoipa` du binaire WASM.
3. **Formatage Dakar sans dépendance horaire lourde (`Amendement 9`)** : `sunustock-app` n'a aucune dépendance directe sur `chrono` ni `chrono-tz` et utilise `js_sys::Date` (`UTC+0`) ; `chrono` (`0.4.46`) n'est tiré transitivement que pour les types `DateTime<Utc>` des DTO `sunustock-shared`.
4. **Features `web-sys` minimales** : limitées à `AbortController`, `AbortSignal`, `BroadcastChannel`, `Crypto`, `Document`, `Element`, `MessageEvent`, `Navigator`, `RequestCredentials`, `Storage`, `Window` sous `target_arch = "wasm32"`.
5. **Compression statique** : `sunustock-api` négocie Brotli / Gzip sur les réponses statiques via `ServeDir`/`CompressionLayer` (`ADR-0007`).
