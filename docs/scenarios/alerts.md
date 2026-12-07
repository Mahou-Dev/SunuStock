# Scénario de bout en bout — Alertes automatiques, Worker CRON & Notifications Email/SMS (`P10`)

> **Branche** : `feature/alerts` · **Tests automatisés** : [crates/api/tests/alerts.rs](../../crates/api/tests/alerts.rs)  
> **Objectif** : illustrer le cycle de vie complet d'une alerte de seuil et d'une alerte de péremption de lot, de l'événement métier jusqu'à la réception dans Mailpit, l'acquittement et la résolution automatique.

---

## 1. Prérequis locaux

```bash
cp .env.example .env
# Démarre PostgreSQL 16 (127.0.0.1:5434) et Mailpit (SMTP 127.0.0.1:1025, UI http://127.0.0.1:8025)
docker compose up -d --wait postgres mailpit
sqlx migrate run
```

Démarrer dans deux terminaux séparés (avec `SMTP_HOST=127.0.0.1` hors Docker) :

```bash
# Terminal 1 — API HTTP
SMTP_HOST=127.0.0.1 cargo run -p sunustock-api

# Terminal 2 — Worker CRON & Outbox
SMTP_HOST=127.0.0.1 SMS_PROVIDER=console cargo run -p sunustock-worker
```

---

## 2. Scénario A — Sortie sous seuil → Alerte → Email Mailpit & SMS → Acquittement → Résolution par réception BC

### Étape 1 : Configurer une règle d'alerte (`Admin` ou `StockManager`)

```bash
curl -sS -X POST http://127.0.0.1:8080/api/v1/alert-rules \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "rule_type": "low_stock",
    "min_threshold_millis": 10000,
    "channels": ["email", "sms", "in_app"],
    "recipient_roles": ["admin", "stock_manager"],
    "recipient_user_ids": []
  }'
```

> **Note sur les destinataires (Amendement 2)** : toute liste `recipient_user_ids` est validée **à l'écriture et à la résolution** (utilisateurs actifs `Admin` ou `StockManager` uniquement ; un `Seller`, un compte désactivé ou un UUID inconnu retourne `422 Unprocessable Entity`). Les numéros SMS suivent strictement le format E.164 (`^\+[1-9][0-9]{7,14}$`).

> **Note sur `seuil = 0` (Amendement 4)** : un produit dont `min_stock_threshold = 0` (sans règle dédiée > 0) **ne déclenche jamais d'alerte**, y compris lorsque son stock atteint `0` (pas d'alerte `out_of_stock`). Côté interface Leptos (P15+), prévoir un avertissement explicite sur la fiche produit lorsqu'un gestionnaire laisse le seuil à `0` : *« Seuil à 0 : aucune alerte de stock bas ni de rupture ne sera émise pour ce produit »*.

### Étape 2 : Sortie de stock sous le seuil

Une vente comptoir (`POST /api/v1/stock/sales`) fait passer le produit `Ciment Sococim 50kg` de `20` à `4` unités (seuil `10`).

- La transaction de vente écrit atomiquement `stock_levels`, `stock_movements`, `domain_events_outbox` (`StockChanged` + `StockBelowThreshold`) et `audit_log`.
- Le worker consomme l'événement dans une unique transaction ACID (`FOR UPDATE SKIP LOCKED`, ordre `ADR-0004`), crée **une seule** alerte `low_stock` (`uq_alerts_active_dedup`), insère les lignes `notification_outbox` (email + SMS) et écrit l'audit automatique `alert.opened_auto` (`actor_id = NULL`).

**Latence mesurée (PostgreSQL 16 local — `po_reception_resolves_alert_measures_latency_and_rollback_leaves_zero_outbox`)** :
- Temps réel entre `POST /api/v1/stock/sales` (franchissement du seuil), consommation `domain_events_outbox` et lecture de l'alerte via `GET /api/v1/alerts?status=open` : **`82 ms` à `238 ms`** (très inférieur à la cible de 5 s).
- En production avec `WORKER_OUTBOX_POLL_MS=500`, la latence bout-en-bout observée reste **< 1 seconde**.

### Étape 3 : Vérifier l'alerte, l'email dans Mailpit et la file de notifications

