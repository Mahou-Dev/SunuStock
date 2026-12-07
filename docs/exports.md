# Exports PDF & Excel (`.xlsx`) (`P12` — `SunuStock`)

Ce document spécifie l'architecture des exports documentaires et comptables PDF et Excel (`.xlsx`) exposés par `SunuStock`, les garanties de sécurité et de performance, la gestion des polices embarquées, l'arrondi `RG-01`, les limites métier (`as_of_date`) ainsi que les échantillons et recoupements SQL vérifiés sur `scripts/seed.sql`.

---

## 1. Catalogue des endpoints & filtres

Tous les exports sont accessibles en lecture (`GET`), authentifiés par JWT Bearer et protégés par `Permission::ReportsExport`.

| Endpoint | Format & MIME | Périmètre & Filtres supportés | Structure produite & Règle clé |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/reports/inventory.pdf` | PDF A4 (`application/pdf`) | `as_of_date`, `warehouse_id`, `category_id` | État d'inventaire valorisé au CUMP courant, groupé par dépôt puis catégorie, sous-totaux, note `RG-01` et pagination `Page i / N`. |
| `GET /api/v1/reports/inventory.xlsx` | Excel 2007+ (`application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`) | `as_of_date`, `warehouse_id`, `category_id` | 3 onglets : `Inventaire` (avec colonne exacte en centimes + total `FCFA` `RG-01`), `Synthèse dépôts`, `Métadonnées`. |
| `GET /api/v1/purchase-orders/{id}/pdf` | PDF A4 (`application/pdf`) | `id` (UUID du bon de commande) | Fiche officielle BC : fournisseur, dépôt, lignes, TVA/Total TTC, historique réceptions, signatures, filigrane `BROUILLON` / `ANNULÉ`, en-têtes répétés multi-pages. |
| `GET /api/v1/reports/products.xlsx` | Excel 2007+ | `include_archived`, `category_id`, `warehouse_id` | 2 onglets : `Produits` (SKU, EAN-13, CUMP, prix TTC, TVA %, seuil, stock, valeur CUMP), `Métadonnées`. |
| `GET /api/v1/reports/stock-movements.xlsx` | Excel 2007+ | `from` & `to` (**obligatoires**, max `366` jours), `warehouse_id`, `product_id`, `movement_type` | 2 onglets : `Mouvements stock` (horodatage `Africa/Dakar`, type, lot, quantité signée numérique, solde après), `Métadonnées`. |
| `GET /api/v1/reports/purchase-orders.xlsx` | Excel 2007+ | `from`, `to`, `warehouse_id`, `supplier_id`, `status` | 2 onglets : `Bons de commande` (statut FR, montants HT/TVA/TTC, dates validation/réception/solde), `Métadonnées`. |
| `GET /api/v1/reports/analytics.xlsx` | Excel 2007+ | `from`, `to`, `warehouse_id`, `dormant_days`, `forecast_window_days`, `safety_days` | 8 onglets : `Synthèse KPI`, `CA & Séries`, `Marge HT`, `Top Produits`, `Tendances MA7 MA30`, `Produits Dormants`, `Réapprovisionnement`, `Métadonnées` (réutilise directement `AnalyticsService` P11 sans duplication SQL). |

---

## 2. RBAC, cloisonnement dépôt & sécurité HTTP

### Contrôle d'accès (`Permission::ReportsExport` + `user_warehouses`)

- **Administrateur (`admin`)** : accès complet sur tous les dépôts, à condition que `warehouse_id` éventuel existe (sinon `403`/`422` selon périmètre).
- **Gestionnaire de stock (`stock_manager`)** : cloisonnement **fail-closed** via `user_warehouses` :
  - `0` dépôt affecté → **`403 Forbidden`** systématique sur les 7 routes (y compris `/purchase-orders/{id}/pdf`).
  - `warehouse_id` demandé (ou dépôt destinataire du bon de commande) hors `user_warehouses` → **`403 Forbidden`**.
  - Sans paramètre `warehouse_id` → les requêtes SQL filtrent automatiquement sur l'ensemble des dépôts affectés (`warehouse_id = ANY($allowed)`).
- **Vendeur (`seller`)** : **`403 Forbidden` strict** sur les 7 routes (aucun coût CUMP, aucune marge ni donnée d'achat exposée).

### En-têtes HTTP & streaming

- Streaming par segments de **64 Kio** (`Body::from_stream` via `tokio::sync::mpsc`) sans blocage du runtime Tokio.
- En-têtes appliqués sur chaque `200 OK` :
  - `Content-Type` exact (`application/pdf` ou MIME `.xlsx`).
  - `Content-Disposition: attachment; filename="<slug>-<horodatage>.<ext>"` généré **exclusivement côté serveur** via `build_safe_report_filename` (caractères ASCII `[A-Za-z0-9._-]`, insensible aux paramètres/en-têtes clients malveillants).
  - `Cache-Control: no-store` et `Vary: Authorization` (aucun stockage partagé entre rôles/dépôts).
  - `X-Content-Type-Options: nosniff` (couche globale Axum).

---

## 3. Règles métier, précision financière (`RG-01`) & limite `as_of_date`

### Conservation des centimes exacts & arrondi `RG-01`

1. Tous les modèles domaine (`InventoryReportModel`, `PurchaseOrderDocumentModel`, `ProductsExportModel`, `PurchaseOrdersExportModel`, `AnalyticsExportModel`) et les requêtes SQL conservent les montants en **centimes exacts (`i64`)** et les quantités en **millièmes (`i64`)**.
2. L'arrondi commercial au **FCFA entier** (*half-up* / *half-away-from-zero* via `round_centimes_to_fcfa`) n'intervient **qu'à l'affichage** (chaînes PDF formatées `#,##0 FCFA` avec espace insécable `\u{00A0}`, et cellules numériques Excel au format `# ##0 "FCFA"`).
3. Chaque sous-total et total général est arrondi **une seule fois depuis la somme exacte en centimes** ; un écart d'arrondi de ±1 FCFA par rapport à la somme des lignes affichées individuellement est documenté par `ROUNDING_NOTE_RG01` en pied de rapport et dans l'onglet `Métadonnées`.
4. Dans `inventory.xlsx`, la colonne **`Valeur exacte (centimes)`** conserve la valeur non arrondie pour permettre un rapprochement exact au centime près avec `GET /api/v1/analytics/stock-value`.

