-- Migration 5 : Stock (product_batches, stock_levels, stock_movements) et ventes (sales, sale_lines, offline_sync_conflicts)
-- Références : RG-01, RG-02, RG-05..RG-13, RG-17, RG-21, RG-22, ADR-0004, ADR-0005

CREATE TABLE product_batches (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    product_id UUID NOT NULL REFERENCES products (id) ON DELETE RESTRICT,
    batch_number VARCHAR(64) NOT NULL CHECK (length(btrim(batch_number)) >= 1),
    expiry_date DATE,
    received_quantity NUMERIC(14, 3) NOT NULL CHECK (received_quantity > 0),
    unit_cost_centimes BIGINT NOT NULL DEFAULT 0 CHECK (unit_cost_centimes >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT uq_product_batches_product_number UNIQUE (product_id, batch_number)
);

-- Accélère le scan quotidien des péremptions J-30 / J-7 et le tri FEFO (RG-09, RG-19)
CREATE INDEX idx_product_batches_expiry
    ON product_batches (expiry_date, product_id)
    WHERE expiry_date IS NOT NULL;

CREATE TABLE stock_levels (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    product_id UUID NOT NULL REFERENCES products (id) ON DELETE RESTRICT,
    warehouse_id UUID NOT NULL REFERENCES warehouses (id) ON DELETE RESTRICT,
    batch_id UUID REFERENCES product_batches (id) ON DELETE RESTRICT,
    quantity NUMERIC(14, 3) NOT NULL DEFAULT 0 CHECK (quantity >= 0),
    version BIGINT NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- PG 16 : NULLS NOT DISTINCT garantit l'unicité même quand batch_id IS NULL (produits non périssables)
    CONSTRAINT uq_stock_levels_product_warehouse_batch
        UNIQUE NULLS NOT DISTINCT (product_id, warehouse_id, batch_id)
);

-- Accélère l'allocation FEFO sous SELECT ... FOR UPDATE (RG-09, ADR-0004)
CREATE INDEX idx_stock_levels_active_fefo
    ON stock_levels (product_id, warehouse_id, batch_id)
    WHERE quantity > 0;

-- Grand livre immuable des mouvements de stock (RG-07, RG-17)
CREATE TABLE stock_movements (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    movement_type movement_type NOT NULL,
    quantity NUMERIC(14, 3) NOT NULL,
    unit_cost_centimes BIGINT NOT NULL DEFAULT 0 CHECK (unit_cost_centimes >= 0),
    unit_price_centimes BIGINT CHECK (unit_price_centimes IS NULL OR unit_price_centimes >= 0),
    balance_after NUMERIC(14, 3) NOT NULL CHECK (balance_after >= 0),
    product_id UUID NOT NULL REFERENCES products (id) ON DELETE RESTRICT,
    warehouse_id UUID NOT NULL REFERENCES warehouses (id) ON DELETE RESTRICT,
    batch_id UUID REFERENCES product_batches (id) ON DELETE RESTRICT,
    reason TEXT,
    reference_type VARCHAR(40),
    reference_id UUID,
    user_id UUID NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT chk_stock_movements_signed_qty CHECK (
        (movement_type IN ('reception', 'transfer_in', 'customer_return') AND quantity > 0)
        OR (movement_type IN ('sale', 'breakage', 'theft', 'transfer_out') AND quantity < 0)
        OR (movement_type = 'adjustment' AND quantity <> 0)
    ),
    CONSTRAINT chk_stock_movements_mandatory_reason CHECK (
        movement_type NOT IN ('breakage', 'theft', 'adjustment', 'customer_return')
        OR (reason IS NOT NULL AND length(btrim(reason)) >= 5)
    )
);

CREATE INDEX idx_stock_movements_reference
    ON stock_movements (reference_type, reference_id)
    WHERE reference_id IS NOT NULL;

-- Ventes comptoir au comptant (RG-01, RG-02, RG-11, RG-12, RG-13, RG-21)
CREATE TABLE sales (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    receipt_number VARCHAR(32) NOT NULL UNIQUE,
    warehouse_id UUID NOT NULL REFERENCES warehouses (id) ON DELETE RESTRICT,
    seller_id UUID NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    payment_method payment_method NOT NULL,
    status sale_status NOT NULL DEFAULT 'completed',
    subtotal_centimes BIGINT NOT NULL CHECK (subtotal_centimes >= 0),
    discount_centimes BIGINT NOT NULL DEFAULT 0 CHECK (discount_centimes >= 0),
    vat_centimes BIGINT NOT NULL DEFAULT 0 CHECK (vat_centimes >= 0),
    total_centimes BIGINT NOT NULL CHECK (total_centimes >= 0),
    idempotency_key UUID NOT NULL UNIQUE,
    origin sale_origin NOT NULL DEFAULT 'online',
    sold_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    synced_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT chk_sales_discount_not_exceeding_subtotal CHECK (discount_centimes <= subtotal_centimes)
);

CREATE INDEX idx_sales_warehouse_sold_at
    ON sales (warehouse_id, sold_at DESC);

CREATE INDEX idx_sales_seller_sold_at
    ON sales (seller_id, sold_at DESC);

CREATE TABLE sale_lines (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    sale_id UUID NOT NULL REFERENCES sales (id) ON DELETE CASCADE,
    product_id UUID NOT NULL REFERENCES products (id) ON DELETE RESTRICT,
    quantity NUMERIC(14, 3) NOT NULL CHECK (quantity > 0),
    unit_price_centimes BIGINT NOT NULL CHECK (unit_price_centimes >= 0),
    unit_cost_centimes BIGINT NOT NULL DEFAULT 0 CHECK (unit_cost_centimes >= 0),
    vat_rate_bps SMALLINT NOT NULL DEFAULT 1800 CHECK (vat_rate_bps IN (0, 1800)),
    discount_bps SMALLINT NOT NULL DEFAULT 0 CHECK (discount_bps BETWEEN 0 AND 10000),
    line_total_centimes BIGINT NOT NULL CHECK (line_total_centimes >= 0)
);

CREATE INDEX idx_sale_lines_sale ON sale_lines (sale_id);
CREATE INDEX idx_sale_lines_product ON sale_lines (product_id);

-- Conflits de synchronisation hors-ligne PWA (RG-22, ADR-0005)
CREATE TABLE offline_sync_conflicts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    client_sale_id UUID NOT NULL,
    idempotency_key UUID NOT NULL UNIQUE,
    warehouse_id UUID NOT NULL REFERENCES warehouses (id) ON DELETE RESTRICT,
    seller_id UUID NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    payload JSONB NOT NULL,
    conflict_reason TEXT NOT NULL CHECK (length(btrim(conflict_reason)) >= 5),
    status conflict_status NOT NULL DEFAULT 'pending_arbitration',
    resolved_by UUID REFERENCES users (id) ON DELETE RESTRICT,
    resolution_note TEXT,
    resolved_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_offline_sync_conflicts_pending
    ON offline_sync_conflicts (warehouse_id, created_at DESC)
    WHERE status = 'pending_arbitration';
