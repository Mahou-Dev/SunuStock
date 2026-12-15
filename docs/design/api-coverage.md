# Couverture API du prototype (`docs/openapi.yaml`) — SunuStock

Ce document recense **chaque fonction visible** dans les 3 écrans du prototype ([login.html](./prototype/login.html), [dashboard.html](./prototype/dashboard.html), [pos.html](./prototype/pos.html)) et son statut vérifié face au contrat réel de l'API ([docs/openapi.yaml](../openapi.yaml), branche `develop` à jour après merge des PR `#17` et `#18`).

- **Légende des statuts :**
  - **`supporté`** : endpoint, paramètres, DTO et permission déjà disponibles dans `docs/openapi.yaml`.
  - **`à ajouter côté API`** : absent (ou paramètre manquant) dans l'API actuelle — nécessite évolution backend, ou retrait de l'écran d'accueil.
  - **`interface seulement`** : calcul ou comportement purement local côté navigateur/WASM sans persistance ni champ API dédiés.

---

## 1. Écran Connexion ([login.html](./prototype/login.html))

| Fonction visible | Statut | Preuve `docs/openapi.yaml` & notes | Traitement prototype / Lots B–C |
| :--- | :--- | :--- | :--- |
| Formulaire email + mot de passe | **`supporté`** | `POST /api/v1/auth/login` (`LoginRequest`: `email`, `password` → `AuthTokensResponse` + cookie `HttpOnly`). | Conservé tel quel (`autocomplete="email"` / `"current-password"`). |
| Verrouillage compte (trop de tentatives) | **`supporté`** | `POST /api/v1/auth/login` répond `423 Locked` (`application/problem+json`). | Affiché dans `#login-alert` avec message français guidant vers le gérant. |
| Renouvellement silencieux & déconnexion | **`supporté`** | `POST /api/v1/auth/refresh`, `POST /api/v1/auth/logout` (`X-Requested-With` requis) et `GET /api/v1/auth/me`. | Géré par le socle session du Lot A. |
| Bouton bascule thème clair/sombre | **`interface seulement`** | Préférence UI locale (`theme-init.js` + liste blanche stockage local). | Conservé. |
| Bouton afficher/masquer mot de passe | **`interface seulement`** | Bascule `type="password"` / `"text"` en mémoire DOM. | Conservé. |
| Aide « Mot de passe oublié ? Adressez-vous au gérant » | **`supporté`** | Aucun auto-service public ; réinitialisation Admin via `POST /api/v1/users/{id}/reset-password` (`users:manage`). | Libellé strictement aligné sur l'API réelle. |

---

## 2. Tableau de bord ([dashboard.html](./prototype/dashboard.html))

