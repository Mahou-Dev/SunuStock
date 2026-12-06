-- Migration 14 : Sessions d'inventaire, Transactional Outbox domaine, Idempotence,
--                Compteurs documentaires (VNT/TRF/INV), Versioning transfers et Index keyset mouvements
-- Références : RG-06, RG-07, RG-16, RG-17, RG-18, RG-19, RG-21, ADR-0004, ADR-0005

-- 1. Cycle de vie des sessions d'inventaire physique
CREATE TYPE inventory_session_status AS ENUM ('open', 'counting', 'validated', 'cancelled');

CREATE TABLE inventory_sessions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    reference VARCHAR(32) NOT NULL UNIQUE,
    warehouse_id UUID NOT NULL REFERENCES warehouses (id) ON DELETE RESTRICT,
    status inventory_session_status NOT NULL DEFAULT 'open',
    notes TEXT,
    version BIGINT NOT NULL DEFAULT 1 CHECK (version >= 1),
    opened_by UUID NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    validated_by UUID REFERENCES users (id) ON DELETE RESTRICT,
    cancelled_by UUID REFERENCES users (id) ON DELETE RESTRICT,
    cancellation_reason TEXT,
    opened_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    validated_at TIMESTAMPTZ,
    cancelled_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT chk_inventory_sessions_validated_consistency
        CHECK (status <> 'validated' OR (validated_by IS NOT NULL AND validated_at IS NOT NULL)),
    CONSTRAINT chk_inventory_sessions_cancelled_consistency
        CHECK (
            status <> 'cancelled'
            OR (
                cancelled_by IS NOT NULL
                AND cancelled_at IS NOT NULL
                AND cancellation_reason IS NOT NULL
                AND length(btrim(cancellation_reason)) >= 5
            )
        )
);

-- Au plus une session d'inventaire active par dépôt simultanément
CREATE UNIQUE INDEX uq_inventory_sessions_one_active_per_warehouse
    ON inventory_sessions (warehouse_id)
    WHERE status IN ('open', 'counting');

CREATE INDEX idx_inventory_sessions_warehouse_created
    ON inventory_sessions (warehouse_id, created_at DESC);

CREATE TRIGGER trg_inventory_sessions_updated_at
    BEFORE UPDATE ON inventory_sessions
    FOR EACH ROW
    EXECUTE FUNCTION set_updated_at_timestamp();

CREATE TABLE inventory_count_lines (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    session_id UUID NOT NULL REFERENCES inventory_sessions (id) ON DELETE CASCADE,
    product_id UUID NOT NULL REFERENCES products (id) ON DELETE RESTRICT,
    batch_id UUID REFERENCES product_batches (id) ON DELETE RESTRICT,
    theoretical_quantity NUMERIC(14, 3) NOT NULL DEFAULT 0 CHECK (theoretical_quantity >= 0),
    counted_quantity NUMERIC(14, 3) NOT NULL CHECK (counted_quantity >= 0),
    variance_quantity NUMERIC(14, 3) NOT NULL DEFAULT 0,
    unit_cost_centimes BIGINT NOT NULL DEFAULT 0 CHECK (unit_cost_centimes >= 0),
    variance_value_centimes BIGINT NOT NULL DEFAULT 0,
    reason TEXT,
    counted_by UUID NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    counted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT uq_inventory_count_lines_item
        UNIQUE NULLS NOT DISTINCT (session_id, product_id, batch_id)
);

CREATE INDEX idx_inventory_count_lines_session
    ON inventory_count_lines (session_id);

