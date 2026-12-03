-- Annulation Migration 9 : Audit Log

DROP FUNCTION IF EXISTS verify_audit_log_chain();
DROP TRIGGER IF EXISTS trg_audit_log_chain ON audit_log;
DROP FUNCTION IF EXISTS audit_log_chain_before_insert();
DROP FUNCTION IF EXISTS compute_audit_log_hash(CHAR(64), BIGINT, UUID, INET, VARCHAR(80), VARCHAR(64), UUID, JSONB, JSONB, TIMESTAMPTZ);
DROP TABLE IF EXISTS audit_log;