| Fonction visible | Statut | Preuve `docs/openapi.yaml` & notes | Traitement prototype / Lots B–C |
| :--- | :--- | :--- | :--- |
| Sélecteur de dépôt (`Tous dépôts`, `Boutique Escale`, `Dépôt Boucotte`) | **`supporté`** | `GET /api/v1/warehouses` (`authenticated`) filtre automatiquement selon rôle (`Admin` = tous actifs ; `Gestionnaire`/`Vendeur` = `user_warehouses` fail-closed). Passe `warehouse_id` en query aux autres appels. | Conservé. |
| Cloche notifications & compteur (`2`) | **`supporté`** | `GET /api/v1/alerts?status=open` (`alert:banner_read`) et `open_alerts_count` sur `GET /api/v1/analytics/summary`. | Conservé. |
| Recherche globale `Ctrl+K` — **articles & code-barres** | **`supporté`** | `GET /api/v1/products?q=...` (`catalog:read`) et `GET /api/v1/products/by-barcode/{code}`. | Conservé (`Rechercher un article...`). |
| Recherche globale `Ctrl+K` — **bons de commande par texte** | **`à ajouter côté API`** | `GET /api/v1/purchase-orders` accepte `status`, `supplier_id`, `from`, `to`, `limit`, `cursor`, **pas de paramètre `q`**. | **Retiré du libellé prototype** (`"..., un bon..."` remplacé par `"Rechercher un article..."`). |
| Bouton `Exporter inventaire` | **`supporté`** | `GET /api/v1/reports/inventory.pdf` et `.xlsx` (`reports:export`, filtres `warehouse_id`, `category_id`). Refusé `403` au Vendeur. | Conservé. |
| Bouton `Ouvrir la caisse` | **`interface seulement`** | Navigation interne vers la route caisse (`/pos`), visible selon rôle. | Conservé. |
| `Ventes du jour`, variation `%` & nb d'encaissements | **`supporté`** | `GET /api/v1/analytics/summary` → `today_revenue_ttc_centimes`, `revenue_variation_bps`, `today_sale_count`. | Conservé. |
| `Valeur du stock disponible` & `Marge estimée 30 j` | **`supporté`** | `GET /api/v1/analytics/summary` → `sellable_stock_value_centimes`, `period_margin_ht_centimes`, `period_margin_rate_bps` (omis pour `Vendeur`). | Conservé. |
| Sous-libellé `"142 articles en rayon"` sous Valeur du stock | **`à ajouter côté API`** *(ou 2e appel)* | `AnalyticsSummaryResponse` ne retourne pas le total d'articles actifs (seuls `out_of_stock_products_count` et `low_stock_products_count` sont présents ; un total catalogue nécessite un appel séparé). | **Remplacé dans `dashboard.html`** par `"2 dépôts · 1 rupture, 3 stocks bas"` issu directement de `/analytics/summary`. |
| Rail « À traiter maintenant » — Ruptures & lots à J-7 | **`supporté`** | `GET /api/v1/alerts?status=open` (`AlertDto`: `product_name`, `warehouse_name`, `alert_type`, `batch_number`, `expiry_date`) + `POST /api/v1/alerts/{id}/acknowledge` (`alert:manage`). Note : les bons en attente viennent de `GET /api/v1/purchase-orders?status=validated` (`PurchaseOrderSummaryDto`: `order_number`, `supplier_name`, `total_centimes`). Note : `PurchaseOrderDto` ne porte pas de date de livraison prévue et `AlertDto` ne porte pas la quantité exacte d'un lot sans croisement avec `GET /api/v1/stock/levels`. | **Sous-libellés corrigés** dans `dashboard.html` pour n'afficher que des champs réels de `AlertDto` et `PurchaseOrderSummaryDto`. |
| Courbe 7 jours comparée à la semaine précédente | **`supporté`** | `GET /api/v1/analytics/sales?granularity=daily&from=...&to=...&warehouse_id=...` (`SalesSeriesPointDto`, 2 appels : semaine N et N-1). | Conservé. |
| Tableau « Derniers mouvements » — **5 lignes + `Voir tout`** | **`supporté`** | `GET /api/v1/stock/movements?limit=5&warehouse_id=...` (`StockMovementDto`: `product_name`, `warehouse_code`, `movement_type`, `signed_quantity_millis`, `unit_price_centimes`, `unit_cost_centimes`, `occurred_at`, `reason`). Montant ligne calculé côté UI à partir de quantité × prix/coût ; `warehouse_code` mappé vers nom via `/warehouses`. Note : le nom utilisateur (`Awa Diallo`) n'est pas sur `StockMovementDto` (`user_id` uniquement). | **Réduit à 5 lignes** avec lien **`Voir tout`** et sous-libellés nettoyés (`Ticket n° 1084` sans nom vendeur absent du DTO). |
| **Onglets du tableau** (`Tout`, `Ventes`, `Réceptions`, `Ajustements`) | **`supporté`** | `GET /api/v1/stock/movements?movement_type=sale` \| `reception` \| `adjustment`. | Conservé (`Tout (5) \| Ventes \| Réceptions \| Ajustements`). |
| Recherche texte `#mov-search` sur le tableau des mouvements | **`à ajouter côté API`** | `GET /api/v1/stock/movements` **n'a pas de paramètre `q`** (filtres disponibles : `movement_type`, `product_id`, `warehouse_id`, `user_id`, `from`, `to`, `limit`, `cursor`). | **Supprimé de `dashboard.html`** (point 5). |
| **Sélection multiple** (cases à cocher) & **bandeau de sélection** (`.bulk-bar`) | **`à ajouter côté API`** | Aucun endpoint d'action groupée sur les mouvements (grand livre immuable) n'existe dans `docs/openapi.yaml`. | **Supprimé de `dashboard.html`** (point 5). |
| Bouton détail par ligne (`•••`) sur mouvements | **`à ajouter côté API`** | Aucun endpoint `GET /api/v1/stock/movements/{id}` n'existe dans `docs/openapi.yaml`. | **Supprimé de `dashboard.html`** (point 5). |
| Mention pied « Règlements fournisseurs Wave à jour (aucun litige en attente) » | **`à ajouter côté API`** | Aucun endpoint global `GET /api/v1/payments` n'existe (seulement `GET /api/v1/purchase-orders/{id}/payments` par bon de commande). | **Supprimé de `dashboard.html`** (point 5) et remplacé par `"5 derniers mouvements · Tous dépôts"`. |
| Navigation mobile basse (Accueil / Comptoir / Mouvements / Urgences) | **`interface seulement`** | Routage client vers `/dashboard`, `/pos`, `/movements`, `/alerts`. | Conservé. |

