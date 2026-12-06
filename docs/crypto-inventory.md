# SunuStock — Inventaire cryptographique & Exposition post-quantique

> **Date** : 2026-12-06 · **Branche** : `feature/pq-readiness` (base `develop` `8fc540e`)  
> **Rôles** : Sécurité · Architecture · Backend Senior  
> **Méthode** : Inventaire exhaustif basé uniquement sur le code réel, les migrations SQLx, `Cargo.lock` et les spécifications validées (`docs/`). Aucune garantie non prouvée.

---

## 1. Grille de lecture de la menace quantique

Avant d'évaluer chaque composant de SunuStock, il est essentiel de distinguer deux menaces de nature totalement différente face à un futur ordinateur quantique cryptographiquement pertinent (**CRQC**) :

1. **Algorithme de Shor (menace critique sur l'asymétrique)** : casse en temps polynomial les problèmes de factorisation (RSA) et de logarithme discret sur courbes elliptiques (ECDH, X25519, ECDSA, Ed25519).
   - **Risque immédiat — *Harvest Now, Decrypt Later* (HNDL)** : un attaquant passif qui capture aujourd'hui un trafic TLS négocié uniquement avec X25519 / ECDHE classique ou une sauvegarde chiffrée avec une clé asymétrique classique pourra les déchiffrer dès qu'un CRQC existera, **si les données ont encore de la valeur à cet horizon** (données financières, comptables, personnelles).
   - **Authentification / signatures éphémères** : Shor ne permet *pas* de forger rétroactivement une authentification qui a expiré avant l'existence d'un CRQC (ex. JWT de 15 min, handshake TLS déjà terminé). En revanche, les certificats X.509 et signatures à longue durée devront migrer avant l'arrivée d'un CRQC.
2. **Algorithme de Grover (réduction quadratique sur le symétrique et le hachage)** : divise au mieux par deux la taille effective de clé pour la recherche exhaustive (256 bits → 128 bits post-quantiques), et réduit la recherche de préimage sur un hash $n$ bits à $O(2^{n/2})$ (et collisions BHT à $O(2^{n/3})$ avec coût mémoire quantique énorme).
   - Les primitives symétriques et de hachage **≥ 256 bits** (`AES-256-GCM`, `HMAC-SHA256`, `SHA-256`, `Argon2id` 256 bits) sont **recommandées comme résistantes au post-quantique** par le NIST et l'ANSSI, à condition d'utiliser des clés à entropie ≥ 256 bits.

---

## 2. Inventaire exhaustif de la cryptographie dans SunuStock

### 2.1 Tableau de synthèse

| # | Composant / Flux | Statut actuel | Algorithme & implémentation | Taille de clé / paramètres | Durée de vie des données protégées | Exposition HNDL | Exposition CRQC (futur) | Dépendance externe |
| :-: | :--- | :--- | :--- | :--- | :--- | :---: | :---: | :--- |
| **1** | **TLS entrant** (Client PWA / API → `sunustock-api`) | **Implémenté en option native** (`TLS_CERT_PATH`/`TLS_KEY_PATH` → `serve_tls`) ; ou délégué au reverse-proxy amont si non renseigné | `rustls =0.23.46` + `aws-lc-rs =1.19.0` (`tokio-rustls =0.26.6`) avec ordre explicite **`[X25519MLKEM768, X25519, SECP256R1, SECP384R1]`** ; prouvé via `OpenSSL 3.5.9` (`scripts/verify-tls-pq.sh`) | Échange hybride `X25519MLKEM768` + `TLS_AES_256_GCM_SHA384` ; certificat X.509 classique (`ECDSA P-256`/`RSA`) | **Longue (3–10 ans)** : CUMP, marges, ventes, comptes, identifiants, paiements | **FAIBLE (atténuée)** si TLS natif ou proxy PQ actif ; **ÉLEVÉE** si proxy amont sans hybride PQ | **MOYENNE** (confidentialité couverte par `X25519MLKEM768` ; cert X.509 WebPKI encore classique) | **Hébergeur / Reverse-proxy / CA WebPKI** |
| **2** | **TLS sortant DB** (`sunustock-api` & `sunustock-worker` → PostgreSQL 16) | **Implémenté côté client** via `sqlx 0.9.1` (`tls-rustls-aws-lc-rs`) + `install_pq_crypto_provider()` ; désactivé en local Docker Compose | `rustls =0.23.46` + **`aws-lc-rs =1.19.0`** (`X25519MLKEM768` prioritaire côté client) | `X25519MLKEM768` si le serveur PostgreSQL le supporte (OpenSSL ≥ 3.5), sinon repli `X25519` | **Longue (3–10 ans)** : l'intégralité des tables financières, utilisateurs et audit | **FAIBLE** si serveur DB OpenSSL ≥ 3.5 + `sslmode=verify-full` ; **MOYENNE** si DB sans PQ sur réseau non isolé | **Dépendant du serveur DB** (client prêt) | **PostgreSQL managé / OpenSSL serveur (≥ 3.5 pour PQ)** |
| **3** | **TLS sortant Tiers** (API Wave, SMTP alertes, SMS) | **Prévu (P10 / P13)** ; non encore câblé en code (`SMTP_HOST=mailpit` en clair en dev) | Futur client HTTP Rust (`rustls` + `aws-lc-rs`) + SMTP STARTTLS | Dépend du fournisseur distant | **Moyenne (1–5 ans)** : références de paiements Wave, destinataires, montants | **MOYENNE** (flux de règlement et alertes) | **ÉLEVÉE** tant que les serveurs tiers ne négocient pas `X25519MLKEM768` | **Tiers (Wave, fournisseur SMTP/SMS)** |
| **4** | **JWT Access Tokens** (`JwtTokenService`, `crates/infrastructure/src/security.rs`) | **Implémenté** (`jsonwebtoken =9.3.1`) + adaptateur expérimental `MlDsa65TokenService` (`ml-dsa =0.1.2`, désactivé par défaut) | **`HMAC-SHA256` (`HS256` figé)** en prod ; en-tête **`alg` + `kid` obligatoire** ; rotation multi-clés sans coupure (`JWT_ACTIVE_KID`, `JWT_PREVIOUS_KEYS`) | Secret symétrique `JWT_SECRET` ≥ 32 octets (**≥ 256 bits**) + trousseau de clés précédentes | **Très courte : 15 min** (`900 s`), claims non confidentiels (`sub`, `role`, `exp`, `iat`, `jti`) | **NULLE** (MAC uniquement, aucun secret chiffré, TTL 15 min) | **FAIBLE (résistant)** : symétrique ≥ 256 bits (≥ 128 bits contre Grover ; insensible à Shor) | Aucune (maîtrise 100 % SunuStock) |
| **5** | **Hachage des mots de passe** (`Argon2PasswordHasher`, `crates/infrastructure/src/security.rs`) | **Implémenté** (`argon2 =0.5.3` + `zeroize =1.9.2`) avec identifiant versionné et **migration transparente au login** | **`Argon2id` v19** (`0x13`), format versionné `v1:argon2id-owasp2024:$argon2id$...` + compatibilité PHC legacy (`AUTH_PASSWORD_REHASHED` audité) | `m = 19 456 KiB` (19 MiB), `t = 2`, `p = 1`, sel `OsRng` **128 bits** (16 o), hash **256 bits** (32 o) | **Longue** (durée de vie du mot de passe utilisateur : mois/années) | **FAIBLE** (uniquement en cas d'exfiltration de la table `users`) | **FAIBLE (résistant)** : mémoire-dur symétrique + migration automatique vers de futurs paramètres | Aucune (maîtrise 100 % SunuStock) |
| **6** | **Refresh Tokens** (`JwtTokenService` + table `refresh_tokens`) | **Implémenté** (`OsRng` + `sha2 =0.11.3`) | Jeton opaque aléatoire **256 bits** (base64url, 43 car.) + stockage exclusif du digest **`SHA-256`** (`CHAR(64)` hex) | Entropie **256 bits** (`OsRng`), digest **256 bits** (`SHA-256`), rotation par famille + détection de rejeu | **Courte : 7 jours** (`604 800 s`), révoqué à chaque rotation / logout / désactivation | **FAIBLE** (cookie `HttpOnly; SameSite=Strict; Secure` sous TLS ; invalide après 7 j) | **FAIBLE (résistant)** : 256 bits d'entropie + SHA-256 (128 bits préimage Grover) | Aucune (transport dépendant du TLS #1) |
| **7** | **HMAC Webhook Wave** (`POST /api/v1/webhooks/wave`) | **Spécifié (P13)** dans `docs/permissions-matrix.md` et `docs/uml/seq-wave-supplier-payment.md` ; **non encore implémenté** | **`HMAC-SHA256`** (`X-Wave-Signature`) | Secret partagé `WAVE_WEBHOOK_SECRET` (taille définie par Wave ; cible ≥ 256 bits) | **Instantanée** (authentification temps réel d'un callback + idempotence `RG-21`) | **NULLE** (authentification en transit uniquement, pas de chiffrement) | **FAIBLE (résistant)** si secret ≥ 256 bits ; choix d'algorithme **imposé par le tiers Wave** | **Tiers (Wave)** |
| **8** | **Hash chaîné du journal d'audit** (`audit_log`, migration 9) | **Implémenté** (`migrations/20261203143646_audit_log.up.sql`) | **`SHA-256`** via PostgreSQL `pgcrypto` (`digest(..., 'sha256')`), chaînage séquentiel sous `pg_advisory_xact_lock`, table append-only par trigger | Sortie **256 bits** (`CHAR(64)` hex), sans clé (hash pur) | **Très longue (5–10 ans)** : traçabilité légale/comptable anti-fraude (`RG-24`) | **NULLE** (intégrité seule, données en clair en base) | **FAIBLE sur la primitive** (SHA-256 ≥ 85–128 bits quantiques), mais **limite architecturale** : sans ancrage externe ni signature, un `SUPERUSER` DB peut recalculer toute la chaîne | **PostgreSQL (`pgcrypto`)** |
| **9** | **Chiffrement de fichiers médias** (`LocalDiskFileStorage`, `crates/infrastructure/src/media.rs`) | **Aucun chiffrement applicatif** (fichiers JPEG/PNG/WebP en clair sur disque local `./storage/media`) | Aucun (protection d'accès par JWT sur `GET /api/v1/products/{id}/photo` et ré-encodage sans EXIF) | N/A | **Moyenne** (photos catalogue produits, **non confidentielles**) | **NULLE** (images catalogue publiques/commerciales sans PII) | **NULLE** (pas de secret) ; en prod S3/disque chiffré par l'hébergeur | **Hébergeur / Stockage objet (S3 SSE)** |
| **10** | **Chiffrement de données, Exports sensibles (P12) & Sauvegardes (`pg_dump`)** | **Port `DataCipher` + `Aes256GcmDataCipher` implémentés** (`v1:aes-256-gcm`) ; **`HybridPqBackupCipher` expérimental** sous `pq-experimental` (exports P12 non encore branchés) | `AES-256-GCM` (`aes-gcm =0.11.1`, enveloppe `VersionedCiphertext` avec `kid` + AAD composite) ; expérimental `X25519 + ML-KEM-768 + HKDF-SHA256 + AES-256-GCM` (`x25519-dalek =3.0.0`, `ml-kem =0.3.4`) | Clé symétrique **256 bits** + nonce 96 bits ; hybride `X25519` (32 o) + `ML-KEM-768` (ct 1 088 o, NIST cat. 3) | **Très longue (5–10 ans)** : bilans valorisés au CUMP, ventes, fournisseurs, utilisateurs, audit | **FAIBLE** dès que chiffré via `DataCipher` (AES-256-GCM ou hybride PQ) ; **ÉLEVÉE** si sauvegarde non chiffrée | **FAIBLE** une fois branché sur backups/exports (et crates PQ auditées `1.0`) | **Exploitation / Hébergeur de backups** |
| **11** | **Aléa & Identifiants** (`OsRng`, `uuid 1.x`, `gen_random_uuid()`) | **Implémenté** (`getrandom` noyau Linux, `UUIDv7` & `UUIDv4`) | CSPRNG système (`OsRng` / `getrandom`), `UUIDv7` horodaté (non secret) | 128 bits (sels) / 256 bits (refresh tokens) | Selon usage | **NULLE** (CSPRNG noyau non vulnérable à Shor) | **FAIBLE (résistant)** | OS / noyau Linux |

---

## 3. Détails techniques vérifiés sur le code implémenté (`feature/pq-readiness`)

### 3.1 `rustls`, `aws-lc-rs` et `sqlx` (`Cargo.toml` / `Cargo.lock`)
- Versions exactes épinglées dans `Cargo.toml` : **`rustls =0.23.46`**, **`aws-lc-rs =1.19.0`**, **`tokio-rustls =0.26.6`**, **`rustls-pki-types =1.16.0`**, **`sqlx 0.9.1`** (`tls-rustls-aws-lc-rs`).
- Vérification directe dans `rustls 0.23.46` :
  - `default = ["aws_lc_rs", "logging", "prefer-post-quantum", "std", "tls12"]` place `X25519MLKEM768` en première position dans `DEFAULT_KX_GROUPS` (`[X25519MLKEM768, X25519, SECP256R1, SECP384R1]`).
  - `crates/infrastructure/src/tls.rs` fixe explicitement cet ordre dans `pq_aws_lc_crypto_provider()` et l'installe au démarrage (`api`, `worker`, `create_pool_lazy`).
- `crates/api/src/main.rs` + `crates/api/src/tls_server.rs` activent le serveur HTTPS natif TLS 1.3 (`X25519MLKEM768`) dès que `TLS_CERT_PATH` et `TLS_KEY_PATH` sont fournis ; à défaut, l'API reste en HTTP interne derrière un reverse-proxy.

### 3.2 Primitives applicatives (`crates/infrastructure/src/security.rs` & `pq_experimental.rs`)
- **JWT (`JwtTokenService`)** :
  - `jsonwebtoken =9.3.1`, algorithme `HS256` figé côté émission et validation (`Validation::new(Algorithm::HS256)` + contrôle explicite `alg == HS256`), secret `JWT_SECRET >= 32` octets (256 bits).
  - En-tête `kid` obligatoire (`JWT_ACTIVE_KID`) et trousseau multi-clés (`JWT_PREVIOUS_KEYS`) permettant une rotation sans coupure testée de bout en bout.
- **Mots de passe (`Argon2PasswordHasher`)** :
  - `argon2 =0.5.3`, `Argon2id` v19, `m=19456 KiB`, `t=2`, `p=1`, sel 16 octets `OsRng`, `zeroize =1.9.2`.
  - Format versionné `v1:argon2id-owasp2024:$argon2id$...` + détection `needs_rehash()` + migration transparente à la connexion (`AUTH_PASSWORD_REHASHED` dans `audit_log`) pour les hash legacy PHC ou paramètres obsolètes.
- **Chiffrement de données (`DataCipher` / `Aes256GcmDataCipher`)** :
  - Enveloppe JSON auto-descriptive `VersionedCiphertext` (`version`, `algorithm`, `key_id`, `kem_header`, `nonce_b64`, `ciphertext_b64`) avec AAD composite ; implémentation standard `AES-256-GCM` (`aes-gcm =0.11.1`) avec rotation par `kid`.
- **Refresh tokens** : 32 octets CSPRNG (`OsRng`), digest `SHA-256` (`sha2 =0.11.3`) en base.
- **Module expérimental (`pq-experimental`, désactivé par défaut)** :
  - `MlDsa65TokenService` (`ml-dsa =0.1.2`, FIPS 204, activable uniquement avec `--features pq-experimental` + `TOKEN_SIGNING_MODE=ml-dsa-65-experimental`) : mesuré à **4 661 octets** (`sign=2,16 ms`, `verify=0,65 ms` en `--release`), **non recommandé en production**.
  - `HybridPqBackupCipher` (`x25519-dalek =3.0.0` + `ml-kem =0.3.4` + `hkdf =0.13.0` + `aes-gcm =0.11.1`) : chiffrement hybride `X25519 + ML-KEM-768 + HKDF-SHA256 + AES-256-GCM` prêt pour les futures archives/exports sensibles.

### 3.3 Chaîne d'audit PostgreSQL (`migrations/20261203143646_audit_log.up.sql`)
- `pgcrypto` (`digest(..., 'sha256')`) avec `prev_hash` → `current_hash` chaîné sous `pg_advisory_xact_lock` et protégé par trigger `trg_audit_log_immutable`.
- Résistant à Grover en tant que primitive de hachage 256 bits, mais ne remplace pas une signature asymétrique / ancrage externe contre une compromission complète du serveur PostgreSQL.

---

## 4. Cartographie des responsabilités : SunuStock vs Hébergeur vs Tiers

| Domaine | Sous contrôle direct de SunuStock | Dépend de l'hébergeur / infrastructure | Dépend d'un tiers externe |
| :--- | :--- | :--- | :--- |
| **TLS entrant (API)** | Option TLS natif `rustls` + `aws-lc-rs` (`X25519MLKEM768` prioritaire) si l'API termine elle-même le TLS ; en-têtes HTTP de sécurité | Si terminaison en amont (Caddy, Nginx, Cloudflare, AWS ALB/CloudFront) : version OpenSSL/Go/BoringSSL du proxy, politique TLS 1.3, HSTS et renouvellement des certificats X.509 | Autorités de certification publiques (Let's Encrypt / WebPKI) pour les futurs certificats signés en PQ (ML-DSA non encore déployé dans WebPKI grand public) et navigateurs clients |
| **TLS base de données** | Choix du backend `sqlx` (`tls-rustls-aws-lc-rs`) et `sslmode=verify-full` dans `DATABASE_URL` | Configuration TLS du serveur PostgreSQL 16 (version OpenSSL ≥ 3.5 requise côté serveur pour `X25519MLKEM768`) et isolation réseau privé | Image/service PostgreSQL managé (RDS, Neon, Supabase, Scaleway, etc.) |
| **JWT & Mots de passe** | **100 % SunuStock** (algorithmes, `kid`, rotation de clés, enveloppe versionnée, ré-hachage transparent, module expérimental `ml-dsa`) | Gestion sécurisée des variables secrètes (`JWT_SECRET`, trousseau de clés, KMS/Vault) | — |
| **Webhook & API Wave** | Vérification temps constant HMAC-SHA256, anti-rejeu idempotent, `rustls` côté client sortant | — | **Wave** impose l'algorithme HMAC du webhook, la taille du secret et la pile TLS de `api.wave.com` / `sandbox.wave.com` |
| **Sauvegardes & Exports** | Module optionnel de chiffrement hybride `X25519 + ML-KEM-768 + AES-256-GCM` pour archives/exports sensibles | Chiffrement disque / S3 SSE, politique de rétention et stockage hors site des backups | Fournisseur de stockage objet (S3 / MinIO / R2) |