1. **API Alertes** (`GET /api/v1/alerts?status=open`) :
   - En tant qu'**Admin** ou **Gestionnaire de stock** : retourne le DTO complet (`alert_type: "low_stock"`, `severity: "warning"`, `current_value_millis: 4000`, `threshold_value_millis: 10000`, `dedup_key`, `message`).
   - En tant que **Vendeur** : lecture seule **fail-closed** sur ses dépôts `user_warehouses` uniquement, projetée sur le **DTO minimal de bandeau caisse** (`id`, `alert_type`, `severity`, `status`, `product_id`, `product_name`, `warehouse_id`, `warehouse_name`, `created_at` — **aucun coût/CUMP ni métadonnée d'administration**). Tout filtre ou détail sur un dépôt non affecté retourne `403 Forbidden`.
2. **Mailpit** (`http://127.0.0.1:8025`) :
   - L'email multipart (texte brut + HTML avec échappement anti-XSS `&lt;`, `&gt;`, `&amp;`, `&quot;`, `&#x27;`) est immédiatement visible dans l'interface Mailpit avec objet `[SunuStock] Stock bas — ...`, dépôt, stock actuel et seuil — **sans CUMP, sans mot de passe, sans secret**.
3. **SMS & Plafond journalier** (`GET /api/v1/notifications`, **Admin uniquement**) :
   - Si plusieurs SMS sont prêts simultanément pour un même destinataire, le worker les regroupe automatiquement en un **digest SMS unique** (`digest_alert_ids`).
   - Si le plafond journalier (`SMS_DAILY_LIMIT_PER_RECIPIENT`, jour civil `Africa/Dakar`) est atteint, **aucune alerte (et en particulier `out_of_stock` / `expired`) n'est supprimée silencieusement** : la notification SMS est marquée `status = "failed"`, `quota_exceeded = true`, `fallback_channel = "email"`, un email de bascule est automatiquement mis en file (`ON CONFLICT DO NOTHING`) et l'alerte reste visible `in_app`.

### Étape 4 : Acquittement puis escalade / résolution automatique

1. **Acquittement** (`Admin` / `StockManager`, `403` pour `Seller`) :
   ```bash
   curl -sS -X POST http://127.0.0.1:8080/api/v1/alerts/$ALERT_ID/acknowledge \
     -H "Authorization: Bearer $MANAGER_TOKEN"
   ```
   Transition `open → acknowledged` enregistrée atomiquement avec `audit_log` (`alert.acknowledged`). Un second appel retourne `409 Conflict`.
2. **Escalade atomique `low_stock → out_of_stock`** : si le stock tombe à `0` avant réapprovisionnement, le worker résout `low_stock` (`alert.resolved_auto`) et ouvre `out_of_stock` (`severity: "critical"`, `alert.opened_auto`) dans **la même transaction** avec **une seule** notification par destinataire/canal.
3. **Résolution automatique par réception de bon de commande (`AL4`)** :
   - `POST /api/v1/purchase-orders/{id}/receive` crédite le stock (`4 → 24 > 10`) et écrit `DomainEvent::StockChanged` dans `domain_events_outbox` **dans la même transaction** (un rollback de réception ne laisse `0` événement dans l'outbox).
   - Le worker consomme l'événement et passe l'alerte à `status = "resolved"` (`resolved_at` renseigné, audit `alert.resolved_auto`).
   - Si le stock repasse ultérieurement sous le seuil, une **nouvelle alerte** (nouvel UUID) est créée.

---

## 3. Scénario B — Lot périssable à J-7 détecté par le balayage CRON `07:00 Africa/Dakar`

1. Un lot périssable `LOT-LAIT-2026` est réceptionné avec une date de péremption `expiry_date`.
2. Chaque matin à `07:00` heure de Dakar (`WORKER_SWEEP_CRON="0 0 7 * * *"`, fuseau `Africa/Dakar`), le worker exécute le balayage global sous verrou consultatif transactionnel `pg_try_advisory_xact_lock` (garantissant qu'une seule instance exécute le balayage en déploiement multi-instances) :
   - `J-31` : aucune alerte.
   - `J-30` (exactement 30 jours restants) : ouverture `expiry_j30` (`warning`). Un nouveau balayage le même jour crée `0` doublon.
   - `J-7` (exactement 7 jours restants, et jusqu'au jour `J-0` inclus) : résolution automatique de `expiry_j30` + ouverture `expiry_j7` (`critical`).
   - `J+1` (`expiry_date < aujourd'hui` en `Africa/Dakar`) : résolution de `expiry_j7` + ouverture `expired` (`critical`).
3. Dès que le lot périmé est détruit via `POST /api/v1/stock/outputs` (`output_type: "breakage"`, `reason: "perime"`), le stock du lot passe à `0` et le worker résout automatiquement l'alerte `expired`.

> **Alignement de la définition du stock disponible (`RG-18`, P6, P8, P10)** : dans SunuStock, la requête unique de stock disponible (P6 `catalog_repos.rs`, P8 `stock/mod.rs` & `stock/reads.rs`, `docs/domain-model.md` `RG-18`) exclut déjà uniformément les lots dont `expiry_date < aujourd'hui` (non vendables en FEFO). P10 réutilise strictement cette définition unique sans duplication ; les lots expirés eux-mêmes sont suivis par l'alerte `expired`.

---

## 4. Relance manuelle d'une notification en échec (`Admin`)

Si le fournisseur SMS/SMTP reste indisponible après `max_attempts = 5` essais avec backoff exponentiel + jitter, la ligne passe en `status = "failed"` avec `last_error` renseigné. L'Administrateur peut consulter et relancer la notification :

```bash
curl -sS "http://127.0.0.1:8080/api/v1/notifications?status=failed" \
  -H "Authorization: Bearer $ADMIN_TOKEN"

curl -sS -X POST "http://127.0.0.1:8080/api/v1/notifications/$NOTIF_ID/retry" \
  -H "Authorization: Bearer $ADMIN_TOKEN"
```

La relance remet `status = "pending"`, `attempts = 0`, `next_retry_at = now()`, et inscrit `notification.retried` dans `audit_log` dans la même transaction.
