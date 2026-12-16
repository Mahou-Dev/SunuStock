# Paiements Fournisseurs — Intégration Wave Sandbox & Simulation (`P13` / `EP-06`)

> **Avertissement — Simulation uniquement** : le module `P13` implémente une **simulation** de règlement fournisseur par Mobile Money (Wave). **Aucun vrai fonds ne circule** ni en mode `mock`, ni en mode `sandbox`. Toute réponse HTTP retournée par l'API porte explicitement l'indicateur `"simulated": true`.

---

## 1. Architecture & Contrat de la passerelle (`PaymentGateway`)

Le cas d'usage `SupplierPaymentService` (`crates/application/src/payment_service.rs`) dialogue exclusivement avec le port sortant [`PaymentGateway`](../crates/application/src/payment_ports.rs) :

- `mode_name() -> &'static str` (`"mock"` ou `"sandbox"`)
- `is_simulated() -> bool` (`true` pour `mock` et `sandbox`)
- `initiate(&GatewayInitiateRequest) -> Result<GatewayInitiateResponse, PaymentGatewayError>`
- `get_status(wave_reference, client_reference) -> Result<GatewayPaymentStatusReport, PaymentGatewayError>`
- `verify_webhook(signature_header, raw_body, now) -> Result<VerifiedWaveWebhookEvent, WebhookVerificationError>`

Deux adaptateurs concrets sont fournis dans [`crates/infrastructure/src/payments/gateway.rs`](../crates/infrastructure/src/payments/gateway.rs) :

1. **`MockGateway`** (mode par défaut `WAVE_GATEWAY_MODE=mock`) :
   - Déterministe en mémoire pour le développement local, les démonstrations (`docs/scenarios/payments.md`) et les tests automatisés (supporte les comportements `Processing`, `ImmediateSuccess`, `Reject4xx`, `FailWith500ThenSucceed`, `TimeoutOnInitiate`, etc.).
   - Permet à lui seul de valider l'ensemble du cycle métier, de l'idempotence, de la réconciliation et des webhooks signés HMAC-SHA256.
2. **`WaveSandboxGateway`** (`WAVE_GATEWAY_MODE=sandbox`) :
   - Client HTTP `reqwest` (`rustls` + TLS 1.2/1.3), timeouts stricts (`WAVE_HTTP_TIMEOUT_MS`, défaut `8000` ms), retries bornés (`WAVE_HTTP_MAX_RETRIES`, défaut `2`, maximum `5`) avec la **même clé d'idempotence HTTP `Idempotency-Key`**, et masquage des secrets dans `Debug` et les messages d'erreur.
   - **Domaine & `FORMAT À VALIDER`** : la documentation publique de Wave référence une URL de base unique (`https://api.wave.com`) et aucun domaine sandbox public officiel n'a pu être vérifié ; par sécurité, aucune URL par défaut `sandbox.wave.com` n'est embarquée dans le code. En mode `sandbox`, `WAVE_API_URL` est **obligatoire**.
   - **⚠️ `FORMAT À VALIDER SUR LA DOCUMENTATION OFFICIELLE / PORTAIL PARTENAIRE WAVE`** :
     - Initiation : `POST /v1/payout` (`receive_amount` en FCFA chaîne ou entier, `currency: "XOF"`, `mobile`, `name`, `client_reference`, `payment_reason`, en-tête `Idempotency-Key`)
     - Requête par référence Wave : `GET /v1/payout/{id}`
     - Recherche d'orphelin par référence interne : `GET /v1/payouts?client_reference={payment_id}`
     - Webhook Wave : `{ "id": "...", "type": "payout.succeeded|payout.failed|payout.processing", "data": { "id": "...", "client_reference": "...", "status": "...", "receive_amount": "...", "currency": "XOF" } }`

### Garde-fous de configuration au démarrage

