# ADR-0007 — Hébergement du frontend Leptos WASM et politique CSP

- **Statut** : Accepté — Option A validée (mono-origine servie par `sunustock-api`)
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

### Option A (Retenue — Acceptée) — Mono-origine : `sunustock-api` (Axum) sert aussi les assets statiques du frontend
- Un stage `frontend-builder` dans `docker/api.Dockerfile` compile le bundle Trunk (`trunk build --release`) dans `/app/dist`.
- Au démarrage, si `FRONTEND_DIST_DIR` est défini (et le dossier existe), `sunustock-api` monte `tower_http::services::ServeDir` pour les fichiers statiques empreintés et sert `index.html` en repli SPA uniquement hors des préfixes API et sonde.
- **Isolation stricte des routes `/api/*`** : toute requête sous `/api/*` (y compris une route `/api/v1/*` inexistante) **ne retombe jamais** sur `index.html`. Le sous-routeur `/api/*` conserve son propre `fallback` et retourne systématiquement `404 Not Found` au format RFC 7807 (`application/problem+json`). Il en va de même pour `/health` et `/ready`.
- **Politique `Cache-Control` différenciée** :
  - `index.html` et `sw.js` (Service Worker PWA) : `Cache-Control: no-cache, must-revalidate` (jamais mis en cache longue durée pour éviter tout décalage de version WASM/API) ;
  - Assets empreintés par Trunk (`.wasm`, `.js` glue, `.css`, `.woff2`) : `Cache-Control: public, max-age=31536000, immutable`.
- **Exception CSP bornée à Swagger UI** : l'assouplissement inline exigé par `utoipa-swagger-ui` est **strictement borné au préfixe `/swagger-ui`** et **actif uniquement lorsque `OPENAPI_ENABLED=true`** (y compris sur le déploiement de démonstration) — jamais globalement sur le routeur, et jamais actif lorsque `OPENAPI_ENABLED=false` (défaut en production).
- En développement local (`FE5`), `trunk serve` écoute sur `127.0.0.1:3000` avec `[[proxy]]` `/api/v1/ -> http://127.0.0.1:8080/api/v1/` (même origine navigateur, cookie `HttpOnly` sans `Secure` activable par `COOKIE_SECURE=false`).

### Option B — Conteneur statique séparé (`Nginx` / `Caddy`) + CORS
- Un conteneur `sunustock/frontend` distinct sert les fichiers statiques, soit derrière un reverse proxy partagé, soit sur un sous-domaine différent avec CORS (`allow_credentials(true)`).
- Avantage : découplage strict du cycle de build API / frontend et possibilité d'offload CDN ultérieur.
- Inconvénients : impose soit de maintenir un reverse proxy supplémentaire en prod même pour une mono-boutique, soit de gérer la complexité cross-origin des cookies `SameSite=Strict` + pré-vols CORS + configuration CSP dupliquée entre Nginx et Axum.

---

## 3. Politique `Content-Security-Policy` (CSP) et styles dynamiques

Pour toute réponse HTML/asset servie en mode applicatif (et sur l'API hors exception bornée `/swagger-ui` quand `OPENAPI_ENABLED=true`) :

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
- **Zéro `'unsafe-inline'` sur `script-src` et `style-src`** :
  - **Script d'initialisation Trunk (`<script type="module">`)** : vérification effectuée sur `Trunk 0.22.2` — Trunk ne propose pas d'option de configuration permettant d'externaliser nativement le `<script type="module">` d'amorçage qu'il injecte dans `index.html` (`inject_scripts = false` désactive toute injection mais oblige à gérer manuellement les hashes de bundle, tandis que `create_nonce` requiert une substitution serveur par requête). Solution retenue dès le Lot A : un hook `post_build` déterministe (`scripts/externalize-trunk-boot.py`) extrait le script d'amorçage dans `/boot-<sha256[:16]>.js` (`Cache-Control: immutable`), ajoute `integrity="sha384-..."`, **conserve tous les attributs `integrity` SRI des autres balises**, et le thème initial sans flash est chargé via `/theme-init.js` externe (`'self'`). **Planifié avant le P19 :** ce script Python transitoire sera migré vers une commande Rust dédiée dans `cargo xtask`. Un test E2E navigateur (A5) vérifie `0` violation `securitypolicyviolation`.
  - **Largeurs et couleurs dynamiques (graphiques, jauges, barres de progression)** : elles passent exclusivement par des **classes CSS** ou des **variables CSS posées via l'API DOM**, **jamais** par des attributs `style="..."` générés dans le HTML.
- **`img-src 'self' blob: data:`** : couvre les photos produits servies par `GET /api/v1/products/{id}/photo`, les prévisualisations `URL.createObjectURL` avant upload, et les motifs SVG encodés `data:`.
- **Exception strictement bornée pour Swagger UI** : lorsque `OPENAPI_ENABLED=true` (environnement local et déploiement de démonstration compris), **seul le préfixe `/swagger-ui`** dispose de l'exception CSP requise par le script/style d'initialisation de `utoipa-swagger-ui`. Cette exception n'est jamais globale et n'est **jamais active** lorsque `OPENAPI_ENABLED=false` (défaut en production).
- **Test automatisé anti-régression** : un test navigateur automatisé échoue dès la moindre violation de CSP (`securitypolicyviolation` ou erreur console CSP).

---

## 4. Impact de l'Option A validée

| Artefact | Modification planifiée |
| :--- | :--- |
| **`docker/api.Dockerfile`** | Ajout d'un stage `frontend-builder` (`trunk build --release` sans dépendance Node grâce à Tailwind v4 intégré à Trunk) copiant `/app/dist` dans l'image finale (ou `FRONTEND_DIST_DIR=/app/dist` optionnel). Budget total image API à re-mesurer. |
| **`.github/workflows/ci.yml`** | Job `frontend` (`fmt`, `clippy --target wasm32-unknown-unknown`, `wasm-bindgen-test` Chrome headless, `cargo deny`/`audit`, contrôle poids WASM ≤ +10 % / ≤ 500 Kio, script de contraste sur `tokens.css`) + vérification du bundle intégré dans `docker-build`. |
| **`crates/api/src/lib.rs`** | Montage optionnel de `FRONTEND_DIST_DIR` (`no-cache, must-revalidate` sur `index.html` et `sw.js` ; `immutable` sur assets empreintés ; isolation `/api/*` → toujours `404 application/problem+json`), couche `Content-Security-Policy` stricte (exemption bornée `/swagger-ui` uniquement si `OPENAPI_ENABLED=true`) et test navigateur confirmant 0 violation CSP. |
| **`docs/deployment.md`** | Documentation du déploiement mono-conteneur `FRONTEND_DIST_DIR`, des règles de cache (`index.html`/`sw.js` vs assets empreintés), de `COOKIE_SECURE=true` en HTTPS (`false` uniquement sur `localhost`), et du proxy `trunk serve` en dev. |

> **Décision validée** : Option A retenue. L'implémentation dans `sunustock-api`, `docker/api.Dockerfile`, `.github/workflows/ci.yml` et `docs/deployment.md` intervient au Lot A/C après merge de `feature/auth-session-hardening` et retour visuel sur le prototype mobile.
