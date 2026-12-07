# Scénario d'audit, de traçabilité et de détection d'altération (`SunuStock`)

Ce scénario reproductible de bout en bout (vérifié automatiquement par `full_audit_scenario_sale_reception_role_change_filter_verify_and_tamper` dans [crates/api/tests/audit.rs](../../crates/api/tests/audit.rs)) démontre le cycle complet de non-répudiation sur `/api/v1/audit*` :

1. Connexion des trois profils (**Admin**, **Gestionnaire**, **Vendeur**) et contrôle RBAC strict (`403 Forbidden` pour Gestionnaire et Vendeur sur les 4 routes d'audit, `405` sur toute écriture) ;
2. Exécution d'opérations métier réelles : **réception de bon de commande**, **vente comptoir**, **sortie casse** et **changement de rôle utilisateur** avec propagation de `X-Request-Id` (`correlation_id`) et `User-Agent` ;
3. Consultation filtrée et paginée par curseur keyset sur `GET /api/v1/audit` ;
4. Inspection du diff lisible champ par champ sur `GET /api/v1/audit/{id}` ;
5. Vérification cryptographique complète (`GET /api/v1/audit/verify` → `status: "ok"`) et export CSV streaming protégé (`GET /api/v1/audit/export.csv`) ;
6. Preuve d'immutabilité SQL (`UPDATE` / `DELETE` / `TRUNCATE` refusés par triggers et par le rôle `sunustock_app`) ;
7. Simulation d'une altération volontaire en base par un attaquant `SUPERUSER` suivie d'une nouvelle vérification (`GET /api/v1/audit/verify` → `status: "corrupted"` pointant sur le `seq` et l'`id` exacts de la ligne altérée).

---

## Prérequis

```bash
just db-up
just migrate
just seed
cargo run -p sunustock-api
```

Identifiants de démonstration issus de [scripts/seed.sql](../../scripts/seed.sql) :
- **Admin** : `admin@sunustock.sn` / `AdminSunuStock#2026`
- **Gestionnaire** : `gestionnaire@sunustock.sn` / `GestSunuStock#2026`
- **Vendeur** : `vendeur@sunustock.sn` / `VendeurSunu#2026` (`id = 01930000-0000-7000-8000-000000000003`)
- **Dépôt `MAG-BOUCOTTE`** : `01930000-0000-7000-8100-000000000001`
- **Fournisseur #1** : `01930000-0000-7000-8200-000000000001`
- **Produit #1 (Ciment 50kg)** : `01930000-0000-7000-8400-000000000001`

---

## Étape 1 — Authentification & contrôle RBAC strict sur `/api/v1/audit*`

```bash
ADMIN_TOKEN=$(curl -sS -X POST http://localhost:8080/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"admin@sunustock.sn","password":"AdminSunuStock#2026"}' \
  | jq -r '.access_token')

MANAGER_TOKEN=$(curl -sS -X POST http://localhost:8080/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"gestionnaire@sunustock.sn","password":"GestSunuStock#2026"}' \
  | jq -r '.access_token')

SELLER_TOKEN=$(curl -sS -X POST http://localhost:8080/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"vendeur@sunustock.sn","password":"VendeurSunu#2026"}' \
  | jq -r '.access_token')

# Gestionnaire et Vendeur -> 403 Forbidden (RFC 7807) sur toutes les routes d'audit
curl -sS -o /dev/null -w "Manager /audit: %{http_code}\n" \
  -H "Authorization: Bearer $MANAGER_TOKEN" http://localhost:8080/api/v1/audit
curl -sS -o /dev/null -w "Seller /audit/verify: %{http_code}\n" \
  -H "Authorization: Bearer $SELLER_TOKEN" http://localhost:8080/api/v1/audit/verify
curl -sS -o /dev/null -w "Seller /audit/export.csv: %{http_code}\n" \
  -H "Authorization: Bearer $SELLER_TOKEN" http://localhost:8080/api/v1/audit/export.csv

# API strictement en lecture seule : DELETE /api/v1/audit -> 405 Method Not Allowed
curl -sS -o /dev/null -w "DELETE /audit: %{http_code}\n" -X DELETE \
  -H "Authorization: Bearer $ADMIN_TOKEN" http://localhost:8080/api/v1/audit
```

---

## Étape 2 — Opérations métier tracées (réception BC, vente comptoir, changement de rôle)

### 2.1 Création, validation et réception d'un bon de commande

```bash
PO_JSON=$(curl -sS -X POST http://localhost:8080/api/v1/purchase-orders \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -H "X-Request-Id: demo-po-create-01" \
  -d '{
    "supplier_id": "01930000-0000-7000-8200-000000000001",
    "warehouse_id": "01930000-0000-7000-8100-000000000001",
    "lines": [{
      "product_id": "01930000-0000-7000-8400-000000000001",
      "ordered_quantity_millis": 20000,
      "unit_cost_centimes": 360000,
      "vat_rate_bps": 1800
    }]
  }')
PO_ID=$(echo "$PO_JSON" | jq -r '.id')
PO_VER=$(echo "$PO_JSON" | jq -r '.version')

PO_VAL=$(curl -sS -X POST "http://localhost:8080/api/v1/purchase-orders/$PO_ID/validate" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -d "{\"expected_version\": $PO_VER}")
PO_VER=$(echo "$PO_VAL" | jq -r '.version')

curl -sS -X POST "http://localhost:8080/api/v1/purchase-orders/$PO_ID/receive" \
  -H "Authorization: Bearer $MANAGER_TOKEN" \
  -H "Content-Type: application/json" \
  -H "X-Request-Id: demo-po-receive-01" \
  -d "{
    \"expected_version\": $PO_VER,
    \"lines\": [{
      \"product_id\": \"01930000-0000-7000-8400-000000000001\",
      \"received_quantity_millis\": 20000
    }]
  }" | jq '{id, status, version}'
```

### 2.2 Vente comptoir (toujours auditée via `sale.created` dans la même transaction)

```bash
SALE_JSON=$(curl -sS -X POST http://localhost:8080/api/v1/stock/sales \
  -H "Authorization: Bearer $SELLER_TOKEN" \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: demo-audit-sale-001" \
  -H "X-Request-Id: demo-sale-req-01" \
  -H "User-Agent: SunuStock-POS/1.0" \
  -d '{
    "warehouse_id": "01930000-0000-7000-8100-000000000001",
    "payment_method": "cash",
    "lines": [{
      "product_id": "01930000-0000-7000-8400-000000000001",
      "quantity_millis": 3000
    }]
  }')
SALE_ID=$(echo "$SALE_JSON" | jq -r '.id')
echo "Vente créée : $SALE_ID"
```

### 2.3 Changement de rôle utilisateur par l'Administrateur (`user.role.changed`)

```bash
SELLER_ID="01930000-0000-7000-8000-000000000003"

curl -sS -X PATCH "http://localhost:8080/api/v1/users/$SELLER_ID/role" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -H "X-Request-Id: demo-role-change-01" \
  -H "User-Agent: SunuStock-AdminConsole/2.1" \
  -d '{"role": "stock_manager"}' | jq '{id, email, role}'
```

---

## Étape 3 — Consultation filtrée (`GET /api/v1/audit`) et diff lisible (`GET /api/v1/audit/{id}`)

```bash
# 1. Filtrer sur la vente fraîchement créée
SALE_AUDIT_ID=$(curl -sS \
  "http://localhost:8080/api/v1/audit?action=sale.created&resource_type=sale&resource_id=$SALE_ID&outcome=success" \
  -H "Authorization: Bearer $ADMIN_TOKEN" | tee /dev/stderr | jq -r '.items[0].id')

# 2. Filtrer sur le changement de rôle et inspecter le diff avant/après
ROLE_AUDIT_ID=$(curl -sS \
  "http://localhost:8080/api/v1/audit?action=user.role.changed&resource_id=$SELLER_ID&limit=5" \
  -H "Authorization: Bearer $ADMIN_TOKEN" | jq -r '.items[0].id')

curl -sS "http://localhost:8080/api/v1/audit/$ROLE_AUDIT_ID" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  | jq '{seq, action, actor_email, user_agent, correlation_id, changes}'
```

Sortie attendue pour `changes` :

```json
{
  "action": "user.role.changed",
  "actor_email": "admin@sunustock.sn",
  "user_agent": "SunuStock-AdminConsole/2.1",
  "correlation_id": "demo-role-change-01",
  "changes": [
    {
      "path": "role",
      "kind": "changed",
      "before": "seller",
      "after": "stock_manager"
    }
  ]
}
```

---

## Étape 4 — Vérification cryptographique (`verify` OK) & Export CSV streaming

```bash
# 1. Vérification complète de la chaîne SHA-256 -> status = "ok"
curl -sS "http://localhost:8080/api/v1/audit/verify" \
  -H "Authorization: Bearer $ADMIN_TOKEN" | jq .

# 2. Reprise bornée par plage (anti-DoS)
curl -sS "http://localhost:8080/api/v1/audit/verify?from_seq=1&max_rows=10&batch_size=50" \
  -H "Authorization: Bearer $ADMIN_TOKEN" | jq '{status, checked_count, has_more, next_from_seq}'

# 3. Export CSV streaming filtré (en-têtes Cache-Control: no-store, cellules anti-formules)
curl -sS -D - "http://localhost:8080/api/v1/audit/export.csv?action=sale.created&order=asc" \
  -H "Authorization: Bearer $ADMIN_TOKEN" | head -n 15
```

---

## Étape 5 — Preuve d'immutabilité SQL & Détection d'une altération simulée (`verify` KO)

### 5.1 Tentatives d'effacement rejetées (triggers + rôle `sunustock_app`)

```bash
# 1. En tant que rôle applicatif `sunustock_app` : SQLSTATE 42501 (permission denied)
psql "$DATABASE_URL" -c "BEGIN; SET LOCAL ROLE sunustock_app; DELETE FROM audit_log; ROLLBACK;"

# 2. En tant que propriétaire de la table : trigger BEFORE TRUNCATE rejette l'effacement
psql "$DATABASE_URL" -c "TRUNCATE TABLE audit_log;"
```

### 5.2 Simulation d'altération directe par un attaquant `SUPERUSER`

> **Attention** : n'exécuter cette étape **que sur une base de démonstration locale** (réinitialisable ensuite avec `just db-reset`).

```bash
# Un superuser contourne volontairement le trigger pour falsifier le montant TTC de la vente dans audit_log
psql "$DATABASE_URL" -c "
  ALTER TABLE audit_log DISABLE TRIGGER trg_audit_log_immutable;
  UPDATE audit_log
     SET after_state = jsonb_set(after_state, '{total_ttc_centimes}', '0'::jsonb)
   WHERE id = '$SALE_AUDIT_ID';
  ALTER TABLE audit_log ENABLE TRIGGER trg_audit_log_immutable;
"

# L'endpoint GET /api/v1/audit/verify détecte immédiatement la rupture de chaîne
curl -sS "http://localhost:8080/api/v1/audit/verify" \
  -H "Authorization: Bearer $ADMIN_TOKEN" | jq .
```

Réponse attendue (`status: "corrupted"`, identifiant et numéro de séquence exacts de la ligne altérée) :

```json
{
  "status": "corrupted",
  "checked_count": 42,
  "first_checked_seq": 1,
  "last_checked_seq": 42,
  "has_more": false,
  "duration_ms": 6,
  "first_anomaly": {
    "seq": 43,
    "id": "<SALE_AUDIT_ID>",
    "kind": "hash_mismatch",
    "expected": "<hash_recalculé_v2>",
    "actual": "<hash_stocké_avant_altération>",
    "action": "sale.created"
  }
}
```

La fonction SQL de secours `SELECT verify_audit_log_chain();` renvoie simultanément `false`.
