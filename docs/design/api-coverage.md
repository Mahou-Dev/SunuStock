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
| **Modes de paiement en caisse** (`Espèces`, `Wave`, `Orange Money`) | **`supporté` (déjà en base & OpenAPI)** | **Vérifié sur `docs/openapi.yaml` et `crates/domain/src/stock.rs` (`L456-461`) :** `CreateSaleRequest.payment_method` accepte `cash`, `wave`, `orange_money` (`RG-12`). Enregistré directement dans `sales.payment_method` (`crates/infrastructure/src/stock/mutations.rs:115-133`) **sans aucun appel ni vérification passerelle** (limite documentée dans [`docs/payments.md`](../payments.md#8-caisse-comptoir--modes-de-r%C3%A8glement-enregistr%C3%A9s-hors-passerelle)). | **Option (a) retenue :** `Espèces`, `Wave` et `Orange Money` en caisse ; **`Carte` retiré**. |
| Champ numéro téléphone client (`#client-phone`) pour Mobile Money | **`supprimé`** | `CreateSaleRequest` n'accepte aucun numéro de téléphone client et `Wave` / `Orange Money` au comptoir sont purement enregistrés sans appel de passerelle. | **Retiré de `pos.html` et exclu du Lot C.** |
| **Rendu de monnaie** (`Somme remise` `15 000` / `20 000`, `Monnaie à rendre : 689 FCFA`) | **`interface seulement`** | Aucun champ `amount_tendered` / `change_due` dans `CreateSaleRequest` ni `SaleDto` ; calcul purement comptoir pour assister la caissière. | Conservé côté interface uniquement si `Espèces` est choisi. |
| Écran de confirmation + n° de ticket (`VNT-...`) | **`supporté`** | `SaleDto` retourné en `201 Created` (`receipt_number`, `total_centimes`, `payment_method`, `lines`). | **Libellé strict : `Vente enregistrée · <Mode>`** (jamais « paiement confirmé ») ; en-tête `Idempotency-Key` transmis. |

---

## 4. Arbitrage caisse validé — Option (a) retenue

> **Décision arrêtée avant le Lot B :** **Option (a) retenue** — conserver `CreateSaleRequest.payment_method` (`supporté` sans migration supplémentaire) en proposant uniquement **`Espèces`**, **`Wave`** et **`Orange Money`** à la caisse, et en supprimant **`Carte`** ainsi que le champ **`#client-phone`**.

### Règles impératives de mise en œuvre (`pos.html` & Lot C)
- **Modes purement enregistrés (jamais vérifiés) :** `Wave` et `Orange Money` en caisse ne déclenchent **aucun appel passerelle** et ne confirment pas la réception des fonds ; l'API enregistre simplement `sales.payment_method` pour la ventilation de caisse du soir (limite documentée dans [`docs/payments.md`](../payments.md#8-caisse-comptoir--modes-de-r%C3%A8glement-enregistr%C3%A9s-hors-passerelle)).
- **Mention explicite à l'écran :** dans la feuille d'encaissement (`#recorded-pay-note`), une note calme rappelle au vendeur de vérifier la réception sur le téléphone boutique avant de valider ; l'écran de confirmation affiche **`Vente enregistrée · Wave`** *(ou `Orange Money` / `Espèces`)* et **jamais « paiement confirmé »**.
- **Calcul de monnaie :** conservé `interface seulement` pour `Espèces`.

<details>
<summary>Archive : comparaison initiale des deux options (a) vs (b)</summary>

| Critère | Option (a) *(retenue)* — `Espèces`, `Wave`, `Orange Money` enregistrés | Option (b) *(écartée)* — Retirer le choix du mode de paiement |
| :--- | :--- | :--- |
| **Impact Backend / DB / OpenAPI** | **0 j** (`CreateSaleRequest.payment_method` déjà présent et conforme `RG-12`). | **0,5 j** (suppression schéma/OpenAPI) ou `"cash"` en dur faussant la caisse. |
| **Impact métier à Ziguinchor** | Distingue en fin de journée le tiroir-caisse (`Espèces`) et les téléphones marchands (`Wave`, `Orange Money`) sans complexité passerelle. | Empêche la ventilation des encaissements du soir. |

</details>