| Variable | Défaut | Règle appliquée au démarrage |
| :--- | :--- | :--- |
| `WAVE_GATEWAY_MODE` | `mock` | Valeurs autorisées : `mock` ou `sandbox`. |
| `WAVE_API_URL` | *(vide)* | **Obligatoire** et URL valide dès que `WAVE_GATEWAY_MODE=sandbox`. |
| `WAVE_API_KEY` | *(placeholder en dev)* | Obligatoire en `sandbox` ; démarrage **refusé** si une clé ressemblant à une clé de production (`wave_prod_*`, `sk_live_*`, `pk_live_*`, `live_*`) est configurée hors `APP_ENV=production`. |
| `WAVE_WEBHOOK_SECRET` | *(placeholder en dev)* | Obligatoire pour vérifier les webhooks ; démarrage **refusé** si une valeur de type `prod`/`live` est configurée hors `APP_ENV=production`. |
| `WAVE_WEBHOOK_TOLERANCE_SECS` | `300` | Fenêtre anti-rejeu en secondes pour `t=` dans `Wave-Signature`. |
| `WAVE_HTTP_TIMEOUT_MS` | `8000` | Timeout par tentative HTTP vers la passerelle. |
| `WAVE_HTTP_MAX_RETRIES` | `2` | Nombre maximal de re-tentatives HTTP sur `5xx`/erreur réseau (`0..=5`). |
| `WAVE_WEBHOOK_RATE_LIMIT_PER_SECOND` / `_BURST` | `10` / `30` | Rate limiter dédié `tower_governor` sur `POST /api/v1/webhooks/wave`. |
| `WORKER_PAYMENT_RECONCILE_POLL_SECS` / `_MIN_AGE_SECS` | `60` / `120` | Fréquence du job `sunustock-worker` et âge minimal avant réconciliation d'un paiement `initiated`. |

---

## 2. Modèle d'états & tableau de correspondance

Le schéma SQL (Migration 4 + Migration 19 `20261208071000_supplier_payments_consolidation`) conserve les **3 états métier canoniques** exigés par [`docs/domain-model.md`](domain-model.md) (`pending` = `en_attente`, `paid` = `payé`, `dispute` = `litige`) et les couple à un sous-état opérationnel strict (`payment_sub_status`) validé par contrainte `CHECK` en base et par le domaine [`crates/domain/src/payments.rs`](../crates/domain/src/payments.rs) :

| État Wave (API / Webhook) | Sous-état interne (`sub_status`) | Statut métier (`status`) | Libellé métier FR (`status_label_fr`) | Libellé d'affichage FR (`sub_status_label_fr`) | Terminal ? | Capacité BC libérée ? |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `processing` *(ou création avant réponse Wave)* | `initiated` | `pending` | `en_attente` | `En attente (initié)` | Non | Non (montant engagé) |
| `succeeded` | `succeeded` | `paid` | `payé` | `Payé (confirmé)` | Oui *(sauf litige avant `/settle`)* | Non (compté dans `paid`) |
| `failed` *(rejet 4xx, webhook `failed`, réconciliation `failed`)* | `failed` | `pending` | `en_attente` | `En attente (échec passerelle)` | **Oui** | **Oui** (permet un nouvel essai avec une nouvelle clé) |
| *(ouverture manuelle Admin sur `paid` avant `/settle`)* | `dispute_opened` | `dispute` | `litige` | `Litige ouvert` | Non (bloque `/settle`) | Non (montant bloqué en litige) |
| *(arbitrage Admin `outcome = "pay_supplier"`)* | `resolved_supplier` | `paid` | `payé` | `Payé (régularisé après litige)` | **Oui** *(sauf nouveau litige avant `/settle`)* | Non (compté dans `paid`) |
| *(arbitrage Admin `outcome = "refund_cancel"`)* | `refunded_cancelled` | `dispute` | `litige` | `Remboursé / Annulé (litige)` | **Oui** | **Oui** (permet un nouveau paiement sur le BC) |

### Machine à états & transitions autorisées

```text
  [Création Phase 1] ──▶ pending / initiated
                              │
        ┌─────────────────────┼─────────────────────┐
        ▼ (webhook/reconcile) ▼ (rejet 4xx/failed)  ▼ (traitement asynchrone)
  paid / succeeded      pending / failed       pending / initiated (wave_ref mis à jour)
        │                 [TERMINAL]
        ▼ (POST /dispute, BC != settled, motif >= 5 car.)
  dispute / dispute_opened
        │
        ├──▶ outcome = "pay_supplier"  ──▶ paid / resolved_supplier
        │
        └──▶ outcome = "refund_cancel" ──▶ dispute / refunded_cancelled  [TERMINAL]
```

