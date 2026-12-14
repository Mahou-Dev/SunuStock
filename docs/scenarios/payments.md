# Scénario E2E — Paiements Fournisseurs Wave Sandbox (`P13` / `EP-06`)

> Ce scénario décrit pas à pas la démonstration complète du règlement fournisseur Wave en mode simulé (`WAVE_GATEWAY_MODE=mock`, aucun fonds réel), incluant la commande `curl` signée en `HMAC-SHA256`, la notification Mailpit Admin, les paiements partiels, le litige/arbitrage et la vérification SQL de l'historique et de l'audit.
>
> Tous les cas ci-dessous sont également exécutés automatiquement en intégration dans [`crates/api/tests/payments.rs`](../../crates/api/tests/payments.rs).

---

## 1. Prérequis & démarrage local

1. Démarrer l'infrastructure locale (PostgreSQL 16 + Mailpit) et appliquer les migrations + le seed :

```bash
docker compose up -d postgres mailpit
source .env
just db-reset && just seed
```

2. Vérifier que `.env` active le mode simulation par défaut :

```bash
WAVE_GATEWAY_MODE=mock
WAVE_WEBHOOK_SECRET=wave_sandbox_webhook_hmac_secret_placeholder
```

3. Lancer l'API et le worker dans deux terminaux séparés :

```bash
cargo run -p sunustock-api
# dans un autre terminal :
cargo run -p sunustock-worker
```

---

## 2. Connexion Administrateur & choix d'un bon de commande reçu

Récupérer un jeton JWT Administrateur (`admin@sunustock.sn` issu de `scripts/seed.sql`) :

```bash
API_URL="http://127.0.0.1:8080/api/v1"

ADMIN_TOKEN=$(curl -sS -X POST "$API_URL/auth/login" \
  -H "Content-Type: application/json" \
  -d '{"email":"admin@sunustock.sn","password":"AdminSunuStock#2026"}' \
  | jq -r '.access_token')
```

Le seed fournit directement le bon de commande `BC-2026-0002` déjà réceptionné (`status = 'received'`, `total_centimes = 18880000` soit **188 800 FCFA**, fournisseur équipé de `wave_phone`) :

```bash
PO_ID="01930000-0000-7000-8800-000000000002"

curl -sS -H "Authorization: Bearer $ADMIN_TOKEN" \
  "$API_URL/purchase-orders/$PO_ID" | jq '{order_number, status, total_centimes, version}'
```

