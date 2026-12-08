-- Migration 19 : Consolidation des règlements fournisseurs Wave sandbox (P13)
-- Références : RG-01, RG-14, RG-20, RG-21, ADR-0004, PY0-PY5 + Amendements 2-12

-- 1. Sous-états internes précis tout en conservant les 3 états métier canoniques
--    (`pending` = en_attente, `paid` = payé, `dispute` = litige)
CREATE TYPE payment_sub_status AS ENUM (
    'initiated',
    'succeeded',
    'failed',
    'dispute_opened',
    'resolved_supplier',
    'refunded_cancelled'
);

-- 2. Suivi de modification du numéro Mobile Money fournisseur (Amendement 4 : alerte fraude < 24 h)
--    La colonne `suppliers.wave_phone` existe depuis la Migration 4.
ALTER TABLE suppliers
    ADD COLUMN wave_phone_changed_at TIMESTAMPTZ;

-- 3. Évolution de `supplier_payments` : sous-états, bénéficiaire figé, motifs, verrou optimiste,
--    bail de tentative passerelle (Amendement 7) et idempotence scopée par BC (Amendement 11)
ALTER TABLE supplier_payments
    ADD COLUMN sub_status payment_sub_status,
    ADD COLUMN recipient_phone VARCHAR(20),
    ADD COLUMN failure_reason TEXT,
    ADD COLUMN resolution_reason TEXT,
    ADD COLUMN version BIGINT NOT NULL DEFAULT 1 CHECK (version >= 1),
    ADD COLUMN gateway_attempt_locked_until TIMESTAMPTZ;

-- Backfill déterministe des lignes existantes avant passage en NOT NULL
UPDATE supplier_payments sp
SET
    sub_status = CASE sp.status
        WHEN 'pending' THEN 'initiated'::payment_sub_status
        WHEN 'paid' THEN 'succeeded'::payment_sub_status
        WHEN 'dispute' THEN 'dispute_opened'::payment_sub_status
    END,
    recipient_phone = COALESCE(
        NULLIF(btrim(s.wave_phone), ''),
        NULLIF(btrim(s.phone), ''),
        '+221770000000'
    )
FROM suppliers s
WHERE s.id = sp.supplier_id;

ALTER TABLE supplier_payments
    ALTER COLUMN sub_status SET NOT NULL,
    ALTER COLUMN sub_status SET DEFAULT 'initiated',
    ALTER COLUMN recipient_phone SET NOT NULL;

ALTER TABLE supplier_payments
    DROP CONSTRAINT IF EXISTS supplier_payments_idempotency_key_key,
    ADD CONSTRAINT uq_supplier_payments_po_idempotency
        UNIQUE (purchase_order_id, idempotency_key),
    ADD CONSTRAINT chk_supplier_payments_amount_fcfa_integer
        CHECK (amount_centimes > 0 AND amount_centimes % 100 = 0),
    ADD CONSTRAINT chk_supplier_payments_recipient_phone
        CHECK (length(btrim(recipient_phone)) >= 6),
    ADD CONSTRAINT chk_supplier_payments_status_sub_status
        CHECK (
            (status = 'pending' AND sub_status IN ('initiated', 'failed'))
            OR (status = 'paid' AND sub_status IN ('succeeded', 'resolved_supplier'))
            OR (status = 'dispute' AND sub_status IN ('dispute_opened', 'refunded_cancelled'))
        ),
    ADD CONSTRAINT chk_supplier_payments_resolution_reason
        CHECK (
            sub_status NOT IN ('resolved_supplier', 'refunded_cancelled')
            OR (resolution_reason IS NOT NULL AND length(btrim(resolution_reason)) >= 5)
        );

-- Autorise plusieurs règlements partiels sur un même BC (somme plafonnée à total_centimes par la logique métier)
DROP INDEX IF EXISTS uq_supplier_payments_paid_po;

CREATE INDEX idx_supplier_payments_po_status
    ON supplier_payments (purchase_order_id, status, sub_status, initiated_at DESC);

CREATE INDEX idx_supplier_payments_pending_reconcile
    ON supplier_payments (initiated_at ASC)
    WHERE status = 'pending' AND sub_status = 'initiated';

-- 4. Enrichissement de `payment_status_history` (sous-états + métadonnées structurées)
ALTER TABLE payment_status_history
    ADD COLUMN from_sub_status payment_sub_status,
    ADD COLUMN to_sub_status payment_sub_status,
    ADD COLUMN metadata JSONB;

UPDATE payment_status_history
SET
    from_sub_status = CASE from_status
        WHEN 'pending' THEN 'initiated'::payment_sub_status
        WHEN 'paid' THEN 'succeeded'::payment_sub_status
        WHEN 'dispute' THEN 'dispute_opened'::payment_sub_status
        ELSE NULL
    END,
    to_sub_status = CASE to_status
        WHEN 'pending' THEN 'initiated'::payment_sub_status
        WHEN 'paid' THEN 'succeeded'::payment_sub_status
        WHEN 'dispute' THEN 'dispute_opened'::payment_sub_status
    END;

ALTER TABLE payment_status_history
    ALTER COLUMN to_sub_status SET NOT NULL;

DROP INDEX IF EXISTS idx_payment_status_history_payment;

CREATE INDEX idx_payment_status_history_payment
    ON payment_status_history (payment_id, changed_at ASC, id ASC);

-- 5. Journal d'idempotence des webhooks Wave traités (anti-rejeu persistant)
CREATE TABLE wave_webhook_events (
    event_id VARCHAR(128) PRIMARY KEY,
    payment_id UUID REFERENCES supplier_payments (id) ON DELETE RESTRICT,
    event_type VARCHAR(64) NOT NULL,
    payload_sha256 CHAR(64) NOT NULL CHECK (payload_sha256 ~ '^[0-9a-f]{64}$'),
    signature_timestamp BIGINT NOT NULL,
    processed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_wave_webhook_events_payment
    ON wave_webhook_events (payment_id, processed_at DESC);

-- 6. Privilèges applicatifs pour le rôle dédié `sunustock_app`
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'sunustock_app') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE wave_webhook_events TO sunustock_app;
    END IF;
END
$$;
