# SunuStock — Séquence 2 : Vente comptoir avec déclenchement d'alerte de seuil

Ce diagramme illustre l'encaissement d'une vente comptoir (`US-STK-02`, `US-ALR-02`) : contrôle RBAC/dépôt/remise (`RG-11`, `RG-23`), verrouillage pessimiste ordonné anti-deadlock (ADR-0004), allocation **FEFO** excluant les lots expirés (`RG-09`), garantie `stock >= 0` (`RG-06`), insertion dans la table d'outbox d'alertes avec déduplication (`RG-18`) et expédition asynchrone Email/SMS par `sunustock-worker`.

```mermaid
sequenceDiagram
    autonumber
    actor Seller as Vendeur
    participant PWA as Frontend Leptos (PWA)
    participant API as sunustock-api (Axum)
    participant UC as CreateSaleUseCase
    participant Domain as sunustock-domain
    participant DB as PostgreSQL (SQLx)
    participant Worker as sunustock-worker
    participant Notif as Pass. Email / SMS

    Seller->>PWA: Scanne produits, saisit remise & paiement comptant
    PWA->>API: POST /api/v1/sales (JWT, idempotency_key, lines, payment_method)
    API->>API: Vérifie JWT, rôle & affectation dépôt [RG-23]
    API->>UC: execute(actor, sale_cmd)

    UC->>DB: BEGIN TRANSACTION
    UC->>DB: SELECT id FROM sales WHERE idempotency_key = $1 [RG-21]

    alt Déjà traitée (rejeu réseau)
        DB-->>UC: Sale existante
        UC->>DB: COMMIT
        UC-->>API: Ok(Sale existante)
        API-->>PWA: 200 OK (réponse idempotente)
    else Nouvelle vente
        UC->>Domain: validate_discount_for_role(actor.role, lines) [RG-11]
        Note over UC,DB: Tri des lignes par product_id ASC (prévention deadlocks ADR-0004)

        loop Pour chaque ligne produit
            UC->>DB: SELECT * FROM stock_batches WHERE product=$1 AND warehouse=$2 AND available_qty > 0 AND (expiry_date IS NULL OR expiry_date >= CURRENT_DATE) ORDER BY expiry_date ASC, id ASC FOR UPDATE
            DB-->>UC: Lots éligibles verrouillés (FEFO)

            UC->>Domain: allocate_fefo(lots, qty_requested) [RG-06, RG-09]
            alt Stock non expiré insuffisant
                Domain-->>UC: Err(InsufficientStock)
                UC->>DB: ROLLBACK
                UC-->>API: Err(409 Conflict)
                API-->>PWA: 409 Conflict (stock insuffisant / lot expiré)
            else Allocation FEFO réussie
                Domain-->>UC: allocations[(batch_id, qty_allocated)]
                UC->>DB: UPDATE stock_batches SET available_qty -= qty_allocated (CHECK >= 0)
                UC->>DB: INSERT stock_movements (kind=Sale, dir=Out, qty_allocated) [RG-07]

                UC->>DB: SELECT SUM(available_qty) + min_threshold (AlertRule ou produit)
                DB-->>UC: new_warehouse_stock, min_threshold

                opt new_warehouse_stock <= min_threshold [RG-18]
                    UC->>DB: INSERT alert_notifications (LowStock, status=Pending, dedup_key) ON CONFLICT DO NOTHING
                end
            end
        end

        UC->>Domain: compute_totals_fcfa_vat(lines) [RG-01, RG-02]
        UC->>DB: INSERT sales & sale_lines (status=Completed, payment_method)
        UC->>DB: COMMIT
        UC-->>API: Ok(SaleReceipt)
        API-->>PWA: 201 Created (reçu vente TTC + TVA)
        PWA-->>Seller: Affiche reçu encaissé

        par Traitement asynchrone des alertes en attente
            Worker->>DB: Poll alert_notifications WHERE status = 'Pending' FOR UPDATE SKIP LOCKED
            DB-->>Worker: Alerte LowStock (produit, dépôt, solde, seuil)
            Worker->>Notif: Envoie Email et/ou SMS au Gestionnaire / Admin
            Notif-->>Worker: Accusé d'envoi (200 OK)
            Worker->>DB: UPDATE alert_notifications SET status = 'Sent', sent_at = NOW()
        end
    end
```