---

## 3. Caisse comptoir ([pos.html](./prototype/pos.html))

| Fonction visible | Statut | Preuve `docs/openapi.yaml` & notes | Traitement prototype / Décision requise |
| :--- | :--- | :--- | :--- |
| Recherche produit ou code-barres (`#pos-search`) | **`supporté`** | `GET /api/v1/products?q=...&warehouse_id=...` et `GET /api/v1/products/by-barcode/{code}?warehouse_id=...`. | Conservé. |
| Filtre catégories (`.cat-strip`) | **`supporté`** | `GET /api/v1/categories` (`CategoryDto`) + `GET /api/v1/products?category_id=...&warehouse_id=...`. | Conservé (avec fondu horizontal de bord). |
| Tuiles articles : nom, prix FCFA, stock restant, rupture désactivée | **`supporté`** | `ProductDto` : `name`, `sale_price_centimes`, `stock_quantity_millis`, `unit`, `stock_status` (`ok` \| `low` \| `out_of_stock`). | Conservé. |
| Badge `Expire dans 5 j` sur tuile article | **`supporté`** *(2e appel)* | Non présent directement dans `ProductDto` (`is_perishable` uniquement) ; obtenu par croisement avec `GET /api/v1/alerts?status=open&alert_type=expiry_j7&warehouse_id=...` (`alert:banner_read`, accessible au Vendeur `AL6`). | Conservé en notant le double appel cacheable en session. |
| Panier (`+ / -`, supprimer, vider, totaux temps réel, dock pouce) | **`interface seulement`** | État local navigateur jusqu'à validation de la vente (`POST /api/v1/stock/sales`). | Conservé (dock masqué quand onglet `Ticket` actif sur mobile). |
| **Remise** sur ligne (`Remise appliquée` / `-5 %`) | **`supporté`** | `SaleLineInput.discount_bps` dans `POST /api/v1/stock/sales` (`0..=10000`, plafonné à `1000` = `10 %` pour un Vendeur, `RG-11`), reflété dans `SaleDto.discount_centimes` et `SaleLineDto.discount_bps`. | Conservé (saisie/édition remise ligne à prévoir en lot C). |
| **Modes de paiement en caisse** (`Espèces`, `Wave`, `Orange Money`, `Carte`) | **`supporté` (déjà en base & OpenAPI)** | **Vérifié sur `docs/openapi.yaml` et `crates/domain/src/stock.rs` (`L456-461`) :** `CreateSaleRequest.payment_method` est **déjà présent et obligatoire**, acceptant `cash`, `wave`, `orange_money`, `card` (`RG-12`). Enregistré directement dans `sales.payment_method` (`crates/infrastructure/src/stock/mutations.rs:115-133`) **sans aucun appel à une passerelle externe**. | **En attente de votre arbitrage (options (a) vs (b) ci-dessous).** |
| Champ numéro téléphone client (`#client-phone`) pour Mobile Money | **`à ajouter côté API`** *(non pertinent si enregistré)* | `CreateSaleRequest` n'accepte aucun numéro de téléphone client. Comme `Wave` au comptoir est un simple enregistrement de mode de règlement (pas un paiement initié par passerelle), ce champ n'a pas de champ cible en base. | Sera retiré avec l'option (a) ou (b). |
| **Rendu de monnaie** (`Somme remise` `15 000` / `20 000`, `Monnaie à rendre : 689 FCFA`) | **`interface seulement`** | Aucun champ `amount_tendered` / `change_due` dans `CreateSaleRequest` ni `SaleDto` ; calcul purement comptoir pour assister la caissière. | Conservé côté interface uniquement si `Espèces` est choisi. |
| Écran de confirmation + n° de ticket (`VNT-...`) | **`supporté`** | `SaleDto` retourné en `201 Created` (`receipt_number`, `total_centimes`, `payment_method`, `lines`). | Conservé (en-tête Idempotency-Key transmis sur `POST /api/v1/stock/sales`). |

