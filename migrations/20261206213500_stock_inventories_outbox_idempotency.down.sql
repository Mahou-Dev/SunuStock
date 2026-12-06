-- Rollback Migration 14 : Sessions d'inventaire, Outbox domaine, Idempotence, Compteurs & Index mouvements

DROP INDEX IF EXISTS idx_stock_movements_user_occurred_id;
DROP INDEX IF EXISTS idx_stock_movements_type_occurred_id;
DROP INDEX IF EXISTS idx_stock_movements_product_occurred_id;
DROP INDEX IF EXISTS idx_stock_movements_warehouse_occurred_id;
DROP INDEX IF EXISTS idx_stock_movements_occurred_id;

ALTER TABLE transfers DROP CONSTRAINT IF EXISTS chk_transfers_cancelled_consistency;
ALTER TABLE transfers
    ADD CONSTRAINT chk_transfers_cancelled_consistency
        CHECK (status <> 'cancelled' OR cancelled_at IS NOT NULL);

ALTER TABLE transfers
    DROP COLUMN IF EXISTS cancellation_reason,
    DROP COLUMN IF EXISTS cancelled_by,
    DROP COLUMN IF EXISTS version;

DROP FUNCTION IF EXISTS next_document_number(VARCHAR, VARCHAR, SMALLINT);
DROP TABLE IF EXISTS document_counters;
DROP TABLE IF EXISTS idempotency_keys;
DROP TABLE IF EXISTS domain_events_outbox;
DROP TABLE IF EXISTS inventory_count_lines;
DROP TRIGGER IF EXISTS trg_inventory_sessions_updated_at ON inventory_sessions;
DROP TABLE IF EXISTS inventory_sessions;
DROP TYPE IF EXISTS inventory_session_status;
