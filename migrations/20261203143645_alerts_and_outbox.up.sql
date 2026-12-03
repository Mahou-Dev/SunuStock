-- Migration 8 : Alertes configurables et file Outbox persistée (RG-18, RG-19, ADR-0004)

CREATE TABLE alert_rules (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    rule_type alert_rule_type NOT NULL,
    product_id UUID REFERENCES products (id) ON DELETE CASCADE,
    category_id UUID REFERENCES categories (id) ON DELETE CASCADE,
    warehouse_id UUID REFERENCES warehouses (id) ON DELETE CASCADE,
    min_threshold NUMERIC(14, 3) CHECK (min_threshold IS NULL OR min_threshold >= 0),
    days_before_expiry SMALLINT CHECK (days_before_expiry IS NULL OR days_before_expiry > 0),
    channels notification_channel[] NOT NULL CHECK (cardinality(channels) >= 1),
    recipients TEXT[] NOT NULL CHECK (cardinality(recipients) >= 1),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Cible soit un produit, soit une catégorie, soit portée globale (jamais produit ET catégorie)
    CONSTRAINT chk_alert_rules_target_exclusive
        CHECK (NOT (product_id IS NOT NULL AND category_id IS NOT NULL)),
    CONSTRAINT chk_alert_rules_params_by_type CHECK (
        (rule_type = 'low_stock' AND min_threshold IS NOT NULL AND days_before_expiry IS NULL)
        OR (rule_type = 'expiry' AND days_before_expiry IS NOT NULL)
    )
);

CREATE INDEX idx_alert_rules_active_type
    ON alert_rules (rule_type, warehouse_id)
    WHERE is_active = TRUE;

CREATE TABLE alerts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    alert_rule_id UUID REFERENCES alert_rules (id) ON DELETE SET NULL,
    alert_type alert_rule_type NOT NULL,
    severity alert_severity NOT NULL,
    status alert_status NOT NULL DEFAULT 'open',
    product_id UUID NOT NULL REFERENCES products (id) ON DELETE RESTRICT,
    warehouse_id UUID NOT NULL REFERENCES warehouses (id) ON DELETE RESTRICT,
    batch_id UUID REFERENCES product_batches (id) ON DELETE RESTRICT,
    deduplication_key VARCHAR(200) NOT NULL,
    message TEXT NOT NULL,
    acknowledged_by UUID REFERENCES users (id) ON DELETE RESTRICT,
    acknowledged_at TIMESTAMPTZ,
    resolved_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT chk_alerts_ack_consistency
        CHECK (status <> 'acknowledged' OR (acknowledged_by IS NOT NULL AND acknowledged_at IS NOT NULL)),
    CONSTRAINT chk_alerts_resolved_consistency
        CHECK (status <> 'resolved' OR resolved_at IS NOT NULL)
);

-- Déduplication stricte tant que l'alerte est ouverte (RG-18, RG-19)
CREATE UNIQUE INDEX uq_alerts_open_dedup
    ON alerts (deduplication_key)
    WHERE status = 'open';

CREATE TABLE notification_outbox (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    alert_id UUID REFERENCES alerts (id) ON DELETE SET NULL,
    channel notification_channel NOT NULL,
    recipient VARCHAR(255) NOT NULL,
    payload JSONB NOT NULL,
    status outbox_status NOT NULL DEFAULT 'pending',
    attempts SMALLINT NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts SMALLINT NOT NULL DEFAULT 5 CHECK (max_attempts >= 1),
    next_retry_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_error TEXT,
    sent_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Index dédié au worker `sunustock-worker` (SELECT ... FOR UPDATE SKIP LOCKED — ADR-0004)
CREATE INDEX idx_notification_outbox_poll
    ON notification_outbox (next_retry_at ASC)
    WHERE status IN ('pending', 'failed');
