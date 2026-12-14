# Guide de Déploiement — API, Worker CRON, Poolers PostgreSQL & Notifications (`SunuStock`)

> **Services** : `sunustock-api` ([docker/api.Dockerfile](../docker/api.Dockerfile)) · `sunustock-worker` ([docker/worker.Dockerfile](../docker/worker.Dockerfile))  
> **Orchestration locale** : [docker-compose.yml](../docker-compose.yml)

---

## 1. Architecture de déploiement

SunuStock s'exécute en deux binaires Rust indépendants partageant la même base PostgreSQL 16 :

1. **`sunustock-api`** : serveur HTTP/HTTPS Axum servant `/api/v1/*`, `/health`, `/ready` et `/swagger-ui`.
2. **`sunustock-worker`** : binaire d'arrière-plan (`sunustock-worker`) assurant trois tâches continues et résilientes avec arrêt gracieux sur `SIGINT` / `SIGTERM` :
   - **Consommateur rapide `domain_events_outbox`** (`WORKER_OUTBOX_POLL_MS=500`) : évalue les alertes de stock/péremption dès qu'un mouvement (vente, sortie, transfert, inventaire, réception BC) est validé, en marquant l'événement consommé dans la même transaction ACID que l'alerte et l'audit.
   - **Balayage quotidien planifié** (`WORKER_SWEEP_CRON="0 0 7 * * *"`, fuseau `Africa/Dakar`) : détecte les lots franchissant `J-30`, `J-7`, `expired` et réconcilie les seuils de stock.
   - **Expéditeur `notification_outbox`** (`WORKER_DISPATCH_POLL_MS=1000`) : reprise automatique des lignes bloquées après crash (`WORKER_PROCESSING_LEASE_SECS=60`), regroupement digest SMS, respect du plafond journalier avec bascule email/`in_app` et backoff exponentiel + jitter.

---

## 2. Verrous consultatifs & compatibilité poolers PostgreSQL (PgBouncer / Neon)

> [!IMPORTANT]
> **Incompatibilité des verrous consultatifs de session avec les poolers en mode transaction (Amendement 6)** :  
> Les verrous consultatifs **de session** (`pg_advisory_lock` / `pg_try_advisory_lock` / `pg_advisory_unlock`) sont **strictement incompatibles** avec **PgBouncer en mode `transaction`** et avec les endpoints poolés **Neon** (`-pooler`). En mode transaction, deux requêtes successives d'une même connexion applicative peuvent être routées vers deux backends PostgreSQL distincts : un verrou acquis via `pg_try_advisory_lock` peut ne jamais être libéré sur le bon backend (fuite de verrou permanente ou double exécution silencieuse).

**Décision d'architecture appliquée dans SunuStock** :
- Le balayage quotidien du worker (`PgAlertEvaluationEngine::run_global_sweep`) utilise **exclusivement un verrou consultatif transactionnel** :
  ```sql
  SELECT pg_try_advisory_xact_lock(hashtextextended('sunustock.worker.daily_sweep', 0))
  ```
  à l'intérieur de la transaction qui exécute le balayage. Le verrou est garanti d'appartenir au backend unique de la transaction et est **libéré automatiquement par PostgreSQL au `COMMIT` ou au `ROLLBACK`** (y compris en cas de crash brutal du worker ou derrière PgBouncer/Neon en mode transaction).
- La chaîne d'audit `audit_log` suit le même principe (`pg_advisory_xact_lock` dans le trigger `BEFORE INSERT`).
- Si un déploiement exécute plusieurs réplicas de `sunustock-worker`, tous peuvent tourner en parallèle en toute sécurité :
  - L'outbox (`domain_events_outbox` & `notification_outbox`) est partitionnée sans contention via `FOR UPDATE SKIP LOCKED`.
  - Le balayage quotidien `07:00 Africa/Dakar` n'est exécuté que par l'unique instance qui obtient `pg_try_advisory_xact_lock = true` ; les autres retournent immédiatement sans doublon.
- **Migrations SQLx** : pour exécuter `sqlx migrate run` sur Neon/PgBouncer, utiliser toujours l'**URL de connexion directe (non poolée)** avec le rôle propriétaire, tandis que l'API et le worker peuvent utiliser l'URL poolée (rôle applicatif non privilégié `sunustock_app`).

---

## 3. Configuration Email (SMTP) & SMS (Twilio / SendFlash / Console)

### Email (`lettre` + `rustls`)
- **Développement / CI** : Mailpit (`SMTP_HOST=mailpit` en Docker Compose, `127.0.0.1` hors Docker ou en CI GitHub Actions, `SMTP_PORT=1025`, `SMTP_USE_TLS=false`, interface web `http://127.0.0.1:8025`).
- **Production** : activer `SMTP_USE_TLS=true` (`STARTTLS` via `rustls`) avec `SMTP_HOST`, `SMTP_PORT=587`, `SMTP_USER`, `SMTP_PASSWORD` et `SMTP_FROM=alertes@sunustock.sn`.

