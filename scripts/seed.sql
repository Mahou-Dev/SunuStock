-- =============================================================================
-- SunuStock — Seed déterministe pour Quincaillerie SunuStock Ziguinchor
-- =============================================================================
-- Comptes de démonstration (hash Argon2id OWASP m=19456, t=2, p=1) :
--   * Administrateur       : admin@sunustock.sn        / AdminSunuStock#2026
--   * Gestionnaire stock   : gestionnaire@sunustock.sn / GestSunuStock#2026
--   * Vendeur              : vendeur@sunustock.sn      / VendeurSunu#2026
--
-- Prérequis : migrations SQLx appliquées sur une base vierge (ex. `just db-reset && just seed`).
-- =============================================================================

BEGIN;

DO $$
DECLARE
    -- Utilisateurs déterministes
    v_admin_id      UUID := '01930000-0000-7000-8000-000000000001';
    v_manager_id    UUID := '01930000-0000-7000-8000-000000000002';
    v_seller_id     UUID := '01930000-0000-7000-8000-000000000003';

    -- Dépôts
    v_wh_store_id   UUID := '01930000-0000-7000-8100-000000000001'; -- Magasin Principal Boucotte
    v_wh_depot_id   UUID := '01930000-0000-7000-8100-000000000002'; -- Entrepôt Tilène

    -- Familles (5)
    v_fam_gros      UUID := '01930000-0000-7000-8200-000000000001';
    v_fam_plomb     UUID := '01930000-0000-7000-8200-000000000002';
    v_fam_elec      UUID := '01930000-0000-7000-8200-000000000003';
    v_fam_peint     UUID := '01930000-0000-7000-8200-000000000004';
    v_fam_outil     UUID := '01930000-0000-7000-8200-000000000005';

    v_subcats       UUID[];
    v_suppliers     UUID[];
    v_products      UUID[] := ARRAY[]::UUID[];

    v_i             INT;
    v_sub_idx       INT;
    v_cat_id        UUID;
    v_prod_id       UUID;
    v_batch_id      UUID;
    v_batch2_id     UUID;
    v_po_id         UUID;
    v_pay_id        UUID;
    v_trf_id        UUID;
    v_rule_id       UUID;
    v_alert_id      UUID;

    v_sale_m1_id    UUID;
    v_sale_m2_id    UUID;
    v_sale_m3_id    UUID;
    v_sale_m4_id    UUID;
    v_ts_m1         TIMESTAMPTZ;
    v_ts_m2         TIMESTAMPTZ;
    v_ts_m3         TIMESTAMPTZ;
    v_ts_m4         TIMESTAMPTZ;
    v_today_dakar   TIMESTAMPTZ;

    v_sku           TEXT;
    v_base12        TEXT;
    v_sum           INT;
    v_k             INT;
    v_check_digit   INT;
    v_ean13         TEXT;
    v_name          TEXT;
    v_unit          unit_of_measure;
    v_fractional    BOOLEAN;
    v_perishable    BOOLEAN;
    v_cost          BIGINT;
    v_price         BIGINT;
    v_min_thresh    NUMERIC(14, 3);

    v_init_depot    NUMERIC(14, 3);
    v_init_store    NUMERIC(14, 3);
    v_sold_m1       NUMERIC(14, 3);
    v_sold_m2       NUMERIC(14, 3);
    v_sold_m3       NUMERIC(14, 3);
    v_sold_m4       NUMERIC(14, 3);
    v_bal_store     NUMERIC(14, 3);
    v_bal_depot     NUMERIC(14, 3);
    v_batch_cur     UUID;
    v_line_total    BIGINT;
    v_vat           BIGINT;
    v_step_idx      INT;
    v_step_id       UUID;
    v_step_idem     UUID;
    v_step_qty      NUMERIC(14, 3);
    v_step_ts       TIMESTAMPTZ;
    v_step_pm       payment_method;

    v_existing_users INT;

    -- Modèles réalistes par sous-famille (15 sous-familles × 10 variantes = 150 produits)
    v_prefixes TEXT[] := ARRAY[
        'Ciment Portland',
        'Fer à béton HA',
        'Tôle ondulée galva',
        'Tuyau PVC évacuation',
        'Robinet mélangeur laiton',
        'Câble électrique U1000R2V',
        'Disjoncteur modulaire',
        'Projecteur LED extérieur',
        'Peinture acrylique mate',
        'Colle carrelage / PVC',
        'Enduit de lissage & mastic',
        'Boîte vis bois / béton',
        'Paquet pointes acier',
        'Outil manuel pro',
        'Machine électroportative'
    ];
    v_variants TEXT[] := ARRAY[
        'Standard 50kg / 12mm',
        'Haute résistance 42.5 / 14mm',
        'Format chantier Pro A',
        'Format chantier Pro B',
        'Série Casamance Renforcée',
        'Qualité BTP Extra',
        'Gamme Artisan Plus',
        'Édition Tropicalisée',
        'Lot Économique Pro',
        'Série Industrielle Dakar'
    ];
