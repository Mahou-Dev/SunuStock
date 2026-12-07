-- Annulation Migration 17 : Restauration du schéma P4 d'alert_rules, alerts, notification_outbox et users

ALTER TABLE users
    DROP CONSTRAINT IF EXISTS chk_users_phone_e164;

DROP INDEX IF EXISTS idx_notification_outbox_list_keyset;
DROP INDEX IF EXISTS idx_notification_outbox_daily_quota;
DROP INDEX IF EXISTS idx_notification_outbox_processing_lease;
DROP INDEX IF EXISTS uq_notification_outbox_idempotency;

ALTER TABLE notification_outbox
    DROP COLUMN IF EXISTS digest_alert_ids,
    DROP COLUMN IF EXISTS fallback_channel,
    DROP COLUMN IF EXISTS quota_exceeded,
    DROP COLUMN IF EXISTS locked_at,
    DROP COLUMN IF EXISTS idempotency_key;

ALTER TABLE alert_rules
    DROP CONSTRAINT IF EXISTS chk_alert_rules_no_seller_role,
    DROP CONSTRAINT IF EXISTS chk_alert_rules_recipients_nonempty,
    DROP CONSTRAINT IF EXISTS chk_alert_rules_params_by_type;

UPDATE alert_rules
SET days_before_expiry = COALESCE(expiry_critical_days, 7)
WHERE rule_type = 'expiry' AND days_before_expiry IS NULL;

UPDATE alert_rules
SET recipients = ARRAY['admin@sunustock.sn']
WHERE cardinality(recipients) = 0;

ALTER TABLE alert_rules
    DROP COLUMN IF EXISTS recipient_user_ids,
    DROP COLUMN IF EXISTS recipient_roles,
    DROP COLUMN IF EXISTS expiry_critical_days,
    DROP COLUMN IF EXISTS expiry_warning_days,
    ALTER COLUMN recipients DROP DEFAULT;

ALTER TABLE alert_rules
    ADD CONSTRAINT alert_rules_recipients_check CHECK (cardinality(recipients) >= 1),
    ADD CONSTRAINT chk_alert_rules_params_by_type CHECK (
        (rule_type = 'low_stock' AND min_threshold IS NOT NULL AND days_before_expiry IS NULL)
        OR (rule_type = 'expiry' AND days_before_expiry IS NOT NULL)
    );

DROP INDEX IF EXISTS idx_alerts_product_warehouse_active;
DROP INDEX IF EXISTS idx_alerts_warehouse_status_keyset;
DROP INDEX IF EXISTS idx_alerts_list_keyset;
DROP INDEX IF EXISTS uq_alerts_active_dedup;

CREATE UNIQUE INDEX uq_alerts_open_dedup
    ON alerts (deduplication_key)
    WHERE status = 'open';

ALTER TABLE alerts
    ALTER COLUMN alert_type TYPE alert_rule_type
    USING (
        CASE
            WHEN alert_type::TEXT IN ('low_stock', 'out_of_stock') THEN 'low_stock'::alert_rule_type
            ELSE 'expiry'::alert_rule_type
        END
    );

DROP TYPE IF EXISTS alert_type_kind;
