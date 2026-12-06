# SunuStock — User Stories & Critères d'acceptation

> **Format** : Regroupées en **7 épopées**, associées aux rôles (`Administrateur`, `Gestionnaire de stock`, `Vendeur`, `Système/Worker`), priorisées selon **MoSCoW** (`Must`, `Should`, `Could`, `Won't`), avec critères d'acceptation **Given / When / Then** et références aux règles de gestion (`RG-xx` dans [domain-model.md](domain-model.md)).

---

## Synthèse des priorités MoSCoW

| Priorité | Signification dans SunuStock (MVP 6 sprints) |
| :--- | :--- |
| **Must** | Indispensable à la mise en production et aux critères de réussite du brief |
| **Should** | Forte valeur métier, intégré dans le périmètre des 6 sprints si le chemin critique est tenu |
| **Could** | Confort opérationnel livré en fin de cycle ou en itération suivante |
| **Won't** | Explicitement hors périmètre MVP (documenté pour éviter la dérive de scope) |

---

## Épopée 1 : Catalogue (`EP-01`)

### `US-CAT-01` — Gérer les catégories (Familles et Sous-familles)
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** créer, modifier et archiver des familles et sous-familles de produits **afin de** structurer clairement le catalogue (quincaillerie, pharmacie, épicerie).
- **Critères d'acceptation** :
  - **Given** je suis authentifié comme Gestionnaire de stock, **When** je crée une famille « Quincaillerie » puis une sous-famille « Ciments » rattachée à « Quincaillerie », **Then** les deux catégories sont enregistrées et visibles dans l'arborescence (`RG-04`).
  - **Given** « Ciments » est déjà une sous-famille, **When** je tente de créer une catégorie enfant rattachée à « Ciments », **Then** le système rejette l'opération avec une erreur métier (`422 Unprocessable Entity`, profondeur max = 2).
  - **Given** une sous-famille contient des produits actifs, **When** je tente de l'archiver, **Then** le système bloque l'opération et m'indique le nombre de produits rattachés (`RG-25`).

### `US-CAT-02` — Créer et modifier une fiche produit complète
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** créer et mettre à jour une fiche produit (nom, SKU, sous-famille, code-barres EAN-13, photo, unité de mesure, conditionnement fournisseur, prix de vente TTC, TVA `0 %`/`18 %`, indicateur périssable, seuil minimum par défaut) **afin de** disposer d'un référentiel fiable.
- **Critères d'acceptation** :
  - **Given** je saisis un produit « Paracétamol 500mg » avec EAN-13 valide, prix `1 500 FCFA` TTC, TVA `0 %`, unité `boîte` et `is_perishable = true`, **When** je valide le formulaire, **Then** le produit est créé, le prix est stocké à `150 000` centimes FCFA (`RG-01`, `RG-02`) et une trace d'audit est enregistrée (`RG-24`).
  - **Given** je saisis un code-barres EAN-13 avec une clé de contrôle invalide ou déjà utilisé par un produit actif, **When** je soumets la fiche, **Then** le système rejette la création avec un message d'erreur explicite (`RG-03`).
  - **Given** je définis un conditionnement fournisseur « 1 carton = 24 boîtes », **When** je sauvegarde la fiche, **Then** le facteur de conversion `24` est conservé pour les futures réceptions (`RG-05`).

### `US-CAT-03` — Téléverser et afficher la photo d'un produit
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Should**
- **En tant que** Gestionnaire de stock, **je veux** associer une photo (JPEG/PNG/WebP ≤ 2 Mo) à chaque produit **afin d'** éviter les confusions visuelles au comptoir ou en réserve.
- **Critères d'acceptation** :
  - **Given** une fiche produit existante, **When** j'uploade une image JPEG de `800 Ko`, **Then** l'image est stockée et affichée sur la fiche produit et dans l'écran de vente.
  - **Given** j'uploade un fichier PDF ou une image de `5 Mo`, **When** je soumets le téléversement, **Then** l'API rejette la requête (`400 Bad Request` / `413 Payload Too Large`).

