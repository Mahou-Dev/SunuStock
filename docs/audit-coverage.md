# SunuStock — Matrice de Couverture d'Audit & Non-Répudiation (`RG-24`)

> **Branches** : `feature/audit` (P9), `feature/alerts` (P10), `feature/reports` (P12), `feature/supplier-payments` (P13), `feature/auth-session-hardening` (P15) · **Migrations** : `20261207104500_audit_consolidation`, `20261207121005_alerts_consolidation`, `20261208071000_supplier_payments_consolidation`  
> **Catalogue typé** : `AuditAction` (80 actions canoniques `dot.case` — zéro chaîne libre autorisée) dans [crates/domain/src/audit.rs](../crates/domain/src/audit.rs)

---

## 1. Principes architecturaux garantis

1. **Catalogue typé exhaustif (`AuditAction` / `AuditResourceType`)** : toute écriture dans `audit_log` passe obligatoirement par `AuditEvent::new(NewAuditEvent { ... })`. Aucune chaîne libre n'est acceptée au compilateur.
2. **Atomicité transactionnelle obligatoire (`AuditedTx`)** : toute mutation métier (`Auth`, `Utilisateurs`, `Catalogue`, `Fournisseurs`, `Bons de commande`, `Stock / Ventes / Transferts / Inventaires`) écrit son événement d'audit **dans la même transaction PostgreSQL**, toujours **en dernier avant `COMMIT`** afin de respecter strictement l'ordre de verrouillage global ([ADR-0004](adr/0004-gestion-concurrence-stock.md)) et minimiser la fenêtre de maintien du verrou de chaîne (`pg_advisory_xact_lock`). Si l'opération métier échoue → `0` ligne d'audit ; si l'écriture d'audit échoue → rollback intégral de l'opération métier.
3. **Rédaction obligatoire (`redact_json_value`)** : appliquée automatiquement et récursivement dans `AuditEvent::new` sur `before_state` et `after_state`. Toute clé contenant `password`, `passwd`, `secret`, `token`, `api_key`, `apikey`, `private_key`, `signing_key`, `authorization`, `cookie`, `credential`, `hmac`, `passphrase`, `pepper` ou `salt` (insensible à la casse) voit sa valeur remplacée par `"[REDACTED]"`.
4. **Chaînage cryptographique déterministe v2 (`SHA-256`)** :
   - Format : `SHA-256(prev_hash || canonical_json_utf8)` où `canonical_json_utf8` est un objet JSON canonique sans espace superflu, clés triées récursivement par ordre binaire UTF-8 (`BTreeMap` en Rust / `COLLATE "C"` dans `canonical_jsonb_text` en PostgreSQL), horodatage UTC fixe `YYYY-MM-DDTHH:MM:SS.ffffffZ` et IP sans masque CIDR (`host(actor_ip)`).
   - **Parité bit-à-bit prouvée** entre `sunustock_domain::compute_audit_hash_v2` (Rust) et `compute_audit_log_hash_v2` (PostgreSQL).
   - **Sérialisation concurrente** par `pg_advisory_xact_lock(hashtextextended('sunustock.audit_log.chain', 0))` dans le trigger `BEFORE INSERT` (`seq` strictement contigu `1..=N`, zéro trou, zéro fourche).
   - **Rétrocompatibilité sans mutation** : colonne `hash_version SMALLINT` (`1` pour les rares lignes historiques pré-migration 15, `2` par défaut pour toutes les nouvelles entrées).
5. **Défense en profondeur contre l'effacement** :
   - Triggers `BEFORE UPDATE OR DELETE` (`trg_audit_log_immutable`) et `BEFORE TRUNCATE` (`trg_audit_log_no_truncate`) sur `audit_log` (ainsi que `trg_stock_movements_no_truncate` sur `stock_movements`).
   - Rôle applicatif dédié non privilégié `sunustock_app` (`NOLOGIN NOSUPERUSER`) muni uniquement de `SELECT, INSERT` sur `audit_log` avec `REVOKE UPDATE, DELETE, TRUNCATE ON TABLE audit_log FROM sunustock_app, PUBLIC` (SQLSTATE `42501` `permission denied` avant même le trigger).
