# ADR-0006 — Agilité cryptographique et préparation post-quantique (PQ Readiness)

- **Statut** : Accepté
- **Date** : 2026-12-06
- **Décideurs** : Équipe SunuStock (Sécurité · Architecture · Backend)
- **Références** : [Inventaire cryptographique](../crypto-inventory.md), [ADR-0002](0002-architecture-hexagonale.md), [ADR-0003](0003-auth-jwt-rbac.md), [Revue de sécurité](../security-review.md), NIST FIPS 203 (ML-KEM) & FIPS 204 (ML-DSA)

---

## 1. Contexte

SunuStock manipule des données commerciales et financières sensibles sur des horizons pluriannuels (3 à 10 ans : CUMP, marges, ventes, comptes utilisateurs, journaux d'audit comptable, paiements fournisseurs). L'émergence future d'un ordinateur quantique cryptographiquement pertinent (**CRQC**) impose de traiter dès aujourd'hui deux axes concrets, **sans surpromesse ni déstabilisation de la production** :

1. **Menace immédiate *Harvest Now, Decrypt Later* (HNDL)** : un trafic TLS ou une archive chiffrée aujourd'hui avec un échange de clés uniquement classique (X25519 / ECDHE / RSA) peut être enregistré puis déchiffré ultérieurement par l'algorithme de Shor.
2. **Agilité cryptographique** : pouvoir faire évoluer les clés, les paramètres de hachage et les primitives de chiffrement ou de signature **sans coupure de service ni réécriture du cœur métier**, grâce aux ports hexagonaux (`TokenService`, `PasswordHasher`, `DataCipher`).

L'inventaire complet de toutes les primitives du projet et de leur exposition réelle (Shor vs Grover) est tenu à jour dans [docs/crypto-inventory.md](../crypto-inventory.md).

---

## 2. Décisions retenues

### 2.1 TLS 1.3 hybride post-quantique (`X25519MLKEM768`)

- **Backend unifié `rustls =0.23.46` + `aws-lc-rs =1.19.0`** :
  - `sqlx` bascule de `tls-rustls-ring` vers **`tls-rustls-aws-lc-rs`** (car `ring` ne supporte pas ML-KEM).
  - Au démarrage de `sunustock-api`, `sunustock-worker` et `create_pool_lazy`, `install_pq_crypto_provider()` enregistre un `CryptoProvider` explicite qui ordonne les groupes d'échange de clés ainsi :
    `[X25519MLKEM768, X25519, SECP256R1, SECP384R1]`.
  - Cette configuration explicite garantit qu'une future mise à jour de `rustls` ne peut pas rétrograder silencieusement la priorité de `X25519MLKEM768`.
- **Mode TLS natif optionnel dans `sunustock-api`** :
  - Si `TLS_CERT_PATH` et `TLS_KEY_PATH` sont renseignés ensemble, `sunustock-api` termine directement TLS 1.3 via `tokio-rustls =0.26.6` + `serve_tls` (`crates/api/src/tls_server.rs`), avec ALPN `["h2", "http/1.1"]`, `ConnectInfo<SocketAddr>` préservé pour `tower_governor`, et cookie `Secure` automatiquement activé.
  - Si ces variables sont omises, l'API écoute en HTTP interne derrière un reverse-proxy de production.
- **Vérification automatisée & preuve reproductible** :
  - Test d'intégration `tls_native_server_negotiates_hybrid_x25519_mlkem768_and_serves_health` (`crates/api/tests/crypto_agility.rs`) vérifiant à la fois `rustls` (`NamedGroup::X25519MLKEM768`) et `openssl s_client` (si OpenSSL ≥ 3.5 est présent).
  - Script exécutable [`scripts/verify-tls-pq.sh`](../../scripts/verify-tls-pq.sh) utilisable en local (autonome) ou en audit contre un reverse-proxy distant.
  - Sortie réelle vérifiée sur `sunustock-api` avec `OpenSSL 3.5.9` :
    ```text
    Peer signature type: ecdsa_secp256r1_sha256
    Negotiated TLS1.3 group: X25519MLKEM768
    New, TLSv1.3, Cipher is TLS_AES_256_GCM_SHA384
    Protocol: TLSv1.3
    HTTP/1.1 200 OK
    {"status":"ok","service":"sunustock-api","version":"0.1.0"}
    ```

#### Configuration attendue lorsque le TLS est terminé en amont (hébergeur / reverse-proxy)

Si l'API tourne en HTTP interne derrière un point d'entrée de production, l'opérateur doit vérifier le point d'entrée avec `./scripts/verify-tls-pq.sh <hote:443> <sni>` :

- **Caddy (compilé avec Go ≥ 1.24)** : `X25519MLKEM768` est activé par défaut en TLS 1.3 ; imposer `protocols tls1.3` (ou `tls1.2 tls1.3`) et `Strict-Transport-Security`.
- **Nginx (lié à OpenSSL ≥ 3.5)** :
  ```nginx
  ssl_protocols TLSv1.3;
  ssl_ecdh_curve X25519MLKEM768:X25519:secp256r1;
  add_header Strict-Transport-Security "max-age=63072000; includeSubDomains" always;
  ```
- **Cloudflare / CDN managé** : activer *Post-Quantum Cryptography (X25519MLKEM768)* en bordure (activé par défaut sur les zones récentes) **et** chiffrer le lien origine (Full Strict) vers `sunustock-api` en TLS natif.

### 2.2 JWT `HS256` (secret ≥ 256 bits) + `kid` obligatoire + rotation sans coupure

- **Maintien de `HS256` en production** :
  - SunuStock est un émetteur/vérificateur monolithique (`sunustock-api`). `HMAC-SHA256` avec un secret ≥ 256 bits (`JWT_SECRET >= 32` octets vérifié au démarrage) est **insensible à l'algorithme de Shor**, conserve une sécurité effective ≥ 128 bits contre Grover, ne transporte aucun secret chiffré (exposition HNDL nulle) et expire en 15 min (`900 s`).
  - Remplacer `HS256` par une signature post-quantique asymétrique en production aujourd'hui n'apporterait **aucun gain de sécurité** tout en augmentant fortement la taille des en-têtes HTTP.
- **Rotation de clés sans coupure (`kid` strict)** :
  - Chaque jeton émis porte explicitement `alg: "HS256"` et `kid: "<JWT_ACTIVE_KID>"` (défaut `"k1"`).
  - La vérification rejette tout jeton sans `kid`, avec `kid` inconnu ou avec `alg != HS256`.
  - `JWT_PREVIOUS_KEYS="k1:<secret1>,k0:<secret0>"` permet une rotation en 3 étapes sans déconnecter les utilisateurs actifs :
    1. Déployer avec `JWT_ACTIVE_KID=k2`, `JWT_SECRET=<secret2>`, `JWT_PREVIOUS_KEYS=k1:<secret1>`.
    2. Attendre `JWT_ACCESS_TTL_SECONDS` (15 min) pour l'expiration naturelle de tous les jetons `k1`.
    3. Retirer `k1` de `JWT_PREVIOUS_KEYS`.

### 2.3 Agilité des mots de passe & du chiffrement de données

- **Identifiant d'algorithme versionné sur les mots de passe** :
  - Nouveau format stocké : `v1:argon2id-owasp2024:$argon2id$v=19$m=19456,t=2,p=1$...`.
  - Compatibilité ascendante totale avec les anciens hash PHC bruts (`$argon2id$...`, ex. `scripts/seed.sql` ou comptes existants), identifiés comme `legacy:argon2id-phc`.
  - `PasswordHasher` expose `active_algorithm_id()`, `identify_algorithm()` et `needs_rehash()`.
  - Lors d'une connexion réussie (`AuthService::login`), si `needs_rehash()` est vrai (format legacy ou paramètres `m/t/p` devenus obsolètes), le mot de passe est immédiatement ré-haché avec le profil courant, persisté en base (`update_password`) et journalisé dans `audit_log` sous l'action `AUTH_PASSWORD_REHASHED` (`before_state.algorithm` → `after_state.algorithm`).
- **Port `DataCipher` et enveloppe `VersionedCiphertext`** :
  - Tout chiffrement de données applicatives passe par le port `DataCipher` et une enveloppe JSON auto-descriptive (`version`, `algorithm`, `key_id`, `kem_header` optionnel, `nonce_b64`, `ciphertext_b64`), liée par un AAD composite incluant `(version, algorithm, key_id, kem_header, aad_contexte)` pour empêcher toute attaque par substitution d'algorithme ou de clé.
  - Implémentation standard : `Aes256GcmDataCipher` (`v1:aes-256-gcm`, 256 bits, rotation par `kid`).

### 2.4 Module expérimental `pq-experimental` (désactivé par défaut)

Isolé derrière la feature Cargo `pq-experimental` (désactivée par défaut dans le binaire de production) et une variable explicite (`TOKEN_SIGNING_MODE=ml-dsa-65-experimental`) :

1. **`MlDsa65TokenService`** (`crates/infrastructure/src/pq_experimental.rs`) :
   - Second adaptateur du trait `TokenService` utilisant **ML-DSA-65 (FIPS 204)** via `ml-dsa =0.1.2` (`alg: "ML-DSA-65"`, `kid`, rotation multi-clés).
   - Prouve par construction l'agilité de l'architecture hexagonale : `AuthService` et les handlers `Axum` fonctionnent sans aucune modification.
   - **Mesures réelles (profil `--release`, `opt-level = "z"`)** :
     | Métrique | `HS256` (production) | `ML-DSA-65` (`pq-experimental`) | Facteur |
     | :--- | :---: | :---: | :---: |
     | Taille du jeton complet | **283 octets** | **4 661 octets** (signature : 3 309 o) | **× 16,5** |
     | Latence signature (`--release`) | ~microsecondes | **2,16 ms** (18,8 ms en debug) | — |
     | Latence vérification (`--release`) | ~microsecondes | **0,65 ms** (7,6 ms en debug) | — |
   - **Position explicite : NON recommandé en production** :
     - Crates RustCrypto PQ encore en `0.x` (`ml-dsa =0.1.2`, `ml-kem =0.3.4`), non auditées formellement.
     - Jeton > 4 Ko (dépasse la limite standard des cookies HTTP et pénalise les réseaux mobiles 3G/4G de Ziguinchor).
     - Aucun gain de sécurité par rapport à `HS256` ≥ 256 bits en architecture mono-émetteur.
2. **`HybridPqBackupCipher`** (`crates/infrastructure/src/pq_experimental.rs`) :
   - Adaptateur du trait `DataCipher` combinant **`X25519` + `ML-KEM-768` + `HKDF-SHA256` + `AES-256-GCM`** (`v1:x25519-mlkem768-hkdf-sha256-aes256gcm`).
   - Sécurité hybride : la clé de données 256 bits reste protégée tant qu'au moins *l'un* des deux schémas (`X25519` ou `ML-KEM-768`) tient.
   - Destiné à préparer le chiffrement futur des sauvegardes PostgreSQL et des exports comptables sensibles (P12), une fois les crates PQ stabilisées en `1.0` et auditées.

### 2.5 Épinglage des versions & gouvernance CI

Toutes les dépendances cryptographiques sont épinglées à une version exacte (`=x.y.z`) dans `Cargo.toml` :
`argon2 =0.5.3`, `jsonwebtoken =9.3.1`, `sha2 =0.11.3`, `hkdf =0.13.0`, `aes-gcm =0.11.1`, `rustls =0.23.46`, `aws-lc-rs =1.19.0`, `tokio-rustls =0.26.6`, `rustls-pki-types =1.16.0`, `zeroize =1.9.2`, et sous `pq-experimental` : `ml-dsa =0.1.2`, `ml-kem =0.3.4`, `x25519-dalek =3.0.0`.
La CI exécute en continu `cargo fmt --check`, `cargo clippy --workspace --all-targets` (défaut et `--all-features`), `cargo deny check`, `cargo audit` et les suites de tests (y compris `pq-experimental`).

---

## 3. Alternatives écartées

| Alternative | Motif de rejet |
| :--- | :--- |
| **Basculer les JWT de production sur ML-DSA-65 dès maintenant** | Régression réseau (× 16,5 de taille par requête), dépendance à une crate `0.1.x` non auditée, zéro gain face à `HS256` 256 bits en mono-émetteur. |
| **Conserver `sqlx` sur `tls-rustls-ring`** | `ring` ne propose aucun échange hybride ML-KEM ; maintenir deux backends TLS (`ring` + `aws-lc-rs`) introduit une complexité inutile et empêche l'utilisation de `X25519MLKEM768` vers PostgreSQL. |
| **KEM post-quantique pur (`ML-KEM-768` sans `X25519`)** | Contraire aux recommandations NIST/ANSSI actuelles : en cas de faille cryptanalytique ou d'implémentation sur un algorithme récent, l'approche hybride garantit au minimum le niveau classique éprouvé de `X25519`. |
| **Accepter les JWT sans `kid` en mode permissif** | Complique l'audit de rotation et autorise des jetons ambigus ; un `kid` strict rend la révocation d'une ancienne clé déterministe et immédiate. |

---

## 4. Limites honnêtes & dépendances externes

Cette implémentation **ne prétend pas** rendre l'ensemble du système « invulnérable au quantique » :

- **Certificats X.509 WebPKI** : l'authentification serveur TLS repose toujours sur des certificats classiques (`ECDSA P-256` / `RSA`) car les autorités publiques (Let's Encrypt / navigateurs) ne déploient pas encore de chaînes `ML-DSA` en production. Cela protège contre le HNDL (confidentialité), mais pas contre un CRQC actif en homme-du-milieu futur tant que WebPKI n'a pas migré.
- **Tiers hors contrôle SunuStock** : la négociation `X25519MLKEM768` vers PostgreSQL exige un serveur PostgreSQL compilé avec OpenSSL ≥ 3.5 ; les appels vers Wave, SMTP et SMS dépendent de la pile TLS de ces fournisseurs ; le webhook Wave impose `HMAC-SHA256`.
- **Chaîne `audit_log`** : `SHA-256` est résistant à Grover, mais l'absence d'ancrage externe ou de signature par clé matérielle laisse un attaquant `SUPERUSER` PostgreSQL capable de recalculer la chaîne complète (risque infrastructurel, indépendant du quantique).
- **`HEALTHCHECK` Docker avec TLS natif** : `--healthcheck` sonde `127.0.0.1:<port>/health` en HTTP clair (mode standard derrière reverse-proxy). Si `TLS_CERT_PATH` est activé dans le conteneur, un probe externe/orchestrateur HTTPS doit être configuré.

