# SunuStock — Revue de Sécurité (OWASP ASVS Niveau 1)

> **Date** : 2026-12-03 · **Branche** : `feature/auth-rbac`  
> **Référentiel** : OWASP Application Security Verification Standard (ASVS) 4.0 — **Niveau 1**  
> **Périmètre audité** : Authentification JWT/Refresh, Politique mot de passe, RBAC, Gestion de session, Validation d'entrées, En-têtes HTTP & Journalisation d'audit chaînée.

---

## Synthèse exécutive

- **Authentification & Mots de passe (V2)** : Conforme Niveau 1 (`Argon2id` OWASP `m=19456 KiB, t=2, p=1`, `PasswordPolicy` ≥ 10 car. + denylist, anti-énumération par dummy hash + `401` uniforme, verrouillage 5 échecs → 15 min, CLI `create-admin` sans route publique).
- **Gestion de session (V3)** : Conforme Niveau 1 (JWT `HS256` figé 15 min, refresh opaque CSPRNG 256 bits stocké haché SHA-256, rotation stricte + détection de réutilisation révoquant toute la famille, révocation globale sur `logout` / `change-password` / désactivation).
- **Contrôle d'accès (V4)** : Conforme Niveau 1 (`AuthUser`, `RequireRole`, `RequirePermission` vérifiés côté serveur, matrice 29 × 3 = 87 cellules testées unitairement, vérification live de `is_active` et `role` en base, protection du dernier Admin actif).
- **Journalisation & Erreurs (V7)** : Conforme Niveau 1 (erreurs RFC 7807 sans fuite interne, zéro `"password"`/`"hash"` dans les réponses JSON, `audit_log` immuable et chaînée SHA-256).

---

## Matrice de conformité OWASP ASVS Niveau 1

### V2 — Authentification

| Contrôle ASVS | Exigence | Statut | Preuve (Code & Tests) | Risque restant / Mitigation |
| :--- | :--- | :---: | :--- | :--- |
| **V2.1.1 / V2.1.2** | Mots de passe ≥ 10–12 car., support jusqu'à ≥ 64 car. sans troncature | **Fait** | `PasswordPolicy::MIN_LENGTH = 10`, `MAX_LENGTH = 128` dans `crates/domain/src/auth.rs` ; test `password_policy_enforces_length_complexity_and_denylist`. | Envisager de relever à 12 car. pour les comptes Admin en prod. |
| **V2.1.7** | Rejet des mots de passe courants / compromis | **Fait** | Denylist `PasswordPolicy::TRIVIAL_PASSWORDS` + rejet caractères répétés + rejet partie locale email dans `crates/domain/src/auth.rs`. | Liste locale statique (20 entrées courantes + règles de complexité) ; enrichissable post-MVP via liste NIST/HIBP hors-ligne. |
| **V2.2.1** | Protection anti brute-force & credential stuffing | **Fait** | Double défense : verrouillage compte 5 échecs → 15 min (`UserAccount::record_failed_login`, `423 Locked`) **+** rate-limiter IP `tower_governor` sur `/api/v1/auth/*` (`429 Too Many Requests`). Tests `lockout_with_injected_clock_and_recovery_after_15_minutes` et `lockout_change_password_reset_password_and_rate_limiting`. | Derrière un reverse-proxy (Nginx/Caddy), vérifier que seul le proxy de confiance peut positionner `X-Forwarded-For` (`trust proxy` en prod). |
| **V2.2.2** | Réponse générique et temps comparable (anti-énumération) | **Fait** | `AuthService::login` exécute `Argon2PasswordHasher::verify_dummy` si l'email est inconnu ou désactivé et retourne strictement le même `401` RFC 7807 (`Identifiants invalides.`). Prouvé par `full_auth_lifecycle_rotation_reuse_logout_and_no_secret_leak`. | Après 5 tentatives sur un même email valide, le code `423 Locked` exigé par le brief indique l'existence du compte ; atténué par le rate-limiting IP. |
| **V2.4.1 / V2.4.5** | Stockage résistant au cassage hors-ligne (`Argon2id`) + sel unique | **Fait** | `Argon2PasswordHasher` (`crates/infrastructure/src/security.rs`) : `Argon2id` v19, `m=19456 KiB`, `t=2`, `p=1`, sel CSPRNG 16 octets, `zeroize` mémoire. | Aucun risque critique ; paramètres réévaluables selon la puissance CPU du serveur cible. |
| **V2.5.1** | Création du premier Admin hors route publique | **Fait** | Commande dédiée `cargo run -p sunustock-api -- create-admin` (`crates/api/src/main.rs`), aucune route publique d'inscription/bootstrap. | Protéger l'accès shell au conteneur en production. |
| **V2.7 / V2.8** | MFA / TOTP pour comptes privilégiés | **À faire** | Non requis en Niveau 1 / MVP P0. | Risque modéré si un mot de passe Admin est compromis ; recommandé en post-MVP (TOTP pour `Admin`). |

