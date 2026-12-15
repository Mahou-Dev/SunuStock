# Critique initiale du prototype SunuStock (Étape 1 — Sans complaisance)

- **Branche :** `feature/frontend-foundation`
- **Périmètre évalué :** [login.html](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html), [dashboard.html](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/dashboard.html), [pos.html](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html), [prototype.css](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/prototype.css), [tokens.css](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/tokens.css) et leurs 18 captures (`360 px`, `768 px`, `1440 px` en clair et en sombre).
- **Statut des références (Option 2) :** évaluation conduite avec les dossiers réels `stripe/`, `polaris/` et `square/`. Le dossier `docs/design/references/wave/` étant encore vide (`0` capture) et [README.md](file:///home/mahou-dev/Documents/SunuStock/docs/design/references/README.md) non encore rempli par l'utilisateur, la comparaison à Wave s'appuie à titre provisoire sur les conventions d'usage courantes au Sénégal et sera révisée dès réception des captures mobiles.

---

## 1. Synthèse des notes (`/5`)

| Critère | `login.html` | `dashboard.html` | `pos.html` | Moyenne critère |
| :--- | :---: | :---: | :---: | :---: |
| 1. Hiérarchie | 2 / 5 | 2 / 5 | 2 / 5 | **2,0 / 5** |
| 2. Rythme et espacement | 3 / 5 | 2,5 / 5 | 2 / 5 | **2,5 / 5** |
| 3. Typographie | 3 / 5 | 2,5 / 5 | 2,5 / 5 | **2,7 / 5** |
| 4. Couleur | 2,5 / 5 | 2 / 5 | 2,5 / 5 | **2,3 / 5** |
| 5. Densité et données | 2 / 5 | 1,5 / 5 | 1,5 / 5 | **1,7 / 5** |
| 6. Contenu et microcopie | 1,5 / 5 | 2 / 5 | 1,5 / 5 | **1,7 / 5** |
| 7. États et interactions | 2,5 / 5 | 2 / 5 | 1,5 / 5 | **2,0 / 5** |
| 8. Identité | 3 / 5 | 3 / 5 | 2,5 / 5 | **2,8 / 5** |
| **Moyenne écran** | **2,4 / 5** | **2,2 / 5** | **2,0 / 5** | **2,2 / 5** |

**Verdict global :** le prototype respecte la palette de base (`tokens.css` passe le contraste AA), mais ressemble encore à une maquette générée pour développeurs plutôt qu'à un outil conçu par une équipe produit : trop de boîtes bordées, trop de pastilles décoratives, un jargon serveur omniprésent, une hiérarchie inversée sur le tableau de bord et une caisse inutilisable à une main.

---

## 2. Critique détaillée écran par écran

### 2.1 `login.html` — Connexion (`2,4 / 5`)

#### 1. Hiérarchie — `2 / 5`
- **Preuve visuelle & CSS :** Sur `login-light-1440.png` et `login-light-360.png`, l'élément visuellement dominant dans la carte est le gros encadré ambre `.alert-box-warning` *« Aperçu état verrouillé (RFC 7807 · 423) »* ([login.html:84-91](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L84-L91)), qui occupe ~110 px de haut juste au-dessus de l'email. Le titre *« Connexion à votre espace »* est concurrencé sur sa droite par le bouton thème `.btn-icon` ([login.html:77-81](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L77-L81)), ce qui force le titre à passer sur deux lignes à `360 px` (`login-light-360.png`). En pied du panneau gauche, `.login-brand-meta` ([login.html:57-63](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L57-L63)) ajoute du bruit technique (*Fuseau*, *API opérationnelle*).
- **Correction concrète :** Retirer le bandeau permanent RFC 423 (l'état d'erreur ne doit apparaître qu'après soumission échouée), supprimer `.login-brand-meta`, sortir le bouton de thème **hors de la carte** (coin supérieur droit de `.login-main`), et faire du duo champs + bouton `Se connecter` le seul point focal de la carte.

#### 2. Rythme et espacement — `3 / 5`
- **Preuve visuelle & CSS :** [login.html](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html) contient **18 attributs `style="..."` inline** (`L23, 32, 38, 59, 60, 70, 72, 73, 85, 93, 101, 102, 103, 115, 120, 128, 129`), cassant la discipline des tokens (ex. `gap: 6px`, `margin: 4px 0 0`, `right: 4px`, `padding-right: 46px`). Le bouton d'affichage du mot de passe ([login.html:103](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L103)) force `min-height: 32px; min-width: 32px`, sous le seuil tactile de `44 px` et désaligné de l'input à `44 px` sur mobile. Sur `360 px` (`login-light-360.png`), l'ombre `.login-card` + marges `16 px` + padding `20 px` rétrécissent les champs à `286 px` utiles.
- **Correction concrète :** Éliminer 100 % des styles inline au profit de classes grille `4 px` ; porter le bouton œil à `44 × 44 px` (`padding-right: 48px` sur l'input) ; sur `360 px`, passer en surface pleine largeur ou carte légère sans marge excédentaire.

#### 3. Typographie — `3 / 5`
- **Preuve visuelle & CSS :** Le paragraphe d'accroche ([login.html:38](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L38)) introduit une taille ad hoc `font-size: 0.95rem` (`15,2 px`) hors échelle typographique (`tokens.css` a déjà `--text-h3: 0.9375rem` et `--text-body: 0.875rem`). Dans l'alerte `L89`, `<span class="mono">15:10</span>` rend en monospace trop large dans la phrase (`15 : 10` visuellement espacé dans `login-light-360.png`). La carte empile 5 tailles proches (`22 px`, `14 px`, `13 px`, `12 px` plus `11 px` dans le message).
- **Correction concrète :** Ramener à 3 niveaux francs (Titre `24 px`, Libellé/champ `14 px`, Aide `12 px`) ; réserver `JetBrains Mono` / `.tnum` aux montants/codes, jamais au milieu d'une phrase d'alerte.

#### 4. Couleur — `2,5 / 5`
- **Preuve visuelle & CSS :** En mode sombre (`login-dark-1440.png` et `login-dark-360.png`), `[data-theme="dark"] .login-brand` passe à `#091E1B` ([prototype.css:301](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/prototype.css#L301)) contre `--bg-canvas: #0D1513` (`tokens.css:155`) : la mangrove devient un gris-noir presque indiscernable du fond, tandis que le CTA principal `.btn-primary` vire au cyan-menthe néon `#2EC4B6` ([tokens.css:168](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/tokens.css#L168)), effaçant l'identité vert mangrove au profit d'un accent générique. En mode clair, la carte cumule 5 teintes simultanées (mangrove du bouton, ambre de l'alerte, vert forêt de la jauge `.pwd-bar.filled`, ocre du liseré haut, gris des textes).
- **Correction concrète :** En mode sombre, conserver un vert mangrove profond soutenu sur le panneau de marque (ex. `#0F3530` distinct du fond `#0D1513`) et éviter le cyan criard sur les grands boutons pleins (garder un mangrove dense ou ocre maîtrisé) ; retirer l'alerte ambre et la jauge verte par défaut réduit la carte à 2 teintes (neutre + mangrove).

#### 5. Densité et données — `2 / 5`
- **Preuve visuelle & CSS :** La carte affiche des informations mutuellement contradictoires sur `login-light-1440.png` : un bandeau dit que le compte est verrouillé jusqu'à `15:10`, pendant que le champ mot de passe est prérempli avec 15 puces et 4 barres vertes proclamant *« Robustesse vérifiée »*, que le bouton `Se connecter` est actif, et qu'un pied de page expose `Liens prototype : Tableau de bord · Caisse comptoir` ([login.html:129](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L129)).
- **Correction concrète :** Présenter un état de connexion nominal propre (champs vides avec placeholders réalistes, zéro bandeau d'erreur permanent, zéro jauge de mot de passe sur un écran de login, zéro lien prototype en bas de carte ; reléguer l'exemple d'état verrouillé hors de l'écran principal ou en variante d'état documentée ailleurs).

#### 6. Contenu et microcopie — `1,5 / 5`
- **Preuve visuelle & CSS :** Jargon technique et développeur partout :
  - *« Ventes comptoir FEFO et scan EAN-13 instantané »* ([login.html:44](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L44))
  - *« Alertes seuils bas et péremption J-30 / J-7 sans doublon »* ([login.html:48](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L48))
  - *« Valorisation CUMP, règlements Wave et piste d'audit »* ([login.html:52](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L52))
  - *« Fuseau : Africa/Dakar (UTC+0) »*, *« API opérationnelle »*, *« Session sécurisée par rôle et par dépôt affecté »*, *« Aperçu état verrouillé (RFC 7807 · 423) »*, *« Robustesse vérifiée (≥ 10 car., majuscule, chiffre et symbole). »*, *« Liens prototype »*.
- **Correction concrète :** Retirer toute mention d'API, de fuseau, de RFC, de liens prototype et la jauge de robustesse (retours utilisateur précédents). Réécrire les 3 arguments en langage de commerçant :
  1. *« Encaissez vite au comptoir, par code-barres ou au toucher »*
  2. *« Soyez prévenu avant la rupture et avant qu'un lot ne périme »*
  3. *« Suivez vos dépôts, vos paiements Wave et chaque mouvement de stock »*
  Sous-titre formulaire : *« Accédez à votre boutique ou à votre entrepôt. »*

#### 7. États et interactions — `2,5 / 5`
- **Preuve visuelle & CSS :** L'icône du bouton `#theme-toggle` est un soleil fixe ([login.html:78-80](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L78-L80)) — en thème sombre (`login-dark-1440.png`), elle montre toujours un soleil. Le bouton œil (`L103`) n'a aucune interaction JS ni changement `aria-pressed`, et mesure `32 × 32 px`. L'input email porte `type="email"` mais `autocomplete="username"` ([login.html:96](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L96)) au lieu de `autocomplete="email"`. Aucun champ « Se souvenir de l'adresse » ou lien « Mot de passe oublié ? Contactez le gérant ».
- **Correction concrète :** Mettre `type="email"` + `autocomplete="email"`, porter le bouton œil à `44 × 44 px` avec bascule réelle `password`/`text`, et synchroniser l'icône du bouton thème (lune en mode clair pour passer en sombre, soleil en mode sombre — ou icône reflétant explicitement l'état actif avec `aria-label` clair).

#### 8. Identité — `3 / 5`
- **Preuve visuelle & CSS :** Le panneau de marque à motif losanges discrets et vert mangrove fonctionne en mode clair, mais la barre `.ribbon-casamance` collée en haut de la `.login-card` ([login.html:68](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/login.html#L68)) fait doublon avec le panneau mangrove adjacent, et se trouve rognée par le `border-radius` de la carte (`login-light-360.png`). En mode sombre, le fond `#091E1B` casse la continuité identitaire.
- **Correction concrète :** Supprimer `.ribbon-casamance` de la carte de connexion pour laisser le panneau latéral porter seul le motif géométrique d'inspiration casamançaise, et préserver la teinte mangrove en mode sombre.

---

### 2.2 `dashboard.html` — Tableau de bord (`2,2 / 5`)

#### 1. Hiérarchie — `2 / 5`
- **Preuve visuelle & CSS :** Sur `dashboard-light-1440.png`, les 3 cartes KPI affichent **toutes exactement la même taille de chiffre** (`.kpi-value { font-size: var(--text-kpi); }` = `1.625rem` = `26 px`, [prototype.css:835-837](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/prototype.css#L835-L837)), à peine `2 px` au-dessus du titre H1 (`24 px`). L'ordre métier est inversé : la carte phare `.kpi-hero` met en avant le **stock comptable (`48 650 000 FCFA`)**, un chiffre inerte qui n'appelle aucune action immédiate, devant le chiffre d'affaires du jour (`1 245 000 FCFA`) et bien avant les **3 alertes urgentes** (`Rupture · Ciment Portland 50kg`, `Lot expire dans 5 j`), reléguées au second rang à droite. En bas à droite, l'état vide *« Aucun litige de paiement ouvert »* ([dashboard.html:307-320](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/dashboard.html#L307-L320)) occupe ~40 % de la largeur juste pour signaler qu'il ne se passe rien. Sur mobile (`dashboard-light-360.png`), **zéro alerte et zéro action urgente n'apparaissent dans les 800 px sans défiler** : tout l'écran est mangé par 2 gros boutons + 3 grosses cartes KPI.
- **Correction concrète :** Inverser la hiérarchie : en tête, mettre un vrai chiffre dominant (ex. CA du jour ou bloc double CA du jour + Urgences à traiter) nettement plus grand (`>= 36 px`) que les sous-indicateurs (`20–24 px`) ; compresser les KPI secondaires dans une bande horizontale unifiée ; remonter les urgences actionnables avant le stock CUMP sur mobile ; remplacer le panneau géant « Aucun litige » par un statut discret de une ligne ou un bloc utile (réceptions/paiements en attente).

#### 2. Rythme et espacement — `2,5 / 5`
- **Preuve visuelle & CSS :** Syndrome « boîtes dans des boîtes » : 7 cartes `.card` (`border-radius: 12px; border: 1px solid #DDD7CA; box-shadow: var(--shadow-sm)`), plus 3 sous-boîtes `.priority-item` elles-mêmes bordées et arrondies (`prototype.css:878-887`), plus les lignes de tableau. En responsive :
  - `dashboard-light-768.png` : le déclencheur de recherche `.cmd-trigger` se coupe **en plein mot** (`Rechercher produit, SK`) face au `Ctrl+K` et aux actions à droite (`flex: 1 1 200px`, [prototype.css:619](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/prototype.css#L619)).
  - `dashboard-light-360.png` : le sélecteur de dépôt `.warehouse-select` fait `36 px` de haut ([prototype.css:661](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/prototype.css#L661)) alors que les boutons `.btn-icon` juste à sa droite font `44 px` (`tokens.css:218`), créant un décalage vertical net de `8 px` dans le header.
  - `dashboard-light-360.png` : la bordure gauche de `.kpi-hero` (`border-left: 3px solid`, `prototype.css:818`) sur une carte `border-radius: 12px` forme deux petits crochets tordus aux coins gauche haut et bas.
- **Correction concrète :** Remplacer les 3 cartes KPI séparées par une bande unifiée à filets verticaux (`1 px`), retirer les sous-cartes `.priority-item` au profit d'une liste séparée par des lignes horizontales fines, aligner tous les contrôles topbar sur `44 px` mobile / `38 px` desktop, et raccourcir le placeholder `.cmd-trigger` à `Rechercher...` sous `1024 px`.

#### 3. Typographie — `2,5 / 5`
- **Preuve visuelle & CSS :** Contrastes d'échelle trop mous : H1 `24 px`, KPI `26 px`, H2 `18 px`, corps `14 px` — aucune métrique ne crève l'écran. Tous les libellés KPI (`.kpi-label`, `prototype.css:830`) et en-têtes de tableau (`th`, `prototype.css:914`) sont forcés en `ALL CAPS` + `letter-spacing`, ce qui alourdit la lecture de *« VALEUR DU STOCK VENDABLE (CUMP) »*. Dans le tableau `Derniers mouvements` (`dashboard-light-1440.png`), la colonne `Quantité` utilise `Plus Jakarta Sans` (`.tnum`) tandis que `Montant` utilise `JetBrains Mono` (`.mono`, [dashboard.html:252](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/dashboard.html#L252)), produisant un écartement exagéré (`46  500  FCFA`) comparé à `1 245 000 FCFA` des KPI. Enfin `.currency-unit` (`0.54em`, `--text-secondary`) concurrence encore le nombre.
- **Correction concrète :** Passer les libellés KPI et `th` en minuscules / casse phrase sobres (comme Stripe et Polaris), augmenter le chiffre principal à `2.25rem–2.5rem` (`36–40 px`), unifier l'affichage des montants en `Plus Jakarta Sans` `tabular-nums` (réserver `JetBrains Mono` aux références SKU/BC), et atténuer l'unité `FCFA` (`0.42em`–`0.45em`, `--text-muted`).

#### 4. Couleur — `2 / 5`
- **Preuve visuelle & CSS :** `dashboard-light-1440.png` compte **14 pastilles/badges colorés** en **6 couleurs différentes** sur un seul écran : `MD · Admin` (vert doux), `↑ +4,2 %` (vert), `18 ventes` (vert doux), `18,4 %` (ocre), `Africa/Dakar` (bleu), `3 urgentes` (rouge), `Rupture` (rouge), `J-7` (rouge), `Réception` dans les priorités (**ambre/warning**, `L221`), `Temps réel` (vert doux), `Vente` (vert doux), `Réception` dans le tableau (**vert/success**, `L257`), `Stock bas` (ambre), plus la pastille rouge `3` sur la cloche ! Pire : **contresens sémantique** entre `Réception` (warning en haut, success en bas) et `18,4 %` de marge (ocre = alerte visuelle sur un chiffre sain). Sur `dashboard-dark-1440.png`, `--color-primary` passe à `#2EC4B6` cyan vif qui fait néon sur fond sombre.
- **Correction concrète :** Supprimer tous les badges décoratifs (`18 ventes`, `Africa/Dakar`, `Temps réel`, `MD · Admin` en pilule colorée, `3 urgentes`), garder la couleur strictement pour les statuts d'action (`Rupture`, `J-7`, `Stock bas`) et un seul accent ocre sur l'action principale ou l'alerte d'attention, et unifier le mode sombre sur une mangrove lisible sans effet néon.

#### 5. Densité et données — `1,5 / 5`
- **Preuve visuelle & CSS :**
  - **Graphique** ([dashboard.html:176-193](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/dashboard.html#L176-L193)) : aucune graduation ni valeur sur l'axe Y, aucune étiquette directe sur la courbe principale ou sur la courbe pointillée orange, aucune légende explicative (impossible de savoir sur l'image seule quelle ligne est le CA et quelle ligne est la moyenne mobile 7 j), dégradé décoratif `#caFill` sous la courbe, point final orange muet sans valeur.
  - **Tableau `Derniers mouvements`** ([dashboard.html:236-269](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/dashboard.html#L236-L269)) : **3 lignes seulement**, soit moins que dans un tutoriel CSS, tout en occupant 55 % d'une rangée entière ! En plus, la 3e ligne (`Peinture Vinyl 15L | Stock bas | 3 u | 73 500 FCFA`) n'est pas un mouvement mais un état de stock mélangé à une vente et une réception.
- **Correction concrète :** Sur le graphique : titre qui formule la conclusion, grille horizontale minimale avec 3 valeurs d'axe Y à droite, étiquetage direct des deux séries en bout de courbe + annotation du pic/jour courant, suppression du gradient décoratif. Sur le tableau : au moins 6 à 8 vraies lignes cohérentes (mouvements réels avec heure et dépôt, sans mélanger des alertes), en-tête fixe, filtre rapide ou onglets, hover de ligne et action directe.

#### 6. Contenu et microcopie — `2 / 5`
- **Preuve visuelle & CSS :** Accumule le jargon métier/technique sans traduction : *(CUMP)* (`L123`), *(HT)* (`L155`), *FCFA TTC* (`L172`), *(Africa/Dakar)* (`L111` + badge `L174`), *SKU, EAN-13* (`L82`), *Wave sandbox* (`L317` ! Le client commerçant de Ziguinchor ne doit jamais lire « sandbox » ni voir un écran qui vante que ses paiements fournisseurs marchent sur un environnement de test). L'alerte *« Lot LOT-26-A expire dans 5 j »* (`L211`) oublie même de citer **le nom du produit** ! Enfin, tous les gros montants sont artificiellement ronds (`48 650 000`, `1 245 000`, `8 920 000`, `2 450 000`).
- **Correction concrète :** Parler en langage commerçant (*« Valeur du stock »*, *« Ventes du jour »*, *« Marge estimée »*), nommer le produit sur le lot qui expire (*« Résine époxy 5 kg · Lot 26-A expire dans 5 j »*), remplacer `Wave sandbox` par un suivi concret des commandes ou factures fournisseurs, et injecter des montants réalistes de quincaillerie (`1 284 750 FCFA`, `48 632 400 FCFA`).

#### 7. États et interactions — `2 / 5`
- **Preuve visuelle & CSS :** Les éléments de `Actions prioritaires` (`L202-222`) ressemblent à des boutons en relief mais ne sont ni des liens `<a>` ni des `<button>`, sans aucune action (*Commander*, *Sortir du rayon*, *Réceptionner*). Le tableau n'a aucun hover, aucun tri, aucune sélection, aucune pagination, aucun état de filtre vide. L'icône soleil du thème (`L100`) ne bascule pas en lune en thème sombre (`dashboard-dark-1440.png`).
- **Correction concrète :** Donner une action explicite cliquable à chaque urgence prioritaire ; ajouter tri/filtres/hover/menu d'action sur le tableau ; corriger l'icône d'état du thème.

#### 8. Identité — `3 / 5`
- **Preuve visuelle & CSS :** L'ambiance papier chaud `#F7F5F0` et la mangrove claire tiennent, mais l'identité est fragmentée entre 4 tics visuels : un liseré haut dans la sidebar (`L24`), une barre ocre sous un seul KPI (`L131`), un motif en coin (`casamance-pattern-corner`), et un double cercle pastel générique en bas à droite (`L308-314`).
- **Correction concrète :** Garder une signature sobre unifiée (typo Grand-Livre FCFA + filet fin + motif limité au cadre de marque ou à un seul ancrage discret), supprimer l'icône en rond générique.

---

### 2.3 `pos.html` — Caisse comptoir (`2,0 / 5`)

#### 1. Hiérarchie — `2 / 5`
- **Preuve visuelle & CSS :**
  - **Double recherche :** la topbar propose `"Scan EAN-13 / Nom produit... [F2]"` ([pos.html:72-75](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html#L72-L75)), puis 80 px plus bas le bloc catalogue ouvre avec `<input type="search" placeholder="Scanner EAN-13 ou rechercher..." />` ([pos.html:110](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html#L110)).
  - **En-tête administratif :** `Vente comptoir · Boutique Centre` + sous-titre de règles + badge bleu `Lots expirés exclus automatiquement` ([pos.html:92-98](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html#L92-L98)) prennent trop de place au-dessus d'un écran de vente rapide.
  - **Mobile `360 px` (`pos-light-360.png`) :** l'empilement header + sous-titre + badge + onglets + cadre + recherche + filtres sur 2 lignes laisse à peine 2 tuiles et demie visibles ; **le panier et le total à encaisser sont totalement invisibles**, sans aucun bouton collant en bas à portée du pouce.
  - **Tablette `768 px` (`pos-light-768.png`) :** `.pos-split` ne bascule en 2 colonnes qu'à `1024 px` ([prototype.css:961](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/prototype.css#L961)) ; à `768 × 1024`, presque la moitié inférieure de la page est du vide beige alors que le panier est caché !
  - **CTA sans montant :** le bouton principal indique `"Valider l'encaissement (Ctrl+Entrée)"` ([pos.html:232](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html#L232)) au lieu de répéter le montant à encaisser.
- **Correction concrète :** En caisse, supprimer le champ recherche redondant dans la topbar, réduire le titre à une ligne utile, adopter une vraie vue 2 colonnes dès `768 px` (tablette comptoir) et ancrer sur `360 px` une barre d'action basse collante au pouce (`Panier (3) · 14 240 FCFA →`) ; afficher le montant dans le bouton d'encaissement (`Encaisser 14 240 FCFA`).

#### 2. Rythme et espacement — `2 / 5`
- **Preuve visuelle & CSS :** Sur `pos-light-1440.png`, seules **4 tuiles** sont enfermées dans une `.card` bordée qui laisse ~45 % d'espace mort en dessous. À droite, les articles du panier réutilisent `.priority-item` (`L184, L198`) comme des cartes encadrées plutôt que des lignes de ticket compactes, et un liseré `.ribbon-casamance` forcé avec des marges négatives inline (`style="margin:-20px -20px 0 -20px;width:calc(100% + 40px)"`, [pos.html:178](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html#L178)) couronne le panier sans raison. Dans `.pay-methods`, **`Orange Money` passe sur 2 lignes** (`pos-light-1440.png`) dans les 4 colonnes serrées.
- **Correction concrète :** Supprimer `.card` autour de la grille produits pour exploiter toute la largeur/hauteur (6 à 8 produits fréquents ou liste compacte selon gabarit), formater le panier en vraies lignes séparées par des filets fins, supprimer la marge négative inline et adapter `.pay-methods` (`grid-template-columns: repeat(2, 1fr)` ou puces flex dimensionnées proprement sans passage à la ligne disgracieux).

#### 3. Typographie — `2,5 / 5`
- **Preuve visuelle & CSS :** Les tuiles produit placent les codes techniques (`4006381333931`, `PRD-FER-12MM`, [pos.html:124,137](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html#L124)) **avant et au-dessus** du nom du produit que cherche la vendeuse. Dans le panier, les montants de lignes (`9  300  FCFA`, `L190, L204`) sont en `JetBrains Mono` alors que le total (`14 240 FCFA`, `L226`) et les prix catalogue sont en `Plus Jakarta Sans`. L'intitulé `TOTAL TTC À ENCAISSER` (`L224`) reste en capitales raides face aux conventions épurées de Wave.
- **Correction concrète :** Mettre le **nom du produit en premier** (puis prix fort), reléguer le code/référence en détail discret ou recherche, unifier toutes les sommes en `Plus Jakarta Sans` `tabular-nums`, et simplifier le libellé en *« Total à encaisser »*.

#### 4. Couleur — `2,5 / 5`
- **Preuve visuelle & CSS :** Sur les tuiles (`pos-light-1440.png`), un stock parfaitement normal (`42 sacs`, `19 u`) porte un badge vert plein `.badge-success`, ce qui concurrence visuellement les alertes de stock bas (`Stock bas · 8 u`, `3 u`) au lieu de les laisser ressortir. Le badge bleu `Lots expirés exclus automatiquement` (`L97`) et le badge ocre `AD · Vendeur` (`L87`) s'ajoutent sans aider la vendeuse à encaisser plus vite.
- **Correction concrète :** Ne mettre aucune pastille colorée sur un stock sain (simple mention neutre `42 en stock`) pour que seul le seuil critique / rupture attire l'œil ; retirer le badge bleu technique ; réserver l'ocre uniquement à l'état d'attention ou au bouton d'encaissement selon la décision d'exploration.

#### 5. Densité et données — `1,5 / 5`
- **Preuve visuelle & CSS :**
  - **Panier statique :** [pos.html:184-210](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html#L184-L210) affiche uniquement `Qté : 2 sacs` et `Qté : 1 u` en texte mort — **aucun bouton `−`, aucun `+`, aucune icône de suppression, aucun réglage de remise !** Impossible de corriger une erreur de frappe au comptoir.
  - **Absence de flux d'encaissement :** aucun calcul du **rendu de monnaie** en espèces (critique au comptoir sénégalais sur billets de 5 000 / 10 000 FCFA), aucun champ téléphone/référence pour Wave / Orange Money, aucun retour d'ajout sur les tuiles déjà dans le panier, et aucun écran/dialogue de **confirmation d'encaissement**.
  - Catalogue limité à **4 articles** sans indication claire d'un lot expirant bientôt ni d'un article épuisé bloqué.
- **Correction concrète :** Ajouter sur chaque ligne de panier un compteur tactile `−  2  +` (`>= 44–48 px`) et une suppression claire, enrichir le catalogue à 8–10 références quincaillerie réalistes (avec prix unitaires, rupture et lot bientôt périmé), montrer sur les tuiles déjà ajoutées la quantité en panier, et prévoir l'étape ou tiroir d'encaissement rapide (monnaie rendue / référence Wave + écran de confirmation net).

#### 6. Contenu et microcopie — `1,5 / 5`
- **Preuve visuelle & CSS :** Jargon dense partout : *« Allocation FEFO automatique »*, *« (RG-11) »*, *« Lots expirés exclus automatiquement »*, *« Scan EAN-13 »*, *« Lot B-09 (FEFO) »* ([pos.html:72,95,97,110,188](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html#L95-L97)). Erreur d'accord visible à `L87` (`AD · Vendeur` alors que `title="Awa Diallo — Vendeuse"`). Le libellé `Remise 5 % (max 10 %)` sur le badge ocre est verbeux et technique.
- **Correction concrète :** Supprimer `FEFO`, `RG-11`, `EAN-13`. Parler comme au comptoir : *« Rechercher un article ou scanner un code-barres »*, *« Lots les plus proches servis en premier »* (seulement si utile en info discrète), *« Remise -5 % »*, *« Awa Diallo · Caisse »*.

#### 7. États et interactions — `1,5 / 5`
- **Preuve visuelle & CSS :** Presque toutes les cibles tactiles importantes sont **sous le seuil de `48 px`** exigé pour une caisse :
  - onglets mobiles `.pos-tab-btn` : `40 px` ([prototype.css:983](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/prototype.css#L983))
  - puces paiement `.pay-chip` : `42 px` ([prototype.css:1045](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/prototype.css#L1045))
  - bouton d'encaissement : `46 px` (`height: 46px`, [pos.html:231](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html#L231))
  - filtres catégories (`Tous`, `Gros œuvre`…) : simples `<span>` non cliquables de `~21 px` de haut ([pos.html:114-117](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/pos.html#L114-L117)) !
  Sur `360 px`, l'onglet Panier est tout en haut (hors d'atteinte du pouce). Aucun état visuel après clic d'ajout ni état « panier vide ».
- **Correction concrète :** Passer toutes les cibles de caisse (`sku-tile`, boutons `−`/`+`, puces paiement, bouton `Encaisser`, filtres) à `>= 48 px` ; transformer les catégories en vrais `<button>` ; ancrer le résumé + CTA panier dans la zone basse du pouce sur `360 px` ; prévoir ajout interactif, confirmation et reçu dans le prototype.

#### 8. Identité — `2,5 / 5`
- **Preuve visuelle & CSS :** L'écran ressemble à un formulaire administratif plutôt qu'à un outil comptoir rapide ; le liseré `.ribbon-casamance` mal intégré au panier et le cyan `#2EC4B6` en mode sombre affaiblissent le caractère du produit.
- **Correction concrète :** Donner au total à encaisser et au bouton d'action une assise franche de type caisse professionnelle, sans ruban collé artificiellement, avec un thème sombre lisible à l'arrière-boutique sans néon.

---

## 3. Comparaison directe aux références

### 3.1 `dashboard.html` vs **Stripe** et **Polaris**

| Dimension | Ce que montrent les références | Où `dashboard.html` est en dessous |
| :--- | :--- | :--- |
| **Chiffres clés** | `stripe/04` : un seul solde net dominant (`1 370,10 $US`) et sous-métriques compactes en dessous sans encadrement superflu. `polaris/08` : 3 métriques réunies dans **un seul conteneur** séparé par des traits fins. `stripe/01` : 3 cartes sobrement bordées dont une active pilotant la courbe. | `dashboard.html` éclate 3 grosses cartes quasi identiques au même niveau (`26 px`), encombre la carte CUMP avec sparkline + liseré + filet + motif + badge vert, et place un indicateur comptable avant l'activité et les urgences du jour. |
| **Graphiques** | `stripe/01` & `stripe/05` : axes gradués à droite, grille très fine, comparaison période précédente en pointillés gris neutre, zéro dégradé décoratif. | `dashboard.html` trace 2 courbes sans aucun axe chiffré, sans étiquette directe, avec un dégradé vertical `#caFill` et un titre purement descriptif. |
| **Tableaux** | `polaris/01`/`02`/`03` & `stripe/02`/`03`/`06` : 6 à 20 lignes denses lisibles immédiatement, barre de recherche/filtres intégrée en tête, en-têtes sans majuscules criardes (Polaris), alignement numérique strict, menu `•••` ou sélection multiple. | `dashboard.html` n'affiche que 3 lignes hétérogènes dans une boîte sans recherche, sans tri, sans action de ligne et avec des en-têtes `ALL CAPS`. |
| **États vides** | `polaris/05`/`06` : bloc calme centré uniquement quand une vraie liste est vide, avec une action unique claire. | `dashboard.html` immobilise en permanence 40 % de la grille inférieure pour féliciter qu'il n'y ait « aucun litige Wave sandbox ». |

### 3.2 `pos.html` vs **Square POS** et **conventions Wave**

> **Rappel provisoire :** `docs/design/references/wave/` contient `0` capture à ce stade. La colonne Wave repose sur les conventions publiques d'usage courant au Sénégal et sera auditée sur vos captures mobiles avant l'Étape 3.

| Dimension | Ce que montrent Square POS et les conventions Wave | Où `pos.html` est en dessous |
| :--- | :--- | :--- |
| **Espace caisse immédiat** | `square/01` : zéro texte explicatif en tête ; la grille d'articles (avec recherche + icône scan intégrée + onglets catégories) et le panier occupent 100 % de la surface utile dès l'ouverture. | `pos.html` empile une barre de navigation globale, un H1 avec règles FEFO/RG-11, un badge bleu, un encadré de carte et une double recherche, ne laissant que 4 tuiles. |
| **Action d'encaissement** | `square/01` & `02` : le bouton primaire porte le montant exact (`Charge $244.19`), contraste maximal au moment de payer, total surdimensionné. | `pos.html` écrit `Valider l'encaissement (Ctrl+Entrée)` sans montant, sur un bouton de `46 px`, enfoui dans un onglet invisible sur mobile. |
| **Contrôle tactile & rapidité** | `square/05` : grandes touches `−  12  +` et pavé `>= 48 px`. **Wave** : un écran = une question, boutons larges au pouce, montants entiers limpides (`14 240 FCFA`). | `pos.html` ne possède aucun bouton `− / +` dans le panier, utilise des filtres `<span>` de `21 px`, et laisse le total hors d'atteinte sur `360 px`. |
| **Confirmation & reçu** | `square/06` & `07` + **Wave** : récapitulatif net avant paiement, confirmation sans ambiguïté immédiatement après encaissement, ticket structuré lisible. | `pos.html` s'arrête au bouton `Valider` : ni encaissement, ni monnaie rendue, ni écran de confirmation. |

---

## 4. Détection des 8 « signes de design générique »

| Signe de design générique à éliminer | Verdict | Preuve exacte dans le prototype | Plan d'élimination (Étapes 3–4) |
| :--- | :---: | :--- | :--- |
| **1. Rangée de cartes KPI identiques** (icône/badge + chiffre + libellé + `%` vert) sans vraie hiérarchie | **Présent** | [dashboard.html:120-164](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/dashboard.html#L120-L164) : 3 `.kpi-card` au même `.kpi-value` `26 px`, même structure libellé + pilule à droite + chiffre + sous-ligne (la bordure gauche de `3 px` ne change pas la lecture de niveau 1). | Explorer 2 architectures réellement différentes (Étape 3), dont une synthèse unifiée dominée par un chiffre ou un bloc d'action prioritaire. |
| **2. Tout est une carte avec ombre et grands arrondis ; même poids visuel** | **Massivement présent** | **7 cartes** `.card` (`radius 12px`, bordure + ombre) sur le dashboard, plus **3 sous-cartes** `.priority-item` dans la carte priorités, plus **2 grandes cartes** sur le POS contenant des **tuiles** et des **sous-cartes panier** `.priority-item`. | Remplacer les regroupements imbriqués par de la proximité et des filets `1 px`, réserver l'élévation à un seul niveau quand utile (ex. carte de connexion ou panneau panier). |
| **3. Dégradés décoratifs, blobs, glassmorphism, icônes en pastilles colorées, emojis** | **Partiellement présent** | `<linearGradient id="caFill">` sur le graphique CA ([dashboard.html:178-181](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/dashboard.html#L178-L181)) ; badge translucide `rgba(255,255,255,0.14)` sur `login.html:32` ; double cercle coloré pastel dans l'état vide ([dashboard.html:308-314](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/dashboard.html#L308-L314)) ; dégradé sec sur `.ribbon-casamance`. (Aucun emoji ni blob détecté.) | Supprimer `#caFill` et la pastille double cercle de l'état vide ; retirer `.ribbon-casamance` redondant ; bannir tout gradient sur les courbes et fonds. |
| **4. Badges et pastilles partout, couleur utilisée comme décoration, trop de teintes** | **Massivement présent** | **14 badges** en **6 couleurs** sur `dashboard.html` (`MD · Admin`, `↑ +4,2 %`, `18 ventes`, `18,4 %`, `Africa/Dakar`, `3 urgentes`, `Rupture`, `J-7`, `Réception` en warning puis `Réception` en success, `Temps réel`, `Vente`, `Stock bas`, cloche `3`) ; filtres catégories en badges non cliquables et stocks verts sur `pos.html`. | Supprimer toute pastille purement informative/décorative ; limiter la couleur aux statuts réels d'état ou de risque (`<= 4` par écran) et tester en niveaux de gris. |
| **5. Titres creux, textes fictifs, noms bidon, chiffres ronds irréalistes** | **Présent** | Noms génériques ou placeholders administratifs (`Tableau de bord · Ziguinchor`, `Synthèse opérationnelle`, `exemple.sn`), chiffres trop propres (`48 650 000`, `1 245 000`, `8 920 000`, `2 450 000`), jargon développeur (`FEFO`, `CUMP`, `EAN-13`, `RFC 7807 · 423`, `Wave sandbox`), alerte `Lot LOT-26-A` sans nom de produit. | Utiliser des données réalistes de quincaillerie à Ziguinchor (Boucotte, Santhiaba, Tilène, montants non ronds crédibles) et des titres portant l'information métier. |
| **6. Graphiques par défaut** (légende séparée ou absente, grille lourde, remplissage sans raison) | **Présent** | [dashboard.html:176-193](file:///home/mahou-dev/Documents/SunuStock/docs/design/prototype/dashboard.html#L176-L193) : zéro axe chiffré, zéro étiquette directe sur les deux séries, titre descriptif, dégradé `#caFill` et point terminal muet. | Titre-conclusion, 3 graduations discrètes à droite, étiquetage direct des deux séries en bout de tracé, annotation du point marquant, zéro remplissage. |
| **7. Tableaux aérés ne montrant que 3 à 6 lignes à l'écran** | **Présent** | `Derniers mouvements` (`dashboard.html:236-269`) n'affiche que **3 lignes** très espacées et confond mouvements et alertes de stock. | Passer à 7–8 lignes compactes et homogènes, en-tête fixe, ligne de total ou lien complet, actions au survol/clavier et vrai état vide filtré disponible. |
| **8. États vides et d'erreur génériques ; animations gratuites** | **Présent** | Encadré permanent artificiel *« Aperçu état verrouillé (RFC 7807 · 423) »* dans `login.html` ; carte permanente *« Aucun litige de paiement ouvert »* occupant 40 % de la rangée sur `dashboard.html` ; aucun état vide de recherche/panier sur `pos.html` ni vraie confirmation. | États d'erreur contextuels et actionnables (langage humain sans code RFC), état vide uniquement là où l'absence de données appelle une action utile (ex. panier vide, filtre sans résultat). |
