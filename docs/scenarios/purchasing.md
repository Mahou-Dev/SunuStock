# Scénario d'approvisionnement bout-en-bout (`SunuStock`)

Ce guide présente un parcours complet et reproductible sur l'API **Approvisionnement** (`/api/v1/suppliers` et `/api/v1/purchase-orders`) pour **Quincaillerie SunuStock Ziguinchor** :

1. Authentification du Gestionnaire de stock et de l'Administrateur ;
2. Création et recherche floue (`pg_trgm`) d'un fournisseur ;
3. Création d'un bon de commande brouillon à 3 lignes (2 produits non périssables + 1 périssable) ;
4. Édition du brouillon et validation (`draft → validated`) ;
5. Réception partielle avec suivi par lot/péremption (`validated → partially_received`) et recalcul automatique du CUMP ;
6. Réception finale (`partially_received → received`) et preuve de protection contre la double réception (`expected_version`) ;
7. Vérification du stock, de l'historique des statuts et du garde-fou de solde `/settle` (`SoD` Admin + paiement `paid`).

---

## Prérequis

Démarrez PostgreSQL, appliquez les migrations + seed de démonstration, puis lancez `sunustock-api` :

```bash
just db-up
just migrate
just seed
cargo run -p sunustock-api
```

L'interface Swagger UI interactive est accessible sur `http://localhost:8080/swagger-ui/`.

---

## Étape 1 — Authentification (Gestionnaire & Administrateur)

```bash
# 1. Connexion Gestionnaire de stock (Aïssatou Badji)
MANAGER_TOKEN=$(curl -sS -X POST http://localhost:8080/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"gestionnaire@sunustock.sn","password":"GestSunuStock#2026"}' \
  | jq -r '.access_token')

# 2. Connexion Administrateur (Mamadou Diatta — requis pour close_remainder et /settle)
ADMIN_TOKEN=$(curl -sS -X POST http://localhost:8080/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"admin@sunustock.sn","password":"AdminSunuStock#2026"}' \
  | jq -r '.access_token')
```

Identifiants déterministes issus de `scripts/seed.sql` :
- **Dépôt Magasin Principal Boucotte** : `01930000-0000-7000-8100-000000000001`
- **Entrepôt Central Tilène** : `01930000-0000-7000-8100-000000000002`
- **Produit #1 (Ciment Portland 50kg, non périssable)** : `01930000-0000-7000-8400-000000000001`
- **Produit #11 (Fer à béton HA, non périssable)** : `01930000-0000-7000-8400-000000000011`
- **Produit #91 (Colle carrelage / PVC, périssable)** : `01930000-0000-7000-8400-000000000091`

---

## Étape 2 — Créer un fournisseur et vérifier la recherche `pg_trgm`

```bash
SUPPLIER_ID=$(curl -sS -X POST http://localhost:8080/api/v1/suppliers \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "code": "FRN-CASA-DEMO",
    "name": "Casamance Distribution Matériaux",
    "contact_name": "Souleymane Diémé",
    "phone": "+221 77 880 44 11",
    "email": "commandes@casamance-dist.sn",
    "address": "Avenue Émile Badiane, Ziguinchor",
    "wave_phone": "+221778804411",
    "payment_terms_days": 30
  }' | jq -r '.id')

echo "SUPPLIER_ID=$SUPPLIER_ID"

# Recherche tolérante aux fautes de frappe (pg_trgm)
curl -sS "http://localhost:8080/api/v1/suppliers?q=casamnce" \
  -H "Authorization: Bearer $MANAGER_TOKEN" | jq '.items[] | {id, code, name}'
```

---

## Étape 3 — Créer un bon de commande brouillon à 3 lignes

Les quantités sont exprimées en **millièmes** (`20000` = `20,000` sacs) et les prix en **centimes de FCFA** (`415000` = `4 150 FCFA`).

```bash
PO_JSON=$(curl -sS -X POST http://localhost:8080/api/v1/purchase-orders \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d "{
    \"supplier_id\": \"$SUPPLIER_ID\",
    \"warehouse_id\": \"01930000-0000-7000-8100-000000000002\",
    \"lines\": [
      {
        \"product_id\": \"01930000-0000-7000-8400-000000000001\",
        \"ordered_quantity_millis\": 40000,
        \"unit_cost_centimes\": 415000,
        \"vat_rate_bps\": 1800
      },
      {
        \"product_id\": \"01930000-0000-7000-8400-000000000011\",
        \"ordered_quantity_millis\": 25000,
        \"unit_cost_centimes\": 325000,
        \"vat_rate_bps\": 1800
      },
      {
        \"product_id\": \"01930000-0000-7000-8400-000000000091\",
        \"ordered_quantity_millis\": 15000,
        \"unit_cost_centimes\": 225000,
        \"vat_rate_bps\": 0
      }
    ]
  }")

PO_ID=$(echo "$PO_JSON" | jq -r '.id')
echo "$PO_JSON" | jq '{id, order_number, status, version, subtotal_centimes, vat_centimes, total_centimes}'
```