### V3 — Gestion de session

| Contrôle ASVS | Exigence | Statut | Preuve (Code & Tests) | Risque restant / Mitigation |
| :--- | :--- | :---: | :--- | :--- |
| **V3.2.1 / V3.2.2** | Jetons générés par CSPRNG avec entropie ≥ 128 bits | **Fait** | Refresh tokens générés via `OsRng` sur **256 bits** (32 octets → 43 car. base64url) dans `JwtTokenService::generate_refresh_token` ; `jti` UUIDv7 unique. | Aucun risque résiduel. |
| **V3.3.1 / V3.3.2** | Révocation effective à la déconnexion, au changement de mot de passe et à la désactivation | **Fait** | `logout` révoque toute la `family_id` ; `change_password`, `reset_user_password` et `set_user_active(false)` appellent `revoke_all_for_user` ; `AuthUser` revérifie `is_active` en base en temps réel. Prouvé par `full_auth_lifecycle_*` et `rbac_denies_*`. | Un `access_token` non expiré après `logout` (sans désactivation) reste valide au maximum 15 min si intercepté ; atténué par TTL court (15 min) + suppression côté client, et liste noire `jti` envisageable en post-MVP. |
| **V3.4.1–V3.4.3** | Attributs de sécurité cookie (`HttpOnly`, `SameSite=Strict`, `Secure`) | **Fait** | `build_refresh_cookie` dans `crates/api/src/handlers.rs` (`HttpOnly; SameSite=Strict; Path=/api/v1/auth`, `Secure` activé dès `APP_ENV=production`). | Le mode hybride retourne aussi `refresh_token` en JSON pour `curl`/Swagger ; la PWA Leptos devra s'appuyer exclusivement sur le cookie `HttpOnly` (jamais `localStorage`) et le mode JSON pourra être désactivable par flag en prod. |
| **V3.5.3** | Validation stricte de la signature et de l'algorithme JWT (refus de `alg: none`) | **Fait** | `Validation::new(Algorithm::HS256)` + assertion explicite `data.header.alg == HS256` + secret `JWT_SECRET >= 32` octets vérifié au démarrage (`AppConfig` & `JwtTokenService::new`). Tests unitaires et d'intégration sur jeton `alg: none` forgé. | Prévoir une procédure de rotation planifiée de `JWT_SECRET` (ou passage à clés asymétriques EdDSA avec `kid`) en exploitation longue durée. |
| **V3.7** | Détection de vol / rejeu de refresh token | **Fait** | Rotation atomique en transaction PostgreSQL (`PgRefreshTokenRepository::rotate`) ; toute réutilisation d'un token révoqué révoque la famille entière + tous les tokens de l'utilisateur et journalise `AUTH_REFRESH_REUSE_DETECTED`. | Des requêtes `refresh` concurrentes depuis 2 onglets peuvent déclencher une fausse alerte ; à sérialiser côté client PWA (`ADR-0003`). |

### V4 — Contrôle d'accès (RBAC)