### Arrêté d'inventaire `as_of_date` (`RP2`)

- **Date future** (`as_of_date > aujourd'hui Africa/Dakar`) → rejet **`422 Unprocessable Entity`**.
- **Date passée** (`as_of_date < aujourd'hui Africa/Dakar`) → reconstitution exacte des quantités par **`(product_id, warehouse_id, batch_id)`** à partir de `stock_movements` (`occurred_at < (as_of_date + 1 jour) 00:00:00 Africa/Dakar`).
- **Limite métier documentée** : le schéma `products` ne stocke que le **`avg_purchase_price_centimes` (CUMP courant)** et non une série historisée des CUMP ; tout arrêté historique est donc valorisé au **CUMP courant**. Cette mention (`"Valorisé au CUMP courant"`) figure explicitement dans l'en-tête PDF et la feuille `Métadonnées` `.xlsx`.
- **Périmètre produits/dépôts** : aligné à 100 % sur `/analytics/stock-value` (`products.is_archived = FALSE AND products.deleted_at IS NULL AND warehouses.is_active = TRUE AND warehouses.deleted_at IS NULL`).

---

## 4. Moteurs PDF, Excel (`constant_memory`), limites & robustesse

### Moteur PDF (`printpdf 0.13.1` + `DroidSans` embarquée)

- **Polices embarquées (`include_bytes!`)** : `DroidSans.ttf` et `DroidSans-Bold.ttf` (`crates/infrastructure/assets/fonts/`, licence **Apache License 2.0** dans `LICENSE-Apache-2.0.txt`), vérifiées à la compilation et par test pour l'ensemble des caractères requis (`é è ê à ç œ « » ’ ° \u{00A0}`).
- **Encodage `/ToUnicode` (arbitrage vérifié)** : `printpdf 0.13.1` (`default-features = false`) embarque les polices en Type0 (`/Encoding /Identity-H`) et génère nativement un flux `/ToUnicode` CMap borné sans nécessiter de post-traitement `lopdf` manuel. La présence de `/ToUnicode` et l'extraction texte exacte sont vérifiées dans `reports.rs` via `lopdf::Document` et `printpdf::PdfDocument::parse`.
- **Identité visuelle & mentions légales (`RP1`)** : aucun identifiant légal inventé ; les variables `COMPANY_NAME`, `COMPANY_NINEA`, `COMPANY_RCCM`, `COMPANY_ADDRESS`, `COMPANY_PHONE`, `COMPANY_EMAIL`, `COMPANY_LEGAL_FOOTER` prennent par défaut des valeurs de substitution explicites (`"NINEA : à renseigner"`, etc.). Les couleurs du logo vectoriel (`BRAND_MANGROVE_GREEN_RGB = (19, 78, 74)`, `BRAND_OCHRE_RGB = (217, 119, 6)`) sont isolées dans `crates/domain/src/reports.rs`.

### Moteur Excel (`rust_xlsxwriter 0.105.0` `constant_memory`)

