-- Annulation Migration 1 : fonction EAN-13, enums et extensions

DROP FUNCTION IF EXISTS is_valid_ean13(TEXT);

DROP TYPE IF EXISTS outbox_status;
DROP TYPE IF EXISTS notification_channel;
DROP TYPE IF EXISTS alert_status;
DROP TYPE IF EXISTS alert_severity;
DROP TYPE IF EXISTS alert_rule_type;
DROP TYPE IF EXISTS transfer_status;
DROP TYPE IF EXISTS conflict_status;
DROP TYPE IF EXISTS sale_origin;
DROP TYPE IF EXISTS sale_status;
DROP TYPE IF EXISTS payment_method;
DROP TYPE IF EXISTS payment_status;
DROP TYPE IF EXISTS purchase_order_status;
DROP TYPE IF EXISTS movement_type;
DROP TYPE IF EXISTS unit_of_measure;
DROP TYPE IF EXISTS warehouse_type;
DROP TYPE IF EXISTS user_role;

DROP EXTENSION IF EXISTS citext;
DROP EXTENSION IF EXISTS pg_trgm;
DROP EXTENSION IF EXISTS pgcrypto;
