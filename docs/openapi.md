# Contrat OpenAPI 3.1, Swagger UI & Collection Postman (`SunuStock`)

> **Sources liées** : [routes.rs](../crates/api/src/routes.rs) · [openapi.rs](../crates/api/src/openapi.rs) · [openapi.yaml](openapi.yaml) · [permissions-matrix.md](permissions-matrix.md) · [deployment.md](deployment.md)

---

## 1. Versions et écart documenté (`OpenAPI 3.1.0` vs mention « OpenAPI 3.0 »)

Les bibliothèques verrouillées dans `Cargo.lock` pour la génération et la validation du contrat API sont :

| Composant | Version `Cargo.lock` | Rôle |
| :--- | :---: | :--- |
| `utoipa` / `utoipa-gen` | `6.0.0` / `6.0.1` | Génération du schéma, attributs `#[utoipa::path]`, extensions `x-*`, export YAML (`yaml_serde 0.10.7`) |
| `utoipa-swagger-ui` | `10.0.2` | Interface interactive `/swagger-ui` avec `persist_authorization(true)` |
| `axum` | `0.8.9` | Routeur HTTP, extracteurs typés et fallbacks JSON |
| `jsonschema` *(dev)* | `0.66.1` | Validation stricte Draft 2020-12 de tous les exemples et des réponses réelles en CI |

> [!NOTE]
> **Écart explicite `OpenAPI 3.1.0` vs « OpenAPI 3.0 »** :
> `utoipa 6.0.0` émet nativement **OpenAPI `3.1.0`** aligné sur **JSON Schema Draft 2020-12** (notamment pour les types nullables `["string", "null"]` sans mot-clé `nullable: true`). La validation automatisée dans `crates/api/tests/openapi.rs` utilise le dialecte **Draft 2020-12** de `jsonschema`. Cette version remplace la mention « OpenAPI 3.0 » du brief initial.

---

## 2. Architecture du routeur unique (`RouteRegistry`) & choix face à `utoipa-axum`

L'API compte **92 opérations HTTP** réparties en **10 tags métier canoniques** (`Auth`, `Catalogue`, `Approvisionnement`, `Stock`, `Alertes`, `Paiements`, `Analytique`, `Exports`, `Audit`, `Administration`).

### Justification du choix `ScopedRouter` (`RouteRegistry`) vs `utoipa-axum`
- **`utoipa-axum` (`OpenApiRouter`)** n'a pas été retenu pour la refonte globale car plusieurs sous-routeurs emploient des couches Tower spécifiques (`GovernorLayer` par IP sur `/api/v1/auth/*` et `/api/v1/webhooks/wave`, `DefaultBodyLimit` distincts de `8 Mio` sur l'upload photo et `64 Kio` sur le webhook Wave, et `.fallback`/`.method_not_allowed_fallback` par préfixe). Enchaîner `OpenApiRouter::nest` et des couches par sous-arbre aurait nécessité de dupliquer les préfixes ou d'aplatir ces couches.
- **`crates/api/src/routes.rs`** déclare une **table unique d'enregistrement** via `ScopedRouter` : chaque méthode `.get`/`.post`/`.put`/`.patch`/`.delete` enregistre simultanément le handler `Axum` **et** un `RouteDescriptor { method, path, tag, access }`.
- Un `Modify` dédié (`RouteMetadataAddon`) parcourt `registered_routes()` pour injecter sur chaque opération :
  - `x-required-permission` : `"public"`, `"public_or_authenticated"`, `"wave_webhook_signature"`, `"authenticated"`, ou l'identifiant exact de `Permission::as_str()` (ex. `catalog.write`) ;
  - `x-allowed-roles` : tableau calculé directement depuis `Role::ALL` et `Role::has_permission` (`["admin", "stock_manager"]`, etc.).
- Les tests d'intégration vérifient la bijection stricte entre `registered_routes()`, `/api-docs/openapi.json` et `docs/permissions-matrix.md` sans jamais analyser le texte source de `lib.rs`.

---

## 3. Fidélité RFC 7807 (`application/problem+json`), en-têtes et CORS

