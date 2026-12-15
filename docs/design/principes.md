# Principes de direction artistique & hiérarchie des écrans — SunuStock (Étape 2)

> **Document de cadrage soumis au feu vert utilisateur avant l'Étape 3 (exploration de variantes).**
> S'applique aux écrans prototypes (`login.html`, `dashboard.html`, `pos.html`) puis aux lots Leptos B et C.

---

## 1. Six principes directeurs (formulés comme des arbitrages)

### P1 — L'action du jour prime sur l'indicateur comptable
- **Arbitrage :** on choisit d'exposer d'abord ce qui exige une décision immédiate au magasin (ventes du jour, ruptures, lots proches de péremption, commandes prêtes à recevoir) plutôt que des chiffres patrimoniaux lents (valeur totale du stock au CUMP) ou une rangée de 3 cartes symétriques au même poids visuel.
- **Conséquence visible et vérifiable :** sur le tableau de bord, un chiffre dominant (`>= 36 px`) et les urgences actionnables apparaissent au-dessus de la ligne de flottaison dès `360 px` ; les indicateurs comptables secondaires (valeur du stock, marge mensuelle) restent subordonnés dans une bande compacte ou une rangée dédiée.
- **Références sources :** Stripe (`01`, `04`), Polaris (`08`).

### P2 — La caisse se manie d'une main, sans lire
- **Arbitrage :** on sacrifie les phrases d'explication, doubles barres de recherche et champs de saisie textuelle en caisse au profit de gestes directs sur de grandes cibles tactiles et d'une zone d'encaissement verrouillée dans l'arc naturel du pouce.
- **Conséquence visible et vérifiable :** sur `pos.html`, toutes les cibles tactiles (tuiles produits, filtres catégories, boutons `−` / `+` du panier, choix du moyen de paiement, bouton d'encaissement) mesurent **`>= 48 px`** de haut ; l'ajout incrémente instantanément avec retour visuel ; sur mobile (`360 px`), un bandeau bas collant affiche le nombre d'articles, le total et déclenche le panier/encaissement sans remonter en haut de l'écran ; le bouton final indique explicitement le montant (`Encaisser 14 240 FCFA`).
- **Références sources :** Square POS (`01`, `02`, `05`, `06`), conventions Wave *(provisoire avant captures)*.

### P3 — La couleur signale une décision ou un risque, jamais une décoration
- **Arbitrage :** on refuse de colorer les informations normales (stock sain, fuseau horaire, temps réel, rôle utilisateur, nombre de ventes) afin que la couleur reste un signal d'alarme ou d'action fiable, même sous le soleil ou en fatigue visuelle.
- **Conséquence visible et vérifiable :** division au moins par 3 des badges colorés sur le tableau de bord (`<= 4` pastilles d'état réelles visibles simultanément, contre 14 aujourd'hui) ; le vert mangrove est réservé à l'action primaire et à la navigation active, l'ocre uniquement au bouton/repère d'action critique ou d'attention, et le rouge/ambre aux ruptures, retards et péremptions ; l'écran reste compréhensible après passage en **niveaux de gris** ; le mode sombre conserve une teinte mangrove soutenue (pas de noir pur + cyan fluo).
- **Références sources :** Stripe (`03`, `06`), Polaris (`01`), identité Casamance.

### P4 — La proximité et les filets remplacent les boîtes dans les boîtes
- **Arbitrage :** on renonce aux cartes individuelles bordées et ombrées imbriquées les unes dans les autres au profit de surfaces larges posées sur le fond papier chaud et découpées par la grille `4 px`, l'espace blanc et des filets fins (`1 px`).
- **Conséquence visible et vérifiable :** zéro sous-carte bordée dans une carte (suppression des `.priority-item` encadrées, du cadre autour de la grille caisse et des bordures redondantes) ; les métriques secondaires partagent une bande unifiée à séparateurs fins verticaux ; une seule élévation légère subsiste là où un plan se détache (carte de connexion, panneau d'encaissement/modal) ; suppression des ornements superflus (`.ribbon-casamance` redondant sur les cartes).
- **Références sources :** Polaris (`02`, `08`), Stripe (`07`).

### P5 — Chaque graphique énonce sa conclusion, chaque tableau se scanne à l'œil
- **Arbitrage :** on préfère un graphique lisible en 3 secondes et un tableau dense de 7–8 lignes utiles à un dessin « joli » (dégradé décoratif sous courbe) ou un tableau squelettique de 3 lignes hétérogènes.
- **Conséquence visible et vérifiable :** le titre du graphique énonce le fait mesuré (ex. *« Ventes en hausse sur 7 jours (+14 %) »*), l'axe chiffré est discret à droite, les séries sont **étiquetées directement** sur le tracé sans légende séparée et le point important est annoté ; le tableau n'a plus d'en-têtes `ALL CAPS`, présente au moins `7–8` lignes cohérentes d'un même objet métier, aligne les chiffres tabulaires à droite dans une police unifiée, distingue visuellement la colonne principale et propose tri/action au survol et au clavier.
- **Références sources :** Stripe (`01`, `02`, `05`), Polaris (`01`, `02`, `03`).

### P6 — Le langage du comptoir de Ziguinchor, jamais celui du serveur
- **Arbitrage :** on bannit la terminologie d'ingénierie, de norme ou de comptabilité analytique brute au profit du vocabulaire réel d'une quincaillerie ou d'un dépôt de Casamance, même si cela exige des libellés un peu moins « techniques ».
- **Conséquence visible et vérifiable :** zéro occurrence de `FEFO`, `EAN-13`, `CUMP`, `RFC 7807`, `sandbox`, `UTC+0`, `API opérationnelle`, `HT` nu ou `sans doublon` sur `login`, `dashboard` et `pos` ; les montants suivent les conventions locales (`14 240 FCFA` sans décimales, unité atténuée) ; les noms de produits, quartiers (`Boucotte`, `Santhiaba`, `Tilène`, `Kandé`) et anomalies (`Ciment en rupture`, `Colle PVC qui expire dans 5 j`) reflètent une vraie journée de magasin ; chaque message d'erreur dit quoi faire.
- **Références sources :** conventions Wave *(provisoire avant captures)*, Square POS (`06`, `07`).

---

## 2. Hiérarchie d'écran et contenu au-dessus de la ligne de flottaison

### 2.1 `login.html` — Connexion

#### 3 tâches dominantes de l'utilisateur
1. **Saisir son adresse email et son mot de passe** sur son poste ou smartphone dès l'ouverture du magasin.
2. **Vérifier le mot de passe saisi sans faute de frappe** (bouton afficher/masquer accessible au pouce `>= 44 px`).
3. **Valider la connexion** (ou comprendre clairement quoi faire si le mot de passe est faux ou le compte bloqué).

#### Ce qui DOIT être visible sans défiler (`1440 × 900` et `360 × 740`)
- Marque SunuStock + promesse courte et claire en langage de commerçant (panneau gauche sur desktop, en-tête compact sur `360 px`).
- Bouton de bascule thème clair/sombre **hors de la carte**, avec icône correspondant à l'état.
- Formulaire centré unique : titre *« Connexion »*, champ Email (`type="email"`, `autocomplete="email"`), champ Mot de passe (`autocomplete="current-password"` + bouton œil `>= 44 px`), bouton primaire `Se connecter`.
- Lien/mention simple d'assistance (*« Mot de passe oublié ? Contactez votre gérant »*).

#### Ce qui DOIT être caché, déplacé ou secondaire
- **Supprimé définitivement :** bandeau technique permanent `Aperçu état verrouillé (RFC 7807 · 423)` (un message de blocage clair en français n'apparaît *que* si la tentative est bloquée), jauge de robustesse `.pwd-meter` (inutile à la connexion), pieds techniques (`API opérationnelle`, `Fuseau : Africa/Dakar`), `Liens prototype`, liseré `.ribbon-casamance` redondant sur la carte.
- **Secondaire / conditionnel :** alerte d'erreur ou de compte temporairement bloqué (visible uniquement après soumission échouée, dans un bloc d'erreur compréhensible sans jargon).

---

### 2.2 `dashboard.html` — Tableau de bord (Admin / Gestionnaire)

#### 3 tâches dominantes de l'utilisateur
1. **Évaluer en 3 secondes la santé du jour** : combien a été vendu aujourd'hui (vs hier / semaine) et quel est l'écart de tendance.
2. **Traiter les urgences de stock qui bloquent les ventes** : produits en rupture, lots proches de la péremption et livraisons prêtes à réceptionner.
3. **Agir ou vérifier le détail** : lancer une vente / un bon de commande, consulter les derniers mouvements ou repérer la valeur globale du stock.

#### Ce qui DOIT être visible sans défiler
- **Sur `1440 × 900` :**
  - En-tête minimal (titre utile, sélecteur de dépôt, bouton principal *« Nouvelle vente »*, action secondaire discrète).
  - Zone haute de synthèse (1 chiffre dominant net + comparatif discret + indicateurs secondaires sobres — dont l'architecture exacte fait l'objet des 2 variantes de l'Étape 3).
  - Courbe d'évolution récente à conclusion lisible + bloc **Urgences à traiter** doté de boutons d'action directs.
  - Haut du tableau `Derniers mouvements` (en-tête + premières lignes immédiatement lisibles).
- **Sur `360 × 740` :**
  - Barre haute propre (logo, sélecteur dépôt à `44 px`, cloche si alerte active, bascule thème).
  - Synthèse du jour (ventes du jour + tendance) ET **bloc Urgences immédiates** dès le premier écran (avant la valeur CUMP ou le détail du tableau).
  - Barre de navigation basse (`Accueil`, `Comptoir`, `Stock`, `Alertes`).

#### Ce qui DOIT être caché, déplacé ou secondaire
- **Supprimé du premier écran :** le bloc géant *« Aucun litige de paiement ouvert »* occupant 40 % du bas de page (un statut de règlements fournisseurs n'a sa place que s'il y a une action ou en ligne compacte), les 10+ badges décoratifs, l'alerte de lot sans nom de produit.
- **Secondaire / dépliable / sous le pli sur mobile :** valeur totale immobilisée au coût d'achat et marge mensuelle (après l'activité du jour et les urgences sur mobile), historique complet des mouvements au-delà des 7–8 derniers, export complet PDF/Excel (dans une action secondaire sobre de barre d'outils).

---

### 2.3 `pos.html` — Caisse comptoir (Vendeur / Gestionnaire)

#### 3 tâches dominantes de l'utilisateur
1. **Ajouter un article en 1 geste** (taper/cliquer sur une grande tuile produit fréquente, ou scanner / chercher par nom ou code).
2. **Ajuster les quantités et vérifier le total face au client** (boutons `−` / `+`, suppression d'une ligne erronée, remise éventuelle bornée, choix du mode de paiement : Espèces / Wave / Orange Money / Carte).
3. **Encaisser et confirmer immédiatement** (calcul rapide du rendu de monnaie si espèces, bouton dominant portant le montant, écran/état de confirmation net prêt pour le client suivant).

#### Ce qui DOIT être visible sans défiler
- **Sur `1440 × 900` et `768 × 1024` :**
  - Vue divisée **2 colonnes** dès `768 px` (catalogue à gauche, panier vivant à droite) sans texte introductif inutile au-dessus.
  - À gauche : champ unique `Rechercher un article ou scanner un code` + vrais boutons catégories (`>= 48 px`) + grille dense d'articles (nom prioritaire, prix clair, discret rappel si article déjà au panier ou stock critique).
  - À droite : lignes du panier avec commandes `−` / `+` (`>= 48 px`), choix de paiement, **total géant** et CTA `Encaisser XX XXX FCFA` (`>= 48 px`).
- **Sur `360 × 740` :**
  - Onglets / accès direct Catalogue ↔ Panier, recherche + filtres simples, au moins **3–4 tuiles tactiles** immédiates (`>= 48 px` / grande zone d'appui), ET **barre inférieure collante atteignable au pouce** affichant `Panier (N) · Total FCFA` + bouton direct vers l'encaissement (sans décaler la navigation).

#### Ce qui DOIT être caché, déplacé ou secondaire
- **Supprimé :** double barre de recherche (celle de la topbar), phrases réglementaires (*Allocation FEFO*, *RG-11*, *Lots expirés exclus automatiquement*), codes internes placés au-dessus du nom du produit, pastilles vertes sur les stocks normaux, accord fautif `Vendeur` pour Awa Diallo.
- **Conditionnel / tiroir :** détail du lot choisi automatiquement (affiché seulement si pertinent en petit sous-texte discret ou en info produit), remise ligne/remise globale (accessible par un bouton compact sans encombrer chaque ligne), pavé de calcul de monnaie rendue / référence Mobile Money (affiché à l'étape d'encaissement ou dès sélection de `Espèces` / `Wave`), écran/modale de confirmation puis reçu détaillé déclenché uniquement après validation.
