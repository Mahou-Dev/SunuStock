# SunuStock — Diagramme Entité-Relation (PostgreSQL 16)

Ce diagramme ER reflète exactement le schéma créé par les 11 migrations réversibles SQLx dans [`migrations/`](../migrations).

```mermaid
erDiagram
    users ||--o{ refresh_tokens : "possède"
    users ||--o{ user_warehouses : "est_affecté"
    warehouses ||--o{ user_warehouses : "autorise"
    users ||--o{ audit_log : "exécute"
    users ||--o{ stock_movements : "enregistre"
    users ||--o{ sales : "encaisse"
    users ||--o{ purchase_orders : "crée_ou_valide"
    users ||--o{ transfers : "initie_ou_reçoit"
    users ||--o{ supplier_payments : "initie"

    categories ||--o{ categories : "parent_famille"
    categories ||--o{ products : "classe"

    products ||--o{ product_batches : "se_décline_en"
    products ||--o{ stock_levels : "est_stocké"
    warehouses ||--o{ stock_levels : "héberge"
    product_batches ||--o{ stock_levels : "détaille_lot"

    products ||--o{ stock_movements : "concerne"
    warehouses ||--o{ stock_movements : "localise"
    product_batches ||--o{ stock_movements : "trace_lot"

    warehouses ||--o{ sales : "réalise"
    sales ||--|{ sale_lines : "contient"
    products ||--o{ sale_lines : "vendu_dans"
    warehouses ||--o{ offline_sync_conflicts : "arbitre"

    warehouses ||--o{ transfers : "source_ou_destination"
    transfers ||--|{ transfer_lines : "transporte"
    products ||--o{ transfer_lines : "transféré"
    product_batches ||--o{ transfer_lines : "lot_transféré"

    suppliers ||--o{ purchase_orders : "fournit"
    warehouses ||--o{ purchase_orders : "reçoit"
    purchase_orders ||--|{ purchase_order_lines : "détaille"
    products ||--o{ purchase_order_lines : "commandé"
    purchase_orders ||--o{ goods_receipts : "réceptionne"
    purchase_orders ||--o{ supplier_payments : "est_réglé_par"
    suppliers ||--o{ supplier_payments : "bénéficie"
    supplier_payments ||--o{ payment_status_history : "historise"

    products ||--o{ alert_rules : "cible_produit"
    categories ||--o{ alert_rules : "cible_catégorie"
    warehouses ||--o{ alert_rules : "cible_dépôt"
    alert_rules ||--o{ alerts : "déclenche"
    products ||--o{ alerts : "concerne"
    warehouses ||--o{ alerts : "localise"
    product_batches ||--o{ alerts : "péremption_lot"
    alerts ||--o{ notification_outbox : "met_en_file"

    users {
        uuid id PK
        citext email UK
        text password_hash
        user_role role
        boolean is_active
        smallint failed_login_attempts
        timestamptz locked_until
    }

    refresh_tokens {
        uuid id PK
        uuid user_id FK
        char64 token_hash UK
        uuid family_id
        uuid replaced_by_token_id FK
        timestamptz expires_at
        timestamptz revoked_at
    }

    categories {
        uuid id PK
        varchar code UK
        varchar name
        uuid parent_id FK
    }

    products {
        uuid id PK
        varchar sku UK
        varchar barcode UK
        varchar name
        uuid category_id FK
        unit_of_measure unit
        bigint avg_purchase_price_centimes
        bigint sale_price_centimes
        smallint vat_rate_bps
        numeric min_stock_threshold
        boolean is_perishable
        boolean is_archived
    }

    suppliers {
        uuid id PK
        varchar code UK
        varchar name
        varchar phone
        varchar wave_phone
        boolean is_active
    }

    warehouses {
        uuid id PK
        varchar code UK
        varchar name
        warehouse_type warehouse_type
        boolean is_active
    }

    user_warehouses {
        uuid user_id PK_FK
        uuid warehouse_id PK_FK
        timestamptz assigned_at
    }

    product_batches {
        uuid id PK
        uuid product_id FK
        varchar batch_number
        date expiry_date
        numeric received_quantity
        bigint unit_cost_centimes
    }

    stock_levels {
        uuid id PK
        uuid product_id FK
        uuid warehouse_id FK
        uuid batch_id FK
        numeric quantity
        bigint version
    }

    stock_movements {
        uuid id PK
        movement_type movement_type
        numeric quantity
        bigint unit_cost_centimes
        numeric balance_after
        uuid product_id FK
        uuid warehouse_id FK
        uuid batch_id FK
        text reason
        uuid user_id FK
        timestamptz occurred_at
    }

    sales {
        uuid id PK
        varchar receipt_number UK
        uuid warehouse_id FK
        uuid seller_id FK
        payment_method payment_method
        sale_status status
        bigint total_centimes
        uuid idempotency_key UK
        timestamptz sold_at
    }

    sale_lines {
        uuid id PK
        uuid sale_id FK
        uuid product_id FK
        numeric quantity
        bigint unit_price_centimes
        bigint unit_cost_centimes
        smallint discount_bps
        bigint line_total_centimes
    }

    offline_sync_conflicts {
        uuid id PK
        uuid client_sale_id
        uuid idempotency_key UK
        uuid warehouse_id FK
        uuid seller_id FK
        conflict_status status
    }

    transfers {
        uuid id PK
        varchar reference UK
        uuid source_warehouse_id FK
        uuid destination_warehouse_id FK
        transfer_status status
        uuid requested_by FK
        uuid received_by FK
    }

    transfer_lines {
        uuid id PK
        uuid transfer_id FK
        uuid product_id FK
        uuid batch_id FK
        numeric quantity
    }

    document_sequences {
        varchar doc_type PK
        smallint year PK
        integer last_value
    }

    purchase_orders {
        uuid id PK
        varchar order_number UK
        uuid supplier_id FK
        uuid warehouse_id FK
        purchase_order_status status
        bigint subtotal_centimes
        bigint vat_centimes
        bigint total_centimes
        uuid created_by FK
    }

    purchase_order_lines {
        uuid id PK
        uuid purchase_order_id FK
        uuid product_id FK
        numeric ordered_quantity
        numeric received_quantity
        bigint unit_cost_centimes
    }

    goods_receipts {
        uuid id PK
        uuid purchase_order_id FK
        uuid received_by FK
        varchar delivery_note_ref
        timestamptz received_at
    }

    supplier_payments {
        uuid id PK
        uuid purchase_order_id FK
        uuid supplier_id FK
        bigint amount_centimes
        payment_status status
        varchar wave_reference UK
        uuid idempotency_key UK
    }

    payment_status_history {
        uuid id PK
        uuid payment_id FK
        payment_status from_status
        payment_status to_status
        timestamptz changed_at
    }

    alert_rules {
        uuid id PK
        alert_rule_type rule_type
        uuid product_id FK
        uuid category_id FK
        uuid warehouse_id FK
        numeric min_threshold
        smallint days_before_expiry
    }

    alerts {
        uuid id PK
        uuid alert_rule_id FK
        alert_rule_type alert_type
        alert_severity severity
        alert_status status
        uuid product_id FK
        uuid warehouse_id FK
        uuid batch_id FK
        varchar deduplication_key
    }

    notification_outbox {
        uuid id PK
        uuid alert_id FK
        notification_channel channel
        varchar recipient
        outbox_status status
        smallint attempts
        timestamptz next_retry_at
    }

    audit_log {
        uuid id PK
        bigint seq UK
        uuid actor_id FK
        inet actor_ip
        varchar action
        varchar resource_type
        uuid resource_id
        char64 prev_hash
        char64 current_hash
        timestamptz occurred_at
    }
```
