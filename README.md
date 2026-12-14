# SunuStock

Plateforme de gestion intelligente des stocks pour quincailleries, pharmacies et épiceries de Ziguinchor.

## Architecture & Stack (P0)

- **Langage** : Rust (édition 2024, architecture hexagonale stricte)
- **API** : Axum + Tokio + `tracing` (logs JSON structurés) + OpenAPI (`utoipa`)
- **Base de données** : PostgreSQL 16 + SQLx (`rustls`, migrations dans `migrations/`)
- **Sécurité** : JWT (Access/Refresh) + RBAC (`Administrateur`, `Gestionnaire de stock`, `Vendeur`)
- **Frontend** : Leptos (WASM / PWA hors-ligne) réservé dans `frontend/`
- **Qualité** : `rustfmt`, `clippy -D warnings`, `cargo-deny`, `cargo-audit`, couverture ≥ 60 % (`cargo-llvm-cov`)

## Structure du workspace

| Crate / Dossier | Rôle |
| :--- | :--- |
| `crates/domain` (`sunustock-domain`) | Cœur métier pur (objets-valeurs, agrégats, invariants, ports) |
| `crates/application` (`sunustock-application`) | Cas d'usage et orchestration applicative |
| `crates/infrastructure` (`sunustock-infrastructure`) | Adaptateurs sortants (PostgreSQL/SQLx, config typée, tracing, Wave, notifications) |
| `crates/shared` (`sunustock-shared`) | Contrats DTO sérialisables partagés (compatible `wasm32-unknown-unknown`) |
| `crates/api` (`sunustock-api`) | Binaire serveur HTTP Axum (`/health`, `/ready`, `/api-docs/openapi.json`) |
| `crates/worker` (`sunustock-worker`) | Binaire tâches de fond (alertes seuils & péremption J-30 / J-7) |
| `frontend/` | Dossier réservé au frontend Leptos (WASM + Trunk) |
| `docs/` | User stories, modèle de domaine, UML Mermaid, ADR, matrice RBAC, roadmap |

## Documentation

