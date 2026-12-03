-- Migration 6 : Transferts inter-dépôts — transfers et transfer_lines (RG-16)

CREATE TABLE transfers (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    reference VARCHAR(32) NOT NULL UNIQUE,
    source_warehouse_id UUID NOT NULL REFERENCES warehouses (id) ON DELETE RESTRICT,
    destination_warehouse_id UUID NOT NULL REFERENCES warehouses (id) ON DELETE RESTRICT,
    status transfer_status NOT NULL DEFAULT 'in_transit',
    requested_by UUID NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    received_by UUID REFERENCES users (id) ON DELETE RESTRICT,
    notes TEXT,
    shipped_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    received_at TIMESTAMPTZ,
    cancelled_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT chk_transfers_distinct_warehouses
        CHECK (source_warehouse_id <> destination_warehouse_id),
    CONSTRAINT chk_transfers_received_consistency
        CHECK (status <> 'received' OR (received_by IS NOT NULL AND received_at IS NOT NULL)),
    CONSTRAINT chk_transfers_cancelled_consistency
        CHECK (status <> 'cancelled' OR cancelled_at IS NOT NULL)
);

CREATE INDEX idx_transfers_status_created
    ON transfers (status, created_at DESC);

CREATE INDEX idx_transfers_warehouses
    ON transfers (source_warehouse_id, destination_warehouse_id);

CREATE TABLE transfer_lines (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    transfer_id UUID NOT NULL REFERENCES transfers (id) ON DELETE CASCADE,
    product_id UUID NOT NULL REFERENCES products (id) ON DELETE RESTRICT,
    batch_id UUID REFERENCES product_batches (id) ON DELETE RESTRICT,
    quantity NUMERIC(14, 3) NOT NULL CHECK (quantity > 0),
    CONSTRAINT uq_transfer_lines_item
        UNIQUE NULLS NOT DISTINCT (transfer_id, product_id, batch_id)
);

CREATE INDEX idx_transfer_lines_transfer
    ON transfer_lines (transfer_id);