6. **API strictement lecture seule, Admin uniquement & auto-auditée** :
   - Routes `/api/v1/audit`, `/api/v1/audit/{id}`, `/api/v1/audit/verify`, `/api/v1/audit/export.csv` réservées à `Permission::AuditLogRead` (`Admin` uniquement → `403` pour `StockManager` et `Seller`, `405` sur `POST`/`PUT`/`PATCH`/`DELETE`).
   - Export CSV streaming O(1) (`Body::from_stream`, lots de 500 lignes, snapshot figé à `max_seq`) avec neutralisation OWASP anti-injection de formules (`=`, `+`, `-`, `@`, `\t`, `\r` préfixés par `'`).

---

## 2. Tableau exhaustif des actions auditées (80 actions × modules × tests)

| # | Action canonique (`AuditAction`) | Module | Ressource | Même TX (atomique) | `before_state` / `after_state` | Preuve / Test automatisé |
| :---: | :--- | :--- | :--- | :---: | :--- | :--- |
| 1 | `auth.login.success` | Auth (P5) | `user` | Oui (`complete_login_success`) | `after`: `role`, `family_id` | `auth_rbac::full_auth_lifecycle_*`, `audit::redaction_*` |
| 2 | `auth.login.failed` | Auth (P5) | `user` | Oui si utilisateur existant (`update_login_state`) ; autonome si email inconnu | `after`: `reason`, `failed_attempts` | `auth_rbac::full_auth_lifecycle_*`, `auth_rbac::lockout_*` |
| 3 | `auth.login.disabled` | Auth (P5) | `user` | Autonome (aucune mutation DB) | `after`: `reason: "account_disabled"` | `auth_rbac::rbac_denies_*` |
| 4 | `auth.login.locked` | Auth (P5) | `user` | Autonome (aucune mutation DB) | `after`: `locked_until` | `auth_rbac::lockout_*` |
| 5 | `auth.account.locked` | Auth (P5) | `user` | Oui (`update_login_state`, même TX que `auth.login.failed`) | `after`: `failed_attempts`, `locked_until` | `auth_rbac::lockout_*` |
| 6 | `auth.password.rehashed` | Auth / PQ | `user` | Oui (`update_password`) | `before`: `algorithm` · `after`: `algorithm` | `crypto_agility::transparent_argon2id_password_rehash_*` |
| 7 | `auth.refresh.rotated` | Auth (P5) | `refresh_token` | Oui (`rotate_with_grace`) | `after`: `family_id`, `jti` | `auth_rbac::full_auth_lifecycle_*`, `auth_rbac::concurrent_refresh_within_grace_*` |
| 7b | `auth.refresh.grace_accepted` | Auth (P15) | `refresh_token` | Oui (`rotate_with_grace`, `pg_advisory_xact_lock`) | `after`: `family_id`, `original_session_id`, `replacement_session_id`, `grace_seconds` | `auth_rbac::concurrent_refresh_within_grace_*`, `auth_service::tests::refresh_grace_window_*` |
| 8 | `auth.refresh.invalid` | Auth (P5) | `refresh_token` | Autonome (aucune mutation DB) | `after`: `reason` | `auth_rbac::full_auth_lifecycle_*` |
| 9 | `auth.refresh.expired` | Auth (P5) | `refresh_token` | Oui (`rotate_with_grace`) | `after`: `family_id` | `application::auth_service::tests` |
| 10 | `auth.refresh.reuse_detected` | Auth (P5) | `refresh_token` | Oui (`rotate_with_grace` / `revoke_reuse_incident`) | `after`: `family_id` | `auth_rbac::full_auth_lifecycle_*`, `auth_rbac::concurrent_refresh_within_grace_*` |
| 11 | `auth.logout` | Auth (P5) | `refresh_token` | Oui (`revoke_family`) | `after`: `family_id`, `sessions_revoked` | `auth_rbac::full_auth_lifecycle_*` |
| 12 | `auth.password.changed` | Auth (P5) | `user` | Oui (`update_password` + révocation sessions) | `after`: `self_service: true`, `sessions_revoked` | `auth_rbac::lockout_change_password_*` |
| 13 | `auth.password.change_failed` | Auth (P5) | `user` | Autonome (aucune mutation DB) | `after`: `reason: "invalid_current_password"` | `auth_rbac::lockout_change_password_*` |
| 14 | `user.created` | Utilisateurs (P5) | `user` | Oui (`create`) | `after`: `email`, `full_name`, `role`, `is_active` | `auth_rbac::rbac_denies_*`, `audit::redaction_*` |
| 15 | `user.role.changed` | Utilisateurs (P5) | `user` | Oui (`update_role`) | `before`: `role` · `after`: `role` | `auth_rbac::rbac_denies_*`, `audit::redaction_*`, `audit::bidirectional_atomicity_*` |
| 16 | `user.activated` | Utilisateurs (P5) | `user` | Oui (`update_active`) | `before`: `is_active: false` · `after`: `is_active: true` | `auth_rbac::rbac_denies_*` |
| 17 | `user.deactivated` | Utilisateurs (P5) | `user` | Oui (`update_active` + révocation sessions) | `before`: `is_active: true` · `after`: `is_active: false` | `auth_rbac::rbac_denies_*` |
| 18 | `user.password.reset` | Utilisateurs (P5) | `user` | Oui (`update_password` + révocation sessions) | `after`: `must_change_password: true`, `sessions_revoked` | `auth_rbac::lockout_change_password_*` |
| 19 | `user.admin_created_cli` | Utilisateurs (P5) | `user` | Oui (`create`) | `after`: `email`, `role: "admin"`, `source: "cli"` | `auth_rbac::full_auth_lifecycle_*`, `audit::redaction_*` |
| 20 | `category.created` | Catalogue (P6) | `category` | Oui (`AuditedTx`) | `after`: `code`, `name`, `parent_id` | `catalog::catalog_categories_crud_*`, `audit::fifty_concurrent_*` |
| 21 | `category.updated` | Catalogue (P6) | `category` | Oui (`AuditedTx`) | `before` / `after`: `code`, `name`, `parent_id` | `catalog::catalog_categories_crud_*` |
| 22 | `category.archived` | Catalogue (P6) | `category` | Oui (`AuditedTx`) | `before`: `archived_at: null` · `after`: `archived_at` | `catalog::catalog_categories_crud_*` |
| 23 | `category.deleted` | Catalogue (P6) | `category` | Oui (`AuditedTx`) | `before`: `code`, `name` · `after`: `deleted: true` | `catalog::catalog_categories_crud_*` |
| 24 | `product.created` | Catalogue (P6) | `product` | Oui (`AuditedTx`) | `after`: `sku`, `name`, `sale_price_centimes`, `vat_rate_bps` | `catalog::catalog_products_crud_*`, `audit::bidirectional_atomicity_*` |
| 25 | `product.updated` | Catalogue (P6) | `product` | Oui (`AuditedTx`) | `before` / `after`: champs métier produit | `catalog::catalog_products_crud_*` |
| 26 | `product.archived` | Catalogue (P6) | `product` | Oui (`AuditedTx`) | `before`: `is_archived: false` · `after`: `is_archived: true` | `catalog::catalog_products_crud_*` |
| 27 | `product.restored` | Catalogue (P6) | `product` | Oui (`AuditedTx`) | `before`: `is_archived: true` · `after`: `is_archived: false` | `catalog::catalog_products_crud_*` |
| 28 | `product.photo.updated` | Catalogue (P6) | `product` | Oui (`AuditedTx`) | `before`: `photo_url` · `after`: `photo_url` | `catalog::photo_upload_security_*` |
| 29 | `product.photo.deleted` | Catalogue (P6) | `product` | Oui (`AuditedTx`) | `before`: `photo_url` · `after`: `photo_url: null` | `catalog::photo_upload_security_*` |
| 30 | `supplier.created` | Approvisionnement (P7) | `supplier` | Oui (`AuditedTx`) | `after`: `code`, `name`, `phone`, `email` | `purchasing::suppliers_crud_*`, `audit::bidirectional_atomicity_*` |
| 31 | `supplier.updated` | Approvisionnement (P7) | `supplier` | Oui (`AuditedTx`) | `before` / `after`: champs fournisseur | `purchasing::suppliers_crud_*` |
| 32 | `supplier.archived` | Approvisionnement (P7) | `supplier` | Oui (`AuditedTx`) | `before`: `archived_at: null` · `after`: `archived_at` | `purchasing::suppliers_crud_*` |
| 33 | `supplier.deleted` | Approvisionnement (P7) | `supplier` | Oui (`AuditedTx`) | `before`: `code`, `name` · `after`: `deleted: true` | `purchasing::suppliers_crud_*` |
| 34 | `purchase_order.created` | Approvisionnement (P7) | `purchase_order` | Oui (`PgPurchasingUnitOfWork`) | `after`: `order_number`, `status`, `total_ttc_centimes` | `purchasing::full_purchase_order_lifecycle_*`, `audit::full_audit_scenario_*` |
| 35 | `purchase_order.updated` | Approvisionnement (P7) | `purchase_order` | Oui (`PgPurchasingUnitOfWork`) | `before` / `after`: `version`, `total_ttc_centimes`, `lines_count` | `purchasing::full_purchase_order_lifecycle_*` |
| 36 | `purchase_order.validated` | Approvisionnement (P7) | `purchase_order` | Oui (`PgPurchasingUnitOfWork`) | `before`: `status: "draft"` · `after`: `status: "validated"` | `purchasing::full_purchase_order_lifecycle_*`, `audit::full_audit_scenario_*` |
| 37 | `purchase_order.cancelled` | Approvisionnement (P7) | `purchase_order` | Oui (`PgPurchasingUnitOfWork`) | `before`: `status` · `after`: `status: "cancelled"`, `reason` | `purchasing::illegal_transitions_*` |
| 38 | `purchase_order.received` | Approvisionnement (P7) | `purchase_order` | Oui (`PgPurchasingUnitOfWork`) | `before`: `status` · `after`: `status`, `receipt_id`, `lines` | `purchasing::full_purchase_order_lifecycle_*`, `audit::full_audit_scenario_*` |
| 39 | `purchase_order.receive_close_remainder` | Approvisionnement (P7) | `purchase_order` | Oui (`PgPurchasingUnitOfWork`) | `before`: `status` · `after`: `close_remainder_reason`, `ordered_vs_received` | `purchasing::illegal_transitions_close_remainder_*` |
| 40 | `purchase_order.settled` | Approvisionnement (P7) | `purchase_order` | Oui (`PgPurchasingUnitOfWork`) | `before`: `status: "received"` · `after`: `status: "settled"` | `purchasing::illegal_transitions_close_remainder_*` |
| 41 | `sale.created` | Stock & Ventes (P8/P9) | `sale` | Oui (`PgStockUnitOfWork`) | `after`: `sale_number`, `warehouse_id`, `payment_method`, `total_ttc_centimes`, `lines_count` | `audit::full_audit_scenario_*`, `audit::bidirectional_atomicity_*` |
| 42 | `sale.below_cump_discount` | Stock & Ventes (P8) | `sale` | Oui (`PgStockUnitOfWork`, même TX que `sale.created`) | `after`: `product_id`, `effective_unit_price_centimes`, `cump_centimes` | `stock::rbac_seller_scope_cump_hidden_discount_and_archived_product` |
| 43 | `stock.output.breakage` | Stock (P8/P9) | `stock_level` | Oui (`PgStockUnitOfWork`) | `before`: `warehouse_balance_millis` · `after`: `signed_quantity_millis`, `warehouse_balance_millis`, `reason`, `comment` | `audit::full_audit_scenario_*`, `stock::fefo_allocates_*` |
| 44 | `stock.output.theft` | Stock (P8/P9) | `stock_level` | Oui (`PgStockUnitOfWork`) | `before`: `warehouse_balance_millis` · `after`: `signed_quantity_millis`, `warehouse_balance_millis`, `reason`, `comment` | `stock::rbac_seller_scope_*` |
| 45 | `stock.adjustment` | Stock (P8/P9) | `stock_level` | Oui (`PgStockUnitOfWork`) | `before`: `warehouse_balance_millis` · `after`: `quantity_delta_millis`, `warehouse_balance_millis`, `reason` | `audit::bidirectional_atomicity_*`, `stock::seed_and_mixed_operations_*` |
| 46 | `transfer.created` | Transferts (P8) | `transfer` | Oui (`PgStockUnitOfWork`) | `after`: `transfer_number`, `source_warehouse_id`, `dest_warehouse_id`, `status` | `stock::transfer_and_inventory_atomicity_rollback_*` |
| 47 | `transfer.received` | Transferts (P8) | `transfer` | Oui (`PgStockUnitOfWork`) | `before`: `status: "in_transit"` · `after`: `status: "received"` | `stock::crossed_concurrent_transfers_*` |
| 48 | `transfer.cancelled` | Transferts (P8) | `transfer` | Oui (`PgStockUnitOfWork`) | `before`: `status: "in_transit"` · `after`: `status: "cancelled"`, `reason` | `stock::seed_and_mixed_operations_*` |
| 49 | `inventory.opened` | Inventaires (P8) | `inventory_session` | Oui (`PgStockUnitOfWork`) | `after`: `session_number`, `warehouse_id`, `status: "open"` | `audit::full_audit_scenario_*`, `stock::transfer_and_inventory_*` |
| 50 | `inventory.counts_recorded` | Inventaires (P8/P9) | `inventory_session` | Oui (`PgStockUnitOfWork`) | `before`: `status` · `after`: `status: "counting"`, `counted_lines` | `audit::full_audit_scenario_*` |
| 51 | `inventory.validated` | Inventaires (P8) | `inventory_session` | Oui (`PgStockUnitOfWork`) | `before`: `status: "counting"` · `after`: `status: "validated"`, `total_variance_value_centimes` | `stock::seed_and_mixed_operations_*` |
| 52 | `inventory.cancelled` | Inventaires (P8) | `inventory_session` | Oui (`PgStockUnitOfWork`) | `before`: `status` · `after`: `status: "cancelled"`, `reason` | `stock::seed_and_mixed_operations_*` |
| 53 | `audit.list` | Audit (P9) | `audit_log` | Auto-audit (`AuditService::list_events`) | `after`: filtres appliqués, `order`, `limit`, `returned_count` | `audit::full_audit_scenario_*` |
| 54 | `audit.read` | Audit (P9) | `audit_log` | Auto-audit (`AuditService::get_event_detail`) | `after`: `viewed_seq`, `viewed_action`, `viewed_resource_type` | `audit::full_audit_scenario_*`, `audit::redaction_*` |
| 55 | `audit.verify` | Audit (P9) | `audit_log` | Auto-audit (`AuditService::verify_integrity`) | `after`: `from_seq`, `to_seq`, `status`, `checked_count`, `first_anomaly_seq` | `audit::tampering_detection_*`, `audit::full_audit_scenario_*` |
| 56 | `audit.export_csv` | Audit (P9) | `audit_log` | Auto-audit (`AuditService::prepare_csv_export`) | `after`: filtres appliqués, `order`, `snapshot_max_seq` | `audit::csv_export_neutralizes_*` |
| 57 | `system.seed_initialized` | Système / Seed | `system` | Transaction SQL `scripts/seed.sql` | `after`: métadonnées d'initialisation | `audit::audit_log_rejects_*`, `stock::seed_and_mixed_operations_*` |
| 58 | `alert_rule.created` | Alertes (P10) | `alert_rule` | Oui (`AuditedTx`) | `after`: `rule_type`, périmètre, seuils, `channels`, destinataires | `alerts::rbac_seller_banner_isolation_*` |
| 59 | `alert_rule.updated` | Alertes (P10) | `alert_rule` | Oui (`AuditedTx`) | `before` / `after`: seuils, `channels`, destinataires, `is_active` | `alerts::rbac_seller_banner_isolation_*` |
| 60 | `alert_rule.deleted` | Alertes (P10) | `alert_rule` | Oui (`AuditedTx`) | `before`: snapshot règle · `after`: `deleted: true` | `alerts::rbac_seller_banner_isolation_*` |
| 61 | `alert.acknowledged` | Alertes (P10) | `alert` | Oui (`AuditedTx`) | `before`: `status: "open"` · `after`: `status: "acknowledged"`, `acknowledged_by` | `alerts::rbac_seller_banner_isolation_*` |
| 62 | `alert.opened_auto` | Worker Alertes (P10) | `alert` | Oui (TX moteur `PgAlertEvaluationEngine`, **acteur système `actor_id = NULL`**, écrit en dernier `ADR-0004`) | `after`: `alert_type`, `severity`, `product_id`, `warehouse_id`, `batch_id`, `dedup_key` | `alerts::expiry_clock_advancement_*`, `alerts::deduplication_100_concurrent_*` |
| 63 | `alert.resolved_auto` | Worker Alertes (P10) | `alert` | Oui (TX moteur `PgAlertEvaluationEngine`, **acteur système `actor_id = NULL`**, écrit en dernier `ADR-0004`) | `before`: `status`, `alert_type` · `after`: `status: "resolved"`, `reason` | `alerts::expiry_clock_advancement_*`, `alerts::po_reception_resolves_alert_*` |
| 64 | `notification.retried` | Notifications (P10) | `notification` | Oui (`AuditedTx`, Admin uniquement) | `before`: `status: "failed"`, `attempts` · `after`: `status: "pending"`, `attempts: 0` | `alerts::sms_retry_wiremock_*` |
| 65 | `report.inventory.export_pdf` | Exports (P12) | `report` | Non (lecture cliché `REPEATABLE READ READ ONLY` puis `audit_log.append` en succès ou échec) | `after`: `format: "pdf"`, `as_of_date`, `warehouse_id`, `category_id`, `row_count`, `bytes_len` (ou `error` + `outcome = "failure"`) | `reports::inventory_pdf_xlsx_*`, `reports::row_bounds_*` |
| 66 | `report.inventory.export_xlsx` | Exports (P12) | `report` | Non (lecture cliché `REPEATABLE READ READ ONLY` puis `audit_log.append`) | `after`: `format: "xlsx"`, `as_of_date`, `warehouse_id`, `category_id`, `row_count`, `bytes_len` | `reports::inventory_pdf_xlsx_*`, `reports::rbac_seller_403_*` |
| 67 | `purchase_order.export_pdf` | Exports (P12) | `purchase_order` | Non (lecture cliché `REPEATABLE READ READ ONLY` puis `audit_log.append`) | `after`: `format: "pdf"`, `order_number`, `status`, `warehouse_id`, `row_count`, `bytes_len` | `reports::po_pdf_watermarks_glyphs_*` |
| 68 | `report.products.export_xlsx` | Exports (P12) | `report` | Non (lecture cliché `REPEATABLE READ READ ONLY` puis `audit_log.append`) | `after`: `format: "xlsx"`, `include_archived`, `category_id`, `warehouse_id`, `row_count`, `bytes_len` | `reports::all_xlsx_exports_*`, `reports::row_bounds_*` |
| 69 | `report.stock_movements.export_xlsx` | Exports (P12) | `report` | Non (lecture cliché `REPEATABLE READ READ ONLY` puis `audit_log.append`) | `after`: `format: "xlsx"`, `from`, `to`, `warehouse_id`, `product_id`, `movement_type`, `row_count`, `bytes_len` | `reports::all_xlsx_exports_*` |
| 70 | `report.purchase_orders.export_xlsx` | Exports (P12) | `report` | Non (lecture cliché `REPEATABLE READ READ ONLY` puis `audit_log.append`) | `after`: `format: "xlsx"`, `from`, `to`, `warehouse_id`, `supplier_id`, `status`, `row_count`, `bytes_len` | `reports::all_xlsx_exports_*` |
| 71 | `report.analytics.export_xlsx` | Exports (P12) | `report` | Non (agrégation P11 `AnalyticsService` puis `audit_log.append`) | `after`: `format: "xlsx"`, `from`, `to`, `warehouse_id`, `dormant_days`, `forecast_window_days`, `row_count`, `bytes_len` | `reports::all_xlsx_exports_*` |
| 72 | `payment.initiated` | Paiements Wave (P13) | `supplier_payment` | Non (`PgSupplierPaymentUnitOfWork::reserve_payment` sous verrous `ADR-0004`) | `after`: `purchase_order_id`, `supplier_id`, `amount_centimes`, `status`, `sub_status`, `recipient_phone`, `recent_phone_change_flagged`, `simulated` | `payments::full_mock_cycle_*` & `payments::wave_phone_change_within_24h_*` |
| 73 | `payment.confirmed` | Paiements Wave (P13) | `supplier_payment` | Non (`PgSupplierPaymentUnitOfWork::{finalize_gateway_initiation,apply_wave_webhook,apply_reconciliation}`) | `after`: `status`, `sub_status`, `wave_reference`, `settled_at`, `source` | `payments::full_mock_cycle_*` |
| 74 | `payment.failed` | Paiements Wave (P13) | `supplier_payment` | Non (`PgSupplierPaymentUnitOfWork::{fail_gateway_initiation,apply_wave_webhook}`, `outcome: failure`) | `after`: `status`, `sub_status`, `failure_reason` | `payments::wiremock_wave_sandbox_*` & `payments::missing_wave_phone_*` |
| 75 | `payment.disputed` | Paiements Wave (P13) | `supplier_payment` | Non (`PgSupplierPaymentUnitOfWork::open_dispute`, bloqué si BC `settled`) | `after`: `status`, `sub_status`, `dispute_reason` | `payments::partial_payments_dispute_*` |
| 76 | `payment.dispute_resolved` | Paiements Wave (P13) | `supplier_payment` | Non (`PgSupplierPaymentUnitOfWork::resolve_dispute`) | `after`: `outcome`, `status`, `sub_status`, `resolution_reason` | `payments::partial_payments_dispute_*` |
| 77 | `payment.reconciled` | Paiements Wave (P13) | `supplier_payment` | Non (`PgSupplierPaymentUnitOfWork::apply_reconciliation`, acteur humain ou `NULL` worker) | `after`: `changed`, `gateway_status`, `sub_status`, `wave_reference` | `payments::worker_reconciles_orphan_*` |
| 78 | `payment.webhook_received` | Paiements Wave (P13) | `webhook` | Non (`apply_wave_webhook` ou `record_standalone_audit`, acteur `NULL`, sans secret) | `after`: `event_id`, `event_type`, `outcome`, `payload_sha256` | `payments::webhook_security_hardening_*` |
| 79 | `payment.security_anomaly` | Paiements Wave (P13) | `supplier_payment` | Non (`apply_wave_webhook` / `reserve_payment`, `outcome: failure`, alerte Admin sur discordance ou modification `wave_phone < 24 h`) | `after`: `reason`, `event_id` / `recent_phone_change_flagged` | `payments::webhook_security_hardening_*` & `payments::wave_phone_change_within_24h_*` |