### `US-CAT-04` — Rechercher un produit par nom, catégorie ou scan code-barres
- **Rôle** : Vendeur / Gestionnaire de stock / Administrateur
- **Priorité MoSCoW** : **Must**
- **En tant que** Vendeur, **je veux** rechercher instantanément un produit par douchette code-barres EAN-13, nom partiel ou catégorie **afin de** servir rapidement les clients au comptoir.
- **Critères d'acceptation** :
  - **Given** le produit « Riz Brisé Parfumé 50kg » possède l'EAN-13 `6001234567895`, **When** je scanne `6001234567895`, **Then** le produit exact est retourné avec son prix TTC et son stock disponible dans mon dépôt affecté en moins de 200 ms.
  - **Given** je tape « riz » et filtre par famille « Épicerie », **When** je lance la recherche, **Then** la liste paginée des produits actifs correspondants s'affiche, sans inclure les produits archivés.

### `US-CAT-05` — Archiver (soft delete) un produit sans perdre son historique
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant qu'** Administrateur, **je veux** archiver un produit qui n'est plus vendu **afin de** nettoyer le catalogue actif tout en préservant l'historique comptable et les mouvements passés.
- **Critères d'acceptation** :
  - **Given** un produit possède des mouvements de stock historiques, **When** je l'archive, **Then** il passe à `is_active = false` (`deleted_at` renseigné), n'apparaît plus à la vente comptoir, mais reste lisible dans les historiques et rapports (`RG-25`).

### `US-CAT-06` — Importer un catalogue initial depuis un fichier CSV/Excel
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Could**
- **En tant que** Gestionnaire de stock migrant depuis Excel, **je veux** importer une liste de produits depuis un modèle CSV/XLSX **afin de** démarrer rapidement sans tout ressaisir à la main.
- **Critères d'acceptation** :
  - **Given** un fichier CSV contenant 50 lignes dont 2 avec EAN-13 invalide, **When** je lance la prévisualisation d'import, **Then** le système identifie précisément les 2 lignes en erreur avant toute écriture en base.

---

## Épopée 2 : Approvisionnement (`EP-02`)

### `US-APP-01` — Gérer le référentiel fournisseurs
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** créer, consulter, modifier et archiver les fiches fournisseurs (nom, contact, téléphone, email, numéro Wave, délai de paiement) **afin de** centraliser mes partenaires d'approvisionnement.
- **Critères d'acceptation** :
  - **Given** je saisis un fournisseur « SOCOCIM Distribution » avec un numéro Wave valide `+221771234567`, **When** j'enregistre, **Then** le fournisseur est disponible lors de la création des bons de commande.
  - **Given** un fournisseur est lié à des bons de commande existants, **When** je l'archive, **Then** il est désactivé sans suppression physique de ses commandes historiques (`RG-25`).