BEGIN
    -- Idempotence : ne réinjecte pas si le seed est déjà présent
    SELECT COUNT(*) INTO v_existing_users FROM users WHERE email = 'admin@sunustock.sn';
    IF v_existing_users > 0 THEN
        RAISE NOTICE 'Seed SunuStock déjà appliqué — aucune modification.';
        RETURN;
    END IF;

    -- -------------------------------------------------------------------------
    -- 1. Utilisateurs (3 : un par rôle)
    -- -------------------------------------------------------------------------
    INSERT INTO users (id, full_name, email, phone, password_hash, role, is_active) VALUES
        (v_admin_id, 'Mamadou Diatta', 'admin@sunustock.sn', '+221771001001',
         '$argon2id$v=19$m=19456,t=2,p=1$7XPHVDPOdkNJAcZyTjdUHQ$gh/sLFZgRaOXrcBFGquwEaNmpeDSQPXFQcj1A8lD6PY',
         'admin', TRUE),
        (v_manager_id, 'Aïssatou Badji', 'gestionnaire@sunustock.sn', '+221771001002',
         '$argon2id$v=19$m=19456,t=2,p=1$P6Oaqs6qfofRJZkodzufEg$6pchh6Pvnnt0D28xaIoe6lEroYgDRskE5zY9eab6OKA',
         'stock_manager', TRUE),
        (v_seller_id, 'Ousmane Sané', 'vendeur@sunustock.sn', '+221771001003',
         '$argon2id$v=19$m=19456,t=2,p=1$ClNCK0kZzisB4U1L3qmTtw$Zw82BVZndD5oaAv4hGHXW779oCFazBWF2YWgVE1GckM',
         'seller', TRUE);

    -- -------------------------------------------------------------------------
    -- 2. Dépôts (2) & affectations (RG-23)
    -- -------------------------------------------------------------------------
    INSERT INTO warehouses (id, code, name, warehouse_type, address) VALUES
        (v_wh_store_id, 'MAG-BOUCOTTE', 'Magasin Principal Boucotte', 'main_store',
         'Avenue Émile Badiane, Quartier Boucotte, Ziguinchor'),
        (v_wh_depot_id, 'ENT-TILENE', 'Entrepôt Central Tilène', 'warehouse',
         'Route de l''Aéroport, Quartier Tilène, Ziguinchor');

    INSERT INTO user_warehouses (user_id, warehouse_id) VALUES
        (v_admin_id, v_wh_store_id),
        (v_admin_id, v_wh_depot_id),
        (v_manager_id, v_wh_store_id),
        (v_manager_id, v_wh_depot_id),
        (v_seller_id, v_wh_store_id);

    -- -------------------------------------------------------------------------
    -- 3. Fournisseurs (8)
    -- -------------------------------------------------------------------------
    v_suppliers := ARRAY[
        '01930000-0000-7000-8300-000000000001'::UUID,
        '01930000-0000-7000-8300-000000000002'::UUID,
        '01930000-0000-7000-8300-000000000003'::UUID,
        '01930000-0000-7000-8300-000000000004'::UUID,
        '01930000-0000-7000-8300-000000000005'::UUID,
        '01930000-0000-7000-8300-000000000006'::UUID,
        '01930000-0000-7000-8300-000000000007'::UUID,
        '01930000-0000-7000-8300-000000000008'::UUID
    ];

    INSERT INTO suppliers (id, code, name, contact_name, phone, email, address, wave_phone, payment_terms_days, lead_time_days) VALUES
        (v_suppliers[1], 'FRN-SOCOCIM', 'SOCOCIM Industries Distribution', 'Ibrahima Ndiaye', '+221775101001', 'ventes@sococim-dist.sn', 'Rufisque / Dépôt Ziguinchor', '+221775101001', 30, 5),
        (v_suppliers[2], 'FRN-DANGOTE', 'Dangote Cement Sénégal', 'Cheikh Fall', '+221775101002', 'commandes@dangote-sn.sn', 'Pout / Relais Casamance', '+221775101002', 30, 7),
        (v_suppliers[3], 'FRN-ACIER', 'Casamance Fer & Acier SARL', 'Lamine Coly', '+221775101003', 'contact@casamance-acier.sn', 'Zone Industrielle Ziguinchor', '+221775101003', 15, 3),
        (v_suppliers[4], 'FRN-PVC', 'Plastiques & PVC du Sud', 'Mariama Diédhiou', '+221775101004', 'commercial@pvc-sud.sn', 'Quartier Kandé, Ziguinchor', '+221775101004', 15, 2),
        (v_suppliers[5], 'FRN-CABLES', 'Sénégal Câbles & Électricité', 'Modou Diop', '+221775101005', 'pro@senegal-cables.sn', 'Zone Franche Dakar', '+221775101005', 30, 7),
        (v_suppliers[6], 'FRN-PEINT', 'Seigneurie Peintures Sénégal', 'Fatou Bâ', '+221775101006', 'pro@seigneurie-sn.sn', 'Route de Rufisque, Dakar', '+221775101006', 30, 8),
        (v_suppliers[7], 'FRN-CHIM', 'Sika & Colles Afrique Ouest', 'Abdoulaye Gomis', '+221775101007', 'orders@colles-ao.sn', 'Dakar Plateau', '+221775101007', 15, 10),
        (v_suppliers[8], 'FRN-OUTIL', 'Outillage Pro Ziguinchor', 'Samba Tendeng', '+221775101008', 'ventes@outillage-zig.sn', 'Marché Saint-Maur, Ziguinchor', '+221775101008', 0, 2);

    -- -------------------------------------------------------------------------
    -- 4. Catégories (20 : 5 familles + 15 sous-familles, profondeur max 2)
    -- -------------------------------------------------------------------------
    INSERT INTO categories (id, code, name, parent_id) VALUES
        (v_fam_gros,  'FAM-GROS',  'Gros Œuvre & Matériaux', NULL),
        (v_fam_plomb, 'FAM-PLOMB', 'Plomberie & Sanitaire',  NULL),
        (v_fam_elec,  'FAM-ELEC',  'Électricité & Éclairage', NULL),
        (v_fam_peint, 'FAM-PEINT', 'Peinture, Colles & Chimie', NULL),
        (v_fam_outil, 'FAM-OUTIL', 'Quincaillerie & Outillage', NULL);

    v_subcats := ARRAY[
        '01930000-0000-7000-8210-000000000001'::UUID,
        '01930000-0000-7000-8210-000000000002'::UUID,
        '01930000-0000-7000-8210-000000000003'::UUID,
        '01930000-0000-7000-8210-000000000004'::UUID,
        '01930000-0000-7000-8210-000000000005'::UUID,
        '01930000-0000-7000-8210-000000000006'::UUID,
        '01930000-0000-7000-8210-000000000007'::UUID,
        '01930000-0000-7000-8210-000000000008'::UUID,
        '01930000-0000-7000-8210-000000000009'::UUID,
        '01930000-0000-7000-8210-000000000010'::UUID,
        '01930000-0000-7000-8210-000000000011'::UUID,
        '01930000-0000-7000-8210-000000000012'::UUID,
        '01930000-0000-7000-8210-000000000013'::UUID,
        '01930000-0000-7000-8210-000000000014'::UUID,
        '01930000-0000-7000-8210-000000000015'::UUID
    ];

    INSERT INTO categories (id, code, name, parent_id) VALUES
        (v_subcats[1],  'CAT-CIM',  'Ciments & Mortiers',        v_fam_gros),
        (v_subcats[2],  'CAT-FER',  'Fer à béton & Acier',       v_fam_gros),
        (v_subcats[3],  'CAT-TOL',  'Tôles & Couverture',        v_fam_gros),
        (v_subcats[4],  'CAT-PVC',  'Tuyaux PVC & Raccords',     v_fam_plomb),
        (v_subcats[5],  'CAT-ROB',  'Robinetterie & Vannes',     v_fam_plomb),
        (v_subcats[6],  'CAT-CAB',  'Câbles électriques',        v_fam_elec),
        (v_subcats[7],  'CAT-DIS',  'Disjoncteurs & Tableaux',   v_fam_elec),
        (v_subcats[8],  'CAT-LED',  'Éclairage LED',             v_fam_elec),
        (v_subcats[9],  'CAT-PNT',  'Peintures bâtiment',        v_fam_peint),
        (v_subcats[10], 'CAT-COL',  'Colles & Mastics',          v_fam_peint),
        (v_subcats[11], 'CAT-END',  'Enduits & Résines',         v_fam_peint),
        (v_subcats[12], 'CAT-VIS',  'Visserie & Boulonnerie',    v_fam_outil),
        (v_subcats[13], 'CAT-CLU',  'Clouterie & Fixations',     v_fam_outil),
        (v_subcats[14], 'CAT-MAN',  'Outillage manuel',          v_fam_outil),
        (v_subcats[15], 'CAT-ELP',  'Outillage électroportatif', v_fam_outil);

    -- -------------------------------------------------------------------------
    -- 5. 150 Produits réalistes (EAN-13 valides, prix FCFA crédibles, 20 périssables)
    --    + 3 mois de mouvements cohérents (stock jamais négatif)
    -- -------------------------------------------------------------------------
    FOR v_i IN 1..150 LOOP
        v_sub_idx := ((v_i - 1) / 10) + 1; -- 1..15 (10 produits par sous-famille)
        v_cat_id  := v_subcats[v_sub_idx];
        v_prod_id := ('01930000-0000-7000-8400-' || lpad(v_i::TEXT, 12, '0'))::UUID;
        v_products := array_append(v_products, v_prod_id);

        v_sku := format('SUNU-%s-%s', lpad(v_sub_idx::TEXT, 2, '0'), lpad(v_i::TEXT, 3, '0'));

        -- Calcul déterministe d'un EAN-13 valide (préfixe 604 + séquence)
        v_base12 := '6042026' || lpad(v_i::TEXT, 5, '0');
        v_sum := 0;
        FOR v_k IN 1..12 LOOP
            IF (v_k % 2) = 1 THEN
                v_sum := v_sum + CAST(substr(v_base12, v_k, 1) AS INT);
            ELSE
                v_sum := v_sum + (CAST(substr(v_base12, v_k, 1) AS INT) * 3);
            END IF;
        END LOOP;
        v_check_digit := (10 - (v_sum % 10)) % 10;
        v_ean13 := v_base12 || v_check_digit::TEXT;

        v_name := format(
            '%s — %s (#%s)',
            v_prefixes[v_sub_idx],
            v_variants[((v_i - 1) % 10) + 1],
            lpad(v_i::TEXT, 3, '0')
        );

        -- Paramétrage métier crédible par sous-famille (prix en centimes FCFA : 1 FCFA = 100)
        v_perishable := (v_sub_idx IN (10, 11)); -- 20 produits périssables (colles, mastics, enduits, résines)
        CASE v_sub_idx
            WHEN 1 THEN -- Ciments (sac 50kg ~ 4 100 -> 4 650 FCFA)
                v_unit := 'bag'; v_fractional := FALSE;
                v_cost := 410000 + ((v_i % 5) * 15000);
                v_price := 465000 + ((v_i % 5) * 20000);
                v_min_thresh := 20.000;
            WHEN 2 THEN -- Fer à béton (barre 12m ~ 3 200 -> 6 800 FCFA)
                v_unit := 'unit'; v_fractional := FALSE;
                v_cost := 320000 + ((v_i % 10) * 35000);
                v_price := 390000 + ((v_i % 10) * 42000);
                v_min_thresh := 15.000;
            WHEN 3 THEN -- Tôles (feuille ~ 4 800 -> 7 500 FCFA)
                v_unit := 'unit'; v_fractional := FALSE;
                v_cost := 480000 + ((v_i % 6) * 40000);
                v_price := 580000 + ((v_i % 6) * 50000);
                v_min_thresh := 12.000;
            WHEN 4 THEN -- Tuyaux PVC (barre 4m ~ 1 800 -> 5 500 FCFA)
                v_unit := 'unit'; v_fractional := FALSE;
                v_cost := 180000 + ((v_i % 8) * 45000);
                v_price := 240000 + ((v_i % 8) * 55000);
                v_min_thresh := 10.000;
            WHEN 5 THEN -- Robinetterie (~ 3 500 -> 14 500 FCFA)
                v_unit := 'unit'; v_fractional := FALSE;
                v_cost := 350000 + ((v_i % 10) * 90000);
                v_price := 475000 + ((v_i % 10) * 120000);
                v_min_thresh := 6.000;
            WHEN 6 THEN -- Câbles électriques au mètre (~ 350 -> 1 250 FCFA/m, fractionnable)
                v_unit := 'm'; v_fractional := TRUE;
                v_cost := 35000 + ((v_i % 10) * 8500);
                v_price := 50000 + ((v_i % 10) * 11500);
                v_min_thresh := 50.000;
            WHEN 7 THEN -- Disjoncteurs (~ 2 500 -> 9 000 FCFA)
                v_unit := 'unit'; v_fractional := FALSE;
                v_cost := 250000 + ((v_i % 8) * 65000);
                v_price := 340000 + ((v_i % 8) * 85000);
                v_min_thresh := 8.000;
            WHEN 8 THEN -- Éclairage LED (~ 1 500 -> 8 500 FCFA)
                v_unit := 'unit'; v_fractional := FALSE;
                v_cost := 150000 + ((v_i % 8) * 75000);
                v_price := 220000 + ((v_i % 8) * 100000);
                v_min_thresh := 10.000;
            WHEN 9 THEN -- Peintures (pot 5kg / 20kg ~ 9 000 -> 28 500 FCFA)
                v_unit := 'l'; v_fractional := FALSE;
                v_cost := 900000 + ((v_i % 6) * 280000);
                v_price := 1180000 + ((v_i % 6) * 350000);
                v_min_thresh := 8.000;
            WHEN 10 THEN -- Colles & Mastics (PÉRISSABLES ~ 2 200 -> 6 500 FCFA)
                v_unit := 'unit'; v_fractional := FALSE;
                v_cost := 220000 + ((v_i % 6) * 55000);
                v_price := 300000 + ((v_i % 6) * 75000);
                v_min_thresh := 10.000;
            WHEN 11 THEN -- Enduits & Résines (PÉRISSABLES ~ 4 500 -> 12 000 FCFA)
                v_unit := 'bag'; v_fractional := FALSE;
                v_cost := 450000 + ((v_i % 5) * 120000);
                v_price := 590000 + ((v_i % 5) * 150000);
                v_min_thresh := 8.000;
            WHEN 12 THEN -- Visserie (boîte ~ 1 200 -> 3 500 FCFA)
                v_unit := 'box'; v_fractional := FALSE;
                v_cost := 120000 + ((v_i % 10) * 20000);
                v_price := 175000 + ((v_i % 10) * 25000);
                v_min_thresh := 12.000;
            WHEN 13 THEN -- Clouterie au kg (~ 900 -> 1 400 FCFA/kg, fractionnable)
                v_unit := 'kg'; v_fractional := TRUE;
                v_cost := 90000 + ((v_i % 5) * 10000);
                v_price := 125000 + ((v_i % 5) * 15000);
                v_min_thresh := 15.000;
            WHEN 14 THEN -- Outillage manuel (~ 2 500 -> 12 000 FCFA)
                v_unit := 'unit'; v_fractional := FALSE;
                v_cost := 250000 + ((v_i % 10) * 80000);
                v_price := 360000 + ((v_i % 10) * 105000);
                v_min_thresh := 5.000;
            ELSE -- Outillage électroportatif (~ 32 000 -> 95 000 FCFA)
                v_unit := 'unit'; v_fractional := FALSE;
                v_cost := 3200000 + ((v_i % 6) * 850000);
                v_price := 4200000 + ((v_i % 6) * 1100000);
                v_min_thresh := 3.000;
        END CASE;

        INSERT INTO products (
            id, sku, barcode, name, description, category_id, unit, allow_fractional,
            purchase_pack_label, purchase_pack_factor,
            avg_purchase_price_centimes, sale_price_centimes, vat_rate_bps,
            min_stock_threshold, is_perishable, photo_url
        ) VALUES (
            v_prod_id, v_sku, v_ean13, v_name,
            format('Article quincaillerie SunuStock Ziguinchor (%s)', v_sku),
            v_cat_id, v_unit, v_fractional,
            CASE WHEN v_sub_idx IN (10, 12) THEN 'Carton de 12' ELSE NULL END,
            CASE WHEN v_sub_idx IN (10, 12) THEN 12.000 ELSE NULL END,
            v_cost, v_price, 1800,
            v_min_thresh, v_perishable,
            format('/media/products/%s.webp', lower(v_sku))
        );

        -- Horodatage garanti sur le jour civil Africa/Dakar courant (<= now())
        v_today_dakar := GREATEST(
            date_trunc('day', now() AT TIME ZONE 'Africa/Dakar') AT TIME ZONE 'Africa/Dakar',
            now() - INTERVAL '10 minutes'
        );

        -- Stock initial cohérent il y a 90 jours + ventes réparties sur 3 mois
        -- * Produits 1..10 : abaissés sous seuil dans Boucotte (tests alertes P10)
        -- * Produits 11..140 : actifs avec ventes M1 (J-75), M2 (J-45), M3 (J-10 ou J-0 pour 126..140)
        --   + M4 (J-3) sur 11..35 pour maintenir > 750 mouvements globaux
        -- * Produits 141..150 : dormants sans sortie depuis 75 jours (1 vente M1 uniquement)
        IF v_i <= 10 THEN
            v_init_store := v_min_thresh + 8.000;
            v_sold_m1 := 4.000;
            v_sold_m2 := 4.000;
            v_sold_m3 := 3.000; -- reste (min_thresh - 3) >= 0 et < min_thresh
            v_sold_m4 := 0.000;
        ELSIF v_i <= 35 THEN
            v_init_store := v_min_thresh * 3.000 + 21.000;
            v_sold_m1 := GREATEST(2.000, floor(v_min_thresh / 2));
            v_sold_m2 := GREATEST(2.000, floor(v_min_thresh / 2));
            v_sold_m3 := GREATEST(1.000, floor(v_min_thresh / 3));
            v_sold_m4 := 1.000;
        ELSIF v_i <= 140 THEN
            v_init_store := v_min_thresh * 3.000 + 20.000;
            v_sold_m1 := GREATEST(2.000, floor(v_min_thresh / 2));
            v_sold_m2 := GREATEST(2.000, floor(v_min_thresh / 2));
            v_sold_m3 := GREATEST(1.000, floor(v_min_thresh / 3));
            v_sold_m4 := 0.000;
        ELSE
            -- Produits 141..150 : dormants depuis 75 jours (aucune sortie récente)
            v_init_store := v_min_thresh * 3.000 + 20.000;
            v_sold_m1 := GREATEST(2.000, floor(v_min_thresh / 2));
            v_sold_m2 := 0.000;
            v_sold_m3 := 0.000;
            v_sold_m4 := 0.000;
        END IF;
        v_init_depot := v_min_thresh * 4.000 + 30.000;

        v_ts_m1 := now() - INTERVAL '75 days';
        v_ts_m2 := now() - INTERVAL '45 days';
        v_ts_m3 := CASE WHEN v_i BETWEEN 126 AND 140 THEN v_today_dakar ELSE now() - INTERVAL '10 days' END;
        v_ts_m4 := now() - INTERVAL '3 days';

        IF v_perishable THEN
            -- Lot 1 : proche péremption (J+5 pour 91..95 -> J-7 ; J+20 pour 96..100 -> J-30 ; sinon J+150)
            v_batch_id := ('01930000-0000-7000-8500-' || lpad(v_i::TEXT, 12, '0'))::UUID;
            v_batch2_id := ('01930000-0000-7000-8510-' || lpad(v_i::TEXT, 12, '0'))::UUID;

            INSERT INTO product_batches (id, product_id, batch_number, expiry_date, received_quantity, unit_cost_centimes) VALUES
                (v_batch_id, v_prod_id, format('LOT-2026-%s-A', lpad(v_i::TEXT, 3, '0')),
                 CASE
                     WHEN v_i BETWEEN 91 AND 95 THEN (CURRENT_DATE + INTERVAL '5 days')::DATE
                     WHEN v_i BETWEEN 96 AND 100 THEN (CURRENT_DATE + INTERVAL '20 days')::DATE
                     ELSE (CURRENT_DATE + INTERVAL '150 days')::DATE
                 END,
                 v_init_store, v_cost),
                (v_batch2_id, v_prod_id, format('LOT-2026-%s-B', lpad(v_i::TEXT, 3, '0')),
                 (CURRENT_DATE + INTERVAL '270 days')::DATE,
                 v_init_depot, v_cost);

            v_bal_store := v_init_store;
            v_bal_depot := v_init_depot;
            v_batch_cur := v_batch_id;

            INSERT INTO stock_movements (movement_type, quantity, unit_cost_centimes, balance_after, product_id, warehouse_id, batch_id, reference_type, user_id, occurred_at) VALUES
                ('reception', v_init_store, v_cost, v_bal_store, v_prod_id, v_wh_store_id, v_batch_id, 'seed_init', v_manager_id, now() - INTERVAL '90 days'),
                ('reception', v_init_depot, v_cost, v_bal_depot, v_prod_id, v_wh_depot_id, v_batch2_id, 'seed_init', v_manager_id, now() - INTERVAL '90 days');
        ELSE
            -- Produit non périssable : batch_id IS NULL
            v_bal_store := v_init_store;
            v_bal_depot := v_init_depot;
            v_batch_cur := NULL;

            INSERT INTO stock_movements (movement_type, quantity, unit_cost_centimes, balance_after, product_id, warehouse_id, batch_id, reference_type, user_id, occurred_at) VALUES
                ('reception', v_init_store, v_cost, v_bal_store, v_prod_id, v_wh_store_id, NULL, 'seed_init', v_manager_id, now() - INTERVAL '90 days'),
                ('reception', v_init_depot, v_cost, v_bal_depot, v_prod_id, v_wh_depot_id, NULL, 'seed_init', v_manager_id, now() - INTERVAL '90 days');
        END IF;

        -- Ventes M1..M4 alignées : chaque mouvement 'sale' est lié par reference_id à sa vente + sale_lines (AN2)
        FOR v_step_idx IN 1..4 LOOP
            IF v_step_idx = 1 THEN
                v_step_qty := v_sold_m1;
                v_step_ts  := v_ts_m1;
                v_step_id  := ('01930000-0000-7000-8601-' || lpad(v_i::TEXT, 12, '0'))::UUID;
                v_step_idem := ('01930000-0000-7000-8611-' || lpad(v_i::TEXT, 12, '0'))::UUID;
            ELSIF v_step_idx = 2 THEN
                v_step_qty := v_sold_m2;
                v_step_ts  := v_ts_m2;
                v_step_id  := ('01930000-0000-7000-8602-' || lpad(v_i::TEXT, 12, '0'))::UUID;
                v_step_idem := ('01930000-0000-7000-8612-' || lpad(v_i::TEXT, 12, '0'))::UUID;
            ELSIF v_step_idx = 3 THEN
                v_step_qty := v_sold_m3;
                v_step_ts  := v_ts_m3;
                v_step_id  := ('01930000-0000-7000-8603-' || lpad(v_i::TEXT, 12, '0'))::UUID;
                v_step_idem := ('01930000-0000-7000-8613-' || lpad(v_i::TEXT, 12, '0'))::UUID;
            ELSE
                v_step_qty := v_sold_m4;
                v_step_ts  := v_ts_m4;
                v_step_id  := ('01930000-0000-7000-8604-' || lpad(v_i::TEXT, 12, '0'))::UUID;
                v_step_idem := ('01930000-0000-7000-8614-' || lpad(v_i::TEXT, 12, '0'))::UUID;
            END IF;

            IF v_step_qty > 0 THEN
                v_line_total := ROUND(v_step_qty * v_price)::BIGINT;
                v_vat := v_line_total - ROUND(v_line_total::NUMERIC / 1.18)::BIGINT;
                v_step_pm := CASE ((v_i + v_step_idx) % 4)
                    WHEN 0 THEN 'cash'::payment_method
                    WHEN 1 THEN 'wave'::payment_method
                    WHEN 2 THEN 'orange_money'::payment_method
                    ELSE 'card'::payment_method
                END;

                INSERT INTO sales (
                    id, receipt_number, warehouse_id, seller_id, payment_method, status,
                    subtotal_centimes, discount_centimes, vat_centimes, total_centimes,
                    idempotency_key, origin, sold_at
                ) VALUES (
                    v_step_id,
                    format('VNT-2026-%s-%s', v_step_idx, lpad(v_i::TEXT, 4, '0')),
                    v_wh_store_id,
                    v_seller_id,
                    v_step_pm,
                    'completed',
                    v_line_total, 0, v_vat, v_line_total,
                    v_step_idem,
                    'online',
                    v_step_ts
                );

                INSERT INTO sale_lines (
                    sale_id, product_id, quantity, unit_price_centimes, unit_cost_centimes,
                    vat_rate_bps, discount_bps, line_total_centimes
                ) VALUES (
                    v_step_id, v_prod_id, v_step_qty, v_price, v_cost, 1800, 0, v_line_total
                );

                v_bal_store := v_bal_store - v_step_qty;
                INSERT INTO stock_movements (
                    movement_type, quantity, unit_cost_centimes, unit_price_centimes, balance_after,
                    product_id, warehouse_id, batch_id, reference_type, reference_id, user_id, occurred_at
                ) VALUES (
                    'sale', -v_step_qty, v_cost, v_price, v_bal_store,
                    v_prod_id, v_wh_store_id, v_batch_cur, 'sale', v_step_id, v_seller_id, v_step_ts
                );
            END IF;
        END LOOP;

        -- Casse réaliste sur quelques articles non périssables (stock reste >= 0)
        IF (NOT v_perishable) AND v_i IN (15, 35, 55) AND v_bal_store >= 2.000 THEN
            v_bal_store := v_bal_store - 1.000;
            INSERT INTO stock_movements (movement_type, quantity, unit_cost_centimes, balance_after, product_id, warehouse_id, batch_id, reason, reference_type, user_id, occurred_at)
            VALUES ('breakage', -1.000, v_cost, v_bal_store, v_prod_id, v_wh_store_id, NULL, 'Article endommagé lors de la manutention', 'manual', v_manager_id, now() - INTERVAL '20 days');
        END IF;

        IF v_perishable THEN
            INSERT INTO stock_levels (product_id, warehouse_id, batch_id, quantity) VALUES
                (v_prod_id, v_wh_store_id, v_batch_id, v_bal_store),
                (v_prod_id, v_wh_depot_id, v_batch2_id, v_bal_depot);
        ELSE
            INSERT INTO stock_levels (product_id, warehouse_id, batch_id, quantity) VALUES
                (v_prod_id, v_wh_store_id, NULL, v_bal_store),
                (v_prod_id, v_wh_depot_id, NULL, v_bal_depot);
        END IF;
    END LOOP;

    -- -------------------------------------------------------------------------
    -- 6. Transfert inter-dépôts exemplaire (Entrepôt Tilène -> Magasin Boucotte)
    -- -------------------------------------------------------------------------
    v_trf_id := '01930000-0000-7000-8700-000000000001';
    INSERT INTO transfers (
        id, reference, source_warehouse_id, destination_warehouse_id, status,
        requested_by, received_by, notes, shipped_at, received_at
    ) VALUES (
        v_trf_id, 'TRF-2026-0001', v_wh_depot_id, v_wh_store_id, 'received',
        v_manager_id, v_manager_id, 'Réapprovisionnement interne ciment Boucotte',
        now() - INTERVAL '15 days', now() - INTERVAL '15 days'
    );
    INSERT INTO transfer_lines (transfer_id, product_id, batch_id, quantity)
    VALUES (v_trf_id, v_products[11], NULL, 10.000);

    -- -------------------------------------------------------------------------
    -- 7. Bons de commande (numérotation sans trou BC-2026-0001..0003) & Paiement Wave
    -- -------------------------------------------------------------------------
    -- BC 1 : Soldé + paiement Wave payé
    v_po_id := '01930000-0000-7000-8800-000000000001';
    INSERT INTO purchase_orders (
        id, order_number, supplier_id, warehouse_id, status,
        subtotal_centimes, vat_centimes, total_centimes,
        created_by, validated_by, validated_at, received_at, settled_at, created_at
    ) VALUES (
        v_po_id, '', v_suppliers[1], v_wh_depot_id, 'settled',
        41000000, 7380000, 48380000,
        v_manager_id, v_admin_id,
        now() - INTERVAL '60 days', now() - INTERVAL '58 days', now() - INTERVAL '55 days',
        now() - INTERVAL '61 days'
    );
    INSERT INTO purchase_order_lines (purchase_order_id, product_id, ordered_quantity, received_quantity, unit_cost_centimes, vat_rate_bps)
    VALUES (v_po_id, v_products[1], 100.000, 100.000, 410000, 1800);
    INSERT INTO goods_receipts (purchase_order_id, warehouse_id, received_by, delivery_note_ref, received_at)
    VALUES (v_po_id, v_wh_depot_id, v_manager_id, 'BL-SOCOCIM-2026-081', now() - INTERVAL '58 days');

    v_pay_id := '01930000-0000-7000-8810-000000000001';
    INSERT INTO supplier_payments (
        id, purchase_order_id, supplier_id, amount_centimes, status, sub_status,
        recipient_phone, wave_reference, idempotency_key, initiated_by, initiated_at, settled_at
    ) VALUES (
        v_pay_id, v_po_id, v_suppliers[1], 48380000, 'paid', 'succeeded',
        '+221775101001', 'WAVE-SBX-2026-0001', '01930000-0000-7000-8820-000000000001',
        v_admin_id, now() - INTERVAL '55 days', now() - INTERVAL '55 days'
    );
    INSERT INTO payment_status_history (
        payment_id, from_status, to_status, from_sub_status, to_sub_status, changed_by, reason, changed_at
    ) VALUES
        (v_pay_id, NULL, 'pending', NULL, 'initiated', v_admin_id, 'Initiation règlement Wave sandbox', now() - INTERVAL '55 days'),
        (v_pay_id, 'pending', 'paid', 'initiated', 'succeeded', v_admin_id, 'Confirmation webhook Wave sandbox', now() - INTERVAL '55 days');

    -- BC 2 : Reçu (en attente de règlement)
    INSERT INTO purchase_orders (
        id, order_number, supplier_id, warehouse_id, status,
        subtotal_centimes, vat_centimes, total_centimes,
        created_by, validated_by, validated_at, received_at, created_at
    ) VALUES (
        '01930000-0000-7000-8800-000000000002', '', v_suppliers[3], v_wh_depot_id, 'received',
        16000000, 2880000, 18880000,
        v_manager_id, v_manager_id,
        now() - INTERVAL '12 days', now() - INTERVAL '10 days', now() - INTERVAL '13 days'
    );
    INSERT INTO purchase_order_lines (purchase_order_id, product_id, ordered_quantity, received_quantity, unit_cost_centimes, vat_rate_bps)
    VALUES ('01930000-0000-7000-8800-000000000002', v_products[11], 50.000, 50.000, 320000, 1800);

    -- BC 3 : Brouillon prêt pour validation
    INSERT INTO purchase_orders (
        id, order_number, supplier_id, warehouse_id, status,
        subtotal_centimes, vat_centimes, total_centimes,
        created_by, created_at
    ) VALUES (
        '01930000-0000-7000-8800-000000000003', '', v_suppliers[7], v_wh_store_id, 'draft',
        4400000, 792000, 5192000,
        v_manager_id, now() - INTERVAL '1 day'
    );
    INSERT INTO purchase_order_lines (purchase_order_id, product_id, ordered_quantity, received_quantity, unit_cost_centimes, vat_rate_bps)
    VALUES ('01930000-0000-7000-8800-000000000003', v_products[91], 20.000, 0.000, 220000, 1800);

    -- BC 4 : Validé en attente de livraison (alimente in_order_quantity_millis & open_purchase_orders_count)
    INSERT INTO purchase_orders (
        id, order_number, supplier_id, warehouse_id, status,
        subtotal_centimes, vat_centimes, total_centimes,
        created_by, validated_by, validated_at, created_at
    ) VALUES (
        '01930000-0000-7000-8800-000000000004', '', v_suppliers[1], v_wh_store_id, 'validated',
        10625000, 1912500, 12537500,
        v_manager_id, v_admin_id, now() - INTERVAL '1 day', now() - INTERVAL '2 days'
    );
    INSERT INTO purchase_order_lines (purchase_order_id, product_id, ordered_quantity, received_quantity, unit_cost_centimes, vat_rate_bps)
    VALUES ('01930000-0000-7000-8800-000000000004', v_products[2], 25.000, 0.000, 425000, 1800);

    -- -------------------------------------------------------------------------
    -- 8. Règles d'alertes, alertes ouvertes (seuil bas + péremption J-7 / J-30) & Outbox
    -- -------------------------------------------------------------------------
    v_rule_id := '01930000-0000-7000-8900-000000000001';
    INSERT INTO alert_rules (
        id, rule_type, category_id, warehouse_id, min_threshold,
        expiry_warning_days, expiry_critical_days, channels, recipient_roles, recipient_user_ids
    ) VALUES
        (v_rule_id, 'low_stock', v_subcats[1], v_wh_store_id, 20.000,
         NULL, NULL,
         ARRAY['email'::notification_channel, 'sms'::notification_channel, 'in_app'::notification_channel],
         ARRAY['admin'::user_role, 'stock_manager'::user_role],
         ARRAY[]::UUID[]),
        ('01930000-0000-7000-8900-000000000002', 'expiry', v_subcats[10], NULL, NULL,
         30, 7,
         ARRAY['email'::notification_channel, 'in_app'::notification_channel],
         ARRAY['admin'::user_role, 'stock_manager'::user_role],
         ARRAY[]::UUID[]);

    -- Alerte seuil bas ouverte sur le produit #1 (Ciment sous seuil à Boucotte)
    v_alert_id := '01930000-0000-7000-8910-000000000001';
    INSERT INTO alerts (id, alert_rule_id, alert_type, severity, status, product_id, warehouse_id, deduplication_key, message)
    VALUES (
        v_alert_id, v_rule_id, 'low_stock', 'warning', 'open',
        v_products[1], v_wh_store_id,
        format('low_stock:%s:%s', v_products[1], v_wh_store_id),
        'Stock bas pour Ciment Portland au Magasin Principal Boucotte'
    );

    -- Alerte péremption J-7 ouverte sur le lot #91 (Colle expirant dans 5 jours)
    INSERT INTO alerts (id, alert_rule_id, alert_type, severity, status, product_id, warehouse_id, batch_id, deduplication_key, message)
    VALUES (
        '01930000-0000-7000-8910-000000000002',
        '01930000-0000-7000-8900-000000000002',
        'expiry_j7', 'critical', 'open',
        v_products[91], v_wh_store_id,
        '01930000-0000-7000-8500-000000000091',
        format('expiry_j7:%s:%s:01930000-0000-7000-8500-000000000091', v_products[91], v_wh_store_id),
        'Lot LOT-2026-091-A expire dans 5 jours (alerte J-7)'
    );

    INSERT INTO notification_outbox (alert_id, channel, recipient, payload, status, idempotency_key) VALUES
        (v_alert_id, 'email', 'gestionnaire@sunustock.sn',
         jsonb_build_object(
             'alert_type', 'low_stock',
             'severity', 'warning',
             'product_sku', 'SUNU-01-001',
             'product_name', 'Ciment Portland CEM II 32.5R 50kg',
             'warehouse_name', 'Magasin Principal Boucotte',
             'message', 'Stock bas pour Ciment Portland au Magasin Principal Boucotte'
         ),
         'pending',
         format('alert:%s:email:gestionnaire@sunustock.sn', v_alert_id));

    -- -------------------------------------------------------------------------
    -- 9. Entrées initiales audit_log chaînées SHA-256
    -- -------------------------------------------------------------------------
    INSERT INTO audit_log (actor_id, actor_ip, action, resource_type, resource_id, after_state) VALUES
        (v_admin_id, '127.0.0.1'::INET, 'system.seed_initialized', 'system', NULL,
         jsonb_build_object('store', 'Quincaillerie SunuStock Ziguinchor', 'products', 150, 'categories', 20, 'suppliers', 8)),
        (v_admin_id, '127.0.0.1'::INET, 'purchase_order.settled', 'purchase_order', v_po_id,
         jsonb_build_object('status', 'settled', 'wave_reference', 'WAVE-SBX-2026-0001'));

    IF NOT verify_audit_log_chain() THEN
        RAISE EXCEPTION 'Échec de vérification de la chaîne de hash audit_log après seed !';
    END IF;
END;
$$;

COMMIT;