---

## 4. Arbitrage caisse requis — Deux options chiffrées pour `payment_method` (aucune modification faite avant décision)

> **Constat factuel vérifié sur le dépôt :** contrairement à ce que le libellé initial supposait, `payment_method` **existe déjà** dans le schéma PostgreSQL (`enum payment_method`, P4), dans `crates/domain/src/stock.rs`, dans `CreateSaleRequest` et dans `docs/openapi.yaml` (`cash`, `wave`, `orange_money`, `card`, champ obligatoire). Aucun appel de passerelle Mobile Money n'est effectué lors d'une vente comptoir (la passerelle Wave simulée du P13 concerne uniquement les paiements fournisseurs).

### Clarification importante sur `Wave` à la caisse
- Dans les deux options s'appuyant sur un choix `Wave`, **`Wave` à la caisse est exclusivement un mode de paiement ENREGISTRÉ sans appel de passerelle** : le client règle par QR code ou transfert sur le compte marchand de la boutique, la caissière constate la réception et sélectionne `Wave` afin d'enregistrer la ventilation de caisse (`sales.payment_method = 'wave'`).
- Conformément à votre consigne, **`Carte` et `Orange Money` seront retirés** de la feuille d'encaissement (sauf demande contraire de votre part), ainsi que le champ `#client-phone` qui laissait croire à tort à un déclenchement de passerelle.

### Comparatif chiffré des deux options

| Critère | Option (a) *(recommandée)* — Garder `payment_method` (enregistré), réduit à `Espèces` et `Wave` | Option (b) — Retirer le choix du mode de paiement en caisse |
| :--- | :--- | :--- |
| **Comportement utilisateur** | Dans la feuille d'encaissement, deux grands pavés `>= 54 px` : **`Espèces`** (affiche billets rapides + **rendu de monnaie côté interface uniquement**) et **`Wave (enregistré)`** (aucun appel passerelle, aucun téléphone à saisir). | Un seul écran d'encaissement sans sélecteur de moyen de règlement (ou uniquement billets rapides / rendu de monnaie espèces côté interface). |
| **Impact Backend / DB / OpenAPI** | **0 j requis** en gardant le contrat actuel (`CreateSaleRequest.payment_method` existe déjà ; le frontend n'envoie que `"cash"` ou `"wave"`). *Variante stricte (+0,5 j)* : restreindre côté serveur/OpenAPI/tests pour refuser `orange_money` et `card` (migration ou validation domaine + `cargo xtask api-docs`). | **0 j** si le frontend envoie `"cash"` en dur *(non recommandé : fausse la comptabilité espèces vs Wave si des clients paient par Wave)*. **0,5 j backend** si l'on supprime ou rend optionnel `payment_method` en DB + domaine + API + `docs/openapi.yaml` + tests. |
| **Impact Frontend (Lot C)** | **0,25 j** : simplifier `.pay-grid` à 2 colonnes (`Espèces`, `Wave`) avec mention discrète « Wave enregistré (hors passerelle) », retirer `#client-phone`, garder calcul monnaie `interface seulement`. | **0,1 j** : supprimer `.pay-grid` et `#mobile-pay-box` de la feuille d'encaissement. |
| **Impact métier à Ziguinchor** | Permet la distinction vitale en fin de journée entre **argent dans le tiroir-caisse (`Espèces`)** et **encaissements sur téléphone boutique (`Wave`)**, sans aucune complexité de passerelle. | Empêche de distinguer les ventes Wave des ventes en espèces lors de l'arrêté de caisse du soir. |

> **Statut actuel :** rien n'a été codé côté backend et les boutons de `pos.html` restent inchangés dans l'attente de votre validation entre l'option **(a)** *(et de l'éventuelle restriction serveur ou non de `orange_money`/`card`)* et l'option **(b)**.
