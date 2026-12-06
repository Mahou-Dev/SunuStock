-- Revert Migration 13

DROP INDEX IF EXISTS idx_goods_receipts_warehouse;
ALTER TABLE goods_receipts DROP COLUMN IF EXISTS warehouse_id;

DROP TABLE IF EXISTS purchase_order_status_history;

DROP INDEX IF EXISTS idx_purchase_orders_status_created_keyset;
DROP INDEX IF EXISTS idx_purchase_orders_created_keyset;
ALTER TABLE purchase_orders DROP COLUMN IF EXISTS version;
