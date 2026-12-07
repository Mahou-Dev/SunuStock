-- Annulation Migration 18 : suppression des index analytiques, restauration à l'identique de `v_daily_sales` (Migration 11)
-- et suppression de `suppliers.lead_time_days` (`Amendement 10`)

DROP INDEX IF EXISTS idx_purchase_order_lines_product_po;
DROP INDEX IF EXISTS idx_stock_movements_customer_return_date;
DROP INDEX IF EXISTS idx_stock_movements_outflow_prod_wh_date;
DROP INDEX IF EXISTS idx_sales_sold_at_wh_valid;

CREATE OR REPLACE VIEW v_daily_sales AS
WITH line_agg AS (
    SELECT
        sale_id,
        SUM(quantity)::NUMERIC(14, 3) AS total_qty,
        SUM(ROUND(quantity * unit_cost_centimes))::BIGINT AS total_cogs_centimes
    FROM sale_lines
    GROUP BY sale_id
)
SELECT
    (s.sold_at AT TIME ZONE 'UTC')::DATE AS sale_date,
    s.warehouse_id,
    w.code AS warehouse_code,
    w.name AS warehouse_name,
    COUNT(s.id) AS sales_count,
    COALESCE(SUM(la.total_qty), 0)::NUMERIC(14, 3) AS total_quantity_sold,
    COALESCE(SUM(s.subtotal_centimes), 0)::BIGINT AS gross_revenue_centimes,
    COALESCE(SUM(s.discount_centimes), 0)::BIGINT AS total_discount_centimes,
    COALESCE(SUM(s.vat_centimes), 0)::BIGINT AS total_vat_centimes,
    COALESCE(SUM(s.total_centimes), 0)::BIGINT AS net_revenue_centimes,
    COALESCE(SUM(la.total_cogs_centimes), 0)::BIGINT AS cogs_centimes
FROM sales s
JOIN warehouses w ON w.id = s.warehouse_id
LEFT JOIN line_agg la ON la.sale_id = s.id
WHERE s.status <> 'returned'
GROUP BY (s.sold_at AT TIME ZONE 'UTC')::DATE, s.warehouse_id, w.code, w.name;

ALTER TABLE suppliers
    DROP COLUMN IF EXISTS lead_time_days;
