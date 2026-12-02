# SunuStock — Diagramme de classes du domaine

Ce diagramme représente les agrégats, entités et objets-valeurs principaux du crate pur `sunustock-domain` (sans aucune dépendance technique SQLx/Axum).

```mermaid
classDiagram
    %% ===== OBJETS-VALEURS =====
    class Money {
        <<ValueObject>>
        +i64 amount_centimes
        +checked_add(Money) Result~Money~
        +checked_sub(Money) Result~Money~
        +round_fcfa() Money
        +extract_vat(VatRate) Money
    }

    class Barcode {
        <<ValueObject>>
        +String ean13
        +parse(str) Result~Barcode~
        +verify_checksum() bool
    }

    class Quantity {
        <<ValueObject>>
        +i64 millis
        +is_zero() bool
        +checked_add(Quantity) Result~Quantity~
        +checked_sub(Quantity) Result~Quantity~
        +convert_pack(Quantity) Result~Quantity~
    }

    class VatRate {
        <<ValueObject>>
        +u16 basis_points
    }

    %% ===== CATALOGUE =====
    class Category {
        <<AggregateRoot>>
        +Uuid id
        +String name
        +Option~Uuid~ parent_id
        +bool is_family()
    }

    class Product {
        <<AggregateRoot>>
        +Uuid id
        +String sku
        +Option~Barcode~ barcode
        +String name
        +Option~String~ photo_url
        +UnitOfMeasure unit
        +bool allow_fractional
        +Option~Quantity~ pack_factor
        +Money sale_price_ttc
        +VatRate vat_rate
        +Money weighted_avg_cost
        +bool is_perishable
        +Quantity default_min_threshold
        +bool is_active
        +recalculate_cump(Quantity, Quantity, Money) Money
    }

    %% ===== STOCK & MULTI-DEPOTS =====
    class Warehouse {
        <<AggregateRoot>>
        +Uuid id
        +String code
        +String name
        +WarehouseType kind
        +bool is_active
    }

    class StockBatch {
        <<AggregateRoot>>
        +Uuid id
        +Uuid product_id
        +Uuid warehouse_id
        +String batch_number
        +Option~NaiveDate~ expiry_date
        +Quantity available_qty
        +Money unit_cost
        +i64 version
        +is_expired(NaiveDate) bool
        +credit(Quantity) Result~Quantity~
        +debit(Quantity) Result~Quantity~
    }

    class StockMovement {
        <<AggregateRoot>>
        +Uuid id
        +MovementType kind
        +Direction direction
        +Quantity quantity
        +Money unit_cost_snapshot
        +Quantity balance_after
        +Option~String~ reason
        +Uuid actor_id
        +DateTime occurred_at
    }

    class StockTransfer {
        <<AggregateRoot>>
        +Uuid id
        +String reference
        +Uuid source_warehouse_id
        +Uuid destination_warehouse_id
        +Uuid actor_id
        +DateTime executed_at
        +validate_distinct_warehouses() Result~Unit~
    }

    %% ===== APPROVISIONNEMENT & PAIEMENTS =====
    class Supplier {
        <<AggregateRoot>>
        +Uuid id
        +String name
        +String phone
        +Option~String~ wave_phone
        +bool is_active
    }

    class PurchaseOrder {
        <<AggregateRoot>>
        +Uuid id
        +String order_number
        +PurchaseOrderStatus status
        +Money total_amount
        +Uuid created_by
        +Option~Uuid~ validated_by
        +validate(Uuid) Result~Unit~
        +record_receipt(GoodsReceipt) Result~Unit~
        +close_remainder(Uuid) Result~Unit~
        +mark_settled() Result~Unit~
        +cancel(String) Result~Unit~
    }

    class PurchaseOrderLine {
        <<Entity>>
        +Uuid id
        +Uuid product_id
        +Quantity ordered_qty
        +Quantity received_qty
        +Money unit_cost
        +remaining_qty() Quantity
    }

    class SupplierPayment {
        <<AggregateRoot>>
        +Uuid id
        +Money amount
        +SupplierPaymentStatus status
        +Uuid idempotency_key
        +Option~String~ wave_tx_id
        +Option~String~ dispute_reason
        +mark_paid(String) Result~Unit~
        +mark_disputed(String) Result~Unit~
    }

    %% ===== VENTES & HORS-LIGNE =====
    class Sale {
        <<AggregateRoot>>
        +Uuid id
        +String receipt_number
        +PaymentMethod payment_method
        +SaleStatus status
        +Money total_ttc
        +Money total_vat
        +Money total_discount
        +Uuid idempotency_key
        +SaleOrigin origin
        +DateTime sold_at
        +apply_return(Uuid, Quantity, String) Result~Unit~
    }

    class SaleLine {
        <<Entity>>
        +Uuid id
        +Uuid product_id
        +Quantity quantity
        +Money unit_price_ttc
        +u16 discount_bps
        +Money line_total_ttc
    }

    class OfflineSyncConflict {
        <<AggregateRoot>>
        +Uuid id
        +Uuid client_sale_id
        +Uuid idempotency_key
        +String conflict_reason
        +ConflictStatus status
        +resolve(Uuid, ConflictStatus, String) Result~Unit~
    }

    %% ===== ALERTES & ADMIN =====
    class AlertRule {
        <<AggregateRoot>>
        +Uuid id
        +Quantity min_threshold
        +u16 expiry_warning_days
        +u16 expiry_critical_days
        +bool notify_email
        +bool notify_sms
    }

    class AlertNotification {
        <<AggregateRoot>>
        +Uuid id
        +AlertType kind
        +Severity severity
        +Channel channel
        +AlertStatus status
        +String deduplication_key
        +acknowledge(Uuid) Result~Unit~
    }

    class User {
        <<AggregateRoot>>
        +Uuid id
        +String full_name
        +String email
        +Role role
        +bool is_active
        +can_apply_discount(u16) bool
    }

    class AuditLog {
        <<AggregateRoot>>
        +Uuid id
        +Uuid actor_id
        +String action
        +String entity_type
        +Uuid entity_id
        +DateTime occurred_at
    }

    %% ===== RELATIONS =====
    Category "0..1" --> "0..*" Category : parent_id
    Category "1" --> "0..*" Product : classe
    Product ..> Money : utilise
    Product ..> Barcode : identifie
    Product ..> Quantity : seuil
    Product ..> VatRate : applique

    Product "1" --> "0..*" StockBatch : stocké_en
    Warehouse "1" --> "0..*" StockBatch : héberge
    StockBatch "1" --> "0..*" StockMovement : tracé_par
    StockTransfer "1" --> "2..*" StockMovement : génère_OUT_IN
    Warehouse "1" --> "0..*" StockTransfer : source_ou_cible

    Supplier "1" --> "0..*" PurchaseOrder : reçoit
    Warehouse "1" --> "0..*" PurchaseOrder : destination
    PurchaseOrder "1" *-- "1..*" PurchaseOrderLine : contient
    PurchaseOrder "1" --> "0..1" SupplierPayment : réglé_par
    PurchaseOrder "1" --> "0..*" StockMovement : réceptionne

    Warehouse "1" --> "0..*" Sale : encaisse
    User "1" --> "0..*" Sale : vend
    Sale "1" *-- "1..*" SaleLine : détaille
    Sale "1" --> "1..*" StockMovement : décrémente
    Warehouse "1" --> "0..*" OfflineSyncConflict : concerne

    Product "1" --> "0..*" AlertRule : surveille
    Warehouse "1" --> "0..*" AlertRule : paramètre
    AlertRule "0..1" --> "0..*" AlertNotification : émet

    User "1" --> "0..*" StockMovement : exécute
    User "1" --> "0..*" AuditLog : audité_dans
    User "0..*" --> "0..*" Warehouse : affecté_à
```