Toute transition illégale (ex. confirmer un `failed` ou `refunded_cancelled`, ouvrir un litige sur un `pending`, arbitrer un paiement non litigieux) lève `AppError::Conflict` (**HTTP `409 Conflict`**).

---

## 3. Règles métier & choix d'architecture

### Paiements partiels & règlement du bon de commande (`/settle`)
- **Précondition du bon de commande** : seul un BC au statut `received` peut recevoir un nouveau règlement (`409` sur `draft`, `validated`, `cancelled`, `settled`).
- **Montants stricts (`RG-01`)** : exprimés en centimes `i64` (`amount_centimes > 0` et multiple exact de `100`, soit des FCFA entiers, sans flottant).
- **Paiements partiels autorisés** : la Migration 19 supprime l'index unique legacy `uq_supplier_payments_paid_po`. La capacité encore initiable sur un BC vaut :
  $$\text{capacité} = \text{total\_centimes} - \big(\text{paid} + \text{initiated} + \text{dispute\_opened}\big)$$
  Les règlements `failed` et `refunded_cancelled` libèrent leur montant pour qu'une nouvelle tentative ou un nouveau règlement puisse être émis.
- **Vérification transactionnelle de `/settle` (`ADR-0004`)** : `POST /api/v1/purchase-orders/{id}/settle` vérifie la règle de clôture **directement dans sa propre transaction SQL** (`verify_po_settled_payments_in_tx` sous verrou `purchase_orders` → `supplier_payments`) :
  - `SUM(paid) == order.total_centimes`
  - `0` règlement en cours (`sub_status = 'initiated'`)
  - `0` litige ouvert (`sub_status = 'dispute_opened'`)
  L'ancien `UnavailablePaymentStatusProvider` du `P7` est remplacé par `PgPaymentStatusProvider`.

### Choix explicite : litige après solde (`settled`) interdit (Amendement 9)
- L'ouverture d'un litige (`POST /api/v1/payments/{id}/dispute`) est **explicitement interdite (`409 Conflict`) dès que le bon de commande est passé au statut `settled`**.
- **Justification** : conformément à `RG-14`, le statut `settled` marque la clôture définitive et immuable du cycle d'achat. Rouvrir silencieusement ou automatiquement un BC déjà `settled` casserait l'invariant comptable de clôture sans tracer d'écriture de contre-passation.
- **Limite assumée** : si un désaccord avec le fournisseur survient après `/settle`, il doit être traité par une opération comptable hors cycle BC (avoir fournisseur ou note de crédit manuelle).

### Bénéficiaire verrouillé sur la fiche fournisseur (Amendement 4)
- `InitiatePaymentRequest` accepte uniquement `{"amount_centimes": ...}` avec `#[serde(deny_unknown_fields)]` : tout champ téléphone libre dans le corps HTTP est rejeté (`422`).
- Le numéro Mobile Money bénéficiaire est lu exclusivement sur `suppliers.wave_phone` (E.164 `+221...`), figé dans `supplier_payments.recipient_phone` au moment de l'initiation. Si `suppliers.wave_phone` est absent ou invalide, l'initiation retourne `422` sans créer de paiement.
- Chaque modification de `suppliers.wave_phone` met à jour `suppliers.wave_phone_changed_at` et est tracée dans `audit_log` (`wave_phone_changed: true`).
- Tout paiement initié moins de **24 heures** après `suppliers.wave_phone_changed_at` positionne `recent_phone_change_flagged: true` dans le DTO et dans `audit_log`, et publie un événement déclenchant une **alerte email de sécurité à l'Administrateur** via l'outbox.

---

## 4. Idempotence, concurrence & réconciliation

### Initiation en 3 phases (pas d'appel réseau dans une transaction SQL)
La clé d'idempotence est unique par `(purchase_order_id, idempotency_key)` (`uq_supplier_payments_po_idempotency`) :

1. **Phase 1 — Réservation SQL (`reserve_payment`, transaction `ADR-0004`)** :
   - Verrouille `purchase_orders` puis les lignes `supplier_payments` du BC.
   - Si `(purchase_order_id, idempotency_key)` existe :
     - montant différent → **`409 Conflict`** ;
     - état finalisé (`wave_reference IS NOT NULL` ou état différent de `initiated`) → rejeu idempotent **`200 OK`** sans second appel Wave ;
     - bail `gateway_attempt_locked_until > now()` → tentative concurrente toujours en vol → **`409 Conflict`** ;
     - bail expiré / libéré → reprise sûre avec renouvellement du bail et du même `payment_id` (`client_reference`) et même `Idempotency-Key`.
   - Sinon : crée la ligne `pending / initiated`, pose `gateway_attempt_locked_until = now + 45s`, écrit `payment_status_history` + `audit_log` (`payment.initiated`).