### `US-APP-02` — Créer et éditer un bon de commande à l'état `brouillon`
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** préparer un bon de commande fournisseur (dépôt de destination, lignes produit, quantité commandée en unité ou conditionnement, coût unitaire d'achat) en brouillon **afin de** vérifier mes besoins avant envoi.
- **Critères d'acceptation** :
  - **Given** je sélectionne un fournisseur actif et un dépôt actif, **When** j'ajoute 3 lignes produits avec quantités `> 0` et coûts `>= 0`, **Then** un bon de commande est créé au statut `brouillon` avec calcul automatique du total en centimes FCFA (`RG-01`).
  - **Given** le BC est en statut `brouillon`, **When** j'ajoute, modifie ou supprime une ligne, **Then** les modifications sont enregistrées et le total est recalculé.

### `US-APP-03` — Valider un bon de commande (`brouillon → validé`)
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** valider un bon de commande brouillon **afin de** figer officiellement la commande envoyée au fournisseur.
- **Critères d'acceptation** :
  - **Given** un BC en statut `brouillon` contenant au moins une ligne, **When** je clique sur « Valider », **Then** son statut passe à `validé`, `validated_by` et `validated_at` sont renseignés, l'audit log est mis à jour et les lignes commandées ne sont plus modifiables (`RG-14`).
  - **Given** un BC en statut `brouillon` sans aucune ligne, **When** je tente de le valider, **Then** le système refuse la transition (`422 Unprocessable Entity`).

### `US-APP-04` — Enregistrer une réception totale ou partielle (`validé → partiellement reçu → reçu`)
- **Rôle** : Administrateur / Gestionnaire de stock *(clôture manuelle de reliquat `close_remainder` : Administrateur uniquement)*
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** réceptionner tout ou partie d'un bon de commande validé (ou partiellement reçu) en saisissant les quantités livrées (et pour les produits périssables, le numéro de lot et la date de péremption) **afin de** mettre à jour le stock et le CUMP dès l'arrivée de la marchandise.
- **Critères d'acceptation** :
  - **Given** un BC `validé` pour `10` unités d'un produit périssable, **When** j'enregistre une réception partielle de `4` unités avec lot `LOT-2026-09` et péremption `2027-06-30`, **Then** le stock du dépôt est crédité de `4` unités sur ce lot (`RG-05`, `RG-08`), un mouvement `reception` immuable est créé (`RG-07`), le CUMP est recalculé (`RG-10`), et le BC passe au statut `partiellement reçu` (`partially_received`) avec un reliquat de `6` unités (`RG-14`, `RG-15`).
  - **Given** j'enregistre la réception des `6` unités restantes, **When** je valide la réception, **Then** le statut du BC passe automatiquement à `reçu` (`received`) (`RG-14`, `RG-15`).
  - **Given** un BC au statut `partiellement reçu`, **When** un Administrateur clôture manuellement le reliquat (`close_remainder = true`) avec un motif `>= 5` caractères, **Then** le BC passe à `reçu` et les quantités commandée vs reçue sont tracées dans `purchase_order_status_history` et `audit_log` (refusé en `403 Forbidden` pour un Gestionnaire).
  - **Given** un produit `is_perishable = true`, **When** je tente de le réceptionner sans numéro de lot, sans date de péremption ou avec une date `<=` aujourd'hui, **Then** toute la transaction de réception est rejetée (`422 Unprocessable Entity`, rollback atomique, `RG-08`).

### `US-APP-05` — Annuler un bon de commande avant réception
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Should**
- **En tant que** Gestionnaire de stock, **je veux** annuler un bon de commande non encore livré **afin de** garder un suivi d'approvisionnement propre en cas de rupture chez le fournisseur.
- **Critères d'acceptation** :
  - **Given** un BC à l'état `brouillon` ou `validé` avec `received_qty = 0` sur toutes ses lignes, **When** je l'annule avec un motif obligatoire (`>= 5` caractères), **Then** son statut passe à `annulé` et aucune réception ultérieure n'est acceptée (`RG-14`).
  - **Given** un BC `partiellement reçu` (ayant déjà reçu une livraison partielle), `reçu` ou `soldé`, **When** je tente de l'annuler, **Then** le système rejette l'opération (`409 Conflict`).

### `US-APP-06` — Exporter un bon de commande au format PDF
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Should**
- **En tant que** Gestionnaire de stock, **je veux** télécharger le PDF officiel d'un bon de commande validé **afin de** l'envoyer par email ou WhatsApp au fournisseur.
- **Critères d'acceptation** :
  - **Given** un BC validé, **When** je clique sur « Télécharger PDF », **Then** un document PDF lisible contenant l'en-tête SunuStock, les coordonnées fournisseur, les lignes détaillées et le total FCFA est généré.

---

## Épopée 3 : Stock & Multi-dépôts (`EP-03`)

### `US-STK-01` — Consulter l'état du stock par dépôt et par lot
- **Rôle** : Administrateur / Gestionnaire de stock / Vendeur
- **Priorité MoSCoW** : **Must**
- **En tant que** utilisateur authentifié, **je veux** consulter les quantités disponibles par produit, par dépôt et par lot (avec dates de péremption et statut d'alerte) **afin d'** avoir une visibilité temps réel sur l'inventaire.
- **Critères d'acceptation** :
  - **Given** je suis Vendeur affecté uniquement à « Boutique Tilène », **When** je consulte le stock, **Then** je vois uniquement les stocks de « Boutique Tilène » (`RG-23`).
  - **Given** je suis Gestionnaire de stock ou Administrateur, **When** je consulte le stock, **Then** je peux filtrer par dépôt, par catégorie, par produits sous seuil ou proches de péremption, et voir le détail par lot trié par date d'expiration.

### `US-STK-02` — Enregistrer une vente comptoir (avec allocation FEFO et remise plafonnée)
- **Rôle** : Vendeur / Gestionnaire de stock / Administrateur
- **Priorité MoSCoW** : **Must**
- **En tant que** Vendeur, **je veux** enregistrer rapidement une vente comptoir (panier multi-lignes, mode de paiement comptant, remise éventuelle) **afin de** décrémenter le stock en temps réel et éditer le reçu.
- **Critères d'acceptation** :
  - **Given** le produit périssable « Lait concentré » dispose de 3 unités dans le lot A (expire dans 15 jours) et 10 unités dans le lot B (expire dans 90 jours), **When** je vends `5` unités en espèces, **Then** le système décrémente automatiquement `3` unités du lot A et `2` unités du lot B (**FEFO**, `RG-09`), crée les mouvements `Sale` immuables (`RG-07`), calcule la TVA et le total arrondi au FCFA (`RG-01`, `RG-02`).
  - **Given** le stock disponible non expiré d'un produit est de `2` unités, **When** je tente d'en vendre `3`, **Then** la transaction est rejetée (`409 Conflict`, stock jamais négatif — `RG-06`).
  - **Given** je suis Vendeur, **When** je tente d'appliquer une remise de `15 %` (ou de modifier le prix catalogue), **Then** l'API rejette la requête (`403 Forbidden`, plafond Vendeur = `10 %` — `RG-11`).

### `US-STK-03` — Déclarer une casse, un vol ou une mise au rebut de périmés
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** déclarer une sortie pour casse, vol ou destruction de lot périmé avec un motif obligatoire **afin de** mesurer fidèlement la démarque et fiabiliser les stocks.
- **Critères d'acceptation** :
  - **Given** un lot périmé de 4 boîtes ou une casse constatée de 2 sacs de ciment, **When** je déclare un mouvement `Breakage` ou `Theft` avec le motif « Sacs déchirés au déchargement », **Then** le stock du lot est décrémenté (sans devenir négatif, `RG-06`), un mouvement immuable et une entrée d'audit sont créés (`RG-07`, `RG-17`).
  - **Given** je laisse le motif vide, **When** je soumets la déclaration, **Then** le système rejette la requête (`422 Unprocessable Entity`).

### `US-STK-04` — Réaliser un ajustement d'inventaire physique
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** saisir le comptage réel d'un inventaire physique et générer automatiquement les mouvements d'ajustement positif ou négatif **afin de** recaler le stock théorique sur la réalité.
- **Critères d'acceptation** :
  - **Given** le stock théorique d'un lot est de `20` unités et le comptage physique relève `18` unités, **When** je valide l'ajustement avec le motif « Inventaire mensuel novembre », **Then** un mouvement `InventoryAdjustmentOut` de `2` unités est créé, le solde passe à `18` et l'écart est tracé dans l'audit (`RG-07`, `RG-17`).
  - **Given** le comptage physique relève `23` unités, **When** je valide l'ajustement, **Then** un mouvement `InventoryAdjustmentIn` de `3` unités est enregistré.

### `US-STK-05` — Transférer du stock entre deux dépôts de façon atomique
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** transférer des quantités d'un dépôt source vers un dépôt destination **afin de** rééquilibrer les stocks entre ma réserve centrale et mes points de vente.
- **Critères d'acceptation** :
  - **Given** le « Dépôt Central » dispose de `50` unités du lot `LOT-A` (péremption `2027-03-01`), **When** je transfère `15` unités vers « Boutique Tilène », **Then** dans une seule transaction atomique, le Dépôt Central est débité de `15` (`TransferOut`), la Boutique Tilène est créditée de `15` (`TransferIn`) sur le même numéro de lot et la même date de péremption (`RG-16`).
  - **Given** la source et la destination sont identiques ou le stock source est insuffisant, **When** je lance le transfert, **Then** l'opération est rejetée sans aucune écriture partielle (`RG-06`, `RG-16`).

### `US-STK-06` — Enregistrer un retour client / annulation compensatoire de vente
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Should**
- **En tant que** Gestionnaire de stock, **je veux** enregistrer un retour client total ou partiel sur une vente existante **afin de** réintégrer la marchandise en stock sans altérer la vente ni les mouvements initiaux.
- **Critères d'acceptation** :
  - **Given** une vente clôturée de `3` unités, **When** j'enregistre un retour de `1` unité avec motif « Article défectueux échangé », **Then** un mouvement `CustomerReturn` (`+1`) est ajouté, la vente passe à `PartiallyReturned` et les mouvements `Sale` initiaux restent intacts (`RG-07`, `RG-13`).
  - **Given** je suis Vendeur, **When** je tente d'enregistrer un retour client, **Then** l'accès est refusé (`403 Forbidden`).

### `US-STK-07` — Enregistrer des ventes comptoir hors-ligne (PWA) et synchroniser
- **Rôle** : Vendeur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Vendeur confronté à une coupure internet à Ziguinchor, **je veux** consulter le catalogue en cache et enregistrer mes ventes comptoir hors-ligne **afin de** ne jamais bloquer la caisse.
- **Critères d'acceptation** :
  - **Given** la PWA est chargée et la connexion internet est perdue, **When** je scanne un produit en cache et encaisse une vente comptoir, **Then** la vente est stockée localement (IndexedDB) avec une `idempotency_key` et un indicateur « En attente de synchronisation ».
  - **Given** la connexion revient et le stock serveur est suffisant, **When** la synchronisation s'exécute automatiquement, **Then** la vente est validée sur le serveur sans doublon même en cas de rejeu réseau (`RG-21`).
  - **Given** la connexion revient mais le stock serveur est insuffisant, **When** la synchronisation s'exécute, **Then** le stock serveur ne passe **pas** en négatif (`RG-06`) et un conflit `OfflineSyncConflict` (`PendingArbitration`) est créé pour arbitrage (`RG-22`).

### `US-STK-08` — Arbitrer un conflit de synchronisation hors-ligne
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Should**
- **En tant que** Gestionnaire de stock, **je veux** consulter et résoudre les ventes hors-ligne en conflit de stock **afin de** rétablir la cohérence de l'inventaire.
- **Critères d'acceptation** :
  - **Given** un conflit `PendingArbitration` portant sur `5` unités alors que le stock serveur affiche `3`, **When** je vérifie le stock physique, passe un ajustement d'inventaire `+2` puis valide la reprise de la vente (ou que j'annule la vente en doublon avec justification), **Then** le conflit passe à `ResolvedAdjusted` ou `Cancelled` avec trace complète dans `audit_logs` (`RG-22`, `RG-24`).

---

## Épopée 4 : Alertes (`EP-04`)

### `US-ALR-01` — Configurer les règles d'alertes (seuils minimum, péremption, canaux)
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** configurer le seuil d'alerte minimum par produit et par dépôt ainsi que les destinataires Email et SMS **afin d'** anticiper les ruptures de stock.
- **Critères d'acceptation** :
  - **Given** je configure un seuil de `10` sacs pour « Ciment 32.5 » sur « Boutique Tilène » avec canal Email + SMS, **When** j'enregistre la règle, **Then** cette règle surcharge le seuil par défaut du produit pour ce dépôt (`RG-18`).

### `US-ALR-02` — Déclencher automatiquement une alerte de seuil minimum
- **Rôle** : Système (`sunustock-worker`) → Gestionnaire de stock / Administrateur
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** recevoir une alerte Email/SMS dès qu'un produit passe sous son seuil minimum dans un dépôt **afin de** déclencher un réapprovisionnement avant la rupture totale.
- **Critères d'acceptation** :
  - **Given** le seuil de « Ciment 32.5 » est `10` et le stock est à `12`, **When** une vente comptoir sort `3` sacs (nouveau solde `9 <= 10`), **Then** une alerte `LowStock` est créée et envoyée par Email/SMS aux destinataires configurés (`RG-18`).
  - **Given** une alerte `LowStock` non acquittée existe déjà pour ce produit et ce dépôt, **When** une autre vente fait passer le stock de `9` à `8`, **Then** aucune notification en doublon n'est renvoyée (déduplication active, `RG-18`).

### `US-ALR-03` — Déclencher les alertes de péremption à J-30, J-7 et lots expirés
- **Rôle** : Système (`sunustock-worker`) → Gestionnaire de stock / Administrateur
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock (pharmacie/épicerie), **je veux** être alerté automatiquement à J-30 (avertissement) et J-7 (critique) avant la péremption d'un lot **afin de** mettre en place des actions commerciales ou éviter de vendre un produit périmé.
- **Critères d'acceptation** :
  - **Given** un lot actif (`available_qty > 0`) expire dans `30` jours (ou `7` jours), **When** le job quotidien du worker s'exécute, **Then** une alerte `ExpiryJ30` (`Warning`) ou `ExpiryJ7` (`Critical`) est créée et expédiée par Email/SMS sans doublon quotidien (`RG-19`).
  - **Given** un lot actif a une `expiry_date < CURRENT_DATE`, **When** le job s'exécute, **Then** une alerte `Expired` (`Critical`) est émise et le lot reste bloqué à la vente (`RG-09`, `RG-19`).

### `US-ALR-04` — Consulter et acquitter les alertes depuis l'interface
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Should**
- **En tant que** Gestionnaire de stock, **je veux** consulter le centre d'alertes (filtré par gravité, type, dépôt) et acquitter les alertes traitées **afin de** suivre ce qui requiert une action immédiate.
- **Critères d'acceptation** :
  - **Given** 5 alertes actives dans le centre d'alertes, **When** j'acquitte une alerte `LowStock`, **Then** son statut passe à `Acknowledged` avec mon identifiant et l'horodatage.

---

## Épopée 5 : Analytique & Exports (`EP-05`)

### `US-ANA-01` — Consulter le tableau de bord décisionnel
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant qu'** Administrateur, **je veux** visualiser un tableau de bord synthétique (valeur totale du stock au CUMP, CA journalier et mensuel, Top 10 des produits vendus, tendances de ventes sur 30 jours/12 mois, nombre d'alertes actives) **afin de** piloter mon commerce sans Excel.
- **Critères d'acceptation** :
  - **Given** des ventes et stocks existants sur 2 dépôts, **When** j'ouvre le tableau de bord (global ou filtré par dépôt et période), **Then** je vois la valeur exacte du stock ($\sum \text{qty} \times \text{CUMP}$, `RG-10`), le CA du jour et du mois en FCFA, le Top 10 en volume et en CA, et la courbe de tendance.
  - **Given** je suis Vendeur, **When** je tente d'accéder au tableau de bord global ou à la valorisation CUMP/marges, **Then** l'accès m'est refusé (`403 Forbidden`).