*(Si le BC a déjà été réglé lors d'un essai précédent, créer puis valider et réceptionner un nouveau bon de commande via `/purchase-orders`, `/validate` et `/receive`.)*

---

## 3. Initiation d'un paiement & rejeu idempotent (`RG-21`)

Initier le paiement du solde complet (`18880000` centimes = `188 800` FCFA). Remarquer qu'aucun numéro Mobile Money n'est envoyé dans le corps JSON (`suppliers.wave_phone` est utilisé exclusivement) :

```bash
IDEM_KEY=$(uuidgen)

PAY_RESP=$(curl -sS -w "\nHTTP:%{http_code}" -X POST \
  "$API_URL/purchase-orders/$PO_ID/payments" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Idempotency-Key: $IDEM_KEY" \
  -H "Content-Type: application/json" \
  -d '{"amount_centimes": 18880000}')

echo "$PAY_RESP"
```

Réponse attendue : **`HTTP 201 Created`** contenant notamment :
- `"status": "pending"`, `"status_label_fr": "en_attente"`, `"sub_status": "initiated"`
- `"amount_fcfa": 188800`
- `"simulated": true`
- `"recipient_phone": "+221..."` (issu de `suppliers.wave_phone`)
- `"wave_reference": "wave_mock_..."`

Extraire l'identifiant et la référence Wave :

```bash
PAY_JSON=$(echo "$PAY_RESP" | sed '/^HTTP:/d')
PAY_ID=$(echo "$PAY_JSON" | jq -r '.id')
WAVE_REF=$(echo "$PAY_JSON" | jq -r '.wave_reference')
```

Rejouer exactement la **même** requête avec la **même** `Idempotency-Key` :

```bash
curl -i -sS -X POST "$API_URL/purchase-orders/$PO_ID/payments" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Idempotency-Key: $IDEM_KEY" \
  -H "Content-Type: application/json" \
  -d '{"amount_centimes": 18880000}'
```

Résultat : **`HTTP 200 OK`** retournant le même `id` sans relancer la passerelle ni créer de second règlement.

---

## 4. Confirmation par webhook signé `HMAC-SHA256` (`POST /api/v1/webhooks/wave`)

Construire la charge utile JSON **sans retour à la ligne parasite** (`printf '%s'`) et calculer l'en-tête `Wave-Signature: t=<ts>,v1=<hmac>` exactement sur `timestamp_ascii || raw_body_bytes` :

```bash
TS=$(date +%s)
BODY=$(printf '{"id":"evt_wave_demo_%s","type":"payout.succeeded","data":{"id":"%s","client_reference":"%s","status":"succeeded","receive_amount":"188800","currency":"XOF"}}' "$TS" "$WAVE_REF" "$PAY_ID")

SIG=$(printf '%s%s' "$TS" "$BODY" \
  | openssl dgst -sha256 -hmac "$WAVE_WEBHOOK_SECRET" -hex \
  | sed 's/^.* //')

curl -i -sS -X POST "$API_URL/webhooks/wave" \
  -H "Content-Type: application/json" \
  -H "Wave-Signature: t=$TS,v1=$SIG" \
  --data-raw "$BODY"
```

Réponse attendue :
- **`HTTP 200 OK`** : `{"received":true,"outcome":"processed","event_id":"evt_wave_demo_..."}`
- Un rejeu du même webhook renvoie **`200 OK`** avec `"outcome":"duplicate_ignored"`.
- Une signature fausse ou un horodatage vieux de > 300 s renvoie **`401 Unauthorized`** avant tout accès base.

Vérifier le passage au statut `paid` (`payé`) :

```bash
curl -sS -H "Authorization: Bearer $ADMIN_TOKEN" \
  "$API_URL/payments/$PAY_ID" | jq '{status, status_label_fr, sub_status, sub_status_label_fr, simulated, settled_at}'
```

---

## 5. Notification email Administrateur dans Mailpit

Le traitement de l'événement domaine `SupplierPaymentStatusChanged` par `sunustock-worker` génère automatiquement un email vers l'Administrateur :

1. Ouvrir Mailpit : `http://127.0.0.1:8025` (ou via API Mailpit `curl -sS http://127.0.0.1:8025/api/v1/messages | jq`).
2. Vérifier la présence du message de confirmation de règlement fournisseur :
   - Mention explicite qu'il s'agit d'une **simulation**.
   - **Zéro secret** (`WAVE_API_KEY`, `WAVE_WEBHOOK_SECRET`, token JWT) ni numéro de carte/donnée sensible inutile.

---

## 6. Clôture du bon de commande (`/settle`)

Récupérer la dernière `version` du bon de commande puis appeler `/settle` :

```bash
PO_VER=$(curl -sS -H "Authorization: Bearer $ADMIN_TOKEN" \
  "$API_URL/purchase-orders/$PO_ID" | jq -r '.version')

curl -sS -X POST "$API_URL/purchase-orders/$PO_ID/settle" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d "{\"expected_version\": $PO_VER}" | jq '{order_number, status, settled_at}'
```

Résultat attendu : `status = "settled"`.
Si l'on tente ensuite d'ouvrir un litige sur ce BC déjà `settled`, l'API répond **`409 Conflict`** (choix explicite documenté dans [`docs/payments.md`](../payments.md#choix-explicite--litige-après-solde-settled-interdit-amendement-9)).

---

## 7. Scénario paiements partiels, litige et résolution (sur un autre BC `received`)

Sur un second BC `received` de `100 000` FCFA (`10 000 000` centimes) :

1. Régler une première tranche (`4 000 000` centimes) et confirmer via webhook → `paid` (`40 %`). `/settle` est refusé (`409 Conflict`).
2. Initier une seconde tranche (`6 000 000` centimes), la confirmer en `paid`, puis ouvrir un litige :

```bash
curl -sS -X POST "$API_URL/payments/$PAY2_ID/dispute" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"reason":"Fournisseur signale un virement non crédité après 24h"}' | jq '{status, status_label_fr, sub_status}'
```

→ `status = "dispute"`, `status_label_fr = "litige"`, `sub_status = "dispute_opened"`. Tant qu'un litige est ouvert, `/settle` retourne **`409 Conflict`**.

3. Arbitrer le litige :
   - `"outcome": "pay_supplier"` → `status = "paid"` (`"payé"`), `sub_status = "resolved_supplier"`, `/settle` redevient autorisé.
   - OU `"outcome": "refund_cancel"` → `status = "dispute"` (`"litige"`), `sub_status = "refunded_cancelled"`, `sub_status_label_fr = "Remboursé / Annulé (litige)"` — libérant les `6 000 000` centimes pour un nouveau paiement.

```bash
curl -sS -X POST "$API_URL/payments/$PAY2_ID/resolve-dispute" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"outcome":"pay_supplier","reason":"Preuve de crédit Wave vérifiée en comptabilité"}' \
  | jq '{status, status_label_fr, sub_status, sub_status_label_fr}'
```

---

## 8. Contrôle de l'historique et de la piste d'audit (`P9` + `P13`)

1. Consulter l'historique complet des transitions du règlement :

```bash
curl -sS -H "Authorization: Bearer $ADMIN_TOKEN" \
  "$API_URL/payments/$PAY_ID/history" | jq
```

2. Consulter les événements d'audit (`payment.initiated`, `payment.confirmed`, `payment.disputed`, `payment.dispute_resolved`, `payment.webhook_received`, `payment.reconciled`) via l'API ou directement en SQL :

```sql
SELECT id, status, sub_status, amount_centimes, wave_reference, settled_at
FROM supplier_payments
WHERE purchase_order_id = '01930000-0000-7000-8800-000000000002';

SELECT from_status, to_status, from_sub_status, to_sub_status, reason, changed_at
FROM payment_status_history
WHERE payment_id = '<PAY_ID>'
ORDER BY changed_at ASC, id ASC;

SELECT seq, action, resource_type, resource_id, outcome, occurred_at
FROM audit_log
WHERE action LIKE 'payment.%'
ORDER BY seq DESC
LIMIT 20;
```