2. **Phase 2 — Appel passerelle hors transaction (`PaymentGateway::initiate`)** :
   - En cas de `Timeout` ou `Unavailable (5xx)` après retries, la transaction de libération débloque le bail (`gateway_attempt_locked_until = NULL`) afin qu'une nouvelle soumission avec la **même `Idempotency-Key`** puisse reprendre sans double débit ni création d'un second paiement.
3. **Phase 3 — Finalisation SQL (`finalize_gateway_initiation` / `fail_gateway_initiation`)** :
   - Verrouille dans l'ordre `purchase_orders` → `supplier_payments`.
   - Si un **webhook précoce** a déjà fait passer le règlement à `paid/succeeded` pendant que Phase 2 s'achevait, Phase 3 complète uniquement `wave_reference` si manquant et **n'écrase jamais** l'état confirmé ni `settled_at`.

### Réconciliation des paiements orphelins & worker
- Si la réponse d'initiation a expiré avant de persister `wave_reference` (`wave_reference IS NULL`), la réconciliation (`POST /api/v1/payments/{id}/reconcile` ou tâche `sunustock-worker`) interroge Wave via `client_reference = payment_id` (`GET /v1/payouts?client_reference={payment_id}`).
- Dans `sunustock-worker`, `PgPaymentReconciler` s'exécute sous **`pg_try_advisory_xact_lock`** (verrou consultatif **transactionnel**, compatible avec les poolers en mode transaction comme PgBouncer/Neon) afin qu'une seule instance exécute la réconciliation à la fois.

---

## 5. Sécurité du webhook Wave (`POST /api/v1/webhooks/wave`)

1. **Contrôles HTTP en amont** :
   - Taille maximale du corps : **`65 536` octets (`64 Kio`)** → `413 Payload Too Large`.
   - Rate limiter dédié `tower_governor` (défaut `10 req/s`, burst `30`) → `429 Too Many Requests`.
2. **Vérification cryptographique avant tout accès base et avant parsing JSON** :
   - En-tête `Wave-Signature: t=<unix>,v1=<hex>[,v1=<hex>...]` (multi-`v1=` supporté pour la rotation sans coupure du secret webhook).
   - Empreinte vérifiée en **temps constant** (`subtle::ConstantTimeEq`) sur `HMAC-SHA256(WAVE_WEBHOOK_SECRET, timestamp_ascii || raw_body_bytes)`.
   - Contrôle de la fenêtre anti-rejeu (`|now - t| <= WAVE_WEBHOOK_TOLERANCE_SECS`, défaut `300 s`).
   - Signature absente/invalide ou horodatage expiré → **`401 Unauthorized`** (avant JSON et avant PostgreSQL) ; JSON invalide après signature valide → **`400 Bad Request`**.
3. **Idempotence & détection d'anomalies (`wave_webhook_events`)** :
   - `event_id` extrait du champ JSON `id`, ou à défaut empreinte `SHA-256` hexadécimale (64 car.) du corps brut.
   - Rejeu d'un `event_id` déjà traité, événement sur un paiement inconnu, ou deuxième webhook (`event_id` différent) sur un paiement déjà `paid` → **`200 OK`** idempotent sans modification d'état, tracé dans `audit_log` sans aucun secret ni charge utile sensible.
   - Discordance critique (montant ≠ `amount_fcfa`, devise ≠ `XOF`, ou `wave_reference` incompatible avec celle déjà enregistrée) → **aucun changement d'état**, retour **`422 Unprocessable Entity`** neutre, enregistrement `payment.security_anomaly` dans `audit_log` et publication d'une **alerte critique Admin** via l'outbox.
   - Verrouillage `ADR-0004` : lecture préalable sans verrou pour retrouver `purchase_order_id`, puis transaction verrouillant `purchase_orders` avant `supplier_payments`, avec relecture vérifiée de l'état.

---

## 6. Routes API (`/api/v1`) & Permissions