### `US-ANA-02` — Consulter l'historique filtrable des mouvements de stock
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant que** Gestionnaire de stock, **je veux** filtrer le grand livre des mouvements par produit, dépôt, type (`Reception`, `Sale`, `Breakage`, `Theft`, `Adjustment`, `Transfer`), utilisateur et plage de dates **afin d'** investiguer immédiatement toute anomalie.
- **Critères d'acceptation** :
  - **Given** 500 mouvements enregistrés, **When** je filtre par type `Theft` sur les 30 derniers jours, **Then** la liste paginée s'affiche avec qui, quoi, combien, solde après mouvement, motif et horodatage (`RG-07`, `RG-24`).

### `US-ANA-03` — Exporter les rapports en PDF et Excel (XLSX)
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Must**
- **En tant qu'** Administrateur, **je veux** exporter l'état du stock valorisé, le journal des mouvements et le rapport des ventes en **PDF** et en **Excel (.xlsx)** **afin de** les transmettre à mon comptable ou les archiver.
- **Critères d'acceptation** :
  - **Given** je sélectionne le rapport « État du stock valorisé » pour le mois en cours, **When** je clique sur « Exporter Excel (.xlsx) » ou « Exporter PDF », **Then** le fichier téléchargé est valide, s'ouvre sans erreur et reflète exactement les filtres appliqués (dépôt, période, catégorie) avec totaux en FCFA.

