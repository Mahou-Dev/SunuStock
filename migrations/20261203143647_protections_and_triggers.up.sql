-- Migration 10 : Triggers de protection, immutabilité, updated_at, périssabilité et compteurs
-- Références : RG-04, RG-07, RG-08, RG-14, RG-24

-- 1. Immutabilité absolue sur stock_movements et audit_log (RG-07, RG-24)
CREATE OR REPLACE FUNCTION prevent_immutable_table_mutation()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    RAISE EXCEPTION
        'Opération % interdite sur la table immuable "%" (RG-07 / RG-24) : utilisez un mouvement ou une entrée compensatoire.',
        TG_OP,
        TG_TABLE_NAME
        USING ERRCODE = 'restrict_violation';
END;
$$;

CREATE TRIGGER trg_stock_movements_immutable
    BEFORE UPDATE OR DELETE ON stock_movements
    FOR EACH ROW
    EXECUTE FUNCTION prevent_immutable_table_mutation();

CREATE TRIGGER trg_audit_log_immutable
    BEFORE UPDATE OR DELETE ON audit_log
    FOR EACH ROW
    EXECUTE FUNCTION prevent_immutable_table_mutation();

-- 2. Mise à jour automatique de updated_at
CREATE OR REPLACE FUNCTION set_updated_at_timestamp()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    NEW.updated_at := now();
    RETURN NEW;
END;
$$;

CREATE TRIGGER trg_users_updated_at
    BEFORE UPDATE ON users FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_categories_updated_at
    BEFORE UPDATE ON categories FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_products_updated_at
    BEFORE UPDATE ON products FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_suppliers_updated_at
    BEFORE UPDATE ON suppliers FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_warehouses_updated_at
    BEFORE UPDATE ON warehouses FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_stock_levels_updated_at
    BEFORE UPDATE ON stock_levels FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_offline_sync_conflicts_updated_at
    BEFORE UPDATE ON offline_sync_conflicts FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_transfers_updated_at
    BEFORE UPDATE ON transfers FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_purchase_orders_updated_at
    BEFORE UPDATE ON purchase_orders FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_supplier_payments_updated_at
    BEFORE UPDATE ON supplier_payments FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_alert_rules_updated_at
    BEFORE UPDATE ON alert_rules FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_alerts_updated_at
    BEFORE UPDATE ON alerts FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();
CREATE TRIGGER trg_notification_outbox_updated_at
    BEFORE UPDATE ON notification_outbox FOR EACH ROW EXECUTE FUNCTION set_updated_at_timestamp();

-- 3. Cohérence produit périssable / lot avec péremption (RG-08)
CREATE OR REPLACE FUNCTION validate_batch_perishability()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    v_is_perishable BOOLEAN;
BEGIN
    SELECT is_perishable INTO v_is_perishable
    FROM products
    WHERE id = NEW.product_id;

    IF v_is_perishable IS FALSE AND NEW.expiry_date IS NOT NULL THEN
        RAISE EXCEPTION
            'Un produit non périssable (product_id=%) ne peut pas avoir de lot avec date de péremption (RG-08).',
            NEW.product_id
            USING ERRCODE = 'check_violation';
    END IF;

    IF v_is_perishable IS TRUE AND NEW.expiry_date IS NULL THEN
        RAISE EXCEPTION
            'Un produit périssable (product_id=%) exige une date de péremption obligatoire sur son lot (RG-08).',
            NEW.product_id
            USING ERRCODE = 'check_violation';
    END IF;

    RETURN NEW;
END;
$$;

CREATE TRIGGER trg_product_batches_perishability
    BEFORE INSERT OR UPDATE OF product_id, expiry_date ON product_batches
    FOR EACH ROW
    EXECUTE FUNCTION validate_batch_perishability();

-- Vérification de cohérence entre stock_levels, product_batches et products.is_perishable
CREATE OR REPLACE FUNCTION validate_stock_level_batch()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    v_is_perishable BOOLEAN;
    v_batch_product_id UUID;
BEGIN
    SELECT is_perishable INTO v_is_perishable
    FROM products
    WHERE id = NEW.product_id;

    IF v_is_perishable IS TRUE AND NEW.batch_id IS NULL THEN
        RAISE EXCEPTION
            'Un produit périssable (product_id=%) doit être suivi par lot (batch_id obligatoire — RG-08).',
            NEW.product_id
            USING ERRCODE = 'check_violation';
    END IF;

    IF NEW.batch_id IS NOT NULL THEN
        SELECT product_id INTO v_batch_product_id
        FROM product_batches
        WHERE id = NEW.batch_id;

        IF v_batch_product_id IS DISTINCT FROM NEW.product_id THEN
            RAISE EXCEPTION
                'Le lot % n''appartient pas au produit %.',
                NEW.batch_id,
                NEW.product_id
                USING ERRCODE = 'foreign_key_violation';
        END IF;
    END IF;

    RETURN NEW;
END;
$$;

CREATE TRIGGER trg_stock_levels_batch_integrity
    BEFORE INSERT OR UPDATE OF product_id, batch_id ON stock_levels
    FOR EACH ROW
    EXECUTE FUNCTION validate_stock_level_batch();

-- 4. Hiérarchie categories limitée à 2 niveaux (Famille -> Sous-famille) et sans cycle (RG-04)
CREATE OR REPLACE FUNCTION validate_category_hierarchy()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    v_parent_parent_id UUID;
    v_has_children BOOLEAN;
BEGIN
    IF NEW.parent_id IS NOT NULL THEN
        SELECT parent_id INTO v_parent_parent_id
        FROM categories
        WHERE id = NEW.parent_id;

        IF v_parent_parent_id IS NOT NULL THEN
            RAISE EXCEPTION
                'Hiérarchie de catégories limitée à 2 niveaux (Famille -> Sous-famille, RG-04) : le parent % est déjà une sous-famille.',
                NEW.parent_id
                USING ERRCODE = 'check_violation';
        END IF;

        IF TG_OP = 'UPDATE' THEN
            SELECT EXISTS (SELECT 1 FROM categories WHERE parent_id = NEW.id)
            INTO v_has_children;

            IF v_has_children THEN
                RAISE EXCEPTION
                    'Impossible de rattacher la famille % sous un parent car elle possède déjà des sous-familles (RG-04).',
                    NEW.id
                    USING ERRCODE = 'check_violation';
            END IF;
        END IF;
    END IF;

    RETURN NEW;
END;
$$;

CREATE TRIGGER trg_categories_hierarchy
    BEFORE INSERT OR UPDATE OF parent_id ON categories
    FOR EACH ROW
    EXECUTE FUNCTION validate_category_hierarchy();

-- 5. Attribution automatique sans trou du numéro BC-AAAA-NNNN sur purchase_orders
CREATE OR REPLACE FUNCTION assign_purchase_order_number()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.order_number IS NULL OR btrim(NEW.order_number) = '' THEN
        NEW.order_number := next_purchase_order_number(
            EXTRACT(YEAR FROM COALESCE(NEW.created_at, now()))::SMALLINT
        );
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER trg_purchase_orders_assign_number
    BEFORE INSERT ON purchase_orders
    FOR EACH ROW
    EXECUTE FUNCTION assign_purchase_order_number();
