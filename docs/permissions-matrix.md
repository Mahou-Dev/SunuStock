# SunuStock — Matrice des permissions (RBAC)

> **Références** : [ADR-0003 (Auth JWT & RBAC)](adr/0003-auth-jwt-rbac.md) · [domain-model.md](domain-model.md) (`RG-11`, `RG-13`, `RG-14`, `RG-20`, `RG-23`, `RG-24`)

## Légende

| Symbole | Signification |
| :---: | :--- |
| ✅ | **Autorisé** sans restriction supplémentaire |
| ⚠️ | **Autorisé sous condition** (règle métier précisée dans la colonne *Condition / Règle*) |
| ❌ | **Interdit** (`403 Forbidden` retourné par `sunustock-api`) |

> **Principe de sécurité (Défense en profondeur)** : Toutes les permissions ci-dessous sont systématiquement vérifiées côté serveur dans la couche `sunustock-application` (`AuthorizationService`). Le masquage d'éléments dans l'interface Leptos n'est qu'un confort UX et ne constitue jamais un contrôle de sécurité.

---

## Matrice Rôle × Action

### 1. Catalogue (`EP-01`)

| Action | Administrateur | Gestionnaire de stock | Vendeur | Condition / Règle |
| :--- | :---: | :---: | :---: | :--- |
| Rechercher / consulter les produits actifs & scanner EAN-13 | ✅ | ✅ | ✅ | Vendeur voit le stock de ses dépôts affectés (`RG-23`) |
| Consulter le coût d'achat / CUMP d'un produit | ✅ | ✅ | ❌ | Donnée financière sensible (marge) |
| Créer / modifier des catégories (Famille / Sous-famille) | ✅ | ✅ | ❌ | Profondeur max 2 niveaux (`RG-04`) |
| Créer / modifier une fiche produit (dont prix TTC & TVA) | ✅ | ✅ | ❌ | Tracé dans `audit_logs` (`RG-11`, `RG-24`) |
| Téléverser / remplacer la photo d'un produit | ✅ | ✅ | ❌ | Formats JPEG/PNG/WebP ≤ 2 Mo |
| Archiver (soft delete) un produit ou une catégorie | ✅ | ✅ | ❌ | Bloqué si catégorie contient des produits actifs (`RG-25`) |
| Importer un catalogue initial (CSV/XLSX) | ✅ | ✅ | ❌ | Prévisualisation & validation stricte préalable |

### 2. Approvisionnement (`EP-02`)

| Action | Administrateur | Gestionnaire de stock | Vendeur | Condition / Règle |
| :--- | :---: | :---: | :---: | :--- |
| Consulter les fournisseurs | ✅ | ✅ | ❌ | — |
| Créer / modifier / archiver un fournisseur | ✅ | ✅ | ❌ | Archivage uniquement si historique présent (`RG-25`) |
| Consulter les bons de commande | ✅ | ✅ | ❌ | — |
| Créer / éditer un bon de commande (`brouillon`) | ✅ | ✅ | ❌ | Édition impossible après validation (`RG-14`) |
| Valider un bon de commande (`brouillon → validé`) | ✅ | ✅ | ❌ | ≥ 1 ligne valide ; audité (`RG-14`, `RG-24`) |
| Annuler un bon de commande (`brouillon`/`validé → annulé`) | ✅ | ✅ | ❌ | Uniquement si `received_qty == 0` + motif (`RG-14`) |
| Enregistrer une réception (totale ou partielle) | ✅ | ✅ | ❌ | Lot + péremption obligatoires si périssable (`RG-08`, `RG-15`) |
| Clôturer manuellement un reliquat de bon de commande (`close_remainder`) | ✅ | ❌ | ❌ | Motif ≥ 5 car. obligatoire, tracé dans `purchase_order_status_history` & `audit_log` (arbitrage `P4`) |
| Exporter un bon de commande en PDF (`GET /api/v1/purchase-orders/{id}/pdf`) | ✅ | ✅ | ❌ | `Permission::ReportsExport` — `Seller -> 403` ; `StockManager` cloisonné **fail-closed** au dépôt destinataire du bon via `user_warehouses` ; audité (`purchase_order.export_pdf`) |

### 3. Stock, Multi-dépôts & Ventes comptoir (`EP-03`)

