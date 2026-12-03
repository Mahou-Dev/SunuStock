-- Migration 4 : Tiers et lieux — suppliers, warehouses et affectations user_warehouses (RG-23, RG-25, RG-26)

CREATE TABLE suppliers (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(32) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL CHECK (length(btrim(name)) >= 2),
    contact_name VARCHAR(120),
    phone VARCHAR(20) NOT NULL,
    email CITEXT,
    address TEXT,
    wave_phone VARCHAR(20),
    payment_terms_days SMALLINT NOT NULL DEFAULT 0 CHECK (payment_terms_days >= 0),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at TIMESTAMPTZ
);

CREATE INDEX idx_suppliers_name_trgm
    ON suppliers USING gin (name gin_trgm_ops);

CREATE TABLE warehouses (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(32) NOT NULL UNIQUE,
    name VARCHAR(140) NOT NULL CHECK (length(btrim(name)) >= 2),
    warehouse_type warehouse_type NOT NULL,
    address TEXT,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at TIMESTAMPTZ
);

CREATE INDEX idx_warehouses_active
    ON warehouses (warehouse_type)
    WHERE is_active = TRUE AND deleted_at IS NULL;

-- Affectation des utilisateurs (notamment vendeurs) à leurs dépôts autorisés (RG-23)
CREATE TABLE user_warehouses (
    user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    warehouse_id UUID NOT NULL REFERENCES warehouses (id) ON DELETE RESTRICT,
    assigned_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, warehouse_id)
);

CREATE INDEX idx_user_warehouses_warehouse
    ON user_warehouses (warehouse_id);
