# ADR-0007 — Hébergement du frontend Leptos WASM et politique CSP

- **Statut** : Proposée — en attente de validation utilisateur
- **Date** : 2026-12-14
- **Contexte** : Socle frontend Leptos CSR / Trunk (`feature/frontend-foundation`, P15) · Liée à [ADR-0001](0001-stack-rust.md) et [ADR-0003](0003-auth-jwt-rbac.md)

---

## 1. Contexte et exigences

Le frontend **SunuStock** est une application WebAssembly compilée avec **Leptos 0.8 (`CSR`)** et packagée par **Trunk** (`index.html` + `.wasm` + JS glue + CSS Tailwind v4 + 4 fichiers `.woff2` auto-hébergés).

Plusieurs contraintes de sécurité et d'exploitation guident le choix d'hébergement :
1. **Authentification JWT en mémoire + cookie `HttpOnly; SameSite=Strict; Path=/api/v1/auth`** (`FE2` / Amendement 3) : le renouvellement silencieux au chargement et la rotation de session exigent des appels fiables vers `/api/v1/auth/refresh` et `/api/v1/auth/logout` sans exposition cross-site.
2. **Politique CSP stricte compatible WASM** (Amendement 5) : Chrome/Firefox modernes imposent `'wasm-unsafe-eval'` pour `WebAssembly.instantiate` sans ouvrir `'unsafe-eval'` au JavaScript.
3. **Simplicité d'exploitation locale / boutique à Ziguinchor** : minimiser le nombre de services à déployer, surveiller et sécuriser sur un petit VPS ou un serveur local de boutique.

---

## 2. Options étudiées

### Option A (Recommandée) — Mono-origine : `sunustock-api` (Axum) sert aussi les assets statiques du frontend
- Un stage `frontend-builder` dans `docker/api.Dockerfile` compile le bundle Trunk (`trunk build --release`) dans `/app/dist`.
- Au démarrage, si `FRONTEND_DIST_DIR` est défini (et le dossier existe), `sunustock-api` monte `tower_http::services::ServeDir::new(dist_dir).not_found_service(ServeFile::new(dist_dir.join("index.html")))` en fallback après `/api/v1/*`, `/health`, `/ready` (et `/swagger-ui` s'il est activé).
- Les en-têtes `Cache-Control` sont différenciés :
  - `/assets/*` (fichiers empreintés par Trunk + `.woff2`) : `public, max-age=31536000, immutable` ;
  - `index.html` (fallback SPA) : `no-cache, must-revalidate`.
- En développement local (`FE5`), `trunk serve` écoute sur `127.0.0.1:3000` avec `[[proxy]]` `/api/v1/ -> http://127.0.0.1:8080/api/v1/` (même origine navigateur, cookie `HttpOnly` sans `Secure` activable par configuration locale).

### Option B — Conteneur statique séparé (`Nginx` / `Caddy`) + CORS
- Un conteneur `sunustock/frontend` distinct sert les fichiers statiques, soit derrière un reverse proxy partagé, soit sur un sous-domaine différent avec CORS (`allow_credentials(true)`).
- Avantage : découplage strict du cycle de build API / frontend et possibilité d'offload CDN ultérieur.
- Inconvénients : impose soit de maintenir un reverse proxy supplémentaire en prod même pour une mono-boutique, soit de gérer la complexité cross-origin des cookies `SameSite=Strict` + pré-vols CORS + configuration CSP dupliquée entre Nginx et Axum.

---

## 3. Politique `Content-Security-Policy` (CSP) proposée

Pour toute réponse HTML/asset servie en mode applicatif (et sur l'API hors `/swagger-ui` en dev) :

```text
default-src 'self';
script-src 'self' 'wasm-unsafe-eval';
style-src 'self';
img-src 'self' blob: data:;
font-src 'self';
connect-src 'self';
object-src 'none';
base-uri 'self';
form-action 'self';
frame-ancestors 'none'
```

- **`'wasm-unsafe-eval'`** : autorise uniquement l'instanciation WebAssembly sans permettre `eval()` JS (contre `'unsafe-eval'`).
- **Zéro `'unsafe-inline'`** sur `script-src` et `style-src` : aucun script ni CSS inline requis par Leptos CSR / Trunk.
- **`img-src 'self' blob: data:`** : couvre les photos produits servies par `GET /api/v1/products/{id}/photo`, les prévisualisations `URL.createObjectURL` avant upload, et d'éventuels SVG encodés `data:`.
- **Exception documentée en développement** : si `OPENAPI_ENABLED=true`, `/swagger-ui/*` conserve une politique dédiée (ou désactive la restriction inline limitée au préfixe `/swagger-ui`) car le bundle `utoipa-swagger-ui` injecte un script/style d'initialisation inline ; en production, `OPENAPI_ENABLED=false` par défaut.

---

## 4. Impact si l'Option A est retenue (à appliquer après accord)

| Artefact | Modification prévue après feu vert |
| :--- | :--- |
| **`docker/api.Dockerfile`** | Ajout d'un stage `frontend-builder` (`trunk build --release` sans dépendance Node grâce à Tailwind v4 intégré à Trunk) copiant `/app/dist` dans l'image finale (ou `FRONTEND_DIST_DIR=/app/dist` optionnel). Budget total image API à re-mesurer. |
| **`.github/workflows/ci.yml`** | Job `frontend` (`fmt`, `clippy --target wasm32-unknown-unknown`, `wasm-bindgen-test` Chrome headless, `cargo deny`/`audit`, contrôle poids WASM ≤ +10 % / ≤ 500 Kio) + vérification du bundle intégré dans `docker-build`. |
| **`crates/api/src/lib.rs`** | Ajout optionnel de `FRONTEND_DIST_DIR`, couche `Content-Security-Policy` stricte sur le routeur principal (avec exemption ciblée `/swagger-ui` quand actif), contrôle `Origin` + en-tête CSRF sur `/auth/refresh` et `/auth/logout`, et test navigateur confirmant 0 erreur CSP en console. |
| **`docs/deployment.md`** | Documentation du déploiement mono-conteneur `FRONTEND_DIST_DIR`, de l'attribut `COOKIE_SECURE=true` en HTTPS (`false` uniquement sur `localhost`), et du proxy `trunk serve` en dev. |

> **Décision attendue** : confirmer l'**Option A (mono-origine servie par `sunustock-api`)** ou l'**Option B (Nginx/Caddy séparé)** avant la finalisation du Lot C de P15.
