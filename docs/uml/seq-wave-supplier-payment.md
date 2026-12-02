# SunuStock — Séquence 3 : Règlement fournisseur via Wave Sandbox

Ce diagramme couvre le flux complet de règlement d'un bon de commande reçu via l'adaptateur **Wave Sandbox** (`US-PAY-01`, `US-PAY-02`, `US-PAY-03`), incluant le contrôle d'état du BC (`RG-14`), l'idempotence (`RG-21`), la vérification de signature HMAC du webhook, la gestion du cas `litige` et la transition atomique vers `payé` + BC `soldé` (`RG-20`).

```mermaid
sequenceDiagram
    autonumber
    actor Admin as Administrateur
    participant PWA as Frontend Leptos (PWA)
    participant API as sunustock-api (Axum)
    participant PayUC as SupplierPaymentUseCase
    participant DB as PostgreSQL (SQLx)
    participant Wave as Adaptateur Wave Sandbox

    %% Phase 1 : Initiation du règlement
    Admin->>PWA: Clique "Régler via Wave" sur un BC reçu
    PWA->>API: POST /api/v1/purchase-orders/{id}/payments/wave (JWT, idempotency_key)
    API->>API: Vérifie JWT + rôle Administrateur [RG-23]
    API->>PayUC: initiate_wave_payment(admin_id, po_id, idempotency_key)

    PayUC->>DB: BEGIN TRANSACTION
    PayUC->>DB: SELECT purchase_order & supplier FOR UPDATE
    DB-->>PayUC: PurchaseOrder (status), Supplier (wave_phone)

    alt BC != Reçu ou paiement déjà Payé/En attente
        PayUC->>DB: ROLLBACK
        PayUC-->>API: Err(409 Conflict) [RG-20]
        API-->>PWA: 409 Conflict (transition illégale)
    else BC == Reçu et idempotency_key nouvelle
        PayUC->>DB: INSERT supplier_payments (status='en_attente', amount, idempotency_key)
        PayUC->>DB: COMMIT

        PayUC->>Wave: POST /sandbox/v1/payouts (amount_fcfa, supplier_wave_phone, idempotency_key)
        alt Appel Wave Sandbox OK
            Wave-->>PayUC: 200 OK (wave_tx_id, checkout_url, status=pending)
            PayUC->>DB: UPDATE supplier_payments SET wave_tx_id, wave_checkout_url
            PayUC-->>API: Ok(SupplierPayment: en_attente)
            API-->>PWA: 202 Accepted (lien/réf sandbox)
        else Erreur réseau / rejet Wave Sandbox
            Wave-->>PayUC: 4xx / 5xx / Timeout
            PayUC->>DB: UPDATE supplier_payments SET status='litige', dispute_reason='Echec Wave'
            PayUC->>DB: INSERT audit_logs (PAYMENT_DISPUTED)
            PayUC-->>API: Ok(SupplierPayment: litige)
            API-->>PWA: 200 OK (paiement placé en litige)
        end
    end

    %% Phase 2 : Retour Webhook Wave Sandbox
    rect rgb(235, 245, 255)
        Note over Wave,DB: Phase 2 — Callback asynchrone Wave Sandbox (Webhook)
        Wave->>API: POST /api/v1/webhooks/wave (X-Wave-Signature HMAC + event payload)
        API->>API: Vérifie signature HMAC-SHA256

        alt Signature invalide
            API-->>Wave: 401 Unauthorized
        else Signature valide
            API->>PayUC: handle_wave_webhook(wave_tx_id, event_status)
            PayUC->>DB: BEGIN TRANSACTION
            PayUC->>DB: SELECT supplier_payment & purchase_order FOR UPDATE

            alt Déjà au statut 'payé' (rejeu webhook)
                PayUC->>DB: COMMIT
                PayUC-->>API: Ok(IdempotentNoOp) [RG-21]
                API-->>Wave: 200 OK
            else event_status == 'succeeded'
                PayUC->>DB: UPDATE supplier_payments SET status='payé', settled_at=NOW()
                PayUC->>DB: UPDATE purchase_orders SET status='soldé', settled_at=NOW() [RG-14, RG-20]
                PayUC->>DB: INSERT audit_logs (PAYMENT_PAID + PO_SETTLED) [RG-24]
                PayUC->>DB: COMMIT
                PayUC-->>API: Ok(Settled)
                API-->>Wave: 200 OK
            else event_status == 'failed' / 'disputed'
                PayUC->>DB: UPDATE supplier_payments SET status='litige', dispute_reason=event.reason
                PayUC->>DB: INSERT audit_logs (PAYMENT_DISPUTED)
                Note over PayUC,DB: Le BC reste au statut 'reçu' jusqu'à résolution du litige
                PayUC->>DB: COMMIT
                PayUC-->>API: Ok(Disputed)
                API-->>Wave: 200 OK
            end
        end
    end
```
