# SunuStock — Modèle de domaine & Règles de gestion

> **Statut** : Validé (Cadrage P0)  
> **Périmètre** : Gestion intelligente des stocks pour quincailleries, pharmacies et épiceries de Ziguinchor  
> **Architecture cible** : Hexagonale (Domain-Driven Design pragmatique — crate pur `sunustock-domain` sans dépendance infra/HTTP/SQL)

---

## 1. Contextes bornés (Bounded Contexts) & Langage ubiquitaire

SunuStock est structuré autour de **6 sous-domaines cohérents** déployés en monolithe modulaire (mono-tenant, multi-dépôts) :

| Sous-domaine | Responsabilité principale | Agrégats racines |
| :--- | :--- | :--- |
| **Catalogue** | Référentiel produits, hiérarchie famille/sous-famille, codes-barres, TVA, conditionnements | `Category`, `Product` |
| **Stock & Multi-dépôts** | Inventaire par dépôt/lot, grand livre immuable des mouvements, FEFO, transferts atomiques | `Warehouse`, `StockBatch`, `StockMovement`, `StockTransfer` |
| **Ventes & Hors-ligne** | Encaissements comptoir au comptant, remises, retours compensatoires, file offline & conflits | `Sale`, `OfflineSyncConflict` |
| **Approvisionnement & Paiements** | Fournisseurs, bons de commande, réceptions (totales/partielles), règlements Wave sandbox | `Supplier`, `PurchaseOrder`, `SupplierPayment` |
| **Alertes & Analytique** | Règles de seuil, détection péremption J-30/J-7, notifications Email/SMS, KPIs & exports | `AlertRule`, `AlertNotification` |
| **Administration & Audit** | Utilisateurs, rôles RBAC, affectation aux dépôts, journal d'audit immuable | `User`, `AuditLog` |

### Langage ubiquitaire (glossaire métier)
- **Dépôt (`Warehouse`)** : emplacement physique de stockage ou point de vente appartenant au commerce (ex. *Dépôt Central Boucotte*, *Boutique Tilène*).
- **Lot (`StockBatch`)** : fraction homogène du stock d'un produit dans un dépôt donné, identifiée par un numéro de lot et une date de péremption optionnelle (obligatoire si `is_perishable = true`).
- **Mouvement de stock (`StockMovement`)** : écriture comptable matière **immuable** traçant toute variation de quantité (entrée ou sortie).
- **CUMP** : Coût Unitaire Moyen Pondéré du produit, recalculé à chaque réception fournisseur et utilisé pour valoriser le stock.
- **FEFO** : *First Expired, First Out* — règle d'allocation priorisant la sortie du lot non expiré ayant la date de péremption la plus proche.
- **Bon de commande (`PurchaseOrder`)** : commande d'achat émise vers un fournisseur, suivant le cycle `brouillon → validé → partiellement reçu → reçu → soldé` (ou `annulé` avant toute réception).

---

## 2. Objets-valeurs (Value Objects)

