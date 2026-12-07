-- Rollback Migration 15 : Restauration de audit_log à l'état de la migration 9/10

-- 1. Suppression des triggers TRUNCATE
DROP TRIGGER IF EXISTS trg_audit_log_no_truncate ON audit_log;
DROP TRIGGER IF EXISTS trg_stock_movements_no_truncate ON stock_movements;

-- 2. Révocation des droits sur la base courante (on ne supprime pas le rôle cluster-wide sunustock_app)
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'sunustock_app') THEN
        REVOKE ALL PRIVILEGES ON TABLE audit_log, stock_movements FROM sunustock_app;
    END IF;
END
$$;

-- 3. Restauration du trigger BEFORE INSERT et de verify_audit_log_chain() v1 (migration 9)
CREATE OR REPLACE FUNCTION audit_log_chain_before_insert()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    v_last_seq BIGINT;
    v_prev_hash CHAR(64);
BEGIN
    PERFORM pg_advisory_xact_lock(hashtext('sunustock_audit_log_chain'));

    SELECT seq, current_hash
    INTO v_last_seq, v_prev_hash
    FROM audit_log
    ORDER BY seq DESC
    LIMIT 1;

    NEW.seq := COALESCE(v_last_seq, 0) + 1;
    NEW.occurred_at := COALESCE(NEW.occurred_at, now());
    NEW.prev_hash := COALESCE(v_prev_hash, repeat('0', 64)::CHAR(64));
    NEW.current_hash := compute_audit_log_hash(
        NEW.prev_hash,
        NEW.seq,
        NEW.actor_id,
        NEW.actor_ip,
        NEW.action,
        NEW.resource_type,
        NEW.resource_id,
        NEW.before_state,
        NEW.after_state,
        NEW.occurred_at
    );

    RETURN NEW;
END;
$$;

CREATE OR REPLACE FUNCTION verify_audit_log_chain()
RETURNS BOOLEAN
LANGUAGE plpgsql
STABLE
AS $$
DECLARE
    v_rec RECORD;
    v_expected_seq BIGINT := 1;
    v_expected_prev CHAR(64) := repeat('0', 64)::CHAR(64);
    v_recomputed CHAR(64);
BEGIN
    FOR v_rec IN
        SELECT seq, actor_id, actor_ip, action, resource_type, resource_id,
               before_state, after_state, occurred_at, prev_hash, current_hash
        FROM audit_log
        ORDER BY seq ASC
    LOOP
        IF v_rec.seq <> v_expected_seq THEN
            RETURN FALSE;
        END IF;
        IF v_rec.prev_hash <> v_expected_prev THEN
            RETURN FALSE;
        END IF;

        v_recomputed := compute_audit_log_hash(
            v_rec.prev_hash,
            v_rec.seq,
            v_rec.actor_id,
            v_rec.actor_ip,
            v_rec.action,
            v_rec.resource_type,
            v_rec.resource_id,
            v_rec.before_state,
            v_rec.after_state,
            v_rec.occurred_at
        );

        IF v_rec.current_hash <> v_recomputed THEN
            RETURN FALSE;
        END IF;

        v_expected_seq := v_expected_seq + 1;
        v_expected_prev := v_rec.current_hash;
    END LOOP;

    RETURN TRUE;
END;
$$;

-- 4. Suppression des fonctions canoniques v2
DROP FUNCTION IF EXISTS compute_audit_log_hash_v2(
    CHAR(64), BIGINT, UUID, INET, TEXT, VARCHAR(64),
    VARCHAR(80), VARCHAR(64), UUID, VARCHAR(16), JSONB, JSONB, TIMESTAMPTZ
);
DROP FUNCTION IF EXISTS canonical_jsonb_text(JSONB);

-- 5. Suppression des index et colonnes ajoutées
DROP INDEX IF EXISTS idx_audit_log_correlation;
DROP INDEX IF EXISTS idx_audit_log_resource_occurred_seq;
DROP INDEX IF EXISTS idx_audit_log_actor_occurred_seq;
DROP INDEX IF EXISTS idx_audit_log_outcome_occurred_seq;
DROP INDEX IF EXISTS idx_audit_log_action_occurred_seq;
DROP INDEX IF EXISTS idx_audit_log_occurred_seq;

ALTER TABLE audit_log
    DROP COLUMN IF EXISTS hash_version,
    DROP COLUMN IF EXISTS outcome,
    DROP COLUMN IF EXISTS correlation_id,
    DROP COLUMN IF EXISTS user_agent;
