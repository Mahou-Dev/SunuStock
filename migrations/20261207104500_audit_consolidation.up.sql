-- Migration 15 : Consolidation de la piste d'audit (chaînage JSON canonique v2,
-- user_agent, correlation_id, outcome, protection TRUNCATE, rôle applicatif append-only,
-- et index keyset de consultation/export).
-- Références : RG-24, ADR-0004

-- 1. Enrichissement non destructif de `audit_log` (sans jamais déclencher d'UPDATE)
--    Les éventuelles lignes préexistantes reçoivent hash_version = 1 en métadonnées,
--    puis la valeur par défaut passe à 2 pour toute nouvelle écriture canonique.
ALTER TABLE audit_log
    ADD COLUMN user_agent TEXT,
    ADD COLUMN correlation_id VARCHAR(64),
    ADD COLUMN outcome VARCHAR(16) NOT NULL DEFAULT 'success'
        CHECK (outcome IN ('success', 'failure')),
    ADD COLUMN hash_version SMALLINT NOT NULL DEFAULT 1
        CHECK (hash_version IN (1, 2));

ALTER TABLE audit_log
    ALTER COLUMN hash_version SET DEFAULT 2;

-- 2. Index composites orientés curseur keyset `(occurred_at DESC, seq DESC)` et filtres `/api/v1/audit`
CREATE INDEX idx_audit_log_occurred_seq
    ON audit_log (occurred_at DESC, seq DESC);

CREATE INDEX idx_audit_log_action_occurred_seq
    ON audit_log (action, occurred_at DESC, seq DESC);

CREATE INDEX idx_audit_log_outcome_occurred_seq
    ON audit_log (outcome, occurred_at DESC, seq DESC);

CREATE INDEX idx_audit_log_actor_occurred_seq
    ON audit_log (actor_id, occurred_at DESC, seq DESC)
    WHERE actor_id IS NOT NULL;

CREATE INDEX idx_audit_log_resource_occurred_seq
    ON audit_log (resource_type, resource_id, occurred_at DESC, seq DESC);

CREATE INDEX idx_audit_log_correlation
    ON audit_log (correlation_id)
    WHERE correlation_id IS NOT NULL;

-- 3. Sérialisation JSON canonique déterministe :
--    - Clés d'objets triées lexicographiquement en UTF-8 binaire (COLLATE "C", identique au BTreeMap Rust)
--    - Zéro espace superflu après ':' et ','
--    - Échappement minimal RFC 8259 identique à serde_json
CREATE OR REPLACE FUNCTION canonical_jsonb_text(p_val JSONB)
RETURNS TEXT
LANGUAGE plpgsql
IMMUTABLE
AS $$
DECLARE
    v_type TEXT;
    v_res TEXT;
BEGIN
    IF p_val IS NULL THEN
        RETURN 'null';
    END IF;

    v_type := jsonb_typeof(p_val);

    IF v_type = 'object' THEN
        SELECT '{' || COALESCE(
            string_agg(
                to_jsonb(k)::TEXT || ':' || canonical_jsonb_text(val),
                ',' ORDER BY k COLLATE "C"
            ),
            ''
        ) || '}'
        INTO v_res
        FROM jsonb_each(p_val) AS t(k, val);
        RETURN v_res;
    ELSIF v_type = 'array' THEN
        SELECT '[' || COALESCE(
            string_agg(
                canonical_jsonb_text(elem),
                ',' ORDER BY ord
            ),
            ''
        ) || ']'
        INTO v_res
        FROM jsonb_array_elements(p_val) WITH ORDINALITY AS t(elem, ord);
        RETURN v_res;
    ELSE
        -- 'string', 'number', 'boolean', 'null'
        RETURN p_val::TEXT;
    END IF;
END;
$$;

-- 4. Hash SHA-256 canonique v2 :
--    SHA-256(prev_hash || canonical_json_utf8)
--    Ordre des 12 clés garanti en UTF-8 (COLLATE "C") :
--    action, actor_id, actor_ip, after_state, before_state, correlation_id,
--    occurred_at, outcome, resource_id, resource_type, seq, user_agent
CREATE OR REPLACE FUNCTION compute_audit_log_hash_v2(
    p_prev_hash CHAR(64),
    p_seq BIGINT,
    p_actor_id UUID,
    p_actor_ip INET,
    p_user_agent TEXT,
    p_correlation_id VARCHAR(64),
    p_action VARCHAR(80),
    p_resource_type VARCHAR(64),
    p_resource_id UUID,
    p_outcome VARCHAR(16),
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
            p_prev_hash
            || '{'
            || '"action":' || to_jsonb(p_action::TEXT)::TEXT
            || ',"actor_id":' || CASE WHEN p_actor_id IS NULL THEN 'null' ELSE to_jsonb(p_actor_id::TEXT)::TEXT END
            || ',"actor_ip":' || CASE WHEN p_actor_ip IS NULL THEN 'null' ELSE to_jsonb(host(p_actor_ip))::TEXT END
            || ',"after_state":' || canonical_jsonb_text(p_after_state)
            || ',"before_state":' || canonical_jsonb_text(p_before_state)
            || ',"correlation_id":' || CASE WHEN p_correlation_id IS NULL THEN 'null' ELSE to_jsonb(p_correlation_id::TEXT)::TEXT END
            || ',"occurred_at":' || to_jsonb(to_char(p_occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"'))::TEXT
            || ',"outcome":' || to_jsonb(p_outcome::TEXT)::TEXT
            || ',"resource_id":' || CASE WHEN p_resource_id IS NULL THEN 'null' ELSE to_jsonb(p_resource_id::TEXT)::TEXT END
            || ',"resource_type":' || to_jsonb(p_resource_type::TEXT)::TEXT
            || ',"seq":' || p_seq::TEXT
            || ',"user_agent":' || CASE WHEN p_user_agent IS NULL THEN 'null' ELSE to_jsonb(p_user_agent)::TEXT END
            || '}',
            'sha256'
        ),
        'hex'
    )::CHAR(64);
$$;

-- 5. Mise à jour du trigger BEFORE INSERT pour chaîner en v2 sous verrou consultatif transactionnel
CREATE OR REPLACE FUNCTION audit_log_chain_before_insert()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    v_last_seq BIGINT;
    v_prev_hash CHAR(64);
BEGIN
    -- Sérialise les insertions d'audit jusqu'au COMMIT/ROLLBACK (ADR-0004 : toujours en fin de TX)
    PERFORM pg_advisory_xact_lock(hashtext('sunustock_audit_log_chain'));

    SELECT seq, current_hash
    INTO v_last_seq, v_prev_hash
    FROM audit_log
    ORDER BY seq DESC
    LIMIT 1;

    NEW.seq := COALESCE(v_last_seq, 0) + 1;
    NEW.occurred_at := COALESCE(NEW.occurred_at, now());
    NEW.outcome := COALESCE(NEW.outcome, 'success');
    NEW.hash_version := 2;
    NEW.prev_hash := COALESCE(v_prev_hash, repeat('0', 64)::CHAR(64));
    NEW.current_hash := compute_audit_log_hash_v2(
        NEW.prev_hash,
        NEW.seq,
        NEW.actor_id,
        NEW.actor_ip,
        NEW.user_agent,
        NEW.correlation_id,
        NEW.action,
        NEW.resource_type,
        NEW.resource_id,
        NEW.outcome,
        NEW.before_state,
        NEW.after_state,
        NEW.occurred_at
    );

    RETURN NEW;
END;
$$;

-- 6. Mise à jour de verify_audit_log_chain() (supporte v1 historique et v2 canonique)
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
        SELECT seq, actor_id, actor_ip, user_agent, correlation_id, action,
               resource_type, resource_id, outcome, before_state, after_state,
               occurred_at, prev_hash, current_hash, hash_version
        FROM audit_log
        ORDER BY seq ASC
    LOOP
        IF v_rec.seq <> v_expected_seq THEN
            RETURN FALSE;
        END IF;
        IF v_rec.prev_hash <> v_expected_prev THEN
            RETURN FALSE;
        END IF;

        IF v_rec.hash_version = 1 THEN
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
        ELSE
            v_recomputed := compute_audit_log_hash_v2(
                v_rec.prev_hash,
                v_rec.seq,
                v_rec.actor_id,
                v_rec.actor_ip,
                v_rec.user_agent,
                v_rec.correlation_id,
                v_rec.action,
                v_rec.resource_type,
                v_rec.resource_id,
                v_rec.outcome,
                v_rec.before_state,
                v_rec.after_state,
                v_rec.occurred_at
            );
        END IF;

        IF v_rec.current_hash <> v_recomputed THEN
            RETURN FALSE;
        END IF;

        v_expected_seq := v_expected_seq + 1;
        v_expected_prev := v_rec.current_hash;
    END LOOP;

    RETURN TRUE;
END;
$$;

-- 7. Protection anti-TRUNCATE par trigger FOR EACH STATEMENT sur audit_log et stock_movements
CREATE TRIGGER trg_audit_log_no_truncate
    BEFORE TRUNCATE ON audit_log
    FOR EACH STATEMENT
    EXECUTE FUNCTION prevent_immutable_table_mutation();

CREATE TRIGGER trg_stock_movements_no_truncate
    BEFORE TRUNCATE ON stock_movements
    FOR EACH STATEMENT
    EXECUTE FUNCTION prevent_immutable_table_mutation();

-- 8. Rôle applicatif dédié non-privilégié `sunustock_app` (moindre privilège append-only)
--    La gestion de duplicate_object / unique_violation garantit l'idempotence sous tests parallèles.
DO $$
BEGIN
    CREATE ROLE sunustock_app NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT;
EXCEPTION
    WHEN duplicate_object OR unique_violation THEN
        NULL;
END
$$;

GRANT USAGE ON SCHEMA public TO sunustock_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO sunustock_app;
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO sunustock_app;
GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA public TO sunustock_app;

-- Révocation explicite des privilèges destructifs sur les journaux immuables
REVOKE UPDATE, DELETE, TRUNCATE ON TABLE audit_log FROM sunustock_app, PUBLIC;
GRANT SELECT, INSERT ON TABLE audit_log TO sunustock_app;

REVOKE UPDATE, DELETE, TRUNCATE ON TABLE stock_movements FROM sunustock_app, PUBLIC;
GRANT SELECT, INSERT ON TABLE stock_movements TO sunustock_app;