| Contrôle ASVS | Exigence | Statut | Preuve (Code & Tests) | Risque restant / Mitigation |
| :--- | :--- | :---: | :--- | :--- |
| **V4.1.1 / V4.1.2** | Contrôle d'accès imposé côté serveur (déni par défaut) | **Fait** | Extracteurs `AuthUser`, `RequireRole<R>`, `RequirePermission<P>` dans `crates/api/src/extractors.rs` **+** double contrôle dans `AuthService` (`ensure_permission`). | Maintenir la discipline sur chaque future route Sprints 2–6 (checklist PR dans `CONTRIBUTING.md`). |
| **V4.1.3** | Principe du moindre privilège (matrice explicite testée) | **Fait** | `role_has_permission` (`crates/domain/src/auth.rs`) couvrant les 87 cellules (29 permissions × 3 rôles) de `docs/permissions-matrix.md` + tests `rbac_matrix_matches_every_cell_of_permissions_matrix_doc` et `403` prouvé sur toutes les routes `/api/v1/users` pour `Seller` et `StockManager`. | Le cloisonnement par dépôt (`user_warehouses`, `RG-23`) est prêt en base (P4) et sera activé sur les endpoints Stock/Ventes (Sprints 3–4). |
| **V4.1.5** | Protection anti-auto-blocage administratif | **Fait** | Interdiction de désactiver ou rétrograder le dernier `Admin` actif (`409 Conflict`). Test `admin_cannot_deactivate_or_demote_last_active_admin`. | Aucun risque résiduel. |

### V5 — Validation des entrées & Protection des sorties

| Contrôle ASVS | Exigence | Statut | Preuve (Code & Tests) | Risque restant / Mitigation |
| :--- | :--- | :---: | :--- | :--- |
| **V5.1.3** | Validation typée stricte des entrées (emails, rôles, noms, mots de passe) | **Fait** | Objets-valeurs domaine `Email::parse`, `Role::from_str`, `PasswordPolicy::validate`, erreurs `422 Unprocessable Entity` RFC 7807. | — |
| **V5.3.4** | Protection anti-injection SQL | **Fait** | Requêtes 100 % paramétrées et vérifiées à la compilation via `sqlx::query!` / `sqlx::query_as!` (`.sqlx/`). | Aucun SQL dynamique non paramétré autorisé. |
| **V5.3 / Confidentialité** | Aucun secret ni hash exposé dans les réponses API ou logs | **Fait** | `UserDto` sans champ mot de passe/hash ; `Debug` masqué (`[REDACTED]`) sur `UserAccount`, `RefreshTokenRecord`, `*Request` ; test `assert_no_secret_leak` vérifiant l'absence de `"password"` et `"hash"` dans toutes les réponses JSON. | Conserver `assert_no_secret_leak` dans les futures suites d'intégration. |

### V7 — Gestion des erreurs, Journalisation & Durcissement HTTP

| Contrôle ASVS | Exigence | Statut | Preuve (Code & Tests) | Risque restant / Mitigation |
| :--- | :--- | :---: | :--- | :--- |
| **V7.1.1 / V7.1.2** | Aucune donnée sensible (mot de passe, token) dans les logs | **Fait** | `tracing` JSON structuré journalisant uniquement `user_id`, `role`, `jti`, `family_id`, jamais les mots de passe ni les tokens bruts. | Auditer les futures routes à chaque PR. |
| **V7.2 / V7.3** | Journalisation complète des événements de sécurité & protection contre l'altération | **Fait** | Chaque login, échec, verrouillage, rotation, réutilisation suspecte, logout, changement/reset mot de passe, création/modification/désactivation utilisateur écrit dans `audit_log` (trigger anti-`UPDATE`/`DELETE` + chaîne cryptographique SHA-256 vérifiée par `verify_audit_log_chain()`). | En production, sauvegarder périodiquement l'ancre du dernier `current_hash` hors de la base (stockage externe / logs SIEM) pour prévenir un accès root DB complet. |
| **V7.4.1** | Erreurs normalisées sans exposition de stacktrace ni détail SQL | **Fait** | `ApiError` (`crates/api/src/error.rs`) au format **RFC 7807** (`application/problem+json`) ; les erreurs `Internal` sont loggées côté serveur et masquées au client. | — |
| **V14.4 / HTTP** | CORS restrictif & en-têtes de sécurité | **Fait** | `CorsLayer` piloté par `CORS_ALLOWED_ORIGINS` (zéro `*`) + `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `Permissions-Policy`, `Cache-Control: no-store` sur `/api/v1/auth/*`. | Ajouter `Strict-Transport-Security` (HSTS) au niveau du reverse-proxy TLS (Caddy/Nginx) en production et désactiver `/swagger-ui` en production (`APP_ENV=production`). |
| **V14.2** | Audit continu des dépendances | **Fait** | `cargo deny check` + `cargo audit` exécutés dans `just lint` et `.github/workflows/ci.yml` ; `unsafe_code = "forbid"`. | — |