-- 2. Transactional Outbox d'événements de domaine (consommé au P10 par sunustock-worker)
CREATE TABLE domain_events_outbox (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    aggregate_type VARCHAR(64) NOT NULL CHECK (length(btrim(aggregate_type)) >= 1),
    aggregate_id UUID NOT NULL,
    event_type VARCHAR(80) NOT NULL CHECK (length(btrim(event_type)) >= 1),
    payload JSONB NOT NULL,
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    published_at TIMESTAMPTZ,
    attempts SMALLINT NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    last_error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Index partiel dédié aux consommateurs `SELECT ... FOR UPDATE SKIP LOCKED`
CREATE INDEX idx_domain_events_outbox_pending
    ON domain_events_outbox (created_at ASC, id ASC)
    WHERE published_at IS NULL;

CREATE INDEX idx_domain_events_outbox_aggregate
    ON domain_events_outbox (aggregate_type, aggregate_id, occurred_at DESC);

-- 3. Table d'idempotence générique avec expiration (ventes comptoir, sorties, sync PWA P17)
CREATE TABLE idempotency_keys (
    scope VARCHAR(64) NOT NULL CHECK (length(btrim(scope)) >= 1),
    idempotency_key VARCHAR(128) NOT NULL CHECK (length(btrim(idempotency_key)) >= 1),
    actor_id UUID NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    request_hash CHAR(64) NOT NULL CHECK (request_hash ~ '^[0-9a-f]{64}$'),
    status_code SMALLINT NOT NULL CHECK (status_code BETWEEN 100 AND 599),
    response_body JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (scope, idempotency_key)
);

CREATE INDEX idx_idempotency_keys_expires_at
    ON idempotency_keys (expires_at);

-- 4. Compteurs annuels sans trou pour VNT-AAAA-NNNN, TRF-AAAA-NNNN et INV-AAAA-NNNN
CREATE TABLE document_counters (
    doc_type VARCHAR(32) NOT NULL CHECK (doc_type IN ('sale', 'transfer', 'inventory')),
    year SMALLINT NOT NULL CHECK (year BETWEEN 2000 AND 9999),
    last_seq INTEGER NOT NULL DEFAULT 0 CHECK (last_seq >= 0),
    PRIMARY KEY (doc_type, year)
);

CREATE OR REPLACE FUNCTION next_document_number(
    p_doc_type VARCHAR(32),
    p_prefix VARCHAR(16),
    p_year SMALLINT
)
RETURNS VARCHAR(32)
LANGUAGE plpgsql
AS $$
DECLARE
    v_existing_max INTEGER := 0;
    v_seq INTEGER;
    v_pattern TEXT;
BEGIN
    -- Sérialise l'initialisation éventuelle sur la toute première séquence d'une année
    PERFORM pg_advisory_xact_lock(hashtext('doc_counter:' || p_doc_type || ':' || p_year::TEXT));

    v_pattern := '^' || p_prefix || '-' || p_year::TEXT || '-[0-9]+$';

    IF NOT EXISTS (
        SELECT 1 FROM document_counters WHERE doc_type = p_doc_type AND year = p_year
    ) THEN
        IF p_doc_type = 'sale' THEN
            SELECT COALESCE(MAX(CAST(split_part(receipt_number, '-', 3) AS INTEGER)), 0)
            INTO v_existing_max
            FROM sales
            WHERE receipt_number ~ v_pattern;
        ELSIF p_doc_type = 'transfer' THEN
            SELECT COALESCE(MAX(CAST(split_part(reference, '-', 3) AS INTEGER)), 0)
            INTO v_existing_max
            FROM transfers
            WHERE reference ~ v_pattern;
        ELSIF p_doc_type = 'inventory' THEN
            SELECT COALESCE(MAX(CAST(split_part(reference, '-', 3) AS INTEGER)), 0)
            INTO v_existing_max
            FROM inventory_sessions
            WHERE reference ~ v_pattern;
        END IF;

        INSERT INTO document_counters (doc_type, year, last_seq)
        VALUES (p_doc_type, p_year, v_existing_max + 1)
        RETURNING last_seq INTO v_seq;
    ELSE
        UPDATE document_counters
        SET last_seq = last_seq + 1
        WHERE doc_type = p_doc_type AND year = p_year
        RETURNING last_seq INTO v_seq;
    END IF;

    RETURN p_prefix || '-' || p_year::TEXT || '-' || lpad(v_seq::TEXT, 4, '0');
END;
$$;

-- 5. Versioning et traçabilité d'annulation sur transfers
ALTER TABLE transfers
    ADD COLUMN version BIGINT NOT NULL DEFAULT 1 CHECK (version >= 1),
    ADD COLUMN cancelled_by UUID REFERENCES users (id) ON DELETE RESTRICT,
    ADD COLUMN cancellation_reason TEXT;

ALTER TABLE transfers
    DROP CONSTRAINT IF EXISTS chk_transfers_cancelled_consistency;

ALTER TABLE transfers
    ADD CONSTRAINT chk_transfers_cancelled_consistency
        CHECK (
            status <> 'cancelled'
            OR (
                cancelled_at IS NOT NULL
                AND (cancellation_reason IS NULL OR length(btrim(cancellation_reason)) >= 5)
            )
        );

-- 6. Index composites avec tie-breaker `id DESC` pour pagination keyset < 150 ms sur GET /stock/movements
CREATE INDEX idx_stock_movements_occurred_id
    ON stock_movements (occurred_at DESC, id DESC);

CREATE INDEX idx_stock_movements_warehouse_occurred_id
    ON stock_movements (warehouse_id, occurred_at DESC, id DESC);

CREATE INDEX idx_stock_movements_product_occurred_id
    ON stock_movements (product_id, occurred_at DESC, id DESC);

CREATE INDEX idx_stock_movements_type_occurred_id
    ON stock_movements (movement_type, occurred_at DESC, id DESC);

CREATE INDEX idx_stock_movements_user_occurred_id
    ON stock_movements (user_id, occurred_at DESC, id DESC);