Tous les rejets HTTP (y compris les erreurs d'extracteurs Axum et de routage) retournent un objet `ProblemDetails` avec `Content-Type: application/problem+json` :

| Mécanisme | Comportement garanti |
| :--- | :--- |
| `ApiJson<T>` / `OptionalApiJson<T>` | `415` si `Content-Type` non JSON ; `400` sur JSON mal formé ; `413` si corps trop volumineux ; `422` si données JSON invalides |
| `ApiPath<T>` / `ApiQuery<T>` | `400` sur UUID ou paramètre de requête invalide |
| `ApiMultipart` | `415` si non `multipart/form-data` ; `413` au-delà de la limite ; `400` si flux corrompu |
| Fallbacks routeur | `404` (`Route introuvable.`) et `405` (`Method Not Allowed`) en `application/problem+json` |
| Rate-limit & surcharge | `429 Too Many Requests` (`GovernorLayer`) et `503 Service Unavailable` (sémaphore exports) incluent toujours `Retry-After` (entier ≥ 1 s) |
| CORS (`CorsLayer`) | `allow_headers` autorise `Authorization`, `Content-Type`, `Accept`, `Idempotency-Key` (jamais `Wave-Signature`, endpoint serveur-à-serveur) ; `expose_headers` expose `Retry-After`, `ETag`, `Content-Disposition`, `X-Request-Id` |

### Sécurité déclarée par route
- **Publiques (`security: [{}]`)** : `GET /health`, `GET /ready`, `POST /api/v1/auth/login`, `POST /api/v1/auth/refresh`.
- **Mixte (`security: [{}, {"bearer_auth": []}]`)** : `POST /api/v1/auth/logout` (accepte cookie `HttpOnly`, corps JSON ou JWT Bearer).
- **Webhook Wave (`security: [{"wave_signature": []}]`)** : `POST /api/v1/webhooks/wave` uniquement (schéma du corps marqué **format à valider sur la documentation officielle Wave**).
- **Toutes les autres routes (86 endpoints)** : `bearer_auth` JWT obligatoire.

---

## 4. Source unique de vérité `sunustock-shared` (Backend + WASM)

Tous les DTO et paramètres de requête (`ToSchema`, `IntoParams`) vivent exclusivement dans `crates/shared` (`sunustock-shared`). Aucun DTO ni struct `*QueryParams` n'est dupliqué dans `crates/api`.

Les dérivations `utoipa` et les exemples sont protégés derrière la feature Cargo `openapi` :
- **API / `xtask`** : activent `sunustock-shared/openapi`.
- **Frontend WASM (Leptos)** : compile `cargo check -p sunustock-shared --target wasm32-unknown-unknown` **sans** la feature `openapi` ni dépendance à `axum`/`utoipa`.

---

## 5. Activation (`OPENAPI_ENABLED`, `OPENAPI_SERVER_URL`)

| Variable | Défaut | Rôle |
| :--- | :---: | :--- |
| `OPENAPI_ENABLED` | `true` (`dev`/`test`), **`false` (`production`)** | Monte `/swagger-ui` et `/api-docs/openapi.json` ; lorsque `false`, les deux routes renvoient `404 application/problem+json` |
| `OPENAPI_SERVER_URL` | *(aucune)* | Ajoute l'URL publique du déploiement dans `servers` avant `http://localhost:8080` |

> [!IMPORTANT]
> En production (`APP_ENV=production`), `OPENAPI_ENABLED` vaut `false` par défaut. Pour un déploiement de démonstration, activez `OPENAPI_ENABLED=true` explicitement et protégez `/swagger-ui` et `/api-docs/openapi.json` au reverse-proxy (authentification HTTP Basic ou restriction IP).

---

## 6. Rejouer un scénario E2E dans Swagger UI (`login → vente`)

1. Ouvrir `http://localhost:8080/swagger-ui` avec les comptes de démonstration du seed local (`OPENAPI_ENABLED=true`).
2. Exécuter **`POST /api/v1/auth/login`** dans le tag **Auth** avec les identifiants de démonstration locaux et copier `access_token`.
3. Cliquer sur **Authorize** (cadenas en haut à droite), coller `access_token` dans **`bearer_auth`** et valider (`persist_authorization(true)` conserve le jeton au rechargement).
4. Appeler **`GET /api/v1/products`** (**Catalogue**) et **`GET /api/v1/stock/levels`** (**Stock**) pour relever `product_id` et `warehouse_id` disposant d'un stock suffisant.
5. Exécuter **`POST /api/v1/stock/sales`** (**Stock**) en renseignant un en-tête `Idempotency-Key` UUID unique, puis vérifier la création `201 Created` (et la réponse idempotente en rejouant la même clé).

---

## 7. Génération déterministe (`xtask`) et collection Postman

Les artefacts statiques sont générés sans aucun horodatage ni aléa (clés triées canoniquement) :

```bash
# Régénérer docs/openapi.yaml, la collection Postman et l'environnement exemple
cargo xtask api-docs

# Vérifier en local ou en CI qu'aucune dérive n'existe (échec si désynchronisé)
cargo xtask api-docs --check
```

- **Spécification YAML** : [docs/openapi.yaml](openapi.yaml)
- **Collection Postman v2.1.0** : [sunustock.postman_collection.json](postman/sunustock.postman_collection.json) (10 dossiers par tag métier, script post-réponse sur `/auth/login` et `/auth/refresh` enregistrant `{{access_token}}`/`{{refresh_token}}`, génération automatique d'`Idempotency-Key`, et script HMAC `Wave-Signature` sur `/webhooks/wave`)
- **Environnement exemple** : [sunustock.postman_environment.example.json](postman/sunustock.postman_environment.example.json) — dupliquer en `*.local.json` (ignoré par `.gitignore`) avant d'y saisir des jetons réels.
