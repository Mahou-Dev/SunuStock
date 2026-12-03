-- Migration 7 : Approvisionnement et règlements fournisseurs Wave sandbox (RG-01, RG-02, RG-14, RG-15, RG-20, RG-21)

-- Table de compteurs verrouillés pour numérotation séquentielle sans trou (BC-AAAA-NNNN)
CREATE TABLE document_sequences (
    doc_type VARCHAR(16) NOT NULL,
    year SMALLINT NOT NULL CHECK (year BETWEEN 2020 AND 2999),
    last_value INTEGER NOT NULL DEFAULT 0 CHECK (last_value >= 0),
    PRIMARY KEY (doc_type, year)
);

-- Fonction atomique sans trou : le verrou ligne PostgreSQL sur UPSERT sérialise les transactions concurrentes
CREATE OR REPLACE FUNCTION next_purchase_order_number(p_year SMALLINT)
RETURNS VARCHAR(16)
LANGUAGE plpgsql
AS $$
DECLARE
    v_next INTEGER;
BEGIN
    INSERT INTO document_sequences (doc_type, year, last_value)
    VALUES ('BC', p_year, 1)
    ON CONFLICT (doc_type, year)
    DO UPDATE SET last_value = document_sequences.last_value + 1
    RETURNING last_value INTO v_next;

    RETURN format('BC-%s-%s', p_year, lpad(v_next::TEXT, 4, '0'));
END;
$$;

CREATE TABLE purchase_orders (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    order_number VARCHAR(16) NOT NULL UNIQUE
        CHECK (order_number ~ '^BC-[0-9]{4}-[0-9]{4,}$'),
    supplier_id UUID NOT NULL REFERENCES suppliers (id) ON DELETE RESTRICT,
    warehouse_id UUID NOT NULL REFERENCES warehouses (id) ON DELETE RESTRICT,
    status purchase_order_status NOT NULL DEFAULT 'draft',
    subtotal_centimes BIGINT NOT NULL DEFAULT 0 CHECK (subtotal_centimes >= 0),
    vat_centimes BIGINT NOT NULL DEFAULT 0 CHECK (vat_centimes >= 0),
    total_centimes BIGINT NOT NULL DEFAULT 0 CHECK (total_centimes >= 0),
    created_by UUID NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    validated_by UUID REFERENCES users (id) ON DELETE RESTRICT,
    validated_at TIMESTAMPTZ,
    received_at TIMESTAMPTZ,
    settled_at TIMESTAMPTZ,
    cancelled_at TIMESTAMPTZ,
    cancellation_reason TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT chk_purchase_orders_total_math
        CHECK (total_centimes = subtotal_centimes + vat_centimes),
    CONSTRAINT chk_purchase_orders_cancel_reason
        CHECK (status <> 'cancelled' OR (cancellation_reason IS NOT NULL AND length(btrim(cancellation_reason)) >= 5))
);

CREATE INDEX idx_purchase_orders_supplier
    ON purchase_orders (supplier_id, created_at DESC);

CREATE TABLE purchase_order_lines (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    purchase_order_id UUID NOT NULL REFERENCES purchase_orders (id) ON DELETE CASCADE,
    product_id UUID NOT NULL REFERENCES products (id) ON DELETE RESTRICT,
    ordered_quantity NUMERIC(14, 3) NOT NULL CHECK (ordered_quantity > 0),
    received_quantity NUMERIC(14, 3) NOT NULL DEFAULT 0
        CHECK (received_quantity >= 0 AND received_quantity <= ordered_quantity),
    unit_cost_centimes BIGINT NOT NULL CHECK (unit_cost_centimes >= 0),
    vat_rate_bps SMALLINT NOT NULL DEFAULT 1800 CHECK (vat_rate_bps IN (0, 1800)),
    CONSTRAINT uq_purchase_order_lines_po_product UNIQUE (purchase_order_id, product_id)
);

CREATE INDEX idx_purchase_order_lines_po
    ON purchase_order_lines (purchase_order_id);

-- Trace des bons de livraison / réceptions partielles ou totales (RG-15)
CREATE TABLE goods_receipts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    purchase_order_id UUID NOT NULL REFERENCES purchase_orders (id) ON DELETE RESTRICT,
    received_by UUID NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    delivery_note_ref VARCHAR(80),
    notes TEXT,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_goods_receipts_po
    ON goods_receipts (purchase_order_id, received_at DESC);

-- Règlements fournisseurs via Wave sandbox (RG-20, RG-21)
CREATE TABLE supplier_payments (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    purchase_order_id UUID NOT NULL REFERENCES purchase_orders (id) ON DELETE RESTRICT,
    supplier_id UUID NOT NULL REFERENCES suppliers (id) ON DELETE RESTRICT,
    amount_centimes BIGINT NOT NULL CHECK (amount_centimes > 0),
    status payment_status NOT NULL DEFAULT 'pending',
    wave_reference VARCHAR(120) UNIQUE,
    wave_checkout_url TEXT,
    idempotency_key UUID NOT NULL UNIQUE,
    dispute_reason TEXT,
    initiated_by UUID NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    initiated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    settled_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT chk_supplier_payments_dispute_reason
        CHECK (status <> 'dispute' OR (dispute_reason IS NOT NULL AND length(btrim(dispute_reason)) >= 5))
);

-- Un bon de commande ne peut être payé qu'une seule fois (RG-20)
CREATE UNIQUE INDEX uq_supplier_payments_paid_po
    ON supplier_payments (purchase_order_id)
    WHERE status = 'paid';

CREATE INDEX idx_supplier_payments_status
    ON supplier_payments (status, initiated_at DESC);

CREATE TABLE payment_status_history (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    payment_id UUID NOT NULL REFERENCES supplier_payments (id) ON DELETE CASCADE,
    from_status payment_status,
    to_status payment_status NOT NULL,
    changed_by UUID REFERENCES users (id) ON DELETE RESTRICT,
    reason TEXT,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_payment_status_history_payment
    ON payment_status_history (payment_id, changed_at ASC);