Les objets-valeurs sont **immuables**, validés à la construction (*parse, don't validate*) et encapsulent leurs invariants dans `sunustock-domain`.

### 2.1 `Money` (Centimes de FCFA / XOF)
- **Représentation Rust** : `struct Money { amount_centimes: i64 }` *(devise implicite `XOF`, 1 FCFA = 100 centimes)*.
- **Stockage PostgreSQL** : `BIGINT NOT NULL` (`amount_centimes`).
- **Pourquoi des centimes pour le FCFA ?** Bien que le FCFA (XOF) circule en unités entières, le calcul du CUMP, de la TVA (18 %) et des remises sur des prix unitaires fractionnaires produit des sous-unités. Stocker en centimes entiers (`i64`) élimine totalement les erreurs flottantes IEEE-754 tout en conservant une précision exacte ; l'arrondi au FCFA entier (multiple de 100 centimes, *half-to-even* ou *half-up* commercial) est appliqué uniquement sur le montant total de ligne/facture (`RG-01`).
- **Invariants** :
  - Arithmétique strictement vérifiée (`checked_add`, `checked_sub`, `checked_mul` — aucun overflow silencieux).
  - Un prix catalogue, un coût d'achat ou un montant de paiement est `>= 0` (`NonNegativeMoney`).

### 2.2 `Barcode` (EAN-13)
- **Représentation Rust** : `struct Barcode(String)`.
- **Stockage PostgreSQL** : `VARCHAR(13) UNIQUE` (index unique partiel `WHERE barcode IS NOT NULL AND deleted_at IS NULL`).
- **Invariants (`RG-03`)** :
  - Exactement 13 chiffres ASCII (`[0-9]{13}`).
  - Clé de contrôle EAN-13 valide : le 13e chiffre vaut `(10 - ((Σ positions impaires + 3 × Σ positions paires) mod 10)) mod 10`.
  - Unicité globale dans le catalogue actif.

### 2.3 `Quantity` & `UnitOfMeasure`
- **Représentation Rust** : `struct Quantity(i64)` représentant des **millièmes d'unité** (`scale = 3`, ex. `1.500 kg` ↔ `1500`, `2 unités` ↔ `2000`), ou `rust_decimal::Decimal` normalisé à 3 décimales.
- **Stockage PostgreSQL** : `NUMERIC(14, 3) NOT NULL`.
- **Invariants (`RG-05`)** :
  - `Quantity` d'un solde de stock : `>= 0` (`NonNegativeQuantity`).
  - `Quantity` d'un mouvement, d'une ligne de vente ou de commande : `> 0` (`PositiveQuantity`, le sens est porté par le type de mouvement `IN`/`OUT`).
  - Pour les unités discrètes (`Unit`, `Box`, `Pack`, `Bag`), l'indicateur `allow_fractional` sur le produit interdit les valeurs non entières (ex. impossible de vendre `0.5` boîte si `allow_fractional = false`).
- **Énumération `UnitOfMeasure`** : `Unit` (unité), `Kilogram` (`kg`), `Gram` (`g`), `Meter` (`m`), `Liter` (`L`), `Box` (`boîte`), `Pack` (`paquet`), `Bag` (`sac`).

### 2.4 Autres Objets-valeurs clés

| Objet-valeur | Représentation / Contraintes | Stockage PostgreSQL |
| :--- | :--- | :--- |
| `VatRate` | Taux en points de base (`0` = 0 % exonéré, `1800` = 18 % Sénégal) | `SMALLINT NOT NULL CHECK (vat_rate_bps IN (0, 1800))` |
| `DiscountRate` | Pourcentage en points de base `0..=10000` (`1000` = 10 %) | `SMALLINT NOT NULL CHECK (discount_bps BETWEEN 0 AND 10000)` |
| `PackagingConversion` | `label: String` (ex. *Carton 24*), `units_per_pack: PositiveQuantity` (`> 0`) | Colonnes `purchase_pack_label VARCHAR(50)`, `purchase_pack_factor NUMERIC(14,3)` |
| `BatchNumber` | Chaîne normalisée non vide (`1..=64` car., alphanumérique + `-`/`_`), ex. `LOT-2026-A1` | `VARCHAR(64) NOT NULL` |
| `ExpiryDate` | `NaiveDate` (`YYYY-MM-DD`) ; obligatoire si `product.is_perishable = true` | `DATE NULL` |
| `PhoneNumber` | Format E.164 validé (priorité Sénégal `+2217[05678][0-9]{7}`) | `VARCHAR(20)` |
| `Email` | Adresse normalisée en minuscules, syntaxe RFC 5322 simplifiée | `VARCHAR(255)` |
| `PaymentMethod` | `Cash`, `Wave`, `OrangeMoney`, `Card` | `ENUM` PostgreSQL `payment_method` |
| `Role` | `Admin`, `StockManager`, `Seller` | `ENUM` PostgreSQL `user_role` |
| `IdempotencyKey` | `Uuid` fourni par le client (PWA / API paiement) pour rejeu sans doublon | `UUID NOT NULL UNIQUE` |

---

## 3. Agrégats et Entités

Tous les identifiants primaires sont des **UUIDv7** (ordonnables chronologiquement, excellents pour la localité d'index B-Tree PostgreSQL et générables côté client PWA hors-ligne). Tous les horodatages sont en **UTC (`TIMESTAMPTZ`)**.

### 3.1 Agrégat `Category` (Catalogue)
- **Racine** : `Category { id, name, parent_id: Option<CategoryId>, code, created_at, deleted_at }`
- **Structure** : hiérarchie stricte à **2 niveaux** :
  - `parent_id = None` → **Famille** (ex. *Quincaillerie lourde*, *Antalgiques*, *Céréales & Huiles*)
  - `parent_id = Some(family_id)` → **Sous-famille** (ex. *Ciments*, *Paracétamol*, *Riz parfumé*)
- **Invariant** : une sous-famille ne peut pas être parent d'une autre catégorie (`RG-04`).

### 3.2 Agrégat `Product` (Catalogue)
- **Racine** : `Product`
  - `id: ProductId` (UUIDv7)
  - `sku: String` (unique, généré ou saisi, ex. `PRD-000142`)
  - `barcode: Option<Barcode>` (EAN-13 unique si présent)
  - `name: String` (unique par catégorie active ou recherché en plein texte)
  - `description: Option<String>`
  - `category_id: CategoryId` (obligatoirement une **sous-famille** ou famille selon paramétrage — par défaut sous-famille si existante)
  - `photo_url: Option<String>` (référence stockage objet / media local)
  - `unit_of_measure: UnitOfMeasure`
  - `allow_fractional: bool`
  - `purchase_packaging: Option<PackagingConversion>`
  - `sale_price_ttc: Money` (prix de vente fixe TTC)
  - `vat_rate: VatRate` (`0 %` ou `18 %`)
  - `weighted_avg_cost: Money` (**CUMP** en centimes FCFA, recalculé à chaque réception)
  - `is_perishable: bool` (active la gestion obligatoire des lots + FEFO)
  - `default_min_threshold: Quantity` (seuil minimum par défaut si non surchargé par dépôt)
  - `is_active: bool` / `deleted_at: Option<DateTime<Utc>>`

### 3.3 Agrégat `Warehouse` (Multi-dépôts)
- **Racine** : `Warehouse { id, code, name, address, warehouse_type (Central | Store), is_active, created_at, deleted_at }`
- Chaque dépôt gère son propre inventaire par produit/lot et peut surcharger le seuil d'alerte via `AlertRule`.

### 3.4 Agrégat `StockBatch` (Solde de stock par Produit × Dépôt × Lot)
- **Racine** : `StockBatch`
  - `id: StockBatchId`
  - `product_id: ProductId`
  - `warehouse_id: WarehouseId`
  - `batch_number: BatchNumber` (valeur sentinelle `DEFAULT` pour les produits `is_perishable = false`)
  - `expiry_date: Option<ExpiryDate>` (`NOT NULL` si `product.is_perishable = true`, `NULL` sinon)
  - `available_qty: Quantity` (**Invariant DB + Domaine : `>= 0`**)
  - `unit_cost_centimes: Money` (coût unitaire d'entrée du lot)
  - `version: i64` (compteur de version pour observabilité / verrouillage optimiste complémentaire)
  - `updated_at: DateTime<Utc>`
- **Unicité** : `(product_id, warehouse_id, batch_number)` unique.

### 3.5 Agrégat `StockMovement` (Grand livre immuable)
- **Racine** : `StockMovement` *(append-only : `INSERT` uniquement)*
  - `id: StockMovementId`
  - `movement_type: MovementType` :
    - `Reception` (`+`) : réception fournisseur
    - `Sale` (`-`) : vente comptoir
    - `Breakage` (`-`) : casse / produit avarié / périmé détruit
    - `Theft` (`-`) : vol / démarque inconnue
    - `InventoryAdjustmentIn` (`+`) / `InventoryAdjustmentOut` (`-`) : écart d'inventaire physique
    - `TransferOut` (`-`) / `TransferIn` (`+`) : transfert inter-dépôts
    - `CustomerReturn` (`+`) : retour / annulation compensatoire d'une vente
  - `product_id: ProductId`
  - `warehouse_id: WarehouseId`
  - `batch_id: StockBatchId`
  - `quantity: PositiveQuantity` (toujours `> 0`)
  - `direction: Direction` (`In` | `Out`)
  - `unit_cost_snapshot: Money` (CUMP ou coût unitaire figé au moment du mouvement)
  - `balance_after: Quantity` (solde du lot après mouvement, pour audit rapide)
  - `reference_type: ReferenceType` (`PurchaseOrder`, `Sale`, `StockTransfer`, `Manual`)
  - `reference_id: Option<Uuid>`
  - `reason: Option<String>` (obligatoire pour `Breakage`, `Theft`, `InventoryAdjustment*`, `CustomerReturn`)
  - `actor_id: UserId` (**qui**)
  - `occurred_at: DateTime<Utc>` (**quand**)

### 3.6 Agrégat `StockTransfer` (Transfert inter-dépôts)
- **Racine** : `StockTransfer`
  - `id: TransferId`, `reference: String` (ex. `TRF-2026-0001`, compteur annuel sans trou)
  - `source_warehouse_id: WarehouseId`
  - `destination_warehouse_id: WarehouseId` (`!= source_warehouse_id`)
  - `status: TransferStatus` (`in_transit` → `received` | `cancelled` — arbitrage `S3` aligné sur la migration 6)
  - `version: i64`, `requested_by: UserId`, `received_by: Option<UserId>`, `cancelled_by: Option<UserId>`, `cancellation_reason: Option<String>`
  - `lines: Vec<StockTransferLine>` (`product_id`, `batch_id`, `quantity` — le lot et sa péremption suivent la marchandise)
  - `notes: Option<String>`, `shipped_at`, `received_at`, `cancelled_at`

### 3.7 Agrégats `Supplier`, `PurchaseOrder` & `SupplierPayment` (Approvisionnement & Paiements)
- **`Supplier`** : `{ id, name, contact_name, phone, email, address, wave_account_phone, payment_terms_days, is_active, deleted_at }`
- **`PurchaseOrder`** :
  - `id: PurchaseOrderId`, `order_number: String` (ex. `BC-2026-0042`, compteur annuel sans trou)
  - `supplier_id: SupplierId`, `warehouse_id: WarehouseId` (dépôt de destination par défaut)
  - `status: PurchaseOrderStatus` : `Draft` (`draft`), `Validated` (`validated`), `PartiallyReceived` (`partially_received`), `Received` (`received`), `Settled` (`settled`), `Cancelled` (`cancelled`)
  - `version: i64` (verrouillage optimiste obligatoire `expected_version` sur édition, validation, annulation, réception et solde)
  - `lines: Vec<OrderLine>` (`product_id`, `ordered_quantity`, `received_quantity`, `unit_cost`, `tax_rate`)
  - `totals: PurchaseOrderTotals` (`subtotal_centimes`, `vat_centimes`, `total_centimes = subtotal + vat`)
  - `created_by: UserId`, `validated_by: Option<UserId>`, `validated_at`, `received_at`, `settled_at`, `cancelled_at`, `cancellation_reason`
  - `receipts: Vec<GoodsReceipt>` (historique des livraisons partielles/totales avec `warehouse_id` et bon de livraison fournisseur)
  - `status_history: Vec<PurchaseOrderStatusHistoryEntry>` (historique chronologique des transitions + métadonnées de clôture)
- **`SupplierPayment`** :
  - `id: SupplierPaymentId`, `purchase_order_id: PurchaseOrderId`, `supplier_id: SupplierId`
  - `amount: Money` (doit correspondre au montant reçu facturé du BC)
  - `provider: PaymentProvider` (`WaveSandbox`)
  - `status: SupplierPaymentStatus` : `Pending` (`en_attente`), `Paid` (`payé`), `Disputed` (`litige`)
  - `idempotency_key: IdempotencyKey`
  - `wave_transaction_id: Option<String>`, `wave_checkout_url: Option<String>`
  - `dispute_reason: Option<String>`
  - `initiated_by: UserId`, `initiated_at`, `settled_at`

### 3.8 Agrégats `Sale` & `OfflineSyncConflict` (Ventes comptoir & PWA)
- **`Sale`** :
  - `id: SaleId` (UUIDv7 généré côté client en offline ou serveur en online)
  - `receipt_number: String` (ex. `VNT-2026-0198`)
  - `warehouse_id: WarehouseId`, `seller_id: UserId`
  - `payment_method: PaymentMethod` (`Cash`, `Wave`, `OrangeMoney`, `Card`)
  - `status: SaleStatus` (`Completed`, `Returned`, `PartiallyReturned`)
  - `lines: Vec<SaleLine>` (`product_id`, `quantity`, `unit_price_ttc`, `vat_rate`, `discount_rate`, `line_total_ttc`, `allocated_batches: Vec<(BatchId, Quantity)>`)
  - `subtotal_ttc: Money`, `total_discount: Money`, `total_vat: Money`, `total_ttc: Money` (arrondi au FCFA entier)
  - `idempotency_key: IdempotencyKey`
  - `origin: SaleOrigin` (`Online` | `OfflineSynced`)
  - `sold_at: DateTime<Utc>`, `synced_at: Option<DateTime<Utc>>`
- **`OfflineSyncConflict`** :
  - `id`, `client_sale_id`, `idempotency_key`, `warehouse_id`, `seller_id`
  - `payload_json: JsonValue` (capture complète de la vente soumise)
  - `conflict_reason: String` (ex. *Stock insuffisant sur Produit X : demandé 5, disponible 2*)
  - `status: ConflictStatus` (`PendingArbitration`, `ResolvedAdjusted`, `Cancelled`)
  - `resolved_by: Option<UserId>`, `resolution_note: Option<String>`, `resolved_at`

### 3.9 Agrégats `AlertRule`, `AlertNotification`, `User` & `AuditLog`
- **`AlertRule`** : `{ id, product_id, warehouse_id, min_stock_threshold, expiry_warning_days (30), expiry_critical_days (7), notify_email: bool, notify_sms: bool, recipients, is_active }`
- **`AlertNotification`** : `{ id, alert_type (LowStock | ExpiryJ30 | ExpiryJ7 | Expired), severity (Warning | Critical), product_id, warehouse_id, batch_id: Option, channel (Email | Sms), recipient, status (Pending | Sent | Failed | Acknowledged), deduplication_key, created_at, sent_at, acknowledged_by }`
- **`User`** : `{ id, full_name, email, phone, password_hash (Argon2id), role: Role, assigned_warehouse_ids: Vec<WarehouseId>, is_active, last_login_at, created_at, deleted_at }`
- **`AuditLog`** *(append-only)* : `{ id, actor_id, actor_role, action, entity_type, entity_id, before_state: Option<Json>, after_state: Option<Json>, ip_address, request_id, occurred_at }`

---

## 4. Invariants métier fondamentaux

Ces **6 invariants** sont non négociables et doivent être garantis simultanément dans `sunustock-domain` (tests unitaires) et dans PostgreSQL (contraintes & transactions) :

1. **Stock jamais négatif** : pour tout tuple `(product_id, warehouse_id, batch_id)`, `available_qty >= 0` en permanence. Toute opération de sortie qui aboutirait à `< 0` est rejetée avant validation transactionnelle.
2. **Mouvements de stock strictement immuables** : aucune ligne de `stock_movements` n'est jamais modifiée ni supprimée. Toute erreur de saisie ou retour client donne lieu à un **nouveau mouvement compensatoire** lié au mouvement ou document d'origine.
3. **Transitions légales des machines à états** :
   - Bon de commande : `brouillon → validé → partiellement reçu → reçu → soldé` (et `validé → reçu` en cas de livraison complète en une fois), avec `annulé` autorisé uniquement depuis `brouillon` ou `validé` (si `received_qty == 0` sur toutes les lignes). Aucune transition arrière ni saut d'état (ex. impossible de passer `brouillon → reçu`, `partiellement reçu → annulé` ou `validé → soldé`).
   - Règlement fournisseur : `en_attente → payé`, `en_attente → litige`, `litige → payé`. Un paiement `payé` est terminal et déclenche le passage du BC `reçu → soldé`.
4. **Atomicité et cycle de vie des transferts inter-dépôts** : un transfert suit le cycle `in_transit → received | cancelled` (`S3`). La création débite atomiquement le dépôt source (`transfer_out`, FEFO si périssable, lots périmés exclus) en figeant chaque `batch_id` sur `transfer_lines`. La réception crédite atomiquement le dépôt destination (`transfer_in`) sur le **même `batch_id`** (lot, péremption et coût conservés). L'annulation (motif ≥ 5 car.) recrédite atomiquement le dépôt source (`transfer_in` compensatoire). À chaque instant, `stock_levels.quantity == SUM(stock_movements.quantity)` est préservé.
5. **FEFO strict pour les produits périssables** : toute sortie sur un produit où `is_perishable = true` (vente, transfert) alloue automatiquement les lots dans l'ordre `expiry_date ASC, created_at ASC` en excluant tout lot expiré (`expiry_date < CURRENT_DATE`). Seule une sortie de type `Breakage` (mise au rebut) ou `InventoryAdjustmentOut` peut déstocker un lot expiré.
6. **Intégrité financière & traçabilité** : aucun calcul monétaire en flottant (`f32`/`f64`) ; toute écriture métier porte obligatoirement `actor_id` et `occurred_at` (UTC).

---

## 5. Règles de gestion numérotées (RG)

### Catalogue & Prix
- **RG-01 (Monnaie FCFA & règle d'arrondi)** : Tous les montants sont stockés en entier `i64` exprimé en centimes de FCFA (1 FCFA = 100 centimes), sans jamais utiliser de flottant.
  - **Totaux de bon de commande (arbitrage P6)** : chaque ligne est calculée en **centimes exacts** (`round_half_up` en arithmétique entière `i128`) : `line_ht = round_half_up(ordered_millis × unit_cost_centimes / 1000)` et `line_vat = round_half_up(line_ht × vat_rate_bps / 10_000)`. Les centimes HT et TVA sont sommés sur l'ensemble des lignes sans perte intermédiaire, puis le **sous-total HT** et la **TVA totale** sont arrondis *half-up* au **FCFA entier** (multiple de 100 centimes) ; enfin `total_centimes = subtotal_centimes + vat_centimes` (garantit `CHECK (total_centimes = subtotal_centimes + vat_centimes)`). Cette méthode évite le biais cumulatif d'un arrondi par ligne (ex. 2 lignes de `100,40 FCFA` somment `200,80 FCFA → 201 FCFA` au lieu de `200 FCFA`).
  - **Précision du CUMP (`RG-01` / `RG-10`)** : contrairement aux totaux de facture/BC arrondis au FCFA entier, le **CUMP** (`products.avg_purchase_price_centimes`) est conservé à la précision du **centime exact** (*half-up* en `i128`) conformément à `RG-01` afin d'éviter toute dérive d'arrondi cumulative sur les coûts unitaires.
- **RG-02 (TVA & prix TTC)** : Le prix de vente catalogue est saisi en TTC. Le taux de TVA est défini par produit (`0 %` exonéré ou `18 %` taux normal Sénégal). La TVA incluse est calculée par `montant_ht = round(montant_ttc / (1 + taux))` et `tva = montant_ttc - montant_ht`.
- **RG-03 (Code-barres EAN-13)** : Lorsqu'il est renseigné, le code-barres doit respecter le format EAN-13 (13 chiffres + clé de contrôle valide) et être unique parmi les produits non archivés.
- **RG-04 (Catégories 2 niveaux)** : Une catégorie est soit une **Famille** (`parent_id IS NULL`), soit une **Sous-famille** rattachée à une Famille. Une profondeur supérieure à 2 niveaux est interdite.
- **RG-05 (Unités & conditionnement)** : Les quantités sont stockées dans l'unité de base avec 3 décimales (`NUMERIC(14,3)`). Si un produit possède un conditionnement fournisseur (`1 carton = N unités`), toute réception saisie en cartons est convertie en `nb_cartons × N` avant crédit du stock et calcul du CUMP.

### Stock, Lots, CUMP & Mouvements
- **RG-06 (Stock ≥ 0)** : Le stock disponible d'un lot ne peut jamais devenir négatif. Le contrôle s'effectue sous verrou transactionnel (`SELECT ... FOR UPDATE`, cf. ADR-0004).
- **RG-07 (Immutabilité du grand livre)** : Les tables `stock_movements` et `audit_logs` sont strictement *append-only*. Des triggers PostgreSQL rejettent tout `UPDATE` ou `DELETE`.
- **RG-08 (Lots périssables vs non-périssables)** : Si `product.is_perishable = true`, toute réception ou ajustement positif exige un `batch_number` et une `expiry_date` strictement future (sauf ajustement d'inventaire explicite). Si `is_perishable = false`, le stock est agrégé sur le lot implicite `DEFAULT` (`expiry_date = NULL`).
- **RG-09 (FEFO & blocage périmés)** : Lors d'une vente comptoir d'un produit périssable, le système sélectionne automatiquement les lots avec `available_qty > 0` et `expiry_date >= CURRENT_DATE` triés par `expiry_date ASC`. Si la somme des lots non expirés est inférieure à la quantité demandée, la vente est refusée (même si des lots expirés existent en stock).
- **RG-10 (Valorisation CUMP)** : À chaque réception fournisseur de quantité $Q_{\text{in}}$ au coût unitaire $C_{\text{in}}$ (en unité de base), le CUMP global du produit est recalculé :
  $$\text{CUMP}_{\text{nouveau}} = \frac{(Q_{\text{actuel}} \times \text{CUMP}_{\text{actuel}}) + (Q_{\text{in}} \times C_{\text{in}})}{Q_{\text{actuel}} + Q_{\text{in}}}$$
  La valeur du stock sur le tableau de bord est égale à $\sum (\text{stock\_disponible} \times \text{CUMP})$.
- **RG-16 (Transfert inter-dépôts atomique)** : Un transfert exige `source_warehouse_id != destination_warehouse_id`. Les quantités transférées conservent leur `batch_number`, leur `expiry_date` et leur `unit_cost_centimes` dans le dépôt cible.
- **RG-17 (Casse, vol et ajustements)** : Tout mouvement de type `Breakage`, `Theft`, `InventoryAdjustmentIn` ou `InventoryAdjustmentOut` exige un motif textuel non vide (minimum 5 caractères) et est journalisé dans `audit_logs`.

### Ventes comptoir, Remises & Hors-ligne
- **RG-11 (Prix fixe & remises)** : Le prix unitaire catalogue est non modifiable par le Vendeur au comptoir. Le Vendeur peut appliquer une remise ligne ou globale plafonnée à **10 %** (`1000 bps`). Le Gestionnaire et l'Administrateur peuvent dépasser ce plafond ; une alerte visuelle et une trace d'audit sont générées si le prix net passe sous le CUMP.
- **RG-12 (Paiement comptant)** : Toute vente comptoir enregistre obligatoirement un moyen d'encaissement (`Cash`, `Wave`, `OrangeMoney`, `Card`). Aucun solde débiteur client (crédit/ardoise) n'est géré dans le MVP.
- **RG-13 (Retours & annulations de vente)** : Une vente clôturée n'est jamais supprimée. Un retour total ou partiel (autorisé uniquement au Gestionnaire ou à l'Administrateur, motif obligatoire) crée des mouvements `CustomerReturn` (`+`) recréditant le lot d'origine (ou un nouveau lot vérifié) et met à jour le statut de la vente (`PartiallyReturned` / `Returned`).
- **RG-21 (Idempotence)** : Toute création de vente (en ligne ou synchronisée depuis la PWA) et tout déclenchement de paiement Wave porte une `idempotency_key` (UUID). Un rejeu réseau renvoie la réponse initiale sans double décrément ni double paiement.
- **RG-22 (Conflit hors-ligne)** : Lorsqu'une vente saisie hors-ligne est synchronisée alors que le stock serveur disponible est inférieur à la quantité vendue, le serveur rejette le décrément (respect de `RG-06`) et crée un enregistrement `OfflineSyncConflict` (`PendingArbitration`) notifié au Gestionnaire/Administrateur pour arbitrage (ajustement d'inventaire préalable + re-validation, ou annulation).

### Approvisionnement & Paiements fournisseurs
- **RG-14 (Transitions bon de commande)** :
  - `draft` (`brouillon`) → `validated` (`validé` : Gestionnaire ou Admin, au moins 1 ligne avec `ordered_qty > 0`, produits non archivés) ou `cancelled` (`annulé`, motif ≥ 5 caractères).
  - `validated` (`validé`) → `partially_received` (`partiellement reçu` si reliquat > 0), `received` (`reçu` si toutes les lignes sont totalement réceptionnées ou sur clôture manuelle du reliquat par l'Admin) ou `cancelled` (`annulé`, uniquement si aucune réception n'a encore été enregistrée + motif ≥ 5 caractères).
  - `partially_received` (`partiellement reçu`) → `partially_received` (livraison partielle supplémentaire) ou `received` (`reçu` lorsque le solde est réceptionné ou clôturé manuellement par l'Administrateur). L'annulation est **strictement interdite** dès cet état.
  - `received` (`reçu`) → `settled` (`soldé` : Administrateur uniquement via `Permission::SupplierPaymentManage`, strictement conditionné à l'existence d'un `SupplierPayment` confirmé au statut `paid` — `RG-20`).
  - Un BC `validated`, `partially_received`, `received`, `settled` ou `cancelled` est **verrouillé** : ses lignes, prix, fournisseur et dépôt ne sont plus modifiables. Toutes les mutations exigent `expected_version` (`409 Conflict` en cas de version divergente).
- **RG-15 (Réceptions partielles & clôture de reliquat)** : Un BC à l'état `validated` ou `partially_received` accepte $1..N$ réceptions (`goods_receipts`, chacune portant son `warehouse_id` effectif). Pour chaque ligne, `received_qty_cumulée <= ordered_qty` (tolérance 0 % : toute sur-réception est rejetée en `409 Conflict`). Chaque réception est exécutée dans une **unique transaction ACID** créditant le stock, créant les lots périssables (`RG-08`), écrivant les mouvements immuables (`RG-07`) et recalculant le CUMP (`RG-10`). La clôture manuelle d'un reliquat (`close_remainder = true`) est **réservée à l'Administrateur** (`403` pour Gestionnaire), exige un motif ≥ 5 caractères et trace les quantités commandée vs reçue par produit dans `purchase_order_status_history` et `audit_log`.
- **RG-20 (Règlement Wave sandbox)** : Un règlement fournisseur ne peut être initié que sur un BC à l'état `reçu` et sans paiement `payé` existant. Transitions autorisées : `en_attente → payé`, `en_attente → litige`, `litige → payé`. Le passage à `payé` fait transiter atomiquement le BC vers `soldé`.

### Alertes, Sécurité & Gouvernance
- **RG-18 (Alertes seuil minimum)** : Après chaque sortie de stock, si la somme `available_qty` (lots non expirés) d'un produit dans un dépôt devient `<= min_stock_threshold`, une alerte `LowStock` est émise sur les canaux configurés (Email/SMS). Une clé de déduplication empêche le spam tant que l'alerte active n'a pas été acquittée ou que le stock n'est pas repassé au-dessus du seuil.
- **RG-19 (Alertes péremption J-30 & J-7)** : Un job planifié quotidien du `sunustock-worker` analyse tous les lots actifs (`available_qty > 0`, `expiry_date IS NOT NULL`) :
  - `7 < jours_restants <= 30` → alerte `ExpiryJ30` (`Warning`)
  - `0 <= jours_restants <= 7` → alerte `ExpiryJ7` (`Critical`)
  - `jours_restants < 0` → alerte `Expired` (`Critical`, lot automatiquement bloqué à la vente selon `RG-09`).
- **RG-23 (RBAC & périmètre dépôts)** : Les permissions sont vérifiées côté serveur (couche Application/API). Un Vendeur ne peut enregistrer des ventes et consulter le stock que sur les dépôts qui lui sont explicitement affectés.
- **RG-24 (Audit complet)** : Toute mutation sensible (création/modification produit ou prix, validation/annulation BC, ajustement/casse/vol, retour vente, paiement Wave, gestion utilisateur/rôle, résolution de conflit offline) écrit dans `audit_logs` (`actor_id`, `action`, `entity`, `before/after`, `occurred_at`).
- **RG-25 (Archivage / Soft delete)** : Un produit, fournisseur, dépôt ou utilisateur référencé par un mouvement, une vente ou un BC ne peut pas être supprimé physiquement ; il est désactivé (`is_active = false`, `deleted_at = NOW()`).
- **RG-26 (Mono-tenant, multi-dépôts)** : Une instance déployée dessert un unique commerce composé de $1..N$ dépôts partageant le même catalogue produits et référentiel fournisseurs.

---

## 6. Directives DBA (Conception PostgreSQL)

En préparation du schéma SQLx (migrations ultérieures), le modèle impose les garanties relationnelles suivantes :

- **Clés primaires** : `UUID` (UUIDv7 généré applicativement) partout pour éviter les séquences distribuées et supporter le mode hors-ligne.
- **Contraintes d'intégrité physiques** :
  - `CHECK (available_qty >= 0)` sur `stock_batches` (`RG-06`).
  - `CHECK (quantity > 0)` sur `stock_movements`, `sale_lines`, `purchase_order_lines`.
  - `CHECK (source_warehouse_id <> destination_warehouse_id)` sur `stock_transfers` (`RG-16`).
  - `CHECK (sale_price_ttc_centimes >= 0 AND weighted_avg_cost_centimes >= 0)` sur `products`.
- **Triggers d'immutabilité** : trigger `BEFORE UPDATE OR DELETE` levant une exception `ERRCODE = 'restrict_violation'` sur `stock_movements` et `audit_logs` (`RG-07`, `RG-24`).
- **Index stratégiques** :
  - `stock_batches(product_id, warehouse_id, expiry_date ASC) WHERE available_qty > 0` → optimise directement l'allocation FEFO (`RG-09`) et les alertes de péremption (`RG-19`).
  - `stock_movements(warehouse_id, occurred_at DESC)` et `(product_id, occurred_at DESC)` → accélère le journal de traçabilité et les exports.
  - `sales(sold_at DESC, warehouse_id)` et `sale_lines(product_id, sale_id)` → alimente le tableau de bord (CA journalier/mensuel, Top 10 ventes).
  - `products(barcode) WHERE barcode IS NOT NULL AND deleted_at IS NULL` (index unique partiel, scan douchette < 5 ms).
  - `pg_trgm` / GIN sur `products(name)` pour recherche rapide au comptoir.
