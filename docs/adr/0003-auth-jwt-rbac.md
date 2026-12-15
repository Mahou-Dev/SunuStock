# ADR-0003 : Authentification JWT (Access/Refresh) et autorisation RBAC multi-dépôts

- **Statut** : Accepté (mis à jour en P5 — `feature/auth-rbac` et P15 — `feature/auth-session-hardening`)
- **Date** : 2026-12-03 *(version initiale : 2026-12-02)*
- **Décideurs** : Architecte, Sécurité, Product Owner (SunuStock)

---

## Contexte

SunuStock manipule des données financières sensibles (CUMP, chiffre d'affaires, règlements Wave, déclarations de vol/casse) et doit lutter contre la fraude interne dans des commerces à plusieurs vendeurs et plusieurs dépôts. Les exigences clés sont :
- Trois rôles distincts : **Administrateur**, **Gestionnaire de stock**, **Vendeur** (`docs/permissions-matrix.md`).
- **Cloisonnement par dépôt** pour les vendeurs (`RG-23`, table `user_warehouses`).
- **Traçabilité irréfutable** (qui, quoi, quand — `RG-24`, `audit_log` chaînée SHA-256).
- **Conformité OWASP ASVS Niveau 1** (politique mot de passe, anti-énumération, verrouillage, rotation de session, rate-limiting).
- Compatibilité avec une **PWA Leptos/WASM** soumise à des coupures réseau intermittentes ainsi qu'avec les clients API / Swagger UI.

## Décision

1. **Hachage des mots de passe** : `Argon2id` v19 (`m = 19 456 KiB`, `t = 2`, `p = 1`, sel CSPRNG 16 octets, `zeroize` en mémoire). Politique `PasswordPolicy` : longueur 10..128 car., rejet des mots de passe triviaux/répétés/contenant l'email, diversité de classes.
2. **Couple Access Token + Refresh Token** :
   - **Access Token (JWT signé `HS256` figé via `jsonwebtoken`)** : durée de vie courte (**15 minutes**), claims strictement minimaux : `sub` (`user_id`), `role`, `iat`, `exp`, `jti`. L'algorithme `HS256` est imposé explicitement à la validation (`alg: none` rejeté). Secret `JWT_SECRET` ≥ 32 octets vérifié au démarrage (refus de démarrer sinon).
     - *Évolution P5* : les dépôts affectés (`warehouses`) ne sont pas embarqués dans les claims JWT afin de garder le jeton minimaliste et d'éviter toute désynchronisation lors d'une réaffectation de dépôt ; ils sont résolus en base via `user_warehouses` lorsque les routes Stock/Ventes l'exigent.
   - **Refresh Token (opaque aléatoire 256 bits CSPRNG, stocké en base uniquement sous forme de digest SHA-256 dans `refresh_tokens`)** : durée de vie **7 jours**, rotation atomique à chaque usage au sein d'une `family_id`, sérialisée par verrou consultatif transactionnel `pg_advisory_xact_lock` par famille.
     - *Fenêtre de grâce concurrente (évolution P15)* : durée configurable via `AUTH_REFRESH_GRACE_SECONDS` (`10..=30 s`, défaut `15 s`) pendant laquelle la représentation concurrente du jeton juste remplacé reste acceptée (`auth.refresh.grace_accepted`) **uniquement** si la famille possède encore au moins un jeton actif non révoqué. Passée cette fenêtre, ou après révocation explicite (`logout`, désactivation, changement de mot de passe), toute réutilisation déclenche la **révocation immédiate de toute la famille** et de tous les jetons actifs de l'utilisateur + `auth.refresh.reuse_detected` dans `audit_log`.
   - *Transport hybride & durcissement CSRF (évolution P5 / P15)* : `POST /api/v1/auth/login` et `POST /api/v1/auth/refresh` posent le cookie `sunustock_refresh_token` (`HttpOnly; SameSite=Strict; Path=/api/v1/auth`, `Secure` piloté par `COOKIE_SECURE` — obligatoire `true` en production, désactivable uniquement hors prod pour `http://localhost`) **et** retournent `refresh_token` dans la réponse JSON pour l'outillage API/Swagger/tests ; `refresh` et `logout` acceptent le cookie en priorité ou le champ JSON, et exigent **systématiquement** l'en-tête anti-CSRF `X-Requested-With` (ex. `SunuStock`) ainsi que la validation stricte de l'en-tête `Origin` (`CORS_ALLOWED_ORIGINS` ou `Host` même origine) sous peine de `403 Forbidden`. La PWA Leptos utilisera exclusivement le cookie `HttpOnly` (jamais `localStorage`).
3. **RBAC centralisé côté serveur & révocation immédiate (Défense en profondeur)** :
   - L'extracteur Axum `AuthUser` valide la signature/expiration JWT **et** vérifie en base l'état courant (`is_active`, `locked_until`, `role` live) par PK `users.id` (< 1 ms) : une désactivation ou rétrogradation prend effet **immédiatement (0 s de grâce)**.
   - Les gardes réutilisables `RequireRole<R>` et `RequirePermission<P>` protègent déclarativement les routes Axum, doublés par `ensure_permission` en couche `sunustock-application`.
   - Le premier Administrateur est créé exclusivement via la commande CLI `cargo run -p sunustock-api -- create-admin` (aucune route publique).
4. **Anti brute-force, anti-énumération & erreurs RFC 7807** :
   - **Verrouillage** : 5 échecs consécutifs verrouillent le compte **15 minutes** (`423 Locked`).
   - **Anti-énumération** : pour un email inconnu ou un compte désactivé, un hash Argon2id factice (`verify_dummy`) est vérifié afin d'égaliser le temps de réponse, et la réponse `401 Unauthorized` RFC 7807 est strictement identique.
   - **Rate-limiting** : middleware `tower_governor` par IP sur `/api/v1/auth/*` retournant `429 Too Many Requests` (RFC 7807 + `Retry-After`).
   - **CORS strict & en-têtes** : `CORS_ALLOWED_ORIGINS` (zéro wildcard `*`), `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: strict-origin-when-cross-origin`, `Permissions-Policy: camera=(self), microphone=(), geolocation=()`, `Content-Security-Policy` stricte (`ADR-0007`), `Cache-Control: no-store` sur `/api/v1/auth/*`.

## Alternatives écartées

1. **JWT unique longue durée (30 jours) stocké dans `localStorage`** :
   - *Écartée* : vulnérable aux attaques XSS et impossible à révoquer proprement lors du départ d'un employé.
2. **Sessions serveur stateful uniquement (Redis obligatoire)** :
   - *Écartée* : ajoute une dépendance Redis superflue pour un déploiement léger à Ziguinchor et ne répond pas au critère P0 imposant JWT.
3. **OAuth2 / OIDC externe (Keycloak, Auth0)** :
   - *Écartée* : surdimensionné et risqué en cas d'instabilité internet locale.
4. **Validation JWT 100 % stateless sans vérification `is_active` en base** :
   - *Écartée en P5* : laissait une fenêtre de 15 min après la désactivation d'un employé ; une lecture PK `users(id)` coûte < 1 ms et supprime totalement cette fenêtre.

## Conséquences

### Positives
- **Conformité OWASP ASVS Niveau 1** vérifiée et documentée ([security-review.md](../security-review.md)).
- **Révocation immédiate** des comptes désactivés/verrouillés et détection automatique du vol de refresh token par famille.
- **Zéro dépendance infrastructure supplémentaire** (PostgreSQL 16 suffit).
- **Traçabilité cryptographiquement chaînée** : chaque événement d'authentification/RBAC alimente `audit_log` (SHA-256).

### Négatives et mitigations
- **1 lecture PK `users(id)` par requête protégée** → *Mitigation* : index primaire UUID en mémoire partagée PostgreSQL (< 1 ms), totalement négligeable à l'échelle d'un commerce.
- **Coexistence cookie `HttpOnly` + champ JSON pour `refresh_token`** → *Mitigation* : discipline côté frontend Leptos (ne jamais persister le refresh token en JS/`localStorage`) et option de désactivation du champ JSON en production stricte.
- **Rotation concurrente multi-onglets** → *Mitigation double* : côté serveur, sérialisation par `pg_advisory_xact_lock` + fenêtre de grâce configurable `AUTH_REFRESH_GRACE_SECONDS` (`10..=30 s`) sans révocation intempestive ; côté frontend Leptos, coordination inter-onglets via `navigator.locks` / `BroadcastChannel`.
- **File hors ligne PWA (`P17`, IndexedDB) sur poste partagé** → *Invariant* : la future file d'attente hors ligne sera **strictement liée à l'utilisateur connecté** (`user_id`) et **purgée ou isolée de manière étanche à la déconnexion**, afin qu'aucune opération en attente d'un utilisateur ne puisse être inspectée ni rejouée sous la session d'un autre opérateur.