### `US-ANA-04` — Analyser les pertes (casse, vol, périmés) par période
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Should**
- **En tant qu'** Administrateur, **je veux** consulter le coût cumulé des pertes ventilé par cause (`Breakage`, `Theft`, lots expirés) **afin de** réduire la démarque interne et les pertes de péremption.
- **Critères d'acceptation** :
  - **Given** des mouvements `Breakage` et `Theft` enregistrés sur le trimestre, **When** j'ouvre la vue Démarque, **Then** le montant valorisé au CUMP par catégorie et par dépôt est affiché.

---

## Épopée 6 : Paiements fournisseurs — Wave Sandbox (`EP-06`)

### `US-PAY-01` — Initier un règlement fournisseur Wave sandbox sur un BC `reçu`
- **Rôle** : Administrateur / Gestionnaire de stock *(initiation Admin par défaut, ou Gestionnaire selon matrice)*
- **Priorité MoSCoW** : **Must**
- **En tant qu'** Administrateur, **je veux** déclencher le règlement Wave (sandbox) d'un bon de commande reçu **afin de** solder mon fournisseur et suivre l'état du paiement depuis SunuStock.
- **Critères d'acceptation** :
  - **Given** un BC au statut `reçu` dont le fournisseur possède un numéro Wave valide et aucun paiement actif, **When** j'initie le règlement Wave avec une `idempotency_key`, **Then** un `SupplierPayment` est créé au statut `en_attente`, l'appel sandbox Wave retourne une référence de transaction simulée (`wave_transaction_id`) et une URL/jeton de validation (`RG-20`, `RG-21`).
  - **Given** le BC est encore à l'état `brouillon`, `validé` ou déjà `soldé`, **When** je tente d'initier un règlement, **Then** l'API rejette la demande (`409 Conflict`, `RG-20`).

