# SunuStock — Revue de Sécurité (OWASP ASVS Niveau 1)

> **Date** : 2026-12-03 · **Branche** : `feature/auth-rbac`  
> **Référentiel** : OWASP Application Security Verification Standard (ASVS) 4.0 — **Niveau 1**  
> **Périmètre audité** : Authentification JWT/Refresh, Politique mot de passe, RBAC, Gestion de session, Validation d'entrées, En-têtes HTTP & Journalisation d'audit chaînée.

---

## Synthèse exécutive

- **Authentification & Mots de passe (V2)** : Conforme Niveau 1 (`Argon2id` OWASP `m=19456 KiB, t=2, p=1`, `PasswordPolicy` ≥ 10 car. + denylist, anti-énumération par dummy hash + `401` uniforme, verrouillage 5 échecs → 15 min, CLI `create-admin` sans route publique).
- **Gestion de session (V3)** : Conforme Niveau 1 (JWT `HS256` figé 15 min, refresh opaque CSPRNG 256 bits stocké haché SHA-256, rotation stricte + détection de réutilisation révoquant toute la famille, révocation globale sur `logout` / `change-password` / désactivation).
- **Contrôle d'accès (V4)** : Conforme Niveau 1 (`AuthUser`, `RequireRole`, `RequirePermission` vérifiés côté serveur, matrice 29 × 3 = 87 cellules testées unitairement, vérification live de `is_active` et `role` en base, protection du dernier Admin actif).
- **Journalisation & Non-répudiation (V7)** : Conforme Niveau 1 (erreurs RFC 7807 sans fuite interne, zéro `"password"`/`"hash"` dans les réponses JSON, catalogue typé `AuditAction` sans chaînes libres, écriture atomique dans la même transaction métier via `AuditedTx`, redaction récursive obligatoire des secrets, chaîne cryptographique déterministe `SHA-256` v2 bit-à-bit Rust ↔ PostgreSQL, protection `UPDATE`/`DELETE`/`TRUNCATE` + rôle non-privilégié `sunustock_app`, API `/api/v1/audit*` Admin lecture seule auto-auditée, export CSV streaming protégé anti-formules).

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
| **V3.4.1–V3.4.3** | Attributs de sécurité cookie (`HttpOnly`, `SameSite=Strict`, `Secure`) & CSRF | **Fait** | `build_refresh_cookie` (`HttpOnly; SameSite=Strict; Path=/api/v1/auth; Max-Age=...`), `COOKIE_SECURE` configurable en dev (`false` par défaut hors prod/TLS) et imposé à `true` lorsque `APP_ENV=production`. Protection anti-CSRF `validate_auth_csrf` sur `POST /api/v1/auth/refresh` et `/auth/logout` exigeant l'en-tête `X-Requested-With` (autorisé en CORS) + validation stricte d'`Origin` contre `CORS_ALLOWED_ORIGINS` ou `Host` même origine (`403` RFC 7807 en cas d'échec). Preuves : `handlers::tests::*`, `auth_rbac::cookie_security_attributes_and_csrf_protection_*`. | Le mode hybride retourne aussi `refresh_token` en JSON pour `curl`/Swagger ; la PWA Leptos s'appuie exclusivement sur le cookie `HttpOnly` (jamais `localStorage`). |
| **V3.5.3** | Validation stricte de la signature et de l'algorithme JWT (refus de `alg: none`) | **Fait** | `Validation::new(Algorithm::HS256)` + assertion explicite `data.header.alg == HS256` + secret `JWT_SECRET >= 32` octets vérifié au démarrage (`AppConfig` & `JwtTokenService::new`). Tests unitaires et d'intégration sur jeton `alg: none` forgé. | Prévoir une procédure de rotation planifiée de `JWT_SECRET` (ou passage à clés asymétriques EdDSA avec `kid`) en exploitation longue durée. |
| **V3.7** | Détection de vol / rejeu de refresh token & concurrence multi-onglets | **Fait** | Rotation atomique sérialisée par famille (`pg_advisory_xact_lock(hashtextextended(...))` + `FOR UPDATE` dans `PgRefreshTokenRepository::rotate_with_grace`). Fenêtre de grâce configurable `AUTH_REFRESH_GRACE_SECONDS` (`10..=30 s`, défaut `15 s`) tolérant deux renouvellements concurrents légitimes (`auth.refresh.grace_accepted`) tant que la famille reste active. Passée la fenêtre — ou après `logout` explicite — toute réutilisation révoque immédiatement toute la famille + tous les tokens utilisateur (`auth.refresh.reuse_detected` → `401`). Preuves : `auth_rbac::concurrent_refresh_within_grace_window_*`, `auth_service::tests::refresh_grace_window_*`. | Combiné côté PWA avec la coordination `navigator.locks` / `BroadcastChannel` (`ADR-0003`) pour éviter tout gaspillage de jetons entre onglets. |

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
| **V7.1.1 / V7.1.2** | Aucune donnée sensible (mot de passe, token, clé API) dans les logs et `audit_log` | **Fait** | `tracing` JSON structuré sans secrets + **redaction récursive obligatoire** dans `AuditEvent::new` (`redact_json_value` dans `crates/domain/src/audit.rs`) remplaçant par `"[REDACTED]"` toute clé sensible (`password_hash`, `refresh_token`, `access_token`, `wave_api_key`, `wave_webhook_secret`, `jwt_secret`, `Authorization`, etc.). Prouvé par `audit::redaction_prevents_sensitive_fields_across_modules_and_detail_diff_works`. | Auditer les nouveaux champs JSON lors de l'ajout de futurs modules (P13 Wave). |
| **V7.2 / V7.3** | Journalisation exhaustive, atomique et protection contre l'altération (`RG-24`) | **Fait** | 57 actions typées (`AuditAction`, voir [audit-coverage.md](audit-coverage.md)) écrites **dans la même transaction** que la mutation métier (`AuditedTx` + `pg_advisory_xact_lock`, rollback bidirectionnel prouvé par `audit::bidirectional_atomicity_*`). Chaîne `SHA-256` v2 déterministe (JSON canonique trié UTF-8, parité bit-à-bit Rust ↔ PostgreSQL vérifiable sur `GET /api/v1/audit/verify`). Défense en profondeur : triggers `BEFORE UPDATE/DELETE` + `BEFORE TRUNCATE` (`audit_log` et `stock_movements`) + rôle non-privilégié `sunustock_app` (`REVOKE UPDATE, DELETE, TRUNCATE` → SQLSTATE `42501`). API `/api/v1/audit*` strictement lecture seule (`Admin` uniquement, auto-auditée, export CSV streaming protégé OWASP anti-injection de formules). | En production, connecter l'API avec un utilisateur appartenant uniquement au rôle `sunustock_app` (distinct du rôle propriétaire des migrations) et **ancrer périodiquement le dernier `current_hash` hors de la base** (stockage WORM / S3 Object Lock / SIEM externe) pour neutraliser un compromis `SUPERUSER` PostgreSQL. |
| **V7.4.1** | Erreurs normalisées sans exposition de stacktrace ni détail SQL | **Fait** | `ApiError` (`crates/api/src/error.rs`) au format **RFC 7807** (`application/problem+json`) ; les erreurs `Internal` sont loggées côté serveur et masquées au client. | — |
| **V14.4 / HTTP** | CORS restrictif & en-têtes de sécurité | **Fait** | `CorsLayer` piloté par `CORS_ALLOWED_ORIGINS` (zéro `*`) + `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: strict-origin-when-cross-origin`, `Permissions-Policy: camera=(self), microphone=(), geolocation=()`, `Content-Security-Policy` stricte sans `'unsafe-inline'` (exemption `/swagger-ui` uniquement si `OPENAPI_ENABLED=true`), `Cache-Control: no-store` sur `/api/v1/auth/*`. | Ajouter `Strict-Transport-Security` (HSTS) au niveau du reverse-proxy TLS (Caddy/Nginx) en production et désactiver `/swagger-ui` en production (`OPENAPI_ENABLED=false` par défaut). |
| **V14.2** | Audit continu des dépendances | **Fait** | `cargo deny check` + `cargo audit` exécutés dans `just lint` et `.github/workflows/ci.yml` ; `unsafe_code = "forbid"`. | — |

---

## Niveau de sécurité post-quantique

> **Mise à jour** : 2026-12-06 · **Branche** : `feature/pq-readiness` · **Références** : [Inventaire cryptographique](crypto-inventory.md) et [ADR-0006](adr/0006-agilite-cryptographique-et-post-quantique.md).

Cette évaluation distingue explicitement ce qui est **prouvé dans le code**, ce qui **dépend de tiers**, et ce qui **reste hors périmètre** afin d'éviter toute surpromesse.

### 1. Couvert et vérifié par SunuStock

| Domaine | Mesure en place | Preuve / Test |
| :--- | :--- | :--- |
| **Échange de clés TLS 1.3 (anti-HNDL)** | `rustls =0.23.46` + `aws-lc-rs =1.19.0` avec priorité explicite `[X25519MLKEM768, X25519, SECP256R1, SECP384R1]` (API HTTPS natif optionnel via `TLS_CERT_PATH`/`TLS_KEY_PATH` + client DB `sqlx` `tls-rustls-aws-lc-rs`). | Tests `negotiates_hybrid_x25519_mlkem768_group_over_tls13`, `tls_native_server_negotiates_hybrid_x25519_mlkem768_and_serves_health` et script `./scripts/verify-tls-pq.sh` (`OpenSSL 3.5.9` → `Negotiated TLS1.3 group: X25519MLKEM768`). |
| **JWT & rotation de clés** | `HS256` avec secret ≥ 256 bits (résistant Shor & ≥ 128 bits Grover, TTL 15 min, exposition HNDL nulle) + en-tête `alg` & `kid` obligatoire + trousseau multi-clés (`JWT_ACTIVE_KID`, `JWT_PREVIOUS_KEYS`). | Tests `jwt_enforces_kid_and_supports_zero_downtime_key_rotation` et `jwt_kid_header_and_zero_downtime_key_rotation_e2e` (rejet de jetons sans `kid`, rotation 3 phases sans coupure). |
| **Agilité mots de passe** | Format versionné `v1:argon2id-owasp2024:$argon2id$...` compatible avec les anciens PHC bruts (`legacy:argon2id-phc`), migration transparente au login + trace `auth.password.rehashed` dans `audit_log`. | Tests `argon2id_hashes_verifies_and_detects_rehash_across_profiles`, `login_transparently_migrates_legacy_password_hash_and_logs_audit` et `transparent_argon2id_password_rehash_from_legacy_phc_on_login_e2e`. |
| **Agilité chiffrement de données** | Port `DataCipher` + enveloppe JSON auto-descriptive `VersionedCiphertext` (AAD composite anti-downgrade) + `Aes256GcmDataCipher` (`v1:aes-256-gcm`, rotation par `kid`). | Test `aes256_gcm_versioned_cipher_supports_rotation_and_tamper_detection`. |
| **Banc expérimental PQ (`pq-experimental`)** | Désactivé par défaut (`Cargo` feature + `TOKEN_SIGNING_MODE=ml-dsa-65-experimental`) : `MlDsa65TokenService` (FIPS 204, mesuré à **4 661 octets**, `sign=2,16 ms`, `verify=0,65 ms` en `--release`) et `HybridPqBackupCipher` (`X25519 + ML-KEM-768 + HKDF-SHA256 + AES-256-GCM`). **Explicitement déconseillé en production** (crates `0.x` non auditées). | Tests `ml_dsa_65_signs_verifies_rotates_and_measures_size_and_latency`, `hybrid_x25519_mlkem768_aes256gcm_roundtrip_and_tamper_resistance` et `ml_dsa_65_drop_in_http_auth_and_hybrid_backup_cipher_e2e`. |
| **Gouvernance dépendances** | Versions exactes épinglées (`=x.y.z`) pour 100 % des crates cryptographiques ; `cargo deny`, `cargo audit` et `clippy --all-features` en CI. | `Cargo.toml`, `deny.toml`, `.github/workflows/ci.yml`. |

### 2. Dépend de l'hébergeur ou de tiers externes

- **Reverse-proxy / CDN de production** : si `sunustock-api` n'est pas exposée en TLS natif, la négociation `X25519MLKEM768` dépend du proxy amont (Caddy Go ≥ 1.24, Nginx + OpenSSL ≥ 3.5, Cloudflare PQ) et doit être auditée via `./scripts/verify-tls-pq.sh <hote:443> <sni>`.
- **Serveur PostgreSQL 16** : le client `sqlx` propose désormais `X25519MLKEM768`, mais le serveur PostgreSQL hébergé doit disposer d'OpenSSL ≥ 3.5 et du TLS activé (`sslmode=verify-full`) pour le négocier effectivement.
- **Tiers Wave / SMTP / SMS** : la pile TLS sortante dépend du serveur distant, et l'algorithme du webhook Wave (`HMAC-SHA256`) est imposé par Wave.

### 3. Non couvert aujourd'hui (limites assumées)

- **Certificats X.509 WebPKI** : toujours signés en `ECDSA` / `RSA` (aucune chaîne publique `ML-DSA` déployée par Let's Encrypt / navigateurs à ce jour). Protège la confidentialité face au HNDL, pas l'authentification WebPKI face à un CRQC actif futur.
- **Chiffrement PQ en production des sauvegardes / exports** : `HybridPqBackupCipher` reste expérimental (`pq-experimental`) en attendant l'audit et la stabilisation `1.0` des crates RustCrypto PQ et le développement du module d'exports (P12).
- **Ancrage externe de `audit_log`** : la chaîne `SHA-256` est résistante à Grover mais demeure recalculable par un attaquant détenant un accès `SUPERUSER` PostgreSQL tant qu'un ancrage hors-base n'est pas ajouté.

---

## Journalisation, Intégrité & Non-Répudiation (P9)

> **Mise à jour** : 2026-12-07 · **Branche** : `feature/audit` · **Références** : [Couverture d'audit](audit-coverage.md) et [Scénario d'audit](scenarios/audit.md).

### 1. Contrôles prouvés dans le code et la base PostgreSQL

| Mécanisme | Implémentation | Preuve automatisée |
| :--- | :--- | :--- |
| **Catalogue d'actions typé** | 57 actions canoniques `dot.case` (`AuditAction`), zéro chaîne libre. | `domain::audit::tests` + compilation workspace |
| **Atomicité métier + audit (`AuditedTx`)** | Écriture `audit_log` dans la même transaction PostgreSQL que la mutation métier, toujours en dernier avant `COMMIT` ([ADR-0004](adr/0004-gestion-concurrence-stock.md)). | `audit::bidirectional_atomicity_business_failure_and_injected_audit_failure` |
| **Rédaction récursive obligatoire** | `AuditEvent::new` neutralise (`"[REDACTED]"`) toute clé contenant `password`, `token`, `secret`, `api_key`, `wave_*`, `jwt_secret`, `authorization`, `cookie`, etc. | `audit::redaction_prevents_sensitive_fields_across_modules_and_detail_diff_works` |
| **Chaînage `SHA-256` canonique v2** | `SHA-256(prev_hash \|\| canonical_json_utf8)` à clés triées UTF-8 (`BTreeMap` / `COLLATE "C"`), parité bit-à-bit Rust ↔ PostgreSQL, sérialisation par `pg_advisory_xact_lock`, rétrocompatibilité `hash_version = 1`. | `audit::tampering_detection_verify_batch_resume_and_bit_for_bit_rust_pg_parity`, `audit::fifty_concurrent_audit_writes_produce_unbroken_linear_chain` |
| **Immutabilité & séparation de rôles** | Triggers `BEFORE UPDATE/DELETE` + `BEFORE TRUNCATE` (`audit_log` et `stock_movements`) + rôle non-privilégié `sunustock_app` (`REVOKE UPDATE, DELETE, TRUNCATE` → SQLSTATE `42501`). | `audit::audit_log_rejects_update_delete_and_truncate_by_trigger_and_app_role` |
| **API lecture seule Admin & auto-audit** | 4 routes `GET /api/v1/audit*` réservées à `Permission::AuditLogRead` (`403` Manager/Seller, `405` sur mutations), auto-auditées (`audit.list`, `audit.read`, `audit.verify`, `audit.export_csv`), vérification par lots bornée anti-DoS (`max_rows <= 50 000`). | `audit::rbac_forbids_manager_and_seller_on_all_audit_endpoints_and_no_mutation_routes`, `audit::full_audit_scenario_*` |
| **Export CSV streaming anti-formules** | Streaming O(1) (`Body::from_stream`, lots de 500, snapshot figé `max_seq`), neutralisation OWASP des cellules débutant par `=`, `+`, `-`, `@`, `\t`, `\r` via préfixe `'`. | `audit::csv_export_neutralizes_formula_injection_streams_large_volume_and_self_audits` |

### 2. Déploiement production & limites assumées

- **Séparation obligatoire des rôles SQL en production** : exécuter les migrations via un rôle d'administration distinct, puis configurer `DATABASE_URL` de `sunustock-api` avec un rôle applicatif `NOSUPERUSER` membre de `sunustock_app` (documenté dans [`.env.example`](../.env.example)).
- **Limite face à un compromis `SUPERUSER` PostgreSQL** : un attaquant disposant de privilèges `SUPERUSER` peut désactiver les triggers et réécrire intégralement la table en recalculant toute la chaîne ; la non-répudiation absolue en production nécessite l'ancrage périodique externe (horaire/quotidien) du tuple `(seq, occurred_at, current_hash)` sur un support append-only hors base (S3 Object Lock / WORM ou SIEM externe).

---

## Intégrité des Paiements Fournisseurs & Sécurité Webhooks Wave (P13)

> **Branche** : `feature/supplier-payments` · **Références** : [Paiements fournisseurs Wave](payments.md), [Scénario E2E paiements](scenarios/payments.md) et [Couverture d'audit](audit-coverage.md).

### 1. Contrôles prouvés dans le code et les tests d'intégration

| Menace / Risque | Contrôle implémenté | Preuve automatisée (`crates/api/tests/payments.rs`) |
| :--- | :--- | :--- |
| **Falsification ou rejeu de webhook Wave** | Vérification cryptographique de `Wave-Signature` (`HMAC-SHA256(WAVE_WEBHOOK_SECRET, t \|\| raw_body)`) en temps constant (`subtle`), support multi-`v1=` pour rotation sans coupure et fenêtre anti-rejeu (`WAVE_WEBHOOK_TOLERANCE_SECS = 300`) exécutés **avant** tout accès PostgreSQL et **avant** parsing JSON (`401`). | `webhook_security_hardening_multi_v1_mismatch_rate_limit_and_unknown` |
| **DoS / saturation HTTP sur endpoint webhook public** | Limite stricte de charge utile `64 Kio` (`MAX_WAVE_WEBHOOK_BODY_BYTES = 65 536` → `413`), rate limiter dédié `tower_governor` (`10 req/s`, burst `30` → `429`), parsing JSON borné (`400`). | `webhook_security_hardening_multi_v1_mismatch_rate_limit_and_unknown` |
| **Altération montant / devise / référence sur callback** | Contrôle strict du montant (`amount_fcfa`), de la devise (`XOF`) et de `wave_reference` sous verrous `ADR-0004` : en cas de discordance, **aucune transition d'état**, réponse `422` neutre, écriture `payment.security_anomaly` dans `audit_log` et alerte critique Admin par outbox. | `webhook_security_hardening_multi_v1_mismatch_rate_limit_and_unknown` |
| **Détournement du numéro Mobile Money bénéficiaire** | `InitiatePaymentRequest` interdit tout champ inconnu (`#[serde(deny_unknown_fields)]`) : le destinataire provient exclusivement de `suppliers.wave_phone` (E.164 `+221...`). Toute modification de `wave_phone` met à jour `wave_phone_changed_at` + audit ; un paiement initié `< 24 h` après changement pose `recent_phone_change_flagged: true`, audit + alerte Admin. | `wave_phone_change_within_24h_is_audited_flagged_and_alerts_admin`, `shared::payments::tests::initiate_payment_request_rejects_unknown_phone_field` |
| **Double décaissement / races concurrence** | Clé d'idempotence scopée `UNIQUE (purchase_order_id, idempotency_key)`, bail d'appel `gateway_attempt_locked_until` (retourne `409` tant qu'une tentative est en vol, libéré sur timeout/`5xx`), ordre de verrouillage `ADR-0004` (`purchase_orders` → `supplier_payments`), vérification `/settle` dans sa propre transaction SQL, déduplication persistante `wave_webhook_events`, `pg_try_advisory_xact_lock` sur le worker. | `wiremock_wave_sandbox_retry_500_timeout_zero_double_debit_and_4xx_reject`, `concurrency_in_flight_retry_returns_409_and_storm_has_zero_deadlock`, `early_webhook_before_phase3_finalization_is_never_overwritten`, `worker_reconciles_orphan_under_advisory_lock_and_manual_reconcile_wiremock` |
| **Fuite de secrets / confusion prod-sandbox** | Masquage `Debug` des clés dans `WaveSandboxConfig`, exclusion des variables secrètes dans les erreurs HTTP RFC 7807, emails outbox et `audit_log` ; refus au démarrage si `WAVE_GATEWAY_MODE=sandbox` sans `WAVE_API_URL` explicite ou si une clé de type `prod`/`live` est configurée hors `APP_ENV=production`. | `wave_phone_change_within_24h_is_audited_flagged_and_alerts_admin`, `infrastructure::payments::gateway::tests::*` |
| **Escalade de privilèges & cloisonnement dépôts** | `Seller` reçoit `403` sur toutes les routes paiement ; `StockManager` limité à la lecture seule cloisonnée (`user_warehouses` fail-closed) et `403` sur mutations ; litige interdit une fois le BC `settled` (`409`). | `rbac_enforces_stock_manager_fail_closed_and_seller_forbidden`, `full_mock_cycle_initiate_webhook_settle_audit_and_admin_email_outbox` |

### 2. Limites assumées (simulation P13)

- **Simulation sans fonds réels & frais non modélisés** : les deux adaptateurs (`mock` et `sandbox`, avec indicateur explicite `"simulated": true`) n'exécutent aucun décaissement réel et ne modélisent pas les commissions Wave.
- **Contrat API Wave externe** : les endpoints `POST /v1/payout`, `GET /v1/payout/{id}` et `GET /v1/payouts?client_reference=...` restent marqués `FORMAT À VALIDER` avant souscription d'un contrat marchand Wave Business réel (double validation quatre-yeux et rapprochement bancaire automatisé requis en production).