---

## 5. Plan de migration phasé

| Phase | Horizon | Actions |
| :--- | :--- | :--- |
| **Phase 1 (Actuelle — implémentée)** | Immédiat | TLS hybride `X25519MLKEM768` (API natif + client `sqlx`), JWT `HS256` ≥ 256 bits avec rotation `kid`, hachage Argon2id versionné + migration transparente, `DataCipher` versionné, banc `pq-experimental` isolé, audit continu CI. |
| **Phase 2 (Infrastructure & P12/P13)** | Court / Moyen terme | Activer `sslmode=verify-full` vers PostgreSQL managé OpenSSL ≥ 3.5 ; vérifier le reverse-proxy prod via `scripts/verify-tls-pq.sh` ; ancrage périodique hors-base de `audit_log` ; chiffrement des exports/sauvegardes sensibles via `DataCipher`. |
| **Phase 3 (Écosystème PQ mature)** | Moyen / Long terme | Passer les crates `ml-kem` / `ml-dsa` sur versions `1.0` auditées (ou `aws-lc-rs` FIPS) pour activer `HybridPqBackupCipher` sur les sauvegardes longue durée ; adopter les certificats X.509 post-quantiques dès leur disponibilité WebPKI ; basculer `TokenService` vers un vérificateur asymétrique PQ uniquement si une architecture multi-services/JWKS publique est introduite. |