### `US-PAY-02` — Confirmer le paiement via webhook / callback Wave sandbox (`en_attente → payé`)
- **Rôle** : Système (API Webhook Wave Sandbox)
- **Priorité MoSCoW** : **Must**
- **En tant que** système SunuStock, **je veux** traiter de façon sécurisée et idempotente le callback Wave confirmant un paiement **afin de** passer le règlement à `payé` et solder automatiquement le bon de commande.
- **Critères d'acceptation** :
  - **Given** un `SupplierPayment` au statut `en_attente` lié au BC `reçu`, **When** le webhook Wave sandbox signé confirme le succès du paiement, **Then** dans une seule transaction, le paiement passe à `payé`, le BC passe à `soldé` (`RG-14`, `RG-20`) et un audit log est créé.
  - **Given** le même webhook est livré une seconde fois, **When** l'API le reçoit, **Then** la réponse est `200 OK` sans erreur ni double traitement (idempotence, `RG-21`).
  - **Given** la signature HMAC du webhook est invalide, **When** l'API reçoit la requête, **Then** elle répond `401 Unauthorized` sans modifier l'état.

### `US-PAY-03` — Déclarer et résoudre un litige de paiement (`en_attente → litige → payé`)
- **Rôle** : Administrateur
- **Priorité MoSCoW** : **Must**
- **En tant qu'** Administrateur, **je veux** marquer un règlement en `litige` (ex. erreur de montant, livraison contestée ou échec Wave) puis le régulariser vers `payé` une fois résolu **afin de** tracer les incidents financiers.
- **Critères d'acceptation** :
  - **Given** un `SupplierPayment` au statut `en_attente`, **When** je le passe en `litige` avec le motif « Montant facturé supérieur au bon de livraison », **Then** son statut devient `litige` et le BC reste à l'état `reçu` (`RG-20`).
  - **Given** un `SupplierPayment` au statut `litige`, **When** j'enregistre la régularisation confirmée (`payé`), **Then** le paiement passe à `payé` et le BC transite vers `soldé`.

