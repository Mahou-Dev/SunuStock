# Analyse des références imposées — SunuStock

- **Règle absolue :** les captures de `docs/design/references/` servent exclusivement à analyser des **principes d'ergonomie, de hiérarchie et de lisibilité**. Aucun composant, illustration, logo ou couleur de marque tiers n'est copié ni embarqué dans SunuStock.
- **Corpus analysé (31 captures réelles) :** **Polaris** (`10`), **Stripe** (`8`), **Square POS** (`7`) et **Wave** (`6` captures **promotionnelles** issues des fiches publiques Google Play SN, App Store SN et `wave.com/fr/` + `wave.com/fr/business/`, en attente de captures réelles de l'application mobile ajoutées par l'utilisateur). Catalogue détaillé dans [INDEX.md](./references/INDEX.md) et arbitrages `(à valider)` dans [README.md](./references/README.md).

---

## 1. Stripe Dashboard (`docs/design/references/stripe/`)

- **Rôle dans SunuStock :** lecture des chiffres financiers, comparaisons de période, graphiques annotés et tableaux denses sur le **tableau de bord**.

### (a) Ce que je retiens et où je l'applique
1. **Un chiffre dominant net + sous-métriques sobres** (`stripe/04-balances-summary.png`, `stripe/07-payouts-overview-table.png`) : le montant principal s'impose par sa taille et son graissage, tandis que les valeurs complémentaires restent subordonnées sans carte individuelle. → *Application :* zone haute de `dashboard.html` pour les ventes du jour / trésorerie et le récapitulatif de dépôt.
2. **Comparaison discrète à la période précédente et courbe sans fioritures** (`stripe/01-payments-analytics-overview.png`, `stripe/05-reporting-chart-net-volume.png`) : série courante pleine et nette, comparaison précédente en pointillés gris discrets, axe chiffré discret à droite, tolérance aux creux ou valeurs négatives, zéro remplissage dégradé. → *Application :* graphique principal du CA dans `dashboard.html`.
3. **Tableaux de réconciliation denses avec onglets de statut, filtres en puces neutres, totaux en pied et menu d'actions** (`stripe/02-activity-breakdown-table.png`, `stripe/03-invoicing-table-actions.png`, `stripe/06-payments-list-table.png`) : onglets en ligne soulignés plutôt que gros boutons, colonnes monétaires alignées à droite, menu contextuel `•••` en fin de ligne. → *Application :* tableau de mouvements/commandes sur `dashboard.html` et futurs écrans d'analytique/paiements.
4. **Tiroir de détail lisible clé-valeur** (`stripe/08-payment-details-drawer.png`) : montant fort en tête, actions empilées puis grille alignée état / date / montant. → *Application :* inspection d'une alerte, d'une vente ou d'un règlement fournisseur.

### (b) Ce que je refuse et pourquoi
- **Le jargon financier et technique Stripe** (`Gross amount`, `Fee amount`, `Authorization`, `Disputes`, `Created date` horodaté à la seconde `2025-10-29 08:48:31`) : un gérant de quincaillerie à Ziguinchor veut savoir ce qui entre en caisse, ce qui manque en rayon et à qui passer commande, pas lire un journal de passerelle carte bancaire.
- **La profusion d'options et de contrôles secondaires** (`Edit columns`, `Give feedback`, rangée de 5+ filtres cumulés visibles en permanence sur `stripe/02` et `06`) : inutilement lourd pour l'écran principal et illisible sur smartphone `360 px`.
- **Le violet/bleu électrique Stripe (`#635BFF`, `#0070F3`)** : contraire à l'ancrage Casamance mangrove & latérite.

