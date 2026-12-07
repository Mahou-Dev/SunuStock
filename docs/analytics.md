# Analytique, Tableaux de bord & Prévisions (`P11` — `SunuStock`)

Ce document spécifie les indicateurs temps réel exposés sur `/api/v1/analytics/*`, leurs formules métier exactes, les décisions d'indexation et d'architecture PostgreSQL 16 (`EXPLAIN (ANALYZE, BUFFERS)`), les recoupements SQL manuels sur le jeu d'essai 3 mois et les limites métier connues.

---

## 1. Catalogue des indicateurs et formules exactes

Tous les regroupements calendaires (`daily` / `monthly`) et toutes les bornes horaires (`from` 00:00:00 à `to + 1 jour` 00:00:00) utilisent exclusivement le fuseau **`Africa/Dakar`** (UTC+0 fixe, sans changement d'heure).

| Endpoint | Permission RBAC | Périmètre & Paramètres | Formule & Règle métier |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/analytics/stock-value` | `AnalyticsDashboardRead` (`Admin`, `StockManager`) | `warehouse_id`, `?format=json\|csv` | Valorisation au CUMP HT (`products.avg_purchase_price_centimes`) : **vendable** (`expiry_date IS NULL OR >= today_dakar`), **périmé** (`expiry_date < today_dakar`), **physique total** (`sellable + expired == SUM(stock_levels.quantity * CUMP)`). Inclut `low_stock_products_count` et `out_of_stock_products_count` selon la règle unique P6/P10 (quantité physique totale). |
| `GET /api/v1/analytics/top-products` | `AnalyticsDashboardRead` (`Admin`, `StockManager`) | `from`, `to` (défaut 30j), `warehouse_id`, `sort_by` (`revenue` \| `quantity`), `limit` (`1..=50`, défaut `10`), `?format=json\|csv` | Classement par quantité ou CA TTC net des ventes validées (`status <> 'returned'`) moins retours clients (`customer_return`) sur `occurred_at`. Compare automatiquement à la période précédente exacte `N-1` (`variation_bps`, `None` si base = 0). |
| `GET /api/v1/analytics/sales` | `OwnSalesSummaryRead` (`Admin`, `StockManager`, `Seller` cloisonné) ; CSV = `ReportsExport` | `from`, `to`, `granularity` (`daily` max 366j \| `monthly` max 730j), `warehouse_id`, `?format=json\|csv` | Séries temporelles complètes (buckets sans vente comblés à `0`). Expose CA brut TTC, retours déduits TTC, CA net TTC/HT, TVA, nombre de ventes/retours, moyenne et médiane sur la série complète. |
| `GET /api/v1/analytics/margin` | `AnalyticsDashboardRead` (`Admin`, `StockManager`) | `from`, `to`, `granularity`, `warehouse_id`, `?format=json\|csv` | Marge brute **HT** (`AN4`) : $\text{CA HT} - \text{COGS HT}$, ventilée en série complète et par catégorie (`by_category`). Trace `lines_without_cost_snapshot` (`unit_cost_centimes == 0`). |
| `GET /api/v1/analytics/trends` | `AnalyticsDashboardRead` (`Admin`, `StockManager`) | `from`, `to` (max 366j), `warehouse_id`, `?format=json\|csv` | Série journalière TTC/HT enrichie des moyennes mobiles **MA7** et **MA30** préchauffées sur `[from - 29 jours, to]`. |
| `GET /api/v1/analytics/dormant-products` | `AnalyticsDashboardRead` (`Admin`, `StockManager`) | `days` (`1..=365`, défaut `30`), `warehouse_id`, `?format=json\|csv` | Produits actifs (`is_archived = false AND deleted_at IS NULL`) avec stock physique > 0 dans le périmètre et 0 vente non annulée depuis `today_dakar - days + 1` (inclut `last_sale_at = NULL`, `days_since_last_sale = None`). |
| `GET /api/v1/analytics/reorder-forecast` | `AnalyticsDashboardRead` (`Admin`, `StockManager`) | `window_days` (`1..=180`, défaut `30`), `safety_days` (`0..=90`, défaut `7`), `warehouse_id`, `only_needed` (défaut `true`), `?format=json\|csv` | Consommation Moyenne Journalière (`CMD`) après exclusion des ruptures sur journée complète, déduction de `in_order_quantity_millis = SUM(ordered - received)` (`validated` / `partially_received`), délai fournisseur résolu via dernier BC non annulé (`supplier_configured`) ou repli `7j` (`default_fallback`). |
| `GET /api/v1/analytics/summary` | `OwnSalesSummaryRead` | `from`, `to`, `warehouse_id`, `dormant_days` | Synthèse KPI dashboard (`no-store`). Pour **Vendeur** (`scope = "seller_own"`), cloisonnement strict sur `seller_id` + `user_warehouses` (fail-closed) et expurgation totale des champs coût, CUMP, marge, stock, alertes et BC (`into_seller_own_summary`). |

### Règles de calcul critiques (`AN4`, `AN6`, `AN7` & Amendements)

1. **Marge brute HT & arrondi (`AN4`, Amendement 5)** :
   Pour chaque ligne de vente (`sale_lines`) ou mouvement de retour (`customer_return`) :
   - $\text{CA HT} = \operatorname{round\_half\_away\_from\_zero}\left(\text{TTC}_\text{signé} \times 10\,000,\, 10\,000 + \text{vat\_rate\_bps}\right)$
   - $\text{COGS HT} = \operatorname{round\_half\_away\_from\_zero}\left(\text{qty\_millis}_\text{signée} \times \text{unit\_cost\_centimes},\, 1\,000\right)$
   - $\text{Marge HT} = \text{CA HT} - \text{COGS HT}$
   L'arrondi symétrique (*half-away-from-zero*) garantit qu'un retour complet annule exactement la ligne initiale au centime près et que `SUM(series[*].margin_ht_centimes) == total_margin_ht_centimes`.

2. **Retours clients (`customer_return`, Amendement 4)** :
   - Déduits exclusivement à la date civile `Africa/Dakar` de `stock_movements.occurred_at`, **jamais rétroactivement** sur `sales.sold_at`.
   - Agrégés via une CTE séparée combinée en `UNION ALL` avec `sale_lines` (résolution `sale_lines` agrégée en `LATERAL` sur `(m.reference_id, m.product_id)`), empêchant toute multiplication de lignes lors de **deux retours partiels successifs** sur la même ligne de vente.

3. **Distinction stock vendable vs alerte stock bas (`AN6`, Amendement 6)** :
   - `/analytics/stock-value` distingue explicitement `sellable_stock_value_centimes` (lots non périmés) et `expired_stock_value_centimes` dont la somme égale `total_physical_stock_value_centimes`.
   - Le compteur `low_stock_products_count` conserve la sémantique P6/P10 sur la **quantité physique totale** (les lots périmés relèvent des alertes `expired` de P10).

4. **Export CSV en streaming (`AN7`, Amendement 7)** :
   - Streaming Axum (`Body::from_stream` via `ReceiverStream`), `Content-Type: text/csv; charset=utf-8`, `Cache-Control: no-store`.
   - Typage strict `CsvCell` : la neutralisation OWASP des formules tableur (`'=` / `'+'` / `'-'` / `'@'`) s'applique **uniquement** aux cellules texte (`CsvCell::Text`) ; les colonnes numériques (`CsvCell::Number`, `CsvCell::OptionalNumber`), y compris les montants négatifs (ex. `-2000`), ne reçoivent **jamais** d'apostrophe.

---

## 2. Stratégie de requêtage, index & `EXPLAIN (ANALYZE, BUFFERS)` (`AN3`)

### Absence de vue matérialisée et absence de cache muté (`AN3`, Amendement 3)

Les **requêtes SQL directes indexées** constituent l'unique source de vérité de tous les endpoints analytiques. Aucune vue matérialisée (`mv_daily_product_sales`) ni aucun cache en mémoire couplé aux mutations n'est nécessaire : toutes les requêtes mesurées sur le jeu d'essai 3 mois (`150` produits, `455` ventes, `758` mouvements) s'exécutent entre **`0,040 ms` et `1,048 ms`**, très largement en deçà du budget cible de **`200 ms`**.

En-têtes HTTP appliqués :
- `Cache-Control: no-store`, `Vary: Authorization` sur `/summary`, `/stock-value` et tous les exports `?format=csv`.
- `Cache-Control: private, max-age=30`, `Vary: Authorization` sur `/top-products`, `/sales`, `/margin`, `/trends`, `/dormant-products` et `/reorder-forecast`.

### Index Migration 18 retenus vs supprimés (Amendements 8 & 10)

| Index Migration 18 | État | Justification mesurée (`EXPLAIN (ANALYZE, BUFFERS)`) |
| :--- | :--- | :--- |
| `idx_sales_sold_at_wh_valid` ON `sales (sold_at DESC, warehouse_id) WHERE status <> 'returned'` | **Conservé** | Utilisé (`Bitmap Index Scan`) par `/sales`, `/margin`, `/trends`, `/top-products`, `/summary`. Temps mesurés : **`0,450 ms`** (CA journalier) et **`1,044 ms`** (top produits). |
| `idx_stock_movements_customer_return_date` ON `stock_movements (occurred_at DESC, warehouse_id, product_id) WHERE movement_type = 'customer_return'` | **Conservé** | Utilisé en **`Index Only Scan`** (`Heap Fetches: 0`) en **`0,040 ms`** sans pénaliser les ventes nominales. |
| `idx_purchase_order_lines_product_po` ON `purchase_order_lines (product_id, purchase_order_id)` | **Conservé** | Utilisé (`Index Scan` / `Index Scan Backward`, **`0,057 ms`** / **`0,330 ms`** sous `enable_seqscan=off`) pour `in_order` et le dernier fournisseur par produit. |
| `idx_stock_movements_outflow_prod_wh_date` ON `stock_movements (product_id, warehouse_id, occurred_at DESC) WHERE quantity < 0` | **Supprimé** | Inutilisé par les requêtes analytiques (PostgreSQL sélectionne `idx_stock_movements_occurred_id` en **`0,275 ms`** sur la fenêtre de réapprovisionnement et `sale_lines JOIN sales` sur les produits dormants en **`1,048 ms`**) tout en alourdissant la table d'écriture chaude `stock_movements`. |

### Extraits `EXPLAIN (ANALYZE, BUFFERS)` vérifiés sur le seed 3 mois

1. **Série CA / Marge sur `sales` (`0,450 ms` < `200 ms`)** :
```text
Bitmap Heap Scan on sales s  (actual time=0.018..0.051 rows=165 loops=1)
  Recheck Cond: ((sold_at >= (now() - '30 days'::interval)) AND (sold_at < (now() + '1 day'::interval)) AND (status <> 'returned'::sale_status))
  -> Bitmap Index Scan on idx_sales_sold_at_wh_valid  (actual time=0.013..0.013 rows=165 loops=1)
Execution Time: 0.450 ms
```

2. **Déduction des retours clients (`0,040 ms` < `200 ms`)** :
```text
-> Index Only Scan using idx_stock_movements_customer_return_date on stock_movements m  (actual time=0.009..0.009 rows=0 loops=1)
     Heap Fetches: 0
Execution Time: 0.040 ms
```

3. **Benchmark écriture concurrente (`two_hundred_concurrent_sales_on_stock_100_yield_exactly_100_successes`)** :
- Avant Migration 18 (`develop` de référence) : **`5,38 s`** (`100/100` succès, 0 deadlock).
- Après Migration 18 (avec les 4 index initiaux) : **`5,58 s`** (`+3,7 %`).
- Après suppression de `idx_stock_movements_outflow_prod_wh_date` (sous charge CPU de compilation/tests locale) : **`8,32 s`** (`100/100` succès, 0 deadlock).

---

## 3. Recoupements SQL manuels sur le seed 3 mois (`scripts/seed.sql`)

Exécutions vérifiées directement via `psql` contre la base ensemencée par `scripts/seed.sql` (exécuté deux fois pour preuve d'idempotence) :

1. **Cohérence grand livre stock & chaînage `reference_id`** :
   - Produits actifs : **`150`**, mouvements : **`758`**, ventes : **`455`**, mouvements `'sale'` liés à `sales` + `sale_lines` par `reference_id` : **`455 / 455` (100 %)** ; écart `stock_levels <> SUM(stock_movements)` : **`0`**.
2. **Valorisation du stock physique total (`stock-value`)** :
   - `SUM(ROUND(sl.quantity * avg_purchase_price_centimes))` = **`11 377 502 500` centimes** (`113 775 025 FCFA`), identique au centime près à `GET /api/v1/analytics/stock-value`.
3. **CA TTC, CA HT, COGS HT, Marge brute HT & Produits dormants** :
   - CA TTC cumulé = **`1 265 995 000` centimes** (`12 659 950 FCFA`)
   - CA HT cumulé = **`1 072 877 113` centimes** (`10 728 771,13 FCFA`)
   - COGS HT cumulé = **`977 915 000` centimes** (`9 779 150 FCFA`)
   - Marge brute HT cumulée = **`94 962 113` centimes** (`949 621,13 FCFA`)
   - Produits dormants `>= 60` jours = **`10`** (`#141..#150`).

---

## 4. Limites métier documentées

1. **Délai fournisseur ponctuel (`AN1`, Amendement 1)** : en l'absence de `preferred_supplier_id` sur `products`, `reorder-forecast` résout le délai depuis le dernier BC non annulé du produit (`supplier_configured`), sinon applique le repli `7` jours (`default_fallback`). Si le dernier BC émanait d'un fournisseur d'appoint exceptionnel, c'est son délai qui est utilisé jusqu'au prochain BC avec le fournisseur habituel.
2. **Rupture partielle en cours de journée (Amendement 9)** : une journée où le stock d'ouverture `opening_stock > 0` tombe à `0` en cours de journée (`closing_stock = 0`, `sold > 0`) n'est pas exclue du dénominateur `active_days` (faute d'interpolation horodatée infra-journalière), ce qui peut légèrement sous-estimer la `CMD` réelle non censurée ; seules les ruptures complètes sur toute la journée (`opening <= 0`, `closing <= 0`, `received <= 0`, `sold <= 0`) sont exclues.
3. **Stock vendable vs alerte stock bas (`AN6`, Amendement 6)** : `sellable_stock_value_centimes` exclut les lots expirés alors que `low_stock_products_count` suit strictement P6/P10 sur la quantité physique totale.
4. **En-têtes de cache locaux** : les réponses JSON analytiques hors `/summary` et `/stock-value` portent `Cache-Control: private, max-age=30` + `Vary: Authorization` côté client HTTP uniquement ; le serveur exécute directement la requête PostgreSQL indexée sans état partagé inter-instances.