| Action | Administrateur | Gestionnaire de stock | Vendeur | Condition / Règle |
| :--- | :---: | :---: | :---: | :--- |
| Consulter l'état du stock par produit / lot | ✅ | ✅ | ⚠️ | Vendeur limité à ses dépôts affectés (`RG-23`) |
| Consulter le grand livre des mouvements de stock | ✅ | ✅ | ❌ | — |
| Enregistrer une vente comptoir (en ligne ou hors-ligne PWA) | ✅ | ✅ | ⚠️ | Vendeur limité à ses dépôts affectés (`RG-23`), comptant uniquement (`RG-12`) |
| Modifier le prix unitaire d'un produit au comptoir | ❌ | ❌ | ❌ | Prix fixe catalogue (`RG-11`) ; passer par la fiche produit |
| Appliquer une remise au comptoir ≤ 10 % | ✅ | ✅ | ✅ | Plafond Vendeur = 10 % (`RG-11`) |
| Appliquer une remise au comptoir > 10 % | ✅ | ⚠️ | ❌ | Gestionnaire/Admin autorisé ; alerte & audit si net < CUMP (`RG-11`) |
| Enregistrer un retour client / annulation compensatoire | ✅ | ✅ | ❌ | Motif obligatoire ; mouvement `CustomerReturn` (`RG-13`) |
| Déclarer une casse, un vol ou une destruction de périmé | ✅ | ✅ | ❌ | Motif ≥ 5 car. + audit obligatoire (`RG-17`, `RG-24`) |
| Réaliser un ajustement d'inventaire physique | ✅ | ✅ | ❌ | Motif obligatoire + audit obligatoire (`RG-17`, `RG-24`) |
| Transférer du stock entre deux dépôts | ✅ | ✅ | ❌ | Source ≠ destination, atomique (`RG-16`) |
| Arbitrer un conflit de synchronisation hors-ligne | ✅ | ✅ | ❌ | Ajustement ou annulation tracée (`RG-22`, `RG-24`) |

### 4. Alertes & Notifications (`EP-04`)

| Action | Administrateur | Gestionnaire de stock | Vendeur | Condition / Règle |
| :--- | :---: | :---: | :---: | :--- |
| Configurer les règles d'alerte (`GET/POST/PATCH/DELETE /api/v1/alert-rules`) | ✅ | ✅ | ❌ | `Permission::AlertManage` — seuils min, J-30/J-7, canaux `email`/`sms`/`in_app`, destinataires validés actifs `Admin`/`StockManager` (`RG-18`, `RG-19`) |
| Consulter toutes les alertes et les acquitter (`POST /api/v1/alerts/{id}/acknowledge`) | ✅ | ✅ | ❌ | `Permission::AlertManage` — multi-dépôts pour Admin & Gestionnaire (`RG-23`), acquittement audité (`alert.acknowledged`) |
| Consulter le bandeau d'alertes en lecture seule (`GET /api/v1/alerts`, `GET /api/v1/alerts/{id}`) | ✅ | ✅ | ⚠️ | `Permission::AlertBannerRead` — Vendeur cloisonné **fail-closed** à ses dépôts `user_warehouses` (`RG-23`), **DTO minimal sans coût ni métadonnée d'administration** (`403` sur autre dépôt) |
| Consulter la file d'expédition et relancer une notification en échec (`GET /api/v1/notifications`, `POST /api/v1/notifications/{id}/retry`) | ✅ | ❌ | ❌ | `Permission::NotificationsManage` — réservé strictement à l'Administrateur, relance auditée (`notification.retried`) |

### 5. Analytique & Exports (`EP-05`)

| Action | Administrateur | Gestionnaire de stock | Vendeur | Condition / Règle |
| :--- | :---: | :---: | :---: | :--- |
| Consulter la valorisation du stock CUMP (`GET /api/v1/analytics/stock-value`) | ✅ | ✅ | ❌ | `Permission::AnalyticsDashboardRead` — distingue stock vendable, périmé et physique total (`AN6`) |
| Consulter Top produits, Marge brute HT, Tendances MA7/MA30, Produits dormants et Prévisions (`GET /api/v1/analytics/{top-products,margin,trends,dormant-products,reorder-forecast}`) | ✅ | ✅ | ❌ | `Permission::AnalyticsDashboardRead` — `403 Forbidden` strict pour le Vendeur (`AN1`, `AN4`, `AN5`) |
| Consulter son résumé KPI & CA journalier/mensuel (`GET /api/v1/analytics/summary`, `/api/v1/analytics/sales`) | ✅ | ✅ | ⚠️ | `Permission::OwnSalesSummaryRead` — Vendeur cloisonné **fail-closed** à ses propres ventes et dépôts `user_warehouses` (`scope = "seller_own"`), **zéro CUMP, marge, stock ni BC** (`403` sur autre dépôt) |
| Exporter les rapports analytiques en CSV streaming (`?format=csv` sur `/api/v1/analytics/*`) | ✅ | ✅ | ❌ | `Permission::ReportsExport` — streaming RFC 4180, `Cache-Control: no-store`, neutralisation de formules sur texte seul (`403` pour le Vendeur — `AN7`) |
| Exporter l'état d'inventaire CUMP en PDF / `.xlsx` (`GET /api/v1/reports/inventory.{pdf,xlsx}`) | ✅ | ✅ | ❌ | `Permission::ReportsExport` — `Seller -> 403` ; `StockManager` cloisonné **fail-closed** (`user_warehouses`, `403` si affectation vide ou autre dépôt) ; `Cache-Control: no-store`, `Vary: Authorization` ; audité (`P12`) |
| Exporter catalogue, mouvements, bons de commande ou classeur analytique `.xlsx` (`GET /api/v1/reports/{products,stock-movements,purchase-orders,analytics}.xlsx`) | ✅ | ✅ | ❌ | `Permission::ReportsExport` — `Seller -> 403` ; `StockManager` cloisonné **fail-closed** (`user_warehouses`) ; streaming 64 Kio, plafonds `2 000` PDF / `10 000` XLSX, sémaphore `503` ; audité (`P12`) |

