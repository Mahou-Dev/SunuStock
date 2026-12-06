# Scénario de gestion du stock bout-en-bout (`SunuStock`)

Ce guide présente un parcours complet, reproductible et vérifié par tests d'intégration sur l'API **Stock, Ventes comptoir, Transferts inter-dépôts & Inventaires physiques** (`/api/v1/stock/*`, `/api/v1/transfers/*`, `/api/v1/inventories/*`) pour **Quincaillerie SunuStock Ziguinchor** :

1. Authentification du **Vendeur** et du **Gestionnaire de stock** et contrôle du cloisonnement par dépôt (`RG-23`, CUMP masqué pour le Vendeur) ;
2. **Vente comptoir** avec allocation **FEFO** automatique, prix lu depuis la base et protection contre les doublons par `Idempotency-Key` ;
3. **Sortie exceptionnelle (casse)** avec motif obligatoire (`RG-17`) ;
4. **Transfert inter-dépôts** `ENT-TILENE → MAG-BOUCOTTE` en deux temps (`in_transit → received`) avec conservation du lot et de la date de péremption ;
5. **Inventaire physique** (ouverture, saisie des comptages, consultation de l'écart valorisé au CUMP, validation atomique) ;
6. **Vérification SQL de cohérence** (`stock_levels == SUM(stock_movements)`, zéro stock négatif, chaîne SHA-256 `audit_log`, événements `domain_events_outbox`) ;
7. **Preuve de performance** `EXPLAIN (ANALYZE, BUFFERS)` mesurée sur le seed de 3 mois d'activité (`< 150 ms`).

---

## Prérequis

Démarrez PostgreSQL 16, appliquez les migrations + seed de démonstration (150 produits, 2 dépôts, 753 mouvements sur 3 mois), puis lancez `sunustock-api` :

```bash
just db-up
just migrate
just seed
cargo run -p sunustock-api
```

L'interface Swagger UI interactive est accessible sur `http://localhost:8080/swagger-ui/`.

Identifiants déterministes issus de [scripts/seed.sql](../../scripts/seed.sql) :
- **Dépôt Magasin Principal Boucotte (`MAG-BOUCOTTE`)** : `01930000-0000-7000-8100-000000000001` (seul dépôt affecté au Vendeur)
- **Entrepôt Central Tilène (`ENT-TILENE`)** : `01930000-0000-7000-8100-000000000002`
- **Produit #1 (Ciment Portland 50 kg, non périssable)** : `01930000-0000-7000-8400-000000000001`
- **Produit #91 (Colle / produit périssable suivi par lots FEFO)** : `01930000-0000-7000-8400-000000000091`

> **Convention d'unités** : toutes les quantités API sont exprimées en **millièmes** (`2000` = `2,000` unités) et tous les montants en **centimes de FCFA** (`465000` = `4 650 FCFA`). Aucun flottant n'est utilisé dans les calculs métier.

---

## Étape 1 — Authentification & cloisonnement RBAC (`RG-23`)

```bash
# 1. Connexion Vendeur (affecté uniquement à MAG-BOUCOTTE)
SELLER_TOKEN=$(curl -sS -X POST http://localhost:8080/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"vendeur@sunustock.sn","password":"VendeurSunu#2026"}' \
  | jq -r '.access_token')

# 2. Connexion Gestionnaire de stock (accès tous dépôts + CUMP + journal des mouvements)
MANAGER_TOKEN=$(curl -sS -X POST http://localhost:8080/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"gestionnaire@sunustock.sn","password":"GestSunuStock#2026"}' \
  | jq -r '.access_token')

# 3. Le Vendeur consulte ses niveaux de stock : seul MAG-BOUCOTTE est retourné
#    et les champs avg_purchase_price_centimes / stock_value_centimes sont absents
curl -sS "http://localhost:8080/api/v1/stock/levels?product_id=01930000-0000-7000-8400-000000000001" \
  -H "Authorization: Bearer $SELLER_TOKEN" | jq '.items[] | {warehouse_code, available_valid_quantity_millis, avg_purchase_price_centimes, stock_value_centimes}'

# 4. Tentative d'accès du Vendeur au dépôt ENT-TILENE -> 403 Forbidden
curl -i -sS "http://localhost:8080/api/v1/stock/levels?warehouse_id=01930000-0000-7000-8100-000000000002" \
  -H "Authorization: Bearer $SELLER_TOKEN"

# 5. Tentative d'accès du Vendeur au journal complet -> 403 Forbidden
curl -i -sS "http://localhost:8080/api/v1/stock/movements" \
  -H "Authorization: Bearer $SELLER_TOKEN"
```

---

## Étape 2 — Vente comptoir (FEFO, prix DB et `Idempotency-Key`)

Le Vendeur enregistre une vente comptoir de 2 sacs de ciment + 1 unité d'un produit périssable (alloué automatiquement par **FEFO** — lot à péremption la plus proche en premier, lots périmés strictement exclus). Le prix unitaire est **toujours lu depuis `products.sale_price_centimes`** (jamais envoyé par le client).

```bash
IDEM_KEY="pos-boucotte-20261206-0001"

SALE_JSON=$(curl -sS -X POST http://localhost:8080/api/v1/stock/sales \
  -H "Authorization: Bearer $SELLER_TOKEN" \
  -H "Idempotency-Key: $IDEM_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "warehouse_id": "01930000-0000-7000-8100-000000000001",
    "payment_method": "wave",
    "discount_bps": 500,
    "lines": [
      {
        "product_id": "01930000-0000-7000-8400-000000000001",
        "quantity_millis": 2000
      },
      {
        "product_id": "01930000-0000-7000-8400-000000000091",
        "quantity_millis": 1000
      }
    ]
  }')

echo "$SALE_JSON" | jq '{id, sale_number, payment_method, subtotal_centimes, discount_centimes, total_centimes, lines}'

# Replay réseau (retry PWA offline) avec la MÊME Idempotency-Key et le MÊME payload :
# renvoie exactement la même vente (même id / sale_number) sans second décrément !
curl -sS -X POST http://localhost:8080/api/v1/stock/sales \
  -H "Authorization: Bearer $SELLER_TOKEN" \
  -H "Idempotency-Key: $IDEM_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "warehouse_id": "01930000-0000-7000-8100-000000000001",
    "payment_method": "wave",
    "discount_bps": 500,
    "lines": [
      {
        "product_id": "01930000-0000-7000-8400-000000000001",
        "quantity_millis": 2000
      },
      {
        "product_id": "01930000-0000-7000-8400-000000000091",
        "quantity_millis": 1000
      }
    ]
  }' | jq '{id, sale_number}'
```

> Une remise `> 1000 bps` (> 10 %) soumise par un Vendeur est rejetée en `403 Forbidden`. Un replay de la même `Idempotency-Key` avec un payload différent est rejeté en `409 Conflict`.

---

## Étape 3 — Sortie exceptionnelle pour casse avec motif (`RG-17`)

Le Gestionnaire de stock déclare 1 sac de ciment éventré lors de la manutention. Le motif (`>= 5` caractères) est obligatoire (sinon `422 Unprocessable Entity`).

```bash
curl -sS -X POST http://localhost:8080/api/v1/stock/outputs \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Idempotency-Key: casse-boucotte-20261206-0001" \
  -H "Content-Type: application/json" \
  -d '{
    "movement_type": "breakage",
    "product_id": "01930000-0000-7000-8400-000000000001",
    "warehouse_id": "01930000-0000-7000-8100-000000000001",
    "quantity_millis": 1000,
    "reason": "Sac éventré lors du déchargement au magasin Boucotte"
  }' | jq '{movement_type, total_signed_quantity_millis, warehouse_balance_after_millis, stock_status}'
```

Résultat attendu : `201 Created`, écriture d'un mouvement immuable `breakage` (`signed_quantity_millis = -1000`) et publication éventuelle d'un événement `StockBelowThreshold` / `StockOutOfStock` dans `domain_events_outbox` si le seuil minimal est atteint.

---

## Étape 4 — Transfert inter-dépôts `ENT-TILENE → MAG-BOUCOTTE` et réception

Le Gestionnaire réapprovisionne le magasin de Boucotte depuis l'entrepôt de Tilène :
1. À la création (`in_transit`), le dépôt source (`ENT-TILENE`) est immédiatement débité (`transfer_out`) ; pour un produit périssable, les lots sont alloués en **FEFO** et le `batch_id` est figé sur la ligne de transfert ;
2. À la réception (`received`), le dépôt destination (`MAG-BOUCOTTE`) est crédité (`transfer_in`) sur **les mêmes lots (`batch_id`)**, conservant intégralement leur date de péremption.

```bash
# 4.1 Création du transfert (débit source ENT-TILENE)
TRF_JSON=$(curl -sS -X POST http://localhost:8080/api/v1/transfers \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "source_warehouse_id": "01930000-0000-7000-8100-000000000002",
    "destination_warehouse_id": "01930000-0000-7000-8100-000000000001",
    "notes": "Réapprovisionnement hebdomadaire Boucotte",
    "lines": [
      {
        "product_id": "01930000-0000-7000-8400-000000000001",
        "quantity_millis": 5000
      },
      {
        "product_id": "01930000-0000-7000-8400-000000000091",
        "quantity_millis": 2000
      }
    ]
  }')

TRF_ID=$(echo "$TRF_JSON" | jq -r '.id')
echo "$TRF_JSON" | jq '{id, reference, status, lines}'

# 4.2 Réception à destination (crédit MAG-BOUCOTTE sur les mêmes lots)
curl -sS -X POST "http://localhost:8080/api/v1/transfers/$TRF_ID/receive" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"notes": "Colisage vérifié conforme à la réception"}' \
  | jq '{id, reference, status, received_at, lines}'
```

> Si le transfert devait être annulé avant réception, `POST /api/v1/transfers/{id}/cancel` (avec `reason >= 5` caractères) recrédite atomiquement `ENT-TILENE` (`transfer_in`, `reference_type = 'transfer_cancel'`) et passe le statut à `cancelled`.

---

## Étape 5 — Inventaire physique avec écart valorisé et validation atomique

Une seule session d'inventaire active (`open` ou `counting`) est autorisée par dépôt (`409 Conflict` en cas de doublon). Lors de la validation, tous les niveaux de stock concernés sont verrouillés (`FOR UPDATE` dans l'ordre canonique de l'[ADR-0004](../adr/0004-gestion-concurrence-stock.md)) et l'écart réel est recalculé sur le stock courant afin d'absorber toute vente survenue pendant le comptage.

```bash
# 5.1 Ouverture d'une session d'inventaire sur MAG-BOUCOTTE
INV_JSON=$(curl -sS -X POST http://localhost:8080/api/v1/inventories \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "warehouse_id": "01930000-0000-7000-8100-000000000001",
    "notes": "Inventaire mensuel Boucotte — décembre 2026"
  }')

INV_ID=$(echo "$INV_JSON" | jq -r '.id')
echo "$INV_JSON" | jq '{id, reference, status}'

# 5.2 Saisie du comptage physique (ex. 10 sacs comptés physiquement)
curl -sS -X PUT "http://localhost:8080/api/v1/inventories/$INV_ID/counts" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "lines": [
      {
        "product_id": "01930000-0000-7000-8400-000000000001",
        "counted_quantity_millis": 10000,
        "reason": "Comptage physique rayon gros œuvre"
      }
    ]
  }' | jq '{id, status, total_variance_value_centimes, lines}'

# 5.3 Consultation de l'inventaire et des écarts valorisés au CUMP
curl -sS "http://localhost:8080/api/v1/inventories/$INV_ID" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  | jq '{reference, status, total_variance_value_centimes, lines: [.lines[] | {product_sku, theoretical_quantity_millis, counted_quantity_millis, variance_quantity_millis, variance_value_centimes}]}'

# 5.4 Validation atomique (génération des mouvements d'ajustement en une transaction)
curl -sS -X POST "http://localhost:8080/api/v1/inventories/$INV_ID/validate" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"notes": "Validation officielle de fin de mois"}' \
  | jq '{id, reference, status, validated_at, total_variance_value_centimes}'
```

---

## Étape 6 — Vérification SQL de cohérence globale et d'audit

Exécutez les contrôles suivants sur PostgreSQL 16 pour prouver que les invariants métier et la piste d'audit sont intacts :

```bash
docker compose exec -T postgres psql -U sunustock -d sunustock <<'SQL'
-- 1. Invariant absolu : stock_levels == SUM(stock_movements) pour chaque (product, warehouse, batch)
SELECT COUNT(*) AS mismatches
FROM (
    SELECT product_id, warehouse_id, batch_id, quantity FROM stock_levels
) sl
FULL OUTER JOIN (
    SELECT product_id, warehouse_id, batch_id, SUM(quantity) AS sum_qty
    FROM stock_movements
    GROUP BY 1, 2, 3
) sm
  ON sl.product_id = sm.product_id
 AND sl.warehouse_id = sm.warehouse_id
 AND sl.batch_id IS NOT DISTINCT FROM sm.batch_id
WHERE COALESCE(sl.quantity, 0) <> COALESCE(sm.sum_qty, 0);

-- 2. Aucun niveau de stock négatif
SELECT COUNT(*) AS negative_levels FROM stock_levels WHERE quantity < 0;

-- 3. Chaîne cryptographique SHA-256 du journal d'audit intacte
SELECT verify_audit_log_chain() AS audit_chain_valid;

-- 4. Événements métier prêts dans la table transactional outbox
SELECT event_type, aggregate_type, COUNT(*) AS nb_events
FROM domain_events_outbox
GROUP BY event_type, aggregate_type
ORDER BY event_type;
SQL
```

Résultats attendus :
- `mismatches = 0`
- `negative_levels = 0`
- `audit_chain_valid = t`
- Événements métier tracés dans `domain_events_outbox` (`StockBelowThreshold`, `StockOutOfStock`, `LotNearExpiry`, `InventoryValidated`, etc.) pour les futurs consumers (alertes / notifications).

---

## Étape 7 — Preuve de performance `EXPLAIN (ANALYZE, BUFFERS)` sur le seed 3 mois

Mesures réelles exécutées sur PostgreSQL 16 après chargement de `scripts/seed.sql` (**753 mouvements** couvrant 3 mois du `2026-09-07` au `2026-11-26`) et `ANALYZE` :

### 1. Page 1 globale (`GET /api/v1/stock/movements?limit=25`)

```text
Limit  (cost=0.58..7.48 rows=26 width=316) (actual time=1.095..1.189 rows=26 loops=1)
  Buffers: shared hit=89 read=2
  ->  Nested Loop Left Join  (cost=0.58..200.34 rows=753 width=316) (actual time=1.094..1.186 rows=26 loops=1)
        ->  Nested Loop  (cost=0.43..163.17 rows=753 width=263) (actual time=1.055..1.120 rows=26 loops=1)
              ->  Nested Loop  (cost=0.43..143.32 rows=753 width=251) (actual time=1.044..1.103 rows=26 loops=1)
                    ->  Index Scan using idx_stock_movements_occurred_id on stock_movements sm
                          (cost=0.28..93.72 rows=753 width=183) (actual time=1.025..1.040 rows=26 loops=1)
                    ->  Memoize -> Index Scan using products_pkey on products p (actual time=0.001..0.001 rows=1 loops=26)
              ->  Materialize -> Seq Scan on warehouses w (rows=2)
        ->  Memoize -> Index Scan using product_batches_pkey on product_batches pb (actual time=0.002..0.002 rows=1 loops=6)
Planning Time: 2.314 ms
Execution Time: 1.290 ms
```

### 2. Page 2 par curseur keyset (`WHERE (sm.occurred_at, sm.id) < ($1, $2) LIMIT 26`)

```text
Index Scan using idx_stock_movements_occurred_id on stock_movements sm
  Index Cond: (ROW(occurred_at, id) < ROW($0, $1))
  (actual time=0.043..0.051 rows=26 loops=1)
Planning Time: 0.478 ms
Execution Time: 0.209 ms
```

### 3. Requête filtrée par dépôt (`GET /api/v1/stock/movements?warehouse_id=...&limit=25`)

```text
Index Scan using idx_stock_movements_warehouse_occurred_id on stock_movements sm
  Index Cond: (warehouse_id = $0)
  (actual time=1.192..1.208 rows=26 loops=1)
Planning Time: 0.332 ms
Execution Time: 1.377 ms
```

| Scénario `GET /api/v1/stock/movements` | Index B-Tree utilisé | `Execution Time` mesuré | Budget cible |
|---|---|---:|---:|
| Page 1 globale (`limit=25`) | `idx_stock_movements_occurred_id` | **1,290 ms** | `< 150 ms` |
| Page 2 curseur keyset (`limit=25`) | `idx_stock_movements_occurred_id` | **0,209 ms** | `< 150 ms` |
| Filtre par dépôt `MAG-BOUCOTTE` (`limit=25`) | `idx_stock_movements_warehouse_occurred_id` | **1,377 ms** | `< 150 ms` |

---

## Rejeu automatisé

L'intégralité de ce scénario (y compris le chargement de `scripts/seed.sql`, la concurrence 50/200 ventes, les transferts croisés `A ↔ B` sans deadlock, le FEFO sur 3 lots + exclusion des périmés, l'atomicité sur panne injectée, l'idempotence, l'outbox transactionnel, le RBAC et `EXPLAIN ANALYZE`) est rejouée automatiquement par :

```bash
cargo test -p sunustock-api --test stock -- --nocapture
```