### `US-PAY-04` — Consulter l'historique des règlements fournisseurs
- **Rôle** : Administrateur / Gestionnaire de stock
- **Priorité MoSCoW** : **Should**
- **En tant qu'** Administrateur, **je veux** consulter la liste filtrable des règlements par statut (`en_attente`, `payé`, `litige`), fournisseur et période **afin de** suivre mes décaissements.
- **Critères d'acceptation** :
  - **Given** plusieurs règlements enregistrés, **When** je filtre par statut `litige`, **Then** seuls les paiements en litige avec leurs motifs et BC associés sont affichés.

---

## Épopée 7 : Administration, Sécurité & Traçabilité (`EP-07`)

### `US-ADM-01` — S'authentifier et renouveler sa session (JWT)
- **Rôle** : Administrateur / Gestionnaire de stock / Vendeur
- **Priorité MoSCoW** : **Must**
- **En tant qu'** utilisateur, **je veux** me connecter avec mon email/mot de passe et rester authentifié de manière sécurisée **afin d'** accéder aux fonctionnalités correspondant à mon rôle.
- **Critères d'acceptation** :
  - **Given** un utilisateur actif avec mot de passe valide (vérifié via Argon2id), **When** il appelle `POST /api/v1/auth/login`, **Then** il reçoit un `access_token` JWT courte durée et un `refresh_token` rotatif ; la connexion est journalisée.
  - **Given** un compte désactivé ou un mot de passe erroné, **When** il tente de se connecter, **Then** l'API renvoie `401 Unauthorized` (avec limitation anti brute-force).
  - **Given** l'utilisateur se déconnecte, **When** il appelle `POST /api/v1/auth/logout`, **Then** son refresh token est révoqué en base.

