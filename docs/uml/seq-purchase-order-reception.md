# SunuStock — Séquence 1 : Réception d'un bon de commande

Ce diagramme détaille la réception totale ou partielle d'un bon de commande (`US-APP-04`), incluant le verrouillage optimiste `expected_version`, l'ordre global de verrouillage anti-deadlock (`ADR-0004`), la validation des lots périssables (`RG-08`), la mise à jour atomique de `stock_levels` et `stock_movements` (`RG-07`), le recalcul du **CUMP** (`RG-10`) et la transition stricte `validated → partially_received → received` (ainsi que la clôture manuelle de reliquat réservée à l'Admin — `RG-14`, `RG-15`).

```mermaid
sequenceDiagram
    autonumber
    actor Manager as Gestionnaire / Admin
    participant PWA as Frontend Leptos (PWA)
    participant API as sunustock-api (Axum)
    participant Svc as PurchasingService
    participant UoW as PgPurchasingUnitOfWork
    participant Domain as sunustock-domain
    participant DB as PostgreSQL 16 (SQLx)

    Manager->>PWA: Saisit quantités reçues (+ lot & péremption si périssable)
    PWA->>API: POST /api/v1/purchase-orders/{id}/receive (JWT + expected_version + payload)
    API->>API: Vérifie JWT + Permission::PurchaseOrderReceive [RG-23]
    API->>Svc: receive_purchase_order(actor, po_id, req)
    Svc->>Svc: Si close_remainder=true : vérifie Role::Admin (403 sinon) + motif >= 5 car. (422)
    Svc->>UoW: receive_purchase_order(cmd)

    UoW->>DB: BEGIN TRANSACTION
    Note over UoW,DB: Ordre global ADR-0004 : purchase_orders -> purchase_order_lines (product_id ASC) -> products (id ASC) -> stock_levels (product_id, warehouse_id, batch_id ASC) -> audit_log
    UoW->>DB: SELECT purchase_orders WHERE id = $1 FOR NO KEY UPDATE
    DB-->>UoW: PurchaseOrder (status, version, warehouse_id)

    alt Statut non recevable ou version != expected_version
        UoW->>DB: ROLLBACK
        UoW-->>API: Err(409 Conflict RFC 7807)
        API-->>PWA: 409 Conflict
    else Réception autorisée
        UoW->>DB: SELECT purchase_order_lines WHERE po_id = $1 ORDER BY product_id ASC FOR NO KEY UPDATE
        UoW->>Domain: apply_receipt() + evaluate_reception_status() [RG-14, RG-15]
        Domain-->>UoW: next_status (partially_received | received)

        UoW->>DB: SELECT products WHERE id = ANY($sorted_ids) ORDER BY id ASC FOR NO KEY UPDATE
        UoW->>DB: SELECT stock_levels WHERE product_id = ANY($sorted_ids) ORDER BY product_id, warehouse_id, batch_id ASC NULLS FIRST FOR UPDATE
        UoW->>DB: INSERT goods_receipts (po_id, warehouse_id, received_by, delivery_note_ref)

        loop Pour chaque ligne réceptionnée (triée par product_id ASC)
            UoW->>Domain: validate_receipt_batch() & recalculate_cump() [RG-08, RG-10]
            Domain-->>UoW: batch_spec, new_cump_centimes
            UoW->>DB: UPSERT product_batches (si périssable)
            UoW->>DB: UPDATE products SET avg_purchase_price_centimes = new_cump_centimes
            UoW->>DB: UPSERT stock_levels (product_id, warehouse_id, batch_id) SET quantity += qty
            UoW->>DB: INSERT stock_movements (movement_type='reception', +qty, balance_after) [RG-07]
            UoW->>DB: UPDATE purchase_order_lines SET received_quantity += qty
        end

        alt Toutes lignes reçues OU clôture manuelle reliquat (Admin)
            UoW->>DB: UPDATE purchase_orders SET status = 'received', received_at = NOW(), version = version + 1
        else Réception partielle (reliquat > 0)
            UoW->>DB: UPDATE purchase_orders SET status = 'partially_received', version = version + 1
        end

        UoW->>DB: INSERT purchase_order_status_history (from, to, reason, metadata: ordered vs received)
        UoW->>DB: INSERT audit_log (chaîné SHA-256, dernier verrou avant COMMIT) [RG-24]
        UoW->>DB: COMMIT
        UoW-->>API: Ok(PurchaseOrderDto)
        API-->>PWA: 200 OK (JSON)
        PWA-->>Manager: Confirme réception, stock crédité, CUMP et nouveau statut BC
    end
```
