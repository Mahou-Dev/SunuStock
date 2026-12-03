# SunuStock — Documentation Base de Données (PostgreSQL 16)

> **Migrations réversibles** : [`migrations/`](../migrations) (11 migrations thématiques `.up.sql` / `.down.sql`)  
> **Diagramme ER** : [er-diagram.md](er-diagram.md) · **Modèle de domaine** : [domain-model.md](domain-model.md)

---

## 1. Conventions DBA retenues

- **Clés primaires** : `UUID DEFAULT gen_random_uuid()` (accepte également les UUIDv7 fournis par l'application ou la PWA hors-ligne).
- **Montants FCFA (`RG-01`)** : `BIGINT` en centimes de FCFA (1 FCFA = 100 centimes), avec `CHECK >= 0`. Aucune colonne flottante (`REAL`/`DOUBLE PRECISION`).
- **Quantités (`RG-05`)** : `NUMERIC(14, 3)` (3 décimales pour câbles au mètre, clous/riz au kg, unités entières pour sacs/boîtes).
- **Horodatages** : `TIMESTAMPTZ` stockés en UTC.
- **Unicité sur `NULL` (PostgreSQL 16)** : `UNIQUE NULLS NOT DISTINCT` sur `stock_levels(product_id, warehouse_id, batch_id)` et `transfer_lines(transfer_id, product_id, batch_id)`.

---

## 2. Justification exhaustive des index

| Index | Table | Colonnes / Condition | Requête ou règle servie |
| :--- | :--- | :--- | :--- |
| `idx_users_role_active` | `users` | `(role) WHERE is_active AND deleted_at IS NULL` | Comptage rapide des Administrateurs actifs (garde-fou anti-suppression du dernier Admin) et filtrage RBAC (`RG-23`). |
| `idx_refresh_tokens_user_active` | `refresh_tokens` | `(user_id, expires_at) WHERE revoked_at IS NULL` | Révocation en masse des tokens actifs lors d'un `change-password`, `reset-password` ou désactivation (`ADR-0003`). |
| `idx_refresh_tokens_family` | `refresh_tokens` | `(family_id)` | Révocation instantanée de toute une famille de refresh tokens en cas de réutilisation frauduleuse (`ADR-0003`). |
| `idx_categories_parent` | `categories` | `(parent_id) WHERE deleted_at IS NULL` | Construction de l'arborescence Famille → Sous-famille et contrôle du trigger anti-cycle (`RG-04`). |
| `uq_products_barcode_active` | `products` | `UNIQUE (barcode) WHERE barcode IS NOT NULL AND is_archived = FALSE` | Lookup douchette code-barres EAN-13 < 5 ms et garantie d'unicité parmi les produits actifs (`RG-03`, `RG-25`). |
| `idx_products_name_trgm` | `products` | `GIN (name gin_trgm_ops)` | Recherche plein texte insensible aux fautes / sous-chaînes (`ILIKE '%ciment%'`) au comptoir (`US-CAT-04`). |
| `idx_products_category_active` | `products` | `(category_id) WHERE is_archived = FALSE` | Filtrage catalogue par sous-famille et blocage d'archivage de catégorie non vide (`RG-25`). |
| `idx_suppliers_name_trgm` | `suppliers` | `GIN (name gin_trgm_ops)` | Autocomplétion rapide fournisseur lors de la saisie des bons de commande (`US-APP-01`). |
| `idx_warehouses_active` | `warehouses` | `(warehouse_type) WHERE is_active AND deleted_at IS NULL` | Sélection des dépôts actifs (magasin principal / entrepôt) dans les formulaires (`RG-26`). |
| `idx_user_warehouses_warehouse` | `user_warehouses` | `(warehouse_id)` | Liste des vendeurs affectés à un dépôt donné (`RG-23`). |
| `idx_product_batches_expiry` | `product_batches` | `(expiry_date, product_id) WHERE expiry_date IS NOT NULL` | Job quotidien de détection des péremptions J-30, J-7 et lots expirés (`RG-19`), et jointure FEFO (`RG-09`). |
| `idx_stock_levels_active_fefo` | `stock_levels` | `(product_id, warehouse_id, batch_id) WHERE quantity > 0` | Verrouillage rapide `SELECT ... FOR UPDATE` des lots disponibles lors d'une vente comptoir ou transfert (`ADR-0004`). |
| `idx_stock_movements_reference` | `stock_movements` | `(reference_type, reference_id) WHERE reference_id IS NOT NULL` | Retrouver immédiatement tous les mouvements générés par un BC, une vente ou un transfert (`RG-07`). |
| `idx_sales_warehouse_sold_at` | `sales` | `(warehouse_id, sold_at DESC)` | Historique des ventes par dépôt et alimentation de la vue `v_daily_sales` (`US-ANA-01`). |
| `idx_sales_seller_sold_at` | `sales` | `(seller_id, sold_at DESC)` | Récapitulatif de caisse journalier du Vendeur (`permissions-matrix.md`). |
| `idx_sale_lines_sale` | `sale_lines` | `(sale_id)` | Chargement des lignes d'un reçu et agrégation CTE de `v_daily_sales`. |
| `idx_sale_lines_product` | `sale_lines` | `(product_id)` | Calcul du Top 10 des ventes sur le tableau de bord (`US-ANA-01`). |
| `idx_offline_sync_conflicts_pending` | `offline_sync_conflicts` | `(warehouse_id, created_at DESC) WHERE status = 'pending_arbitration'` | File d'arbitrage des conflits hors-ligne PWA pour le Gestionnaire (`RG-22`, `ADR-0005`). |
| `idx_transfers_status_created` | `transfers` | `(status, created_at DESC)` | Suivi des transferts en transit / reçus (`RG-16`). |
| `idx_transfers_warehouses` | `transfers` | `(source_warehouse_id, destination_warehouse_id)` | Filtrage des transferts par dépôt source ou cible. |
| `idx_purchase_orders_supplier` | `purchase_orders` | `(supplier_id, created_at DESC)` | Historique des commandes par fournisseur (`US-APP-02`). |
| `idx_purchase_order_lines_po` | `purchase_order_lines` | `(purchase_order_id)` | Chargement et verrouillage des lignes d'un BC lors de la réception (`RG-15`). |
| `idx_goods_receipts_po` | `goods_receipts` | `(purchase_order_id, received_at DESC)` | Historique des livraisons partielles d'un BC (`RG-15`). |
| `uq_supplier_payments_paid_po` | `supplier_payments` | `UNIQUE (purchase_order_id) WHERE status = 'paid'` | Garantit qu'un bon de commande ne peut jamais être payé deux fois (`RG-20`). |
| `idx_supplier_payments_status` | `supplier_payments` | `(status, initiated_at DESC)` | Suivi des règlements `pending` et `dispute` (`US-PAY-04`). |
| `idx_payment_status_history_payment` | `payment_status_history` | `(payment_id, changed_at ASC)` | Audit chronologique des transitions de paiement Wave. |
| `idx_alert_rules_active_type` | `alert_rules` | `(rule_type, warehouse_id) WHERE is_active = TRUE` | Résolution rapide des seuils applicables après chaque sortie de stock (`RG-18`). |
| `uq_alerts_open_dedup` | `alerts` | `UNIQUE (deduplication_key) WHERE status = 'open'` | Déduplication stricte empêchant le spam tant qu'une alerte reste ouverte (`RG-18`, `RG-19`). |
| `idx_notification_outbox_poll` | `notification_outbox` | `(next_retry_at ASC) WHERE status IN ('pending', 'failed')` | Dépilement ultra-rapide par `sunustock-worker` avec `SELECT ... FOR UPDATE SKIP LOCKED` (`ADR-0004`). |
| `idx_audit_log_occurred` | `audit_log` | `(occurred_at DESC)` | Consultation paginée chronologique du journal d'audit Admin (`US-ADM-04`). |
| `idx_audit_log_actor` | `audit_log` | `(actor_id, occurred_at DESC) WHERE actor_id IS NOT NULL` | Enquête anti-fraude sur les actions d'un utilisateur spécifique (`RG-24`). |
| `idx_audit_log_resource` | `audit_log` | `(resource_type, resource_id, occurred_at DESC)` | Historique complet d'une entité (produit, BC, utilisateur). |
| `idx_stock_movements_product_date` | `stock_movements` | `(product_id, occurred_at DESC)` | **Reporting** : fiche de stock chronologique d'un produit (`US-ANA-02`). |
| `idx_stock_movements_warehouse_date` | `stock_movements` | `(warehouse_id, occurred_at DESC)` | **Reporting** : journal des mouvements d'un dépôt (`US-ANA-02`). |
| `idx_stock_movements_type_date` | `stock_movements` | `(movement_type, occurred_at DESC)` | **Reporting** : analyse des pertes (`breakage`, `theft`) et démarque par période (`US-ANA-04`). |
| `idx_purchase_orders_status_date` | `purchase_orders` | `(status, created_at DESC)` | **Reporting** : suivi des achats en cours, reçus ou à solder (`US-APP-02`). |
| `idx_alerts_status` | `alerts` | `(status, created_at DESC)` | **Reporting** : compteur d'alertes ouvertes sur le tableau de bord et centre d'alertes (`US-ALR-04`). |

---

## 3. Justification exhaustive des triggers & fonctions PL/pgSQL

| Trigger / Fonction | Table(s) | Règle servie & rôle exact |
| :--- | :--- | :--- |
| `is_valid_ean13(TEXT)` | `products` (`CHECK`) | Valide les 13 chiffres et la clé de contrôle modulo 10 d'un code-barres EAN-13 (`RG-03`) au niveau physique. |
| `next_purchase_order_number(SMALLINT)` + `trg_purchase_orders_assign_number` | `document_sequences`, `purchase_orders` | Attribue automatiquement un numéro `BC-AAAA-NNNN` strictement consécutif **sans trou** grâce à `INSERT ... ON CONFLICT DO UPDATE` verrouillant la ligne compteur jusqu'au commit (`RG-14`). |
| `compute_audit_log_hash(...)` + `trg_audit_log_chain` + `verify_audit_log_chain()` | `audit_log` | Sérialise les insertions par `pg_advisory_xact_lock`, attribue un `seq` monotone sans trou et calcule le chaînage cryptographique SHA-256 (`prev_hash` → `current_hash`) permettant de prouver l'absence de falsification (`RG-24`). |
| `trg_stock_movements_immutable` | `stock_movements` | Bloque physiquement tout `UPDATE` ou `DELETE` (`ERRCODE = 'restrict_violation'`) avec un message explicite (`RG-07`). |
| `trg_audit_log_immutable` | `audit_log` | Bloque physiquement tout `UPDATE` ou `DELETE` (`ERRCODE = 'restrict_violation'`) pour préserver la piste d'audit et la chaîne de hash (`RG-24`). |
| `trg_*_updated_at` (`set_updated_at_timestamp()`) | 13 tables mutables | Met automatiquement `updated_at = now()` à chaque `UPDATE` sans dépendre de la couche applicative. |
| `trg_product_batches_perishability` | `product_batches` | Empêche la création d'un lot avec `expiry_date` sur un produit non périssable et impose `expiry_date NOT NULL` si `is_perishable = TRUE` (`RG-08`). |
| `trg_stock_levels_batch_integrity` | `stock_levels` | Impose `batch_id IS NOT NULL` pour tout produit périssable et garantit que le lot référencé appartient bien au même `product_id` (`RG-08`). |
| `trg_categories_hierarchy` | `categories` | Empêche toute profondeur > 2 niveaux (`Famille → Sous-famille`) et toute formation de cycle lors d'un `INSERT` ou `UPDATE` (`RG-04`). |

---

## 4. Vue de reporting : `v_daily_sales`

- **Définition** : vue SQL agrégeant par `(sale_date UTC, warehouse_id)` le nombre de ventes (`sales_count`), la quantité totale vendue, le CA brut TTC, les remises, la TVA, le CA net TTC et le coût des marchandises vendues au CUMP (`cogs_centimes`), en utilisant un CTE `line_agg` pour éviter tout double-comptage sur les ventes multi-lignes.
- **Évolution envisagée** : exposée en `VIEW` simple tant que le volume reste modeste (< 500 000 ventes — données temps réel immédiat pour le tableau de bord). Si la volumétrie croît fortement, elle pourra être convertie en `MATERIALIZED VIEW` avec index unique `(sale_date, warehouse_id)` rafraîchie de façon non bloquante (`REFRESH MATERIALIZED VIEW CONCURRENTLY`) par `sunustock-worker`.

---

## 5. Jeu de données de démonstration (`just seed`)

Le script [`scripts/seed.sql`](../scripts/seed.sql) peuple une quincaillerie réaliste de Ziguinchor (*Quincaillerie SunuStock Ziguinchor*) de manière **déterministe et idempotente** :
- **3 utilisateurs** (hash Argon2id OWASP `m=19456, t=2, p=1`) :
  - Administrateur : `admin@sunustock.sn` / `AdminSunuStock#2026`
  - Gestionnaire de stock : `gestionnaire@sunustock.sn` / `GestSunuStock#2026`
  - Vendeur : `vendeur@sunustock.sn` / `VendeurSunu#2026`
- **2 dépôts** (`MAG-BOUCOTTE`, `ENT-TILENE`), **8 fournisseurs**, **20 catégories** (5 familles + 15 sous-familles), **150 produits** avec EAN-13 valides et prix FCFA crédibles (dont 20 produits périssables avec lots J+5 et J+20), **3 mois de mouvements cohérents** (stock jamais négatif), 10 produits volontairement sous seuil minimum, 3 bons de commande + paiement Wave soldé, alertes ouvertes et entrées `audit_log` chaînées.