### (c) Preuve visuelle dans le prototype mis à jour
- **Chiffre dominant unique + sous-métriques sans sous-cartes** (`stripe/04`) : dans [dashboard-light-1440.png](./prototype/screenshots/dashboard-light-1440.png) et [dashboard-light-360.png](./prototype/screenshots/dashboard-light-360.png), `Ventes du jour` (`1 284 750 FCFA`) domine en `38 px`, suivi sous filet `1 px` des sous-métriques `Valeur du stock disponible` et `Marge estimée sur 30 jours` (`22 px`) sans boîtes séparées.
- **Courbe sans dégradé avec comparaison pointillée et axe à droite** (`stripe/01`, `05`) : dans [dashboard-light-1440.png](./prototype/screenshots/dashboard-light-1440.png) et [dashboard-dark-1440.png](./prototype/screenshots/dashboard-dark-1440.png), la courbe sur `7 jours` supprime `#caFill`, compare en pointillés gris neutre (`Sem. préc. · 1,12 M`) face au trait plein (`Cette sem. · 1,28 M`), place les graduations (`1,5 M / 1,0 M / 500 k / 0`) à droite et énonce la conclusion dans son titre.
- **Tableau sobre à onglets soulignés et alignement strict** (`stripe/02`, `06`) : le panneau `Derniers mouvements` propose `Tout (5) | Ventes | Réceptions | Ajustements` soulignés (alignés sur `GET /api/v1/stock/movements`), 5 lignes denses avec alignement à droite et lien `Voir tout` vers l'historique complet (les fonctions non encore exposées par l'API — recherche texte sur mouvements, sélection multiple, détail unitaire — ont été retirées du tableau d'accueil).

---

## 2. Shopify Admin & Polaris (`docs/design/references/polaris/`)

- **Rôle dans SunuStock :** inventaire, quantités par dépôt, ajustements, tableaux de données, filtres et états vides sur les **listes et écrans d'opérations**.
- **Appui documentaire Polaris :** patterns Web Components & Compositions vus dans `polaris/01` à `polaris/10` (`Table`, `IndexTable`, `EmptyState`, `Metrics card`, `Metrics bar`, `Resource index`).