> **Note sur la traçabilité des exports PDF / XLSX (P12)** : chaque génération s'appuie sur un cliché PostgreSQL `BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY` (sans verrou d'écriture), suivi d'un enregistrement `audit_log` daté contenant les filtres appliqués, le nombre de lignes et la taille binaire produite (`outcome = 'success'`). Si le rendu binaire échoue après lecture du snapshot, l'échec est journalisé via `tracing::error!` ET persisté dans `audit_log` sous la même action avec `outcome = 'failure'` et le détail d'erreur expurgé.

> **Note sur les acteurs système (`actor_id = NULL`, Amendement 10)** : les créations (`alert.opened_auto`) et résolutions automatiques (`alert.resolved_auto`) déclenchées par le worker d'arrière-plan (`sunustock-worker`, outbox `domain_events_outbox` ou balayage quotidien `07:00 Africa/Dakar`) sont enregistrées dans la même transaction PostgreSQL avec `actor_id = NULL` et `insert_audit_event_in_tx` exécuté en dernier avant `COMMIT` (conformément à l'ordre canonique de verrouillage `ADR-0004` : `products FOR KEY SHARE` → `stock_levels` → `alerts` → `notification_outbox` → `audit_log`).

---

## 3. Modules à venir (extensions prévues)

Les futurs modules (Synchronisation hors-ligne — P14+) ajouteront leurs variantes dédiées directement dans `AuditAction` (ex. `sync.conflict.resolved`) et utiliseront obligatoirement `AuditedTx` / `insert_audit_event_in_tx` dans la transaction métier correspondante. Le module Paiements fournisseurs Wave (`P13`) est désormais couvert par les actions `72` à `79` (`payment.*`) et l'audit des changements de `suppliers.wave_phone`.