### 6. Paiements fournisseurs — Wave Sandbox (`EP-06`)

| Action | Administrateur | Gestionnaire de stock | Vendeur | Condition / Règle |
| :--- | :---: | :---: | :---: | :--- |
| Consulter les règlements et l'historique d'un BC (`GET /api/v1/purchase-orders/{id}/payments`, `GET /api/v1/payments/{id}`, `GET /api/v1/payments/{id}/history`) | ✅ | ⚠️ | ❌ | `Permission::SupplierPaymentRead` — lecture seule pour le Gestionnaire, cloisonné **fail-closed** aux dépôts affectés `user_warehouses` sur `purchase_orders.warehouse_id` (`403` si affectation vide ou autre dépôt) ; `403` pour le Vendeur (`PY5`) |
| Initier un règlement fournisseur Wave sandbox (`POST /api/v1/purchase-orders/{id}/payments`) | ✅ | ❌ | ❌ | `Permission::SupplierPaymentManage` — BC `received` obligatoire ; `Idempotency-Key` UUID obligatoire (`RG-21`) ; bénéficiaire lu uniquement depuis `suppliers.wave_phone` (alerte si modifié < 24 h) ; somme engagée ≤ total TTC (`RG-20`) |
| Ouvrir un litige, arbitrer (`pay_supplier` / `refund_cancel`), réconcilier ou solder un BC (`POST /api/v1/payments/{id}/{dispute,resolve-dispute,reconcile}`, `POST /api/v1/purchase-orders/{id}/settle`) | ✅ | ❌ | ❌ | `Permission::SupplierPaymentManage` — motif ≥ 5 car. sur litige/arbitrage ; litige interdit après `settled` (`409`) ; `/settle` vérifie en transaction `SUM(paid) == total_centimes` sans `initiated` ni `dispute_opened` (`RG-20`, `RG-24`, `ADR-0004`) |
| Endpoint Webhook Wave (`POST /api/v1/webhooks/wave`) | — | — | — | Authentifié par signature **HMAC-SHA256** `Wave-Signature` (multi-`v1=`, anti-rejeu temporel, plafond 64 Kio, rate-limit dédié ; pas de JWT utilisateur) |

### 7. Administration, Sécurité & Traçabilité (`EP-07`)

| Action | Administrateur | Gestionnaire de stock | Vendeur | Condition / Règle |
| :--- | :---: | :---: | :---: | :--- |
| S'authentifier, rafraîchir son token, se déconnecter, changer son mot de passe | ✅ | ✅ | ✅ | Propre compte uniquement |
| Créer / modifier / désactiver un utilisateur & changer son rôle | ✅ | ❌ | ❌ | Interdiction de désactiver le dernier Administrateur actif |
| Affecter un utilisateur à un ou plusieurs dépôts | ✅ | ❌ | ❌ | Détermine le périmètre `RG-23` |
| Créer / modifier / archiver un dépôt | ✅ | ❌ | ❌ | Archivage bloqué si stock dépôt > 0 (`RG-25`) |
| Lister les dépôts actifs accessibles (`GET /api/v1/warehouses`) | ✅ | ⚠️ | ⚠️ | Authentifié tout rôle : Admin = tous les dépôts actifs ; Gestionnaire et Vendeur = dépôts affectés `user_warehouses` uniquement (*fail-closed* `RG-23`, liste vide si aucune affectation) |
| Consulter la piste d'audit complète (`audit_logs`) | ✅ | ❌ | ❌ | Lecture seule (table immuable `RG-24`) |
| Accéder à `/health`, `/ready` et `/api-docs/openapi.json` | ✅ | ✅ | ✅ | Probes publiques techniques ; Swagger désactivable en prod |

---

## Synthèse des garde-fous de séparation des tâches (SoD)
1. **Un Vendeur** encaisse au comptoir (y compris hors-ligne) uniquement sur ses dépôts affectés, ne peut ni modifier les prix, ni dépasser `10 %` de remise, ni supprimer ou annuler une vente passée, ni voir les marges/CUMP.
2. **Un Gestionnaire de stock** pilote les opérations quotidiennes (catalogue, achats, réceptions, stock, transferts, inventaires, casse/vol, retours, alertes, rapports), mais ne peut ni décaisser les paiements fournisseurs Wave, ni gérer les comptes utilisateurs, ni consulter/altérer le journal d'audit global.
3. **Un Administrateur** dispose de la gouvernance complète (utilisateurs, rôles, dépôts, décaissements Wave, arbitrage de litiges, audit immuable).