### (a) Ce que je retiens et où je l'applique
1. **En-tête de tableau en casse phrase et alignement rigoureux** (`polaris/01-data-table-stock-badges.png`, `polaris/02-index-table-default.png`) : en-têtes sobrement teintés (`Product`, `Status`, `Inventory`, `Price` sans majuscules criardes), texte à gauche, quantités et prix tabulaires alignés à droite. → *Application :* `.data-table` de `dashboard.html` (et futurs écrans Catalogue / Stock & Lots).
2. **Sémantique des statuts stock limitée à ce qui compte** (`polaris/01`) : distinction claire entre état nominal discret et alerte (`Low stock` ambre, `Out of stock` rouge), reprise sans excès d'ornement. → *Application :* badges de rupture, stock bas et péremption sur `dashboard.html` et `pos.html`.
3. **Bandeau de métriques unifié à séparateurs verticaux** (`polaris/08-metrics-card-summary.png`, `polaris/09-metrics-bar-sparklines.png`) : plusieurs indicateurs partageant un seul conteneur avec séparateurs fins `1 px` et mini-tendance sobre sans empiler des boîtes séparées. → *Application :* variante explorée pour le haut du tableau de bord à l'Étape 3.
4. **Barre recherche + tri intégrée et états de sélection / chargement / vide contextuel** (`polaris/02`, `03`, `04`, `06`, `07`) : distinction nette entre liste encore vierge (`polaris/05` avec une action unique) et recherche filtrée sans résultat (`polaris/06` *« Aucun article ne correspond à cette recherche »* sans illusion d'erreur). → *Application :* recherche caisse `pos.html` et tableau `dashboard.html`.

### (b) Ce que je refuse et pourquoi
- **Les miniatures photo systématiques et le jargon e-commerce** (`polaris/02`, `03`, `10` : vignettes de paysages/produits, `Draft`, `Sales channels`) : en quincaillerie/dépôt de matériaux, les photos ralentissent le 3G et apportent peu sur 50 références de boulons ou ciment ; SunuStock gère des dépôts physiques et des ventes comptoir, pas une boutique en ligne.
- **Le vert fluo des badges `Active` (`#B4FE7B`) et les boutons pill noirs `#1A1A1A`** (`polaris/01`, `05`) : le vert néon heurte notre contraste WCAG AA en clair et brouille la lecture avec le vert mangrove ; de plus, un stock sain n'a pas besoin d'une pastille fluo permanente.
- **Les illustrations ludiques type jeu de puzzle (`polaris/10`)** : ton inadéquat pour un outil professionnel de gestion de stock et de caisse.

### (c) Preuve visuelle dans le prototype mis à jour
- **En-tête de tableau en casse phrase et alignement numérique** (`polaris/01`, `02`) : dans [dashboard-light-1440.png](./prototype/screenshots/dashboard-light-1440.png), les colonnes `Produit / Dépôt / Opération / Quantité / Montant / Heure` abandonnent les majuscules forcées, mettent la colonne `Produit` en valeur et alignent quantités et montants à droite.
- **Sémantique stock limitée au besoin réel** (`polaris/01`) : les articles en stock sain sur [pos-light-1440.png](./prototype/screenshots/pos-light-1440.png) restent neutres (`42 sacs`, `19 en stock`), ne colorant que `6 restants`, `Expire dans 5 j` et `Rupture`.
- **État vide filtré et lisibilité par rôle** (`polaris/06`) : vue `.empty-filtered` (`Aucun mouvement trouvé` + `Tout afficher`) lorsque aucun mouvement récent ne correspond à l'onglet sélectionné sur [dashboard.html](./prototype/dashboard.html) ; la recherche intégrée et la sélection multiple restent réservées aux pages disposant d'endpoints API complets (ex. Catalogue `GET /api/v1/products?q=`).
- **Sous-métriques dans un seul conteneur à séparateur vertical** (`polaris/08`) : `Valeur du stock disponible` et `Marge estimée sur 30 jours` partagent la même bande basse divisée par un trait vertical `1 px`.

---

## 3. Square POS (`docs/design/references/square/`)

- **Rôle dans SunuStock :** ergonomie de **caisse tactile** (`pos.html`), ajout instantané au panier, calcul lisible, écran d'encaissement et reçu.

### (a) Ce que je retiens et où je l'applique
1. **Espace caisse 100 % utile sans préambule** (`square/01-retail-mode-item-grid-cart.png`) : barre recherche + scan code-barres directement intégrée au-dessus d'onglets catégories rapides et d'une grille d'articles dense ; panier vivant à droite avec total et gros bouton d'encaissement portant le montant (`Charge $244.19`). → *Application :* suppression de l'en-tête administratif de `pos.html` et affichage direct du total sur le CTA.
2. **Contraste élevé sur l'étape d'encaissement et récapitulatif ligne par ligne** (`square/02-standard-mode-checkout-payment.png`, `square/06-terminal-itemized-order-confirm.png`) : bascule vers une vue dédiée épurée au moment de payer (`Pay $59.13` / choix du mode / confirmation pleine largeur) afin d'éviter toute erreur de montant face au client. → *Application :* flux ou panneau d'encaissement + confirmation dans `pos.html`.
3. **Comptage tactile au pouce / gros pavé `−` / `+`** (`square/05-retail-stock-count-keypad.png`) : grandes cibles espacées, compteur direct `−  12  +` bien visible sans précision millimétrique. → *Application :* steppers de quantité du panier et boutons tactiles `>= 48 px` de `pos.html`.
4. **Structure claire du reçu / ticket** (`square/07-terminal-itemized-receipt.png`) : en-tête boutique, référence, détail articles + remises aligné à droite, total en gras et mode de règlement. → *Application :* confirmation / reçu après validation d'une vente dans `pos.html`.

### (b) Ce que je refuse et pourquoi
- **L'empilement de remises automatiques, pourboires, surcharges carte et `Bag Fee`** (`square/02`, `04`, `06`, `07`) : hors contexte quincaillerie sénégalaise (encombre le panier et ralentit la file au comptoir).
- **Les vignettes photo vestimentaires** sur les tuiles articles (`square/01` : photos de chemises sur fond gris) : poids réseau inutile en 3G et faible lisibilité comparé à un nom franc + prix + niveau de stock quand bas.
- **Les écrans restauration / salon de beauté / fidélité client** (déjà écartés lors de la collecte dans [INDEX.md](./references/INDEX.md)) et le **bleu vif Square (`#006AFF`)** remplacé par la palette Casamance.

### (c) Preuve visuelle dans le prototype mis à jour
- **Espace caisse immédiat dès l'ouverture et 2 colonnes dès `768 px`** (`square/01`) : sur [pos-light-1440.png](./prototype/screenshots/pos-light-1440.png) et [pos-light-768.png](./prototype/screenshots/pos-light-768.png), la barre de recherche unique, les onglets catégories `<button>` et 8 tuiles quincaillerie cohabitent avec le `Ticket en cours` sans texte réglementaire superflu.
- **Compteurs tactiles `− / +` et bouton portant le montant** (`square/01`, `05`) : dans [pos-cart-light-360.png](./prototype/screenshots/pos-cart-light-360.png) et [pos-light-1440.png](./prototype/screenshots/pos-light-1440.png), chaque ligne dispose de boutons `−` / `+` de `48 × 48 px` et le CTA affiche `Encaisser 14 311 FCFA` (`56 px` de haut).
- **Feuille d'encaissement dédiée à fort contraste** (`square/02`, `06`) : [pos-checkout-light-360.png](./prototype/screenshots/pos-checkout-light-360.png) et [pos-checkout-light-1440.png](./prototype/screenshots/pos-checkout-light-1440.png) isolent `14 311 FCFA`, la grille `2 × 2` (`54 px` par bouton, `Orange Money` sur une ligne), les billets rapides (`Exact`, `15 000`, `20 000`) et le calcul instantané `Monnaie à rendre : 689 FCFA`.

---

## 4. Application Wave (`docs/design/references/wave/` — 6 captures promotionnelles)

> **Corpus observé :** 6 captures **promotionnelles** issues des fiches publiques des magasins d'applications (Google Play / App Store) et du site public `wave.com` (`01-personal-home-balance-qr.png` à `06-appstore-four-flows-overview.png`). Aucune capture publique disponible ne montre l'écran réel post-validation d'un transfert ou paiement ; l'écran de confirmation de `pos.html` s'appuie donc aujourd'hui sur la sobriété générale observée sur `wave/01` à `wave/04`. **Révision prévue :** dès que l'utilisateur ajoutera ses propres captures de l'application mobile Wave (dont la confirmation d'envoi) dans `docs/design/references/wave/`, l'écran de confirmation de `pos.html` sera révisé si l'écart le justifie.

### (a) Ce que je retiens et où je l'applique
1. **Un montant clé dominant dans un grand espace respirant** (`wave/01-personal-home-balance-qr.png`, `wave/03-business-app-portal-sales.png`) : le solde (`150.500F` / `160.000F`) est immédiatement lisible en 1 seconde sans bordures superflues autour. → *Application :* total à encaisser sur `pos.html` et chiffre dominant du jour sur `dashboard.html`.
2. **Listes d'opérations épurées sans sous-boîtes ni pastilles** (`wave/01`, `wave/03` — liste `Vendu à Cheick · Jan 04 · Abibata | 5.000F`) : fond continu, deux lignes claires à gauche (quoi + quand/qui), somme alignée à droite, zéro encadrement par ligne et zéro badge multicolore. → *Application :* suppression des sous-cartes `.priority-item` dans `dashboard.html` et `pos.html`, listes mobiles `360 px` propres à filets fins.
3. **Écran d'encaissement minimal centré sur l'action et le pouce** (`wave/02-personal-send-money-keypad.png`, `wave/04-checkout-mobile-cart-pay.png`) : panier simple à filet fin, choix clair du mode de paiement par lignes nettes (`wave/04`), puis gros bouton pleine largeur positionné juste au-dessus du clavier / de l'arc du pouce (`wave/02`, `Envoyer`). → *Application :* barre basse au pouce `360 px`, feuille d'encaissement et bouton unique `Encaisser 14 311 FCFA` de `pos.html`.
4. **Français direct du quotidien commercial** (`wave/02`, `wave/03` : `Envoyer de l'argent`, `Vendu à…`, `Panier d'achat`) : aucun terme technique. → *Application :* microcopie de `login.html`, `dashboard.html` et `pos.html`.

### (b) Ce que je refuse et pourquoi
- **Le cyan/bleu/violet de marque Wave (`#1DC8FF`) et la mascotte pingouin** (`wave/01`, `05`) : identité tierce ; SunuStock s'ancre dans le vert mangrove et l'ocre latérite Casamance.
- **Le séparateur de milliers par point (`150.500F`, `25.000F`) et l'abréviation `F`** : contraires à la règle métier `RG-01` et au standard documentaire français déjà validé sur SunuStock ; nous conservons strictement l'espace insécable et le suffixe `FCFA` (`150 500 FCFA`, `25 000 FCFA`).
- **Le bloc QR personnel ou les écrans grand public sur le pilotage back-office** : les écrans de gestion admin (`dashboard.html`) gardent la densité analytique de Stripe et Polaris.

### (c) Preuve visuelle dans le prototype mis à jour
- **Montants dominants en FCFA entier + respiration** (`wave/01`, `03`) : `1 284 750 FCFA` sur [dashboard-light-360.png](./prototype/screenshots/dashboard-light-360.png) et `14 311 FCFA` sur [pos-checkout-light-360.png](./prototype/screenshots/pos-checkout-light-360.png) appliquent le format `RG-01` à espace insécable avec unité atténuée.
- **Listes mobiles sans boîtes ni pastilles** (`wave/01`, `03`) : dans [dashboard-light-360.png](./prototype/screenshots/dashboard-light-360.png) et [pos-cart-light-360.png](./prototype/screenshots/pos-cart-light-360.png), les lignes `À traiter maintenant`, les mouvements mobile et les articles du ticket ne sont séparés que par de simples filets `1 px`.
- **Action mobile au pouce et confirmation limpide** (`wave/02`, `04`) : sur [pos-light-360.png](./prototype/screenshots/pos-light-360.png), le dock bas collant (`3 articles au ticket · 14 311 FCFA` + `Encaisser →`) se situe à `y = 673..738 px` ; après validation, [pos-confirm-light-360.png](./prototype/screenshots/pos-confirm-light-360.png) affiche la coche franche, `Encaissement validé`, `14 311 FCFA`, le rendu de monnaie et l'unique bouton `Nouvelle vente`.

---

## 5. Synthèse des arbitrages `(à valider)` dans `docs/design/references/README.md`

- **Polaris *(à valider)* :** *Retient* en-têtes sobres sans majuscules, alignement tabulaire à droite, bande métriques à filets `1 px`, recherche intégrée là où l'API la supporte, distinction vide/filtré ; *Refuse* badges fluo, photos systématiques, jargon e-commerce et visuels ludiques.
- **Stripe *(à valider)* :** *Retient* chiffre dominant net, courbe sans gradient avec axe Y à droite et pointillés comparatifs, tableaux denses à onglets soulignés et tiroir clé-valeur ; *Refuse* jargon anglophone, filtres/colonnes pléthoriques et bleu `#635BFF`.
- **Square POS *(à valider)* :** *Retient* caisse 2 colonnes immédiate sans préambule, CTA portant le montant, volet paiement fort contraste, steppers `>= 48 px` et ticket structuré ; *Refuse* photos sur chaque tuile, remises/frais/pourboires et bleu `#006AFF`.
- **Wave *(à valider — captures promotionnelles)* :** *Retient* échelle franche du montant clé, listes sans boîtes ni badges, encaissement en 1 question avec gros CTA au pouce et français direct ; *Refuse* cyan/violet/pingouin et séparateur par point (`150.500F`) au profit du format `RG-01` (`150 500 FCFA`).
