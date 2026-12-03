-- Migration 1 : Extensions PostgreSQL 16, enums métier et fonction EAN-13
-- Références : docs/domain-model.md (RG-01 à RG-26), ADR-0003, ADR-0004

CREATE EXTENSION IF NOT EXISTS pgcrypto;
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE EXTENSION IF NOT EXISTS citext;

-- Rôles RBAC (RG-23, ADR-0003)
CREATE TYPE user_role AS ENUM ('admin', 'stock_manager', 'seller');

-- Typologie de dépôts (RG-26)
CREATE TYPE warehouse_type AS ENUM ('main_store', 'warehouse');

-- Unités de mesure de base (RG-05)
CREATE TYPE unit_of_measure AS ENUM ('unit', 'kg', 'g', 'm', 'l', 'box', 'pack', 'bag');

-- Types de mouvement du grand livre immuable (RG-07, RG-13, RG-17)
CREATE TYPE movement_type AS ENUM (
    'reception',
    'sale',
    'breakage',
    'theft',
    'adjustment',
    'transfer_in',
    'transfer_out',
    'customer_return'
);

-- Cycle de vie bon de commande (RG-14, RG-15)
CREATE TYPE purchase_order_status AS ENUM (
    'draft',
    'validated',
    'partially_received',
    'received',
    'settled',
    'cancelled'
);

-- Cycle de vie règlement fournisseur Wave sandbox (RG-20)
CREATE TYPE payment_status AS ENUM ('pending', 'paid', 'dispute');

-- Moyens d'encaissement comptoir comptant (RG-12)
CREATE TYPE payment_method AS ENUM ('cash', 'wave', 'orange_money', 'card');

-- Statut et origine des ventes comptoir (RG-13, RG-22)
CREATE TYPE sale_status AS ENUM ('completed', 'partially_returned', 'returned');
CREATE TYPE sale_origin AS ENUM ('online', 'offline_synced');

-- Arbitrage des conflits de synchronisation hors-ligne PWA (RG-22, ADR-0005)
CREATE TYPE conflict_status AS ENUM ('pending_arbitration', 'resolved_adjusted', 'cancelled');

-- Cycle de vie transfert inter-dépôts (RG-16)
CREATE TYPE transfer_status AS ENUM ('in_transit', 'received', 'cancelled');

-- Alertes & outbox de notifications (RG-18, RG-19, ADR-0004)
CREATE TYPE alert_rule_type AS ENUM ('low_stock', 'expiry');
CREATE TYPE alert_severity AS ENUM ('warning', 'critical');
CREATE TYPE alert_status AS ENUM ('open', 'acknowledged', 'resolved');
CREATE TYPE notification_channel AS ENUM ('email', 'sms');
CREATE TYPE outbox_status AS ENUM ('pending', 'processing', 'sent', 'failed');

-- Validation pure de la clé de contrôle EAN-13 (RG-03)
CREATE OR REPLACE FUNCTION is_valid_ean13(p_code TEXT)
RETURNS BOOLEAN
LANGUAGE plpgsql
IMMUTABLE
STRICT
AS $$
DECLARE
    v_sum INT := 0;
    v_digit INT;
    v_idx INT;
    v_expected INT;
BEGIN
    IF p_code !~ '^[0-9]{13}$' THEN
        RETURN FALSE;
    END IF;

    FOR v_idx IN 1..12 LOOP
        v_digit := CAST(substr(p_code, v_idx, 1) AS INT);
        IF (v_idx % 2) = 1 THEN
            v_sum := v_sum + v_digit;
        ELSE
            v_sum := v_sum + (v_digit * 3);
        END IF;
    END LOOP;

    v_expected := (10 - (v_sum % 10)) % 10;
    RETURN v_expected = CAST(substr(p_code, 13, 1) AS INT);
END;
$$;
