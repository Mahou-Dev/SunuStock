-- Migration 18 : Délai de livraison fournisseur (`lead_time_days`), vue `v_daily_sales` en `Africa/Dakar`
--                et index analytiques ciblés (`P11`)
-- Références : docs/user-stories.md (EP-05), RG-02, RG-10, RG-13, AN1, AN3, Amendements 1, 8, 10

-- 1. Délai de livraison contractuel fournisseur (AN1 / Amendement 1)
ALTER TABLE suppliers
    ADD COLUMN lead_time_days SMALLINT NOT NULL DEFAULT 7
    CONSTRAINT chk_suppliers_lead_time_days CHECK (lead_time_days BETWEEN 0 AND 365);

-- 2. Alignement de `v_daily_sales` sur le fuseau civil sénégalais (`Africa/Dakar`)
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
    (s.sold_at AT TIME ZONE 'Africa/Dakar')::DATE AS sale_date,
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
GROUP BY (s.sold_at AT TIME ZONE 'Africa/Dakar')::DATE, s.warehouse_id, w.code, w.name;

-- 3. Index analytiques ciblés (sans colonne `INCLUDE` lourde sur `sales`/`stock_levels`)
-- Accélère les requêtes temporelles globales sur les ventes non annulées (`sales`, `top-products`, `margin`, `trends`, `summary`)
CREATE INDEX idx_sales_sold_at_wh_valid
    ON sales (sold_at DESC, warehouse_id)
    WHERE status <> 'returned';

-- Accélère la détection des produits dormants (`MAX(occurred_at)` sur sorties négatives par produit × dépôt)
CREATE INDEX idx_stock_movements_outflow_prod_wh_date
    ON stock_movements (product_id, warehouse_id, occurred_at DESC)
    WHERE quantity < 0;

-- Accélère la déduction des retours client à leur date `occurred_at` (`Amendement 4`) sans pénaliser les ventes
CREATE INDEX idx_stock_movements_customer_return_date
    ON stock_movements (occurred_at DESC, warehouse_id, product_id)
    WHERE movement_type = 'customer_return';

-- Accélère le calcul `SUM(ordered - received)` et le dernier fournisseur par produit (`reorder-forecast`)
CREATE INDEX idx_purchase_order_lines_product_po
    ON purchase_order_lines (product_id, purchase_order_id);