### SMS (`SMS_PROVIDER`)
| Valeur `SMS_PROVIDER` | Usage | Statut |
| :--- | :--- | :--- |
| `console` (ou `sandbox`, défaut) | Développement local sans appel réseau externe (journalisation structurée) | Prêt dev |
| `twilio` | Production / préproduction — API REST officielle `POST /2010-04-01/Accounts/{AccountSid}/Messages.json` (HTTP Basic + `application/x-www-form-urlencoded` + `Idempotency-Key`) | **Référence officielle vérifiée** |
| `sendflash` | Passerelle locale Sénégal (`SMS_API_URL`, `SMS_API_KEY`, `SMS_SENDER_ID`) | **Format non vérifié, à valider sur la documentation officielle `SendFlash` avant toute mise en production** |

### Plafond journalier SMS & non-perte des alertes critiques
- Variable `SMS_DAILY_LIMIT_PER_RECIPIENT` (défaut `20` SMS/destinataire/jour civil `Africa/Dakar`).
- Lorsqu'un destinataire atteint son plafond journalier, les alertes (en particulier `out_of_stock` et `expired`) ne sont **jamais ignorées silencieusement** : la ligne SMS passe en `status = failed` avec `quota_exceeded = true` et `fallback_channel = email`, un email de bascule est automatiquement enfilé (`ON CONFLICT DO NOTHING`) et l'alerte reste visible `in_app`.

---

## 4. Variables d'environnement du Worker

| Variable | Défaut | Rôle |
| :--- | :--- | :--- |
| `DATABASE_URL` | *(obligatoire)* | Connexion PostgreSQL 16 (pooler transactionnel compatible) |
| `SMTP_HOST` / `SMTP_PORT` / `SMTP_USE_TLS` | `mailpit` / `1025` / `false` | Relais SMTP (Mailpit dev / STARTTLS prod) |
| `SMTP_USER` / `SMTP_PASSWORD` / `SMTP_FROM` | vide / vide / `alertes@sunustock.sn` | Identifiants et expéditeur SMTP |
| `SMS_PROVIDER` | `console` | `console` \| `twilio` \| `sendflash` |
| `TWILIO_ACCOUNT_SID` / `TWILIO_AUTH_TOKEN` / `TWILIO_FROM` | *(requis si `twilio`)* | Identifiants Twilio (numéro E.164 ou Sender ID) |
| `TWILIO_BASE_URL` | `https://api.twilio.com` | URL de base API Twilio (surchargeable en test) |
| `SMS_API_URL` / `SMS_API_KEY` / `SMS_SENDER_ID` | sandbox / vide / `SunuStock` | Paramètres `SendFlash` *(format non vérifié)* |
| `SMS_DAILY_LIMIT_PER_RECIPIENT` | `20` | Plafond SMS/destinataire/jour (`Africa/Dakar`) |
| `WORKER_OUTBOX_POLL_MS` | `500` | Intervalle de lecture `domain_events_outbox` (ms) |
| `WORKER_DISPATCH_POLL_MS` | `1000` | Intervalle d'expédition `notification_outbox` (ms) |
| `WORKER_SWEEP_CRON` | `0 0 7 * * *` | Planification CRON 6 champs (avec secondes) en `Africa/Dakar` |
| `WORKER_PROCESSING_LEASE_SECS` | `60` | Délai avant reprise d'une notification bloquée après crash worker |

---

## 5. Sécurité & séparation des rôles PostgreSQL

En production :
1. Exécuter les migrations avec un rôle administrateur dédié via connexion directe (`DATABASE_URL_DIRECT`).
2. Exécuter `sunustock-api` et `sunustock-worker` avec un compte `LOGIN NOSUPERUSER` membre du rôle `sunustock_app` (migrations 15 et 17) : accès lecture/écriture sur les tables métier + `alert_rules`, `alerts`, `notification_outbox`, `domain_events_outbox`, et **strictement `SELECT, INSERT` sur `audit_log`** (`UPDATE`, `DELETE`, `TRUNCATE` révoqués).
3. Vérifier la terminaison TLS post-quantique (`X25519MLKEM768`) avec `./scripts/verify-tls-pq.sh`.

---

## 6. Exposition OpenAPI / Swagger UI (`OPENAPI_ENABLED`, `OPENAPI_SERVER_URL`)

- **En production (`APP_ENV=production`)** : `OPENAPI_ENABLED` vaut **`false` par défaut**. Les routes `/swagger-ui` et `/api-docs/openapi.json` ne sont pas montées et retournent `404 application/problem+json` pour limiter la surface d'énumération.
- **Sur le déploiement de démonstration** : activer explicitement `OPENAPI_ENABLED=true` et renseigner `OPENAPI_SERVER_URL` (ex. `https://api-demo.exemple.sn`) pour pré-sélectionner le serveur cible dans Swagger UI. Idéalement, protéger `/swagger-ui/*` et `/api-docs/openapi.json` au niveau du reverse-proxy (Basic Auth ou liste blanche IP).
- Détails complets du contrat et régénération CI dans [docs/openapi.md](openapi.md).