### `US-ADM-02` — Gérer les utilisateurs, leurs rôles et leurs dépôts affectés
- **Rôle** : Administrateur
- **Priorité MoSCoW** : **Must**
- **En tant qu'** Administrateur, **je veux** créer, modifier, affecter à un ou plusieurs dépôts et désactiver les comptes utilisateurs (Administrateur, Gestionnaire de stock, Vendeur) **afin de** contrôler strictement qui peut faire quoi.
- **Critères d'acceptation** :
  - **Given** je suis Administrateur, **When** je crée un compte Vendeur affecté à « Boutique Tilène », **Then** cet utilisateur ne peut vendre et consulter le stock que sur « Boutique Tilène » (`RG-23`).
  - **Given** je désactive un compte utilisateur, **When** cet utilisateur tente d'utiliser son token ou de le rafraîchir, **Then** l'accès est refusé et ses actions passées restent attribuées dans les journaux (`RG-25`).
  - **Given** je tente de désactiver le dernier Administrateur actif, **When** je soumets la requête, **Then** le système refuse l'opération (`409 Conflict`).

### `US-ADM-03` — Gérer les dépôts / points de vente
- **Rôle** : Administrateur
- **Priorité MoSCoW** : **Must**
- **En tant qu'** Administrateur, **je veux** créer, modifier et archiver des dépôts (dépôt central, boutiques) **afin d'** adapter SunuStock à la croissance de mon commerce.
- **Critères d'acceptation** :
  - **Given** je suis Administrateur, **When** je crée le dépôt « Annexe Lindiane » (`Store`), **Then** il est immédiatement disponible pour les réceptions, transferts, affectations vendeurs et ventes.
  - **Given** un dépôt possède encore un stock disponible `> 0`, **When** je tente de l'archiver, **Then** le système bloque l'archivage jusqu'au transfert ou inventaire à zéro du stock restant.

### `US-ADM-04` — Consulter la piste d'audit complète (qui, quoi, quand)
- **Rôle** : Administrateur
- **Priorité MoSCoW** : **Must**
- **En tant qu'** Administrateur, **je veux** consulter le journal d'audit immuable (filtré par utilisateur, action, entité, période) **afin de** garantir la traçabilité anti-fraude et diagnostiquer tout incident.
- **Critères d'acceptation** :
  - **Given** un Gestionnaire a modifié le prix d'un produit et déclaré une casse, **When** j'ouvre le journal d'audit, **Then** je vois pour chaque action l'utilisateur, son rôle, l'horodatage UTC, l'entité ciblée et l'état avant/après (`RG-24`).
  - **Given** je suis Gestionnaire ou Vendeur, **When** je tente d'accéder au journal d'audit complet d'administration, **Then** l'accès m'est refusé (`403 Forbidden`).

### `US-ADM-05` — Hors périmètre MVP (`Won't`)
- **Priorité MoSCoW** : **Won't (MVP)**
- Les besoins suivants sont explicitement reportés post-MVP afin de sécuriser la livraison des 6 sprints :
  - Architecture multi-tenant SaaS (plusieurs commerces distincts sur une même base — hypothèse mono-tenant retenue, `RG-26`).
  - Gestion des comptes clients à crédit (« ardoise ») et relances impayés clients (`RG-12`).
  - Intégration de terminaux de paiement physiques ou facturation électronique fiscale certifiée.
  - Prévision de demande par Machine Learning (remplacée en MVP par tendances analytiques + seuils configurables).
