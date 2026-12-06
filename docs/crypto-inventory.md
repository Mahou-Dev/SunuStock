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
| **1** | **TLS entrant** (Client PWA / API → `sunustock-api`) | **HTTP clair** dans `sunustock-api` (`crates/api/src/main.rs`) ; terminaison TLS déléguée en amont | Aucun TLS natif dans l'API aujourd'hui ; reverse-proxy (Caddy/Nginx/CDN) en prod | Dépend du proxy (souvent TLS 1.3 `X25519` + `AES-256-GCM` / `ChaCha20-Poly1305`, cert RSA/ECDSA) | **Longue (3–10 ans)** : CUMP, marges, ventes, comptes, identifiants, paiements | **ÉLEVÉE** si X25519 seul sans hybride PQ | **ÉLEVÉE** (Shor sur échange de clés classique + certificats X.509) | **Hébergeur / Reverse-proxy / CA X.509** |
| **2** | **TLS sortant DB** (`sunustock-api` & `sunustock-worker` → PostgreSQL 16) | **Implémenté côté client** via `sqlx 0.9.1` (`tls-rustls-ring`) ; **désactivé** dans `docker-compose.yml` local | `rustls 0.23.46` + backend **`ring 0.17.14`** (ECDHE classique uniquement, **pas de `X25519MLKEM768`**) | `X25519` / `P-256` / `P-384` (classique) ; pas de PQ avec `ring` | **Longue (3–10 ans)** : l'intégralité des tables financières, utilisateurs et audit | **MOYENNE à ÉLEVÉE** si DB distante / managée hors réseau isolé | **ÉLEVÉE** sur l'échange de clés si lien inter-hôtes sans hybride PQ | **PostgreSQL managé / OpenSSL serveur (≥ 3.5 pour PQ)** |
| **3** | **TLS sortant Tiers** (API Wave, SMTP alertes, SMS) | **Prévu (P10 / P13)** ; non encore câblé en code (`SMTP_HOST=mailpit` en clair en dev) | Futur client HTTP Rust (`rustls`) + SMTP STARTTLS | Dépend du fournisseur distant | **Moyenne (1–5 ans)** : références de paiements Wave, destinataires, montants | **MOYENNE** (flux de règlement et alertes) | **ÉLEVÉE** tant que les serveurs tiers ne négocient pas `X25519MLKEM768` | **Tiers (Wave, fournisseur SMTP/SMS)** |
| **4** | **JWT Access Tokens** (`JwtTokenService`, `crates/infrastructure/src/security.rs`) | **Implémenté** (`jsonwebtoken 9.3.1`) | **`HMAC-SHA256` (`HS256` figé)** ; refus explicite de `alg=none` et d'autres algorithmes | Secret symétrique `JWT_SECRET` ≥ 32 octets (**≥ 256 bits**), **sans `kid` ni rotation** aujourd'hui | **Très courte : 15 min** (`900 s`), claims non confidentiels (`sub`, `role`, `exp`, `iat`, `jti`) | **NULLE** (MAC uniquement, aucun secret chiffré, TTL 15 min) | **FAIBLE (résistant)** : symétrique ≥ 256 bits (≥ 128 bits contre Grover ; insensible à Shor) | Aucune (maîtrise 100 % SunuStock) |
| **5** | **Hachage des mots de passe** (`Argon2PasswordHasher`, `crates/infrastructure/src/security.rs`) | **Implémenté** (`argon2 0.5.3` + `zeroize 1.9.2`) | **`Argon2id` v19** (`0x13`), format PHC `$argon2id$v=19$m=19456,t=2,p=1$...` | `m = 19 456 KiB` (19 MiB), `t = 2`, `p = 1`, sel `OsRng` **128 bits** (16 o), hash **256 bits** (32 o) | **Longue** (durée de vie du mot de passe utilisateur : mois/années) | **FAIBLE** (uniquement en cas d'exfiltration de la table `users`) | **FAIBLE (résistant)** : mémoire-dur symétrique, Grover fortement bridé par la RAM ; aucune agilité/migration auto des paramètres aujourd'hui | Aucune (maîtrise 100 % SunuStock) |
| **6** | **Refresh Tokens** (`JwtTokenService` + table `refresh_tokens`) | **Implémenté** (`OsRng` + `sha2 0.10.9`) | Jeton opaque aléatoire **256 bits** (base64url, 43 car.) + stockage exclusif du digest **`SHA-256`** (`CHAR(64)` hex) | Entropie **256 bits** (`OsRng`), digest **256 bits** (`SHA-256`), rotation par famille + détection de rejeu | **Courte : 7 jours** (`604 800 s`), révoqué à chaque rotation / logout / désactivation | **FAIBLE** (cookie `HttpOnly; SameSite=Strict; Secure` sous TLS ; invalide après 7 j) | **FAIBLE (résistant)** : 256 bits d'entropie + SHA-256 (128 bits préimage Grover) | Aucune (transport dépendant du TLS #1) |
| **7** | **HMAC Webhook Wave** (`POST /api/v1/webhooks/wave`) | **Spécifié (P13)** dans `docs/permissions-matrix.md` et `docs/uml/seq-wave-supplier-payment.md` ; **non encore implémenté** | **`HMAC-SHA256`** (`X-Wave-Signature`) | Secret partagé `WAVE_WEBHOOK_SECRET` (taille définie par Wave ; cible ≥ 256 bits) | **Instantanée** (authentification temps réel d'un callback + idempotence `RG-21`) | **NULLE** (authentification en transit uniquement, pas de chiffrement) | **FAIBLE (résistant)** si secret ≥ 256 bits ; choix d'algorithme **imposé par le tiers Wave** | **Tiers (Wave)** |
| **8** | **Hash chaîné du journal d'audit** (`audit_log`, migration 9) | **Implémenté** (`migrations/20261203143646_audit_log.up.sql`) | **`SHA-256`** via PostgreSQL `pgcrypto` (`digest(..., 'sha256')`), chaînage séquentiel sous `pg_advisory_xact_lock`, table append-only par trigger | Sortie **256 bits** (`CHAR(64)` hex), sans clé (hash pur) | **Très longue (5–10 ans)** : traçabilité légale/comptable anti-fraude (`RG-24`) | **NULLE** (intégrité seule, données en clair en base) | **FAIBLE sur la primitive** (SHA-256 ≥ 85–128 bits quantiques), mais **limite architecturale** : sans ancrage externe ni signature, un `SUPERUSER` DB peut recalculer toute la chaîne | **PostgreSQL (`pgcrypto`)** |
| **9** | **Chiffrement de fichiers médias** (`LocalDiskFileStorage`, `crates/infrastructure/src/media.rs`) | **Aucun chiffrement applicatif** (fichiers JPEG/PNG/WebP en clair sur disque local `./storage/media`) | Aucun (protection d'accès par JWT sur `GET /api/v1/products/{id}/photo` et ré-encodage sans EXIF) | N/A | **Moyenne** (photos catalogue produits, **non confidentielles**) | **NULLE** (images catalogue publiques/commerciales sans PII) | **NULLE** (pas de secret) ; en prod S3/disque chiffré par l'hébergeur | **Hébergeur / Stockage objet (S3 SSE)** |
| **10** | **Exports sensibles (PDF/XLSX P12) & Sauvegardes PostgreSQL (`pg_dump`)** | **Aucun chiffrement applicatif aujourd'hui** (exports P12 à venir ; sauvegardes à la charge de l'exploitation) | Aucun aujourd'hui | N/A | **Très longue (5–10 ans)** : bilans valorisés au CUMP, ventes, fournisseurs, utilisateurs, audit | **ÉLEVÉE** si export ou sauvegarde stocké/transmis en clair ou chiffré uniquement en asymétrique classique (RSA/X25519) | **ÉLEVÉE sans chiffrement hybride PQ ou symétrique 256 bits** | **Exploitation / Hébergeur de backups** |
| **11** | **Aléa & Identifiants** (`OsRng`, `uuid 1.x`, `gen_random_uuid()`) | **Implémenté** (`getrandom` noyau Linux, `UUIDv7` & `UUIDv4`) | CSPRNG système (`OsRng` / `getrandom`), `UUIDv7` horodaté (non secret) | 128 bits (sels) / 256 bits (refresh tokens) | Selon usage | **NULLE** (CSPRNG noyau non vulnérable à Shor) | **FAIBLE (résistant)** | OS / noyau Linux |

---

## 3. Détails techniques vérifiés sur le code existant

### 3.1 `rustls` et `sqlx` (`Cargo.toml` / `Cargo.lock`)
- Version exacte résolue dans `Cargo.lock` : **`rustls 0.23.46`**, **`sqlx 0.9.1`**, **`ring 0.17.14`**.
- Vérification directe dans le manifeste et le code source de `rustls 0.23.46` :
  - `default = ["aws_lc_rs", "logging", "prefer-post-quantum", "std", "tls12"]` : **`prefer-post-quantum` est activé par défaut** lorsque le backend `aws_lc_rs` est utilisé, plaçant `X25519MLKEM768` en première position dans `DEFAULT_KX_GROUPS` (`[X25519MLKEM768, X25519, SECP256R1, SECP384R1]`).
  - En revanche, `Cargo.toml` active actuellement `sqlx = { ..., features = ["tls-rustls-ring", ...] }`, ce qui force `ring 0.17.14` — or **`ring` ne supporte pas ML-KEM / `X25519MLKEM768`**.
  - `sqlx 0.9.1` expose bien la feature `tls-rustls-aws-lc-rs`, permettant de basculer le client PostgreSQL sur `aws-lc-rs` (si le serveur PostgreSQL cible supporte OpenSSL 3.5+ / PQ hybride, le lien DB pourra aussi négocier `X25519MLKEM768`).
- `crates/api/src/main.rs` écoute actuellement uniquement en HTTP clair (`TcpListener::bind(addr)`). La terminaison TLS n'y est pas encore implémentée.

### 3.2 Primitives applicatives existantes (`crates/infrastructure/src/security.rs`)
- **JWT (`JwtTokenService`)** :
  - `jsonwebtoken 9.3.1`, algorithme `HS256` figé côté émission (`Header::new(JwtAlgorithm::HS256)`) et validation (`Validation::new(JwtAlgorithm::HS256)` + vérification explicite `data.header.alg == JwtAlgorithm::HS256`).
  - Secret unique `JWT_SECRET` (minimum 32 octets = 256 bits vérifié dans `AppConfig` et `JwtTokenService::new`).
  - **Manque actuel d'agilité** : aucun `kid` dans l'en-tête JWT, aucune prise en charge de clés multiples (clé active + clés précédentes en lecture) pour une rotation sans coupure.
- **Mots de passe (`Argon2PasswordHasher`)** :
  - `argon2 0.5.3`, `Argon2id` v19, `m=19456 KiB`, `t=2`, `p=1`, sel 16 octets via `OsRng`, sortie 32 octets, `zeroize` sur les buffers en clair.
  - **Manque actuel d'agilité** : `PasswordHasher` ne signale pas si un hash stocké utilise un identifiant/jeu de paramètres obsolète et `AuthService::login` ne ré-hache pas automatiquement à la connexion lors d'une montée de paramètres.
- **Refresh tokens** : 32 octets CSPRNG (`OsRng`), digest `SHA-256` (`sha2 0.10.9`) en base. Déjà conforme aux exigences post-quantiques (256 bits d'entropie + SHA-256).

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
