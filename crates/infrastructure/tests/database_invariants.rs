//! Tests d'intégration PostgreSQL 16 prouvant les invariants physiques du schéma `SunuStock`.
//!
//! Chaque test utilise `#[sqlx::test(migrations = "../../migrations")]` sur une base isolée.

use sqlx::PgPool;
use std::collections::BTreeSet;
use uuid::Uuid;

struct Fixtures {
    user: Uuid,
    warehouse: Uuid,
    supplier: Uuid,
    category: Uuid,
    non_perishable_product: Uuid,
    perishable_product: Uuid,
}

async fn setup_fixtures(pool: &PgPool) -> Result<Fixtures, sqlx::Error> {
    let user_id = sqlx::query_scalar!(
        r#"
        INSERT INTO users (full_name, email, password_hash, role)
        VALUES ('Admin Test', 'admin-test@sunustock.sn', '$argon2id$v=19$m=19456,t=2,p=1$7XPHVDPOdkNJAcZyTjdUHQ$gh/sLFZgRaOXrcBFGquwEaNmpeDSQPXFQcj1A8lD6PY', 'admin')
        RETURNING id
        "#
    )
    .fetch_one(pool)
    .await?;

    let warehouse_id = sqlx::query_scalar!(
        r#"
        INSERT INTO warehouses (code, name, warehouse_type)
        VALUES ('WH-TEST-1', 'Magasin Test Boucotte', 'main_store')
        RETURNING id
        "#
    )
    .fetch_one(pool)
    .await?;

    let supplier_id = sqlx::query_scalar!(
        r#"
        INSERT INTO suppliers (code, name, phone)
        VALUES ('SUP-TEST-1', 'Fournisseur Test Ziguinchor', '+221770000001')
        RETURNING id
        "#
    )
    .fetch_one(pool)
    .await?;

    let category_id = sqlx::query_scalar!(
        r#"
        INSERT INTO categories (code, name)
        VALUES ('FAM-TEST', 'Gros Oeuvre Test')
        RETURNING id
        "#
    )
    .fetch_one(pool)
    .await?;

    let non_perishable_product_id = sqlx::query_scalar!(
        r#"
        INSERT INTO products (
            sku, barcode, name, category_id, unit,
            avg_purchase_price_centimes, sale_price_centimes, is_perishable
        )
        VALUES (
            'SKU-CIM-001', '4006381333931', 'Ciment 32.5 50kg', $1, 'bag',
            410000, 465000, FALSE
        )
        RETURNING id
        "#,
        category_id
    )
    .fetch_one(pool)
    .await?;

    let perishable_product_id = sqlx::query_scalar!(
        r#"
        INSERT INTO products (
            sku, barcode, name, category_id, unit,
            avg_purchase_price_centimes, sale_price_centimes, is_perishable
        )
        VALUES (
            'SKU-COL-001', '5901234123457', 'Colle Carrelage 25kg', $1, 'bag',
            250000, 340000, TRUE
        )
        RETURNING id
        "#,
        category_id
    )
    .fetch_one(pool)
    .await?;

    Ok(Fixtures {
        user: user_id,
        warehouse: warehouse_id,
        supplier: supplier_id,
        category: category_id,
        non_perishable_product: non_perishable_product_id,
        perishable_product: perishable_product_id,
    })
}

