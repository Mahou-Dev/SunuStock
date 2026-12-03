-- Annulation Migration 11 : Vue et index de reporting

DROP VIEW IF EXISTS v_daily_sales;

DROP INDEX IF EXISTS idx_alerts_status;
DROP INDEX IF EXISTS idx_purchase_orders_status_date;
DROP INDEX IF EXISTS idx_stock_movements_type_date;
DROP INDEX IF EXISTS idx_stock_movements_warehouse_date;
DROP INDEX IF EXISTS idx_stock_movements_product_date;
