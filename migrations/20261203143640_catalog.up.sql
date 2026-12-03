-- Migration 3 : Catalogue — categories (famille/sous-famille) et products (RG-01..RG-05, RG-08, RG-10, RG-25)

CREATE TABLE categories (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(32) NOT NULL UNIQUE,
    name VARCHAR(120) NOT NULL CHECK (length(btrim(name)) >= 2),
    parent_id UUID REFERENCES categories (id) ON DELETE RESTRICT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at TIMESTAMPTZ,
    CONSTRAINT chk_categories_no_self_parent CHECK (parent_id IS DISTINCT FROM id)
);

CREATE INDEX idx_categories_parent
    ON categories (parent_id)
    WHERE deleted_at IS NULL;

CREATE TABLE products (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    sku VARCHAR(64) NOT NULL UNIQUE,
    barcode VARCHAR(13),
    name VARCHAR(200) NOT NULL CHECK (length(btrim(name)) >= 2),
    description TEXT,
    category_id UUID NOT NULL REFERENCES categories (id) ON DELETE RESTRICT,
    unit unit_of_measure NOT NULL,
    allow_fractional BOOLEAN NOT NULL DEFAULT FALSE,
    purchase_pack_label VARCHAR(50),
    purchase_pack_factor NUMERIC(14, 3)
        CHECK (purchase_pack_factor IS NULL OR purchase_pack_factor > 0),
    avg_purchase_price_centimes BIGINT NOT NULL DEFAULT 0
        CHECK (avg_purchase_price_centimes >= 0),
    sale_price_centimes BIGINT NOT NULL
        CHECK (sale_price_centimes >= 0),
    vat_rate_bps SMALLINT NOT NULL DEFAULT 1800
        CHECK (vat_rate_bps IN (0, 1800)),
    min_stock_threshold NUMERIC(14, 3) NOT NULL DEFAULT 0
        CHECK (min_stock_threshold >= 0),
    is_perishable BOOLEAN NOT NULL DEFAULT FALSE,
    photo_url TEXT,
    is_archived BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at TIMESTAMPTZ,
    CONSTRAINT chk_products_barcode_ean13 CHECK (barcode IS NULL OR is_valid_ean13(barcode))
);

-- Unicité du code-barres EAN-13 parmi les produits actifs (RG-03, RG-25)
CREATE UNIQUE INDEX uq_products_barcode_active
    ON products (barcode)
    WHERE barcode IS NOT NULL AND is_archived = FALSE;

-- Recherche floue rapide par nom au comptoir (US-CAT-04)
CREATE INDEX idx_products_name_trgm
    ON products USING gin (name gin_trgm_ops);

CREATE INDEX idx_products_category_active
    ON products (category_id)
    WHERE is_archived = FALSE;
