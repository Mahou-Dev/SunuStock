-- Annulation Migration 10 : Triggers de protection

DROP TRIGGER IF EXISTS trg_purchase_orders_assign_number ON purchase_orders;
DROP FUNCTION IF EXISTS assign_purchase_order_number();

DROP TRIGGER IF EXISTS trg_categories_hierarchy ON categories;
DROP FUNCTION IF EXISTS validate_category_hierarchy();

DROP TRIGGER IF EXISTS trg_stock_levels_batch_integrity ON stock_levels;
DROP FUNCTION IF EXISTS validate_stock_level_batch();

DROP TRIGGER IF EXISTS trg_product_batches_perishability ON product_batches;
DROP FUNCTION IF EXISTS validate_batch_perishability();

DROP TRIGGER IF EXISTS trg_notification_outbox_updated_at ON notification_outbox;
DROP TRIGGER IF EXISTS trg_alerts_updated_at ON alerts;
DROP TRIGGER IF EXISTS trg_alert_rules_updated_at ON alert_rules;
DROP TRIGGER IF EXISTS trg_supplier_payments_updated_at ON supplier_payments;
DROP TRIGGER IF EXISTS trg_purchase_orders_updated_at ON purchase_orders;
DROP TRIGGER IF EXISTS trg_transfers_updated_at ON transfers;
DROP TRIGGER IF EXISTS trg_offline_sync_conflicts_updated_at ON offline_sync_conflicts;
DROP TRIGGER IF EXISTS trg_stock_levels_updated_at ON stock_levels;
DROP TRIGGER IF EXISTS trg_warehouses_updated_at ON warehouses;
DROP TRIGGER IF EXISTS trg_suppliers_updated_at ON suppliers;
DROP TRIGGER IF EXISTS trg_products_updated_at ON products;
DROP TRIGGER IF EXISTS trg_categories_updated_at ON categories;
DROP TRIGGER IF EXISTS trg_users_updated_at ON users;
DROP FUNCTION IF EXISTS set_updated_at_timestamp();

DROP TRIGGER IF EXISTS trg_audit_log_immutable ON audit_log;
DROP TRIGGER IF EXISTS trg_stock_movements_immutable ON stock_movements;
DROP FUNCTION IF EXISTS prevent_immutable_table_mutation();