- Chaque classeur écrit ses feuilles via **`Workbook::add_worksheet_with_constant_memory()`** à l'intérieur d'un répertoire temporaire privé (`0o700`, nom `UUIDv7` imprévisible) géré par le garde RAII `TempDirGuard`, garantissant la suppression du fichier temporaire même en cas d'erreur de rendu.
- **Vérification XML `freeze_panes` + `autofilter`** : le test unitaire `constant_memory_preserves_freeze_panes_and_autofilter_xml` (`xlsx.rs`) extrait `xl/worksheets/sheet1.xml` via `unzip -p` et atteste la présence effective de `ySplit="1"` et `<autoFilter` sur une feuille produite en mode `constant_memory`.
- **Protection OWASP anti-injection de formules** : `sanitize_spreadsheet_text` préfixe par `'` les chaînes débutant par `=`, `+`, `-`, `@`, `\t`, `\r`, `\n` **exclusivement sur les colonnes texte**. Les cellules numériques (`Data::Float` / `Data::Int`), y compris négatives (ex. `-2 500 FCFA`), restent strictement numériques sans apostrophe.

### Plafonds, concurrence & traçabilité (`audit_log`)

- **Plafonds distincts configurables** :
  - `REPORT_MAX_PDF_ROWS=2000` (défaut `2 000`)
  - `REPORT_MAX_XLSX_ROWS=10000` (défaut `10 000`)
  - Tout dépassement (détecté en `LIMIT max + 1` SQL) retourne **`422 Unprocessable Entity`** avant tout rendu binaire.
- **Sémaphore & délestage `503`** : `REPORT_MAX_CONCURRENT=4` protège mémoire/CPU avec timeout (`2 s`). En cas de saturation, l'API renvoie **`503 Service Unavailable`** (RFC 7807) accompagné de l'en-tête **`Retry-After`**.
- **Cliché transactionnel & audit (`RG-24`)** : toutes les lectures SQL s'exécutent dans `BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY`, suivi d'une écriture `audit_log` horodatée (`outcome = 'success'` ou `outcome = 'failure'` + `tracing::error!` en cas d'erreur de rendu). Voir [docs/audit-coverage.md](audit-coverage.md).

---

## 5. Échantillons versionnés (`docs/samples/*`) & 3 réconciliations SQL (`scripts/seed.sql`)

Les 3 fichiers d'exemple déterministes suivants sont générés directement depuis l'environnement ensemencé par `scripts/seed.sql` (avec coordonnées de substitution explicites `"NINEA : à renseigner"`, etc.) par le test `seed_generates_deterministic_samples_and_reconciles_sql_totals` :

- [purchase-order-BC-2026-0001.pdf](samples/purchase-order-BC-2026-0001.pdf) (`211 Kio`)
- [inventory-report.pdf](samples/inventory-report.pdf) (`250 Kio`)
- [inventory-report.xlsx](samples/inventory-report.xlsx) (`30 Kio`)

### Vérifications SQL directes sur `scripts/seed.sql`

1. **État d'inventaire (`inventory-report.pdf` / `inventory-report.xlsx`) vs `stock_levels * CUMP` & `/analytics/stock-value`** :
   - Requête SQL : `SUM(ROUND(sl.quantity * p.avg_purchase_price_centimes))` sur `stock_levels` actifs = **`11 377 502 500` centimes** (`113 775 025 FCFA`, dont `11 377 502 500` centimes vendables et `0` centime périmé).
   - Identique au centime près à `GET /api/v1/analytics/stock-value` (`11 377 502 500` centimes) et à la colonne exacte en centimes de `inventory-report.xlsx` (`TOTAL GÉNÉRAL` = `113 775 025 FCFA` / `11 377 502 500` centimes) ainsi qu'au montant affiché dans `inventory-report.pdf` (`113 775 025 FCFA`).
2. **Bon de commande officiel (`purchase-order-BC-2026-0001.pdf`) vs `purchase_orders`** :
   - En base (`order_number = 'BC-2026-0001'`, statut `'settled'`) : sous-total HT = **`41 000 000` centimes** (`410 000 FCFA`), TVA = **`7 380 000` centimes** (`73 800 FCFA`), total TTC = **`48 380 000` centimes** (`483 800 FCFA`).
   - Identique aux montants extraits du PDF `purchase-order-BC-2026-0001.pdf` par `printpdf::PdfDocument::parse`.
3. **Exports tabulaires (`products.xlsx` & `purchase-orders.xlsx`) vs tables SQL** :
   - `products.xlsx` (onglet `Produits`) : **`150` lignes de données**, exactement égal à `COUNT(*) FROM products WHERE is_archived = FALSE AND deleted_at IS NULL` (`150`).
   - `purchase-orders.xlsx` (onglet `Bons de commande`) : **`4` bons de commande** (`BC-2026-0001`..`0004`, cumul TTC = **`84 989 500` centimes** = `849 895 FCFA`), exactement égal à `COUNT(*)` (`4`) et `SUM(total_centimes)` (`84 989 500`) sur `purchase_orders`.
