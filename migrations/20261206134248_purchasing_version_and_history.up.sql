-- Migration 13 : Verrouillage optimiste des bons de commande, historique de statuts et dépôt de réception (P7, RG-14, RG-15, RG-24)

-- 1. Colonne de verrouillage optimiste sur purchase_orders (version >= 1)
ALTER TABLE purchase_orders
    ADD COLUMN version BIGINT NOT NULL DEFAULT 1 CHECK (version >= 1);

-- Index keyset pour GET /api/v1/purchase-orders (filtres status + pagination created_at DESC, id DESC)
CREATE INDEX idx_purchase_orders_created_keyset
    ON purchase_orders (created_at DESC, id DESC);

CREATE INDEX idx_purchase_orders_status_created_keyset
    ON purchase_orders (status, created_at DESC, id DESC);

-- 2. Historique chronologique immuable des transitions d'état des bons de commande
CREATE TABLE purchase_order_status_history (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    purchase_order_id UUID NOT NULL REFERENCES purchase_orders (id) ON DELETE CASCADE,
    from_status purchase_order_status,
    to_status purchase_order_status NOT NULL,
    changed_by UUID REFERENCES users (id) ON DELETE RESTRICT,
    reason TEXT,
    metadata JSONB,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_po_status_history_po
    ON purchase_order_status_history (purchase_order_id, changed_at ASC, id ASC);

-- Rattrapage d'une entrée initiale pour les bons déjà présents (ex. seed de démo)
INSERT INTO purchase_order_status_history (
    purchase_order_id, from_status, to_status, changed_by, reason, changed_at
)
SELECT
    po.id,
    NULL,
    po.status,
    po.created_by,
    'État initial migré',
    po.created_at
FROM purchase_orders po
WHERE NOT EXISTS (
    SELECT 1 FROM purchase_order_status_history h WHERE h.purchase_order_id = po.id
);

-- 3. Dépôt de réception sur goods_receipts (ajout nullable -> backfill -> NOT NULL, amendement P2)
ALTER TABLE goods_receipts
    ADD COLUMN warehouse_id UUID REFERENCES warehouses (id) ON DELETE RESTRICT;

UPDATE goods_receipts AS gr
SET warehouse_id = po.warehouse_id
FROM purchase_orders AS po
WHERE gr.purchase_order_id = po.id
  AND gr.warehouse_id IS NULL;

ALTER TABLE goods_receipts
    ALTER COLUMN warehouse_id SET NOT NULL;

CREATE INDEX idx_goods_receipts_warehouse
    ON goods_receipts (warehouse_id, received_at DESC);
