-- Rollback Migration 19 : Consolidation des règlements fournisseurs Wave sandbox (P13)
-- Vérifie préalablement l'absence de paiements partiels multiples ou de clés d'idempotence
-- dupliquées avant de restaurer les contraintes uniques globales (Amendement 10).

DO $$
DECLARE
    v_duplicate_paid_pos BIGINT;
    v_duplicate_idem_keys BIGINT;
BEGIN
    SELECT COUNT(*)
    INTO v_duplicate_paid_pos
    FROM (
        SELECT purchase_order_id
        FROM supplier_payments
        WHERE status = 'paid'
        GROUP BY purchase_order_id
        HAVING COUNT(*) > 1
    ) dup_po;

    IF v_duplicate_paid_pos > 0 THEN
        RAISE EXCEPTION
            'Rollback Migration 19 impossible : % bon(s) de commande possèdent plusieurs règlements payés (paiements partiels). Consolidez avant de restaurer uq_supplier_payments_paid_po.',
            v_duplicate_paid_pos
            USING ERRCODE = 'integrity_constraint_violation';
    END IF;

    SELECT COUNT(*)
    INTO v_duplicate_idem_keys
    FROM (
        SELECT idempotency_key
        FROM supplier_payments
        GROUP BY idempotency_key
        HAVING COUNT(*) > 1
    ) dup_key;

    IF v_duplicate_idem_keys > 0 THEN
        RAISE EXCEPTION
            'Rollback Migration 19 impossible : % clé(s) d''idempotence apparaissent sur plusieurs bons de commande. Dédupliquez avant de restaurer la contrainte globale.',
            v_duplicate_idem_keys
            USING ERRCODE = 'integrity_constraint_violation';
    END IF;
END
$$;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'sunustock_app') THEN
        REVOKE ALL ON TABLE wave_webhook_events FROM sunustock_app;
    END IF;
END
$$;

DROP INDEX IF EXISTS idx_wave_webhook_events_payment;
DROP TABLE IF EXISTS wave_webhook_events;

DROP INDEX IF EXISTS idx_payment_status_history_payment;
CREATE INDEX idx_payment_status_history_payment
    ON payment_status_history (payment_id, changed_at ASC);

ALTER TABLE payment_status_history
    DROP COLUMN IF EXISTS metadata,
    DROP COLUMN IF EXISTS to_sub_status,
    DROP COLUMN IF EXISTS from_sub_status;

DROP INDEX IF EXISTS idx_supplier_payments_pending_reconcile;
DROP INDEX IF EXISTS idx_supplier_payments_po_status;

CREATE UNIQUE INDEX uq_supplier_payments_paid_po
    ON supplier_payments (purchase_order_id)
    WHERE status = 'paid';

ALTER TABLE supplier_payments
    DROP CONSTRAINT IF EXISTS chk_supplier_payments_resolution_reason,
    DROP CONSTRAINT IF EXISTS chk_supplier_payments_status_sub_status,
    DROP CONSTRAINT IF EXISTS chk_supplier_payments_recipient_phone,
    DROP CONSTRAINT IF EXISTS chk_supplier_payments_amount_fcfa_integer,
    DROP CONSTRAINT IF EXISTS uq_supplier_payments_po_idempotency,
    ADD CONSTRAINT supplier_payments_idempotency_key_key UNIQUE (idempotency_key);

ALTER TABLE supplier_payments
    DROP COLUMN IF EXISTS gateway_attempt_locked_until,
    DROP COLUMN IF EXISTS version,
    DROP COLUMN IF EXISTS resolution_reason,
    DROP COLUMN IF EXISTS failure_reason,
    DROP COLUMN IF EXISTS recipient_phone,
    DROP COLUMN IF EXISTS sub_status;

ALTER TABLE suppliers
    DROP COLUMN IF EXISTS wave_phone_changed_at;

DROP TYPE IF EXISTS payment_sub_status;
