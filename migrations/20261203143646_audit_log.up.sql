-- Migration 9 : Piste d'audit immuable et chaînée SHA-256 (RG-24)

CREATE TABLE audit_log (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    seq BIGINT NOT NULL UNIQUE,
    actor_id UUID REFERENCES users (id) ON DELETE RESTRICT,
    actor_ip INET,
    action VARCHAR(80) NOT NULL CHECK (length(btrim(action)) >= 2),
    resource_type VARCHAR(64) NOT NULL CHECK (length(btrim(resource_type)) >= 2),
    resource_id UUID,
    before_state JSONB,
    after_state JSONB,
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    prev_hash CHAR(64) NOT NULL,
    current_hash CHAR(64) NOT NULL
);

CREATE INDEX idx_audit_log_occurred
    ON audit_log (occurred_at DESC);

CREATE INDEX idx_audit_log_actor
    ON audit_log (actor_id, occurred_at DESC)
    WHERE actor_id IS NOT NULL;

CREATE INDEX idx_audit_log_resource
    ON audit_log (resource_type, resource_id, occurred_at DESC);

-- Calcul canonique SHA-256 d'une entrée d'audit
CREATE OR REPLACE FUNCTION compute_audit_log_hash(
    p_prev_hash CHAR(64),
    p_seq BIGINT,
    p_actor_id UUID,
    p_actor_ip INET,
    p_action VARCHAR(80),
    p_resource_type VARCHAR(64),
    p_resource_id UUID,
    p_before_state JSONB,
    p_after_state JSONB,
    p_occurred_at TIMESTAMPTZ
)
RETURNS CHAR(64)
LANGUAGE sql
IMMUTABLE
AS $$
    SELECT encode(
        digest(
            concat_ws(
                '|',
                p_prev_hash,
                p_seq::TEXT,
                COALESCE(p_actor_id::TEXT, ''),
                COALESCE(host(p_actor_ip), ''),
                p_action,
                p_resource_type,
                COALESCE(p_resource_id::TEXT, ''),
                COALESCE(p_before_state::TEXT, ''),
                COALESCE(p_after_state::TEXT, ''),
                to_char(p_occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
            ),
            'sha256'
        ),
        'hex'
    )::CHAR(64);
$$;

-- Trigger BEFORE INSERT : verrou transactionnel garantissant une chaîne linéaire sans fork ni trou
CREATE OR REPLACE FUNCTION audit_log_chain_before_insert()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    v_last_seq BIGINT;
    v_prev_hash CHAR(64);
BEGIN
    -- Sérialise les insertions d'audit jusqu'au COMMIT/ROLLBACK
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

CREATE TRIGGER trg_audit_log_chain
    BEFORE INSERT ON audit_log
    FOR EACH ROW
    EXECUTE FUNCTION audit_log_chain_before_insert();

-- Fonction de vérification d'intégrité de l'ensemble de la chaîne audit_log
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
