-- Migration 17 : Consolidation du module Alertes & Notifications (P10)
-- Références : RG-18, RG-19, RG-23, ADR-0004, arbitrages AL1-AL8 + Amendements 1-7

-- 1. Type précis des alertes émises (`low_stock`, `out_of_stock`, `expiry_j30`, `expiry_j7`, `expired`)
CREATE TYPE alert_type_kind AS ENUM (
    'low_stock',
    'out_of_stock',
    'expiry_j30',
    'expiry_j7',
    'expired'
);

ALTER TABLE alerts
    ALTER COLUMN alert_type TYPE alert_type_kind
    USING (
        CASE
            WHEN alert_type::TEXT = 'low_stock' AND deduplication_key LIKE 'out_of_stock:%' THEN 'out_of_stock'::alert_type_kind
            WHEN alert_type::TEXT = 'low_stock' THEN 'low_stock'::alert_type_kind
            WHEN alert_type::TEXT = 'expiry' AND deduplication_key LIKE 'expiry_j30:%' THEN 'expiry_j30'::alert_type_kind
            WHEN alert_type::TEXT = 'expiry' AND deduplication_key LIKE 'expired:%' THEN 'expired'::alert_type_kind
            ELSE 'expiry_j7'::alert_type_kind
        END
    );

-- 2. Déduplication stricte tant que l'alerte est ouverte OU acquittée (`AL2`)
DROP INDEX IF EXISTS uq_alerts_open_dedup;

CREATE UNIQUE INDEX uq_alerts_active_dedup
    ON alerts (deduplication_key)
    WHERE status IN ('open', 'acknowledged');

-- Index keyset et filtres pour GET /api/v1/alerts et la résolution automatique
CREATE INDEX idx_alerts_list_keyset
    ON alerts (created_at DESC, id DESC);

CREATE INDEX idx_alerts_warehouse_status_keyset
    ON alerts (warehouse_id, status, created_at DESC, id DESC);

CREATE INDEX idx_alerts_product_warehouse_active
    ON alerts (product_id, warehouse_id, alert_type)
    WHERE status IN ('open', 'acknowledged');

-- 3. Évolution de `alert_rules` : seuils configurables J-30/J-7 et destinataires par rôle/ID validé (`AL3`)
ALTER TABLE alert_rules
    DROP CONSTRAINT IF EXISTS chk_alert_rules_params_by_type,
    DROP CONSTRAINT IF EXISTS alert_rules_recipients_check;

ALTER TABLE alert_rules
    ADD COLUMN expiry_warning_days SMALLINT,
    ADD COLUMN expiry_critical_days SMALLINT,
    ADD COLUMN recipient_roles user_role[] NOT NULL DEFAULT ARRAY['admin'::user_role, 'stock_manager'::user_role],
    ADD COLUMN recipient_user_ids UUID[] NOT NULL DEFAULT '{}';

UPDATE alert_rules
SET
    expiry_warning_days = CASE
        WHEN days_before_expiry IS NOT NULL AND days_before_expiry > 7 THEN days_before_expiry
        ELSE 30
    END,
    expiry_critical_days = CASE
        WHEN days_before_expiry IS NOT NULL AND days_before_expiry < 30 THEN days_before_expiry
        ELSE 7
    END
WHERE rule_type = 'expiry';

ALTER TABLE alert_rules
    ALTER COLUMN recipients SET DEFAULT '{}';

ALTER TABLE alert_rules
    ADD CONSTRAINT chk_alert_rules_params_by_type CHECK (
        (
            rule_type = 'low_stock'
            AND min_threshold IS NOT NULL
            AND expiry_warning_days IS NULL
            AND expiry_critical_days IS NULL
        )
        OR (
            rule_type = 'expiry'
            AND min_threshold IS NULL
            AND expiry_warning_days IS NOT NULL
            AND expiry_critical_days IS NOT NULL
            AND expiry_critical_days >= 1
            AND expiry_warning_days > expiry_critical_days
            AND expiry_warning_days <= 1095
        )
    ),
    ADD CONSTRAINT chk_alert_rules_recipients_nonempty CHECK (
        cardinality(recipient_roles) >= 1 OR cardinality(recipient_user_ids) >= 1
    ),
    ADD CONSTRAINT chk_alert_rules_no_seller_role CHECK (
        NOT ('seller'::user_role = ANY(recipient_roles))
    );

-- 4. Évolution de `notification_outbox` : idempotence, lease crash-recovery, digest SMS et plafond journalier
ALTER TABLE notification_outbox
    ADD COLUMN idempotency_key VARCHAR(200),
    ADD COLUMN locked_at TIMESTAMPTZ,
    ADD COLUMN quota_exceeded BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN fallback_channel notification_channel,
    ADD COLUMN digest_alert_ids UUID[] NOT NULL DEFAULT '{}';

CREATE UNIQUE INDEX uq_notification_outbox_idempotency
    ON notification_outbox (idempotency_key)
    WHERE idempotency_key IS NOT NULL;

CREATE INDEX idx_notification_outbox_processing_lease
    ON notification_outbox (locked_at ASC)
    WHERE status = 'processing';

CREATE INDEX idx_notification_outbox_daily_quota
    ON notification_outbox (channel, recipient, sent_at DESC)
    WHERE status = 'sent';

CREATE INDEX idx_notification_outbox_list_keyset
    ON notification_outbox (created_at DESC, id DESC);

-- 5. Validation E.164 du téléphone utilisateur (`Amendement 2`)
ALTER TABLE users
    ADD CONSTRAINT chk_users_phone_e164
    CHECK (phone IS NULL OR phone ~ '^\+[1-9][0-9]{7,14}$');

-- 6. Privilèges applicatifs pour le rôle dédié `sunustock_app`
GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE alert_rules, alerts, notification_outbox, domain_events_outbox TO sunustock_app;