- [User Stories](docs/user-stories.md)
- [Modèle de domaine & règles de gestion](docs/domain-model.md)
- [Diagrammes UML](docs/uml/README.md)
- [Architecture Decision Records (ADR)](docs/adr/README.md)
- [Matrice des permissions RBAC](docs/permissions-matrix.md)
- [Couverture d'audit & non-répudiation](docs/audit-coverage.md)
- [Analytique, Tableaux de bord & Prévisions (`P11`)](docs/analytics.md)
- [Exports PDF & Excel `.xlsx` (`P12`)](docs/exports.md)
- [Paiements fournisseurs Wave Sandbox & Simulation (`P13`)](docs/payments.md)
- [Contrat OpenAPI 3.1, Swagger UI & Collection Postman (`P14`)](docs/openapi.md) · [openapi.yaml](docs/openapi.yaml)
- [Guide de déploiement (API, Worker, PgBouncer/Neon, SMTP/SMS)](docs/deployment.md)
- [Scénario d'alertes & notifications (Mailpit / SMS)](docs/scenarios/alerts.md)
- [Scénario E2E paiements fournisseurs Wave (`curl` HMAC / Mailpit / litige)](docs/scenarios/payments.md)
- [Inventaire cryptographique & PQ](docs/crypto-inventory.md)
- [Revue de sécurité (OWASP ASVS & PQ)](docs/security-review.md)
- [Roadmap 6 sprints](docs/roadmap.md)

## Niveau de sécurité post-quantique

SunuStock adopte une approche **pragmatique, mesurée et sans surpromesse** documentée dans [docs/crypto-inventory.md](docs/crypto-inventory.md) et [ADR-0006](docs/adr/0006-agilite-cryptographique-et-post-quantique.md).

- **Ce qui est couvert et vérifié aujourd'hui** :
  - **Protection anti-*Harvest Now, Decrypt Later* (HNDL) en TLS 1.3** : `rustls =0.23.46` + `aws-lc-rs =1.19.0` négocie en priorité le groupe hybride **`X25519MLKEM768`** (mode TLS natif optionnel `TLS_CERT_PATH`/`TLS_KEY_PATH` + client PostgreSQL `sqlx` `tls-rustls-aws-lc-rs`), vérifié par tests automatisés et par `./scripts/verify-tls-pq.sh` (`OpenSSL 3.5.9`).
  - **Primitives symétriques & hachage résistantes à Grover** : JWT `HS256` (secret ≥ 256 bits, TTL 15 min) avec en-tête `kid` obligatoire et rotation sans coupure (`JWT_ACTIVE_KID`, `JWT_PREVIOUS_KEYS`), `Argon2id` (OWASP 2024) versionné avec migration transparente à la connexion, refresh tokens opaques 256 bits (`OsRng` + `SHA-256`), enveloppe AEAD `AES-256-GCM` versionnée (`DataCipher`).
  - **Agilité prouvée (module `pq-experimental` isolé, désactivé par défaut)** : adaptateurs drop-in `ML-DSA-65` (FIPS 204) et chiffrement hybride `X25519 + ML-KEM-768 + AES-256-GCM` testés et mesurés en CI, **explicitement déconseillés en production** tant que les crates PQ RustCrypto sont en `0.x` non auditées.
- **Ce qui dépend de l'hébergeur ou d'un tiers** :
  - Terminaison TLS amont si l'API est déployée derrière un reverse-proxy/CDN (Caddy Go ≥ 1.24, Nginx + OpenSSL ≥ 3.5, Cloudflare PQ) — contrôlable avec `./scripts/verify-tls-pq.sh <hote:443> <sni>`.
  - Support serveur TLS `X25519MLKEM768` sur PostgreSQL managé (OpenSSL ≥ 3.5 requis côté DB), ainsi que la pile TLS et l'algorithme HMAC des tiers externes (Wave, SMTP, SMS).
- **Ce qui n'est pas couvert aujourd'hui** :
  - Les **certificats X.509 WebPKI** restent classiques (`ECDSA`/`RSA`) en attendant leur standardisation et leur déploiement par les autorités publiques et navigateurs.
  - Les **sauvegardes et exports longue durée** ne sont pas encore chiffrés automatiquement en production par `HybridPqBackupCipher` (prévu après stabilisation/audit `1.0` des crates PQ et implémentation des exports P12).
  - La chaîne `SHA-256` d'`audit_log` ne dispose pas encore d'un **ancrage cryptographique externe** contre une compromission `SUPERUSER` PostgreSQL.

## Alertes automatiques, Worker CRON & Notifications (`P10`)

- **Worker asynchrone (`crates/worker`)** : consomme `domain_events_outbox` en quasi temps réel (< 1 s), exécute le balayage quotidien à `07:00 Africa/Dakar` (`J-30`, `J-7`, `expired` + seuils) et expédie `notification_outbox` avec reprise après crash, digest SMS, plafond journalier (avec bascule email/`in_app`, sans suppression silencieuse des alertes critiques) et backoff exponentiel + jitter.
- **Compatibilité poolers PostgreSQL (PgBouncer / Neon)** : les verrous consultatifs de **session** (`pg_advisory_lock`) étant incompatibles avec les poolers en mode transaction, le balayage quotidien utilise exclusivement un verrou consultatif **transactionnel** (`pg_try_advisory_xact_lock`) libéré automatiquement au `COMMIT`/`ROLLBACK` (détails dans [docs/deployment.md](docs/deployment.md)).
- **Fournisseurs Email / SMS** :
  - **Email** : `lettre` (`rustls`), **Mailpit** en local (`SMTP 127.0.0.1:1025`, UI `http://127.0.0.1:8025`) et CI, `STARTTLS` en production.
  - **SMS** : `console` (défaut local), **`twilio`** (**référence officielle vérifiée**) et `sendflash` (**format non vérifié, à valider sur la documentation officielle `SendFlash` avant toute mise en production**).
- **Sémantique `seuil = 0`** : un produit dont `min_stock_threshold = 0` (sans règle dédiée > 0) ne génère aucune alerte, y compris en rupture (avertissement à afficher côté interface produit).

## Paiements fournisseurs Wave (`P13` — Simulation)

> Documentation complète dans [docs/payments.md](docs/payments.md) et walkthrough dans [docs/scenarios/payments.md](docs/scenarios/payments.md).

- **Simulation uniquement (`simulated: true`)** : mode `WAVE_GATEWAY_MODE=mock` par défaut en local et CI ; aucun vrai fonds ne circule.
- **Mode `sandbox` sécurisé (`FORMAT À VALIDER`)** : aucun domaine `sandbox.wave.com` inventé par défaut (`WAVE_API_URL` explicite exigée, ex. `https://api.wave.com` après validation partenaire), et démarrage refusé si une clé de type `prod` est détectée hors `APP_ENV=production`.
- **Sécurité & idempotence** : bénéficiaire lu exclusivement sur `suppliers.wave_phone` (alerte Admin si modifié `< 24 h`), idempotence `(purchase_order_id, idempotency_key)` + réconciliation worker des orphelins sous `pg_try_advisory_xact_lock`, et vérification `Wave-Signature` (`HMAC-SHA256` temps constant + anti-rejeu) avant JSON/DB.

## Démarrage rapide

```bash
cp .env.example .env
just up        # Démarre PostgreSQL 16, Mailpit (http://127.0.0.1:8025), API et Worker via Docker Compose
just lint test cov
```
