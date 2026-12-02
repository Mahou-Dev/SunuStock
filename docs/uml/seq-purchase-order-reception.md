# SunuStock — Séquence 1 : Réception d'un bon de commande

Ce diagramme détaille la réception totale ou partielle d'un bon de commande (`US-APP-04`), incluant la conversion de conditionnement (`RG-05`), la validation des lots périssables (`RG-08`), la mise à jour atomique du stock, l'écriture du mouvement immuable (`RG-07`), le recalcul du **CUMP** (`RG-10`) et la transition éventuelle `validé → reçu` (`RG-14`, `RG-15`).

```mermaid
sequenceDiagram
    autonumber
    actor Manager as Gestionnaire de stock
    participant PWA as Frontend Leptos (PWA)
    participant API as sunustock-api (Axum)
    participant UC as ReceivePurchaseOrderUseCase
    participant Domain as sunustock-domain
    participant DB as PostgreSQL (SQLx)

    Manager->>PWA: Saisit quantités reçues (+ lot & péremption si périssable)
    PWA->>API: POST /api/v1/purchase-orders/{id}/receipts (JWT + payload)
    API->>API: Vérifie JWT + rôle (Gestionnaire / Admin) [RG-23]
    API->>UC: execute(actor, po_id, receipt_lines)

    UC->>DB: BEGIN TRANSACTION
    UC->>DB: SELECT purchase_order & lines FOR UPDATE
    DB-->>UC: PurchaseOrder (status, lines)

    alt Statut != Validé ou dépassement quantité commandée
        UC->>Domain: validate_receipt(po, receipt_lines)
        Domain-->>UC: Err(InvalidStateTransition / OverReceipt)
        UC->>DB: ROLLBACK
        UC-->>API: Err(409 Conflict / 422)
        API-->>PWA: 409 / 422 (message métier explicite)
    else Réception valide
        loop Pour chaque ligne réceptionnée (triée par product_id ASC)
            UC->>DB: SELECT product FOR UPDATE
            DB-->>UC: Product (is_perishable, pack_factor, CUMP)
            UC->>Domain: convert_packaging() & validate_batch_expiry() [RG-05, RG-08]
            Domain-->>UC: qty_base, batch_number, expiry_date

            UC->>DB: SELECT SUM(available_qty) FROM stock_batches WHERE product_id = $1
            DB-->>UC: current_global_qty

            UC->>Domain: recalculate_cump(current_global_qty, qty_base, unit_cost) [RG-10]
            Domain-->>UC: new_cump_centimes

            UC->>DB: UPSERT stock_batches (product, warehouse, batch) SET available_qty += qty_base
            UC->>DB: INSERT stock_movements (kind=Reception, dir=In, qty_base, balance_after) [RG-07]
            UC->>DB: UPDATE products SET weighted_avg_cost = new_cump_centimes
            UC->>DB: UPDATE purchase_order_lines SET received_qty += qty_line
        end

        UC->>DB: INSERT goods_receipts (po_id, actor_id, delivery_note_ref)
        UC->>Domain: evaluate_po_completion(lines, close_remainder) [RG-15]

        alt Toutes lignes reçues OU clôture explicite reliquat
            UC->>DB: UPDATE purchase_orders SET status = 'received', received_at = NOW()
        else Réception partielle (reliquat > 0)
            Note over UC,DB: Le BC reste au statut 'validated'
        end

        UC->>DB: INSERT audit_logs (actor_id, PO_RECEIPT_RECORDED) [RG-24]
        UC->>DB: COMMIT
        UC-->>API: Ok(ReceiptSummary + nouveau statut BC)
        API-->>PWA: 201 Created (JSON)
        PWA-->>Manager: Confirme réception, stock crédité et statut BC
    end
```
