-- Migration 11 : Index de reporting et vue des ventes journalières (US-ANA-01, US-ANA-02)

CREATE INDEX idx_stock_movements_product_date
    ON stock_movements (product_id, occurred_at DESC);

CREATE INDEX idx_stock_movements_warehouse_date
    ON stock_movements (warehouse_id, occurred_at DESC);

CREATE INDEX idx_stock_movements_type_date
    ON stock_movements (movement_type, occurred_at DESC);

CREATE INDEX idx_purchase_orders_status_date
    ON purchase_orders (status, created_at DESC);

CREATE INDEX idx_alerts_status
    ON alerts (status, created_at DESC);

-- Vue de base des ventes journalières (CA TTC, remises, TVA, volume, valorisation CUMP)
-- NB : volontairement exposée en VIEW simple pour le MVP ; évoluera vers une MATERIALIZED VIEW
-- rafraîchie périodiquement (`REFRESH MATERIALIZED VIEW CONCURRENTLY`) si le volume dépasse 500k ventes.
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