| Route | Permission requise | `Admin` | `StockManager` | `Seller` |
| :--- | :--- | :--- | :--- | :--- |
| `POST /api/v1/purchase-orders/{id}/payments` | `SupplierPaymentManage` | ✅ (`Idempotency-Key` requis) | ❌ `403` | ❌ `403` |
| `GET /api/v1/purchase-orders/{id}/payments` | `SupplierPaymentRead` | ✅ | ⚠️ Lecture seule cloisonnée sur ses `user_warehouses` (fail-closed) | ❌ `403` |
| `GET /api/v1/payments/{id}` | `SupplierPaymentRead` | ✅ | ⚠️ Lecture seule cloisonnée sur ses `user_warehouses` (fail-closed) | ❌ `403` |
| `GET /api/v1/payments/{id}/history` | `SupplierPaymentRead` | ✅ | ⚠️ Lecture seule cloisonnée sur ses `user_warehouses` (fail-closed) | ❌ `403` |
| `POST /api/v1/payments/{id}/dispute` | `SupplierPaymentManage` | ✅ | ❌ `403` | ❌ `403` |
| `POST /api/v1/payments/{id}/resolve-dispute` | `SupplierPaymentManage` | ✅ | ❌ `403` | ❌ `403` |
| `POST /api/v1/payments/{id}/reconcile` | `SupplierPaymentManage` | ✅ | ❌ `403` | ❌ `403` |
| `POST /api/v1/webhooks/wave` | *(Publique signée HMAC)* | — | — | — *(vérification `Wave-Signature` obligatoire)* |

---

## 7. Limites de la simulation & prérequis pour un usage réel

### Limites assumées du périmètre P13
1. **Simulation stricte** : aucun mouvement financier réel auprès d'un établissement de monnaie électronique.
2. **Frais Wave non modélisés** : les éventuelles commissions opérateur Wave Business (en % ou forfaitaires) ne sont ni calculées ni déduites ; la somme des paiements `paid` est comparée directement au `total_centimes` TTC du bon de commande.
3. **Absence de litige post-`settled`** : une contestation après clôture du BC doit passer par une écriture comptable d'avoir hors API BC.
4. **Contrat HTTP Wave à confirmer** : les chemins (`/v1/payout`, `/v1/payout/{id}`, `/v1/payouts?client_reference=...`) et champs JSON sont annotés `FORMAT À VALIDER`.

### Prérequis avant mise en production avec fonds réels
- Signature d'un **contrat partenaire Wave Business** et validation des schémas HTTP/Webhook sur la documentation officielle et un compte marchand agréé.
- **Conformité réglementaire BCEAO / KYC** : vérification d'identité et validation des numéros Mobile Money bénéficiaires des fournisseurs avant activation.
- **Double validation (workflow quatre-yeux)** pour les décaissements dépassant un plafond configurable, afin de limiter le risque de fraude interne même avec une `wave_phone` auditée.
- **Rapprochement bancaire & relevés automatisés** : import périodique des relevés de règlement Wave pour détecter tout écart de frais, rejet tardif ou différence de solde entre le journal comptable et `supplier_payments`.

---

## 8. Caisse comptoir : modes de règlement enregistrés (hors passerelle)

À la différence des paiements fournisseurs `P13` ci-dessus, la sélection du moyen de paiement à la caisse comptoir (`POST /api/v1/stock/sales`, champ obligatoire `payment_method` acceptant côté UI **`Espèces` (`cash`)**, **`Wave` (`wave`)** et **`Orange Money` (`orange_money`)**, sans `Carte`) est **exclusivement déclarative / enregistrée** :

- **Aucun appel API vers Wave ni Orange Money** : l'API n'interroge ni ne déclenche aucune passerelle Mobile Money lors d'une vente au comptoir et ne vérifie pas la réception effective du transfert sur le téléphone de la boutique.
- **Aucune saisie de téléphone client** : le vendeur constate manuellement l'encaissement sur le téléphone marchand puis sélectionne `Wave` ou `Orange Money` uniquement pour ventiler le journal de caisse journalier.
- **Formulation de l'écran de confirmation** : pour prévenir toute confusion juridique ou opérationnelle, la confirmation de caisse indique **`Vente enregistrée · Wave`** (ou `Orange Money` / `Espèces`) et **jamais « paiement confirmé »**.