Résultat attendu : `201 Created`, numéro séquentiel sans trou `BC-2026-NNNN`, `status = "draft"`, `version = 1`.

---

## Étape 4 — Valider le bon de commande (`draft → validated`)

`expected_version` est **obligatoire** sur toutes les transitions :

```bash
curl -sS -X POST "http://localhost:8080/api/v1/purchase-orders/$PO_ID/validate" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"expected_version": 1}' \
  | jq '{order_number, status, version, validated_at}'
```

Résultat attendu : `200 OK`, `status = "validated"`, `version = 2`. Toute tentative de `PATCH` ultérieure retourne `409 Conflict`.

---

## Étape 5 — Réception partielle (`validated → partially_received`)

Livraison partielle de 20/40 sacs de ciment, 10/25 fers à béton et 5/15 colles périssables (lot + date de péremption strictement future obligatoires selon `RG-08`) :

```bash
curl -sS -X POST "http://localhost:8080/api/v1/purchase-orders/$PO_ID/receive" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "expected_version": 2,
    "delivery_note_ref": "BL-CASA-2026-101",
    "notes": "Première livraison conforme à Tilène",
    "lines": [
      {
        "product_id": "01930000-0000-7000-8400-000000000001",
        "received_quantity_millis": 20000
      },
      {
        "product_id": "01930000-0000-7000-8400-000000000011",
        "received_quantity_millis": 10000
      },
      {
        "product_id": "01930000-0000-7000-8400-000000000091",
        "received_quantity_millis": 5000,
        "batch_number": "LOT-2026-COL-ZIG1",
        "expiry_date": "2027-09-30"
      }
    ]
  }' | jq '{order_number, status, version, receipts_count: (.receipts | length)}'
```

Résultat attendu : `200 OK`, `status = "partially_received"`, `version = 3`.
En une seule transaction SQL atomique : le lot périssable est créé dans `product_batches`, `stock_levels` est crédité, les mouvements `reception` sont ajoutés dans `stock_movements` et le CUMP des 3 produits est recalculé (`RG-10`).

> **Protection double réception** : rejouer exactement le même payload (`expected_version: 2`) renvoie `409 Conflict` sans créditer le stock une seconde fois.

---

## Étape 6 — Réception finale (`partially_received → received`)

```bash
curl -sS -X POST "http://localhost:8080/api/v1/purchase-orders/$PO_ID/receive" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "expected_version": 3,
    "delivery_note_ref": "BL-CASA-2026-102",
    "notes": "Solde livré intégralement",
    "lines": [
      {
        "product_id": "01930000-0000-7000-8400-000000000001",
        "received_quantity_millis": 20000
      },
      {
        "product_id": "01930000-0000-7000-8400-000000000011",
        "received_quantity_millis": 15000
      },
      {
        "product_id": "01930000-0000-7000-8400-000000000091",
        "received_quantity_millis": 10000,
        "batch_number": "LOT-2026-COL-ZIG1",
        "expiry_date": "2027-09-30"
      }
    ]
  }' | jq '{order_number, status, version, received_at, receipts_count: (.receipts | length)}'
```

Résultat attendu : `200 OK`, `status = "received"`, `version = 4`, `received_at` renseigné.

---

## Étape 7 — Vérifier le stock, le CUMP, l'historique et le garde-fou `/settle`

```bash
# 1. Consulter le stock et le nouveau CUMP du Ciment (#1)
curl -sS "http://localhost:8080/api/v1/products/01930000-0000-7000-8400-000000000001" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  | jq '{sku, name, stock_quantity_millis, stock_status, avg_purchase_price_centimes}'

# 2. Consulter la chronologie complète des transitions du BC
curl -sS "http://localhost:8080/api/v1/purchase-orders/$PO_ID/history" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  | jq '.items[] | {from_status, to_status, changed_by_name, reason, changed_at}'

# 3. Garde-fou SoD sur /settle :
#    - Gestionnaire -> 403 Forbidden (Permission::SupplierPaymentManage réservée à l'Admin)
curl -i -sS -X POST "http://localhost:8080/api/v1/purchase-orders/$PO_ID/settle" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"expected_version": 4}' | head -n 1

#    - Admin sans règlement Wave 'paid' confirmé -> 409 Conflict (RG-20 / P8)
curl -i -sS -X POST "http://localhost:8080/api/v1/purchase-orders/$PO_ID/settle" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"expected_version": 4}' | head -n 1
```