#[sqlx::test(migrations = "../../migrations")]
async fn stock_movements_refuses_update_and_delete(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let fx = setup_fixtures(&pool).await?;

    let movement_id = sqlx::query_scalar!(
        r#"
        INSERT INTO stock_movements (
            movement_type, quantity, unit_cost_centimes, balance_after,
            product_id, warehouse_id, user_id
        )
        VALUES ('reception', 10.000, 410000, 10.000, $1, $2, $3)
        RETURNING id
        "#,
        fx.non_perishable_product,
        fx.warehouse,
        fx.user
    )
    .fetch_one(&pool)
    .await?;

    let update_err =
        sqlx::query("UPDATE stock_movements SET reason = 'tentative altération' WHERE id = $1")
            .bind(movement_id)
            .execute(&pool)
            .await;
    assert!(
        update_err.is_err(),
        "UPDATE sur stock_movements doit être refusé par le trigger d'immutabilité"
    );

    let delete_err = sqlx::query("DELETE FROM stock_movements WHERE id = $1")
        .bind(movement_id)
        .execute(&pool)
        .await;
    assert!(
        delete_err.is_err(),
        "DELETE sur stock_movements doit être refusé par le trigger d'immutabilité"
    );

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn negative_stock_is_refused(pool: PgPool) -> Result<(), Box<dyn std::error::Error>> {
    let fx = setup_fixtures(&pool).await?;

    let insert_negative = sqlx::query(
        "INSERT INTO stock_levels (product_id, warehouse_id, batch_id, quantity) VALUES ($1, $2, NULL, -1.000)",
    )
    .bind(fx.non_perishable_product)
    .bind(fx.warehouse)
    .execute(&pool)
    .await;
    assert!(
        insert_negative.is_err(),
        "L'insertion d'un stock négatif doit être rejetée par CHECK (quantity >= 0)"
    );

    sqlx::query(
        "INSERT INTO stock_levels (product_id, warehouse_id, batch_id, quantity) VALUES ($1, $2, NULL, 5.000)",
    )
    .bind(fx.non_perishable_product)
    .bind(fx.warehouse)
    .execute(&pool)
    .await?;

    let update_negative = sqlx::query(
        "UPDATE stock_levels SET quantity = quantity - 6.000 WHERE product_id = $1 AND warehouse_id = $2",
    )
    .bind(fx.non_perishable_product)
    .bind(fx.warehouse)
    .execute(&pool)
    .await;
    assert!(
        update_negative.is_err(),
        "La décrémentation menant à un stock négatif doit être rejetée"
    );

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn duplicate_and_invalid_ean13_are_refused(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let fx = setup_fixtures(&pool).await?;

    // Doublon EAN-13 actif (4006381333931 déjà pris par SKU-CIM-001)
    let dup_err = sqlx::query(
        "INSERT INTO products (sku, barcode, name, category_id, unit, sale_price_centimes) \
         VALUES ('SKU-DUP-001', '4006381333931', 'Produit Doublon', $1, 'unit', 100000)",
    )
    .bind(fx.category)
    .execute(&pool)
    .await;
    assert!(
        dup_err.is_err(),
        "Un code-barres EAN-13 en double sur un produit actif doit être refusé"
    );

    // Clé de contrôle EAN-13 invalide
    let invalid_err = sqlx::query(
        "INSERT INTO products (sku, barcode, name, category_id, unit, sale_price_centimes) \
         VALUES ('SKU-BAD-EAN', '4006381333932', 'Produit EAN Invalide', $1, 'unit', 100000)",
    )
    .bind(fx.category)
    .execute(&pool)
    .await;
    assert!(
        invalid_err.is_err(),
        "Un code-barres EAN-13 à clé invalide doit être refusé par is_valid_ean13"
    );

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn non_perishable_product_cannot_have_batch_with_expiry(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let fx = setup_fixtures(&pool).await?;

    let err = sqlx::query(
        "INSERT INTO product_batches (product_id, batch_number, expiry_date, received_quantity) \
         VALUES ($1, 'LOT-INTERDIT', CURRENT_DATE + 30, 10.000)",
    )
    .bind(fx.non_perishable_product)
    .execute(&pool)
    .await;
    assert!(
        err.is_err(),
        "Un produit non périssable ne peut pas avoir de lot avec date de péremption"
    );

    // Inversement, un produit périssable exige une date de péremption
    let missing_expiry = sqlx::query(
        "INSERT INTO product_batches (product_id, batch_number, expiry_date, received_quantity) \
         VALUES ($1, 'LOT-SANS-DATE', NULL, 10.000)",
    )
    .bind(fx.perishable_product)
    .execute(&pool)
    .await;
    assert!(
        missing_expiry.is_err(),
        "Un produit périssable doit exiger une date de péremption sur le lot"
    );

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn twenty_concurrent_purchase_orders_generate_gapless_numbers(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let fx = setup_fixtures(&pool).await?;

    let mut handles = Vec::with_capacity(20);
    for _ in 0..20 {
        let pool_clone = pool.clone();
        let supplier_id = fx.supplier;
        let warehouse_id = fx.warehouse;
        let user_id = fx.user;

        handles.push(tokio::spawn(async move {
            sqlx::query_scalar!(
                r#"
                INSERT INTO purchase_orders (
                    order_number, supplier_id, warehouse_id, created_by,
                    subtotal_centimes, vat_centimes, total_centimes
                )
                VALUES ('', $1, $2, $3, 100000, 18000, 118000)
                RETURNING order_number
                "#,
                supplier_id,
                warehouse_id,
                user_id
            )
            .fetch_one(&pool_clone)
            .await
        }));
    }

    let mut numbers = BTreeSet::new();
    for handle in handles {
        let order_number = handle.await??;
        assert!(
            numbers.insert(order_number.clone()),
            "Numéro de bon de commande en doublon détecté: {order_number}"
        );
    }

    assert_eq!(numbers.len(), 20);
    let year = chrono::Utc::now().format("%Y").to_string();
    let expected: BTreeSet<String> = (1..=20).map(|n| format!("BC-{year}-{n:04}")).collect();
    assert_eq!(
        numbers, expected,
        "Les 20 numéros BC doivent être strictement consécutifs et sans trou"
    );

    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn audit_log_hash_chain_is_valid_and_immutable_under_concurrency(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let fx = setup_fixtures(&pool).await?;

    let mut handles = Vec::with_capacity(15);
    for idx in 0..15 {
        let pool_clone = pool.clone();
        let actor_id = fx.user;
        handles.push(tokio::spawn(async move {
            let action = format!("TEST_EVENT_{idx:02}");
            let after = serde_json::json!({ "index": idx });
            sqlx::query_scalar!(
                r#"
                INSERT INTO audit_log (actor_id, action, resource_type, after_state)
                VALUES ($1, $2, 'system', $3)
                RETURNING id
                "#,
                actor_id,
                action,
                after
            )
            .fetch_one(&pool_clone)
            .await
        }));
    }

    let mut inserted_ids = Vec::with_capacity(15);
    for handle in handles {
        inserted_ids.push(handle.await??);
    }

    // Vérifie que la chaîne cryptographique SQL complète est valide
    let chain_ok = sqlx::query_scalar!("SELECT verify_audit_log_chain() AS \"ok!\"")
        .fetch_one(&pool)
        .await?;
    assert!(chain_ok, "verify_audit_log_chain() doit retourner TRUE");

    // Vérifie manuellement le chaînage séquentiel seq = 1..=15 et prev_hash == previous current_hash
    let rows = sqlx::query!(
        r#"
        SELECT seq, prev_hash, current_hash
        FROM audit_log
        ORDER BY seq ASC
        "#
    )
    .fetch_all(&pool)
    .await?;

    assert_eq!(rows.len(), 15);
    let mut expected_prev = "0".repeat(64);
    for (idx, row) in rows.iter().enumerate() {
        let expected_seq = i64::try_from(idx + 1)?;
        assert_eq!(row.seq, expected_seq);
        assert_eq!(row.prev_hash, expected_prev);
        assert_eq!(row.current_hash.len(), 64);
        expected_prev.clone_from(&row.current_hash);
    }

    // Vérifie l'immutabilité (UPDATE & DELETE refusés sur audit_log)
    let target_id = inserted_ids[0];
    let upd_err = sqlx::query("UPDATE audit_log SET action = 'FORGED' WHERE id = $1")
        .bind(target_id)
        .execute(&pool)
        .await;
    assert!(upd_err.is_err(), "UPDATE sur audit_log doit être refusé");

    let del_err = sqlx::query("DELETE FROM audit_log WHERE id = $1")
        .bind(target_id)
        .execute(&pool)
        .await;
    assert!(del_err.is_err(), "DELETE sur audit_log doit être refusé");

    Ok(())
}
