# Journal de revue visuelle & preuves (Étape 5 — 2 itérations)

- **Branche :** `feature/frontend-foundation`
- **Prototype évalué :** [login.html](./prototype/login.html), [dashboard.html](./prototype/dashboard.html), [pos.html](./prototype/pos.html), [tokens.css](./prototype/tokens.css), [prototype.css](./prototype/prototype.css)
- **Outillage utilisé :** Google Chrome headless (`360 × 800`, `768 × 1024`, `1440 × 900`, clair & sombre), `chrome-devtools-mcp` (DOM, focus clavier `Tab`, console), Pillow `PIL` (flou gaussien rayon `8 px` & niveaux de gris) et `scripts/check-design-tokens-contrast.py`.

---

## 1. Déroulement des 2 itérations (Critique → Correction → Nouvelle capture)

### Itération 1 — Premier passage complet (21 captures proto + 8 captures variantes + 18 rendus flou/gris)
Après application des principes `P1` à `P6` et des variantes `A` retenues, l'inspection visuelle réelle des captures et des relevés DOM a révélé **6 défauts précis** :

1. **Collision de texte sur le graphique (`dashboard-light-1440.png` & `dashboard-dark-1440.png`) :**
   - *Constat :* l'étiquette directe `Sem. passée · 1,12 M` (`x = 574, y = 88`) chevauchait directement la graduation `1,0 M` de l'axe Y à droite (`x = 654, y = 80`).
2. **Tableau `Derniers mouvements` repoussé sous la ligne de flottaison (`dashboard-light-1440.png`) :**
   - *Constat :* à `1440 × 900`, seul le bord supérieur arrondi du panneau tableau apparaissait à `y = 875`, aucune colonne ni ligne n'étant lisible sans défiler.
3. **Écrasement des tuiles POS à `768 px` (`pos-light-768.png`) :**
   - *Constat :* `.pos-catalog-grid` basculait en 2 colonnes dès `min-width: 500px`, réduisant chaque tuile à `~180 px` dans la colonne gauche (`~375 px`) sur tablette `768 px` : plusieurs montants (`24 850`, `5 275`, `3 400`, `4 150`) se cassaient sur **2 lignes**, et la pastille `Expire dans 5 j` était rognée contre la bordure droite.
4. **Placeholder de recherche coupé à `360 px` (`pos-light-360.png`) :**
   - *Constat :* `"Chercher un produit ou scanner un code-barres (F2)..."` était tronqué à `"scanner un code-"` sur mobile, avec une mention clavier `(F2)` sans objet sur téléphone.
5. **Alignement vertical mobile sur `login.html` (`login-light-360.png`) :**
   - *Constat :* le centrage vertical strict laissait un espace beige vide un peu haut entre le bandeau de marque et la carte sur `360 × 800`.
6. **Erreur console 404 `/favicon.ico` & avertissement accessibilité `<select>` sans `id`/`name` :**
   - *Constat :* relevé via `chrome-devtools-mcp` sur `dashboard.html` et `pos.html`.

### Itération 2 — Corrections appliquées, re-capture (22 captures proto) et re-vérification
1. **Graphique Stripe corrigé (`dashboard.html` + `dashboard-kpi-variant-b.html`) :** grille arrêtée à `x = 540`, graduations alignées à droite en `x = 756 text-anchor="end"`, étiquettes directes placées dans un couloir dégagé à `x = 536` (`Cette sem. · 1,28 M`, `Sem. préc. · 1,12 M`) laissant `> 70 px` de blanc sans aucune collision à `1440 px`, `768 px` et en mode sombre.
2. **Compacité verticale `1440 × 900` (`prototype.css` + SVG `viewBox="0 0 760 156"`) :** l'en-tête du tableau, les onglets `Tout | Ventes | Réceptions | Ajustements`, les intitulés de colonnes et la première ligne (`Ciment 32,5 R 50 kg`) sont désormais visibles au-dessus de `900 px` sur [dashboard-light-1440.png](./prototype/screenshots/dashboard-light-1440.png) et [dashboard-dark-1440.png](./prototype/screenshots/dashboard-dark-1440.png).
3. **Grille tablette POS `768 px` corrigée (`prototype.css`) :** `white-space: nowrap` sur `.ledger-amount` (montant indivisible), bascule à 2 colonnes uniquement à `>= 1024 px` (colonne gauche large), padding de catégorie ramené à `12 px` → sur [pos-light-768.png](./prototype/screenshots/pos-light-768.png) et [pos-dark-768.png](./prototype/screenshots/pos-dark-768.png), aucun prix ne casse sur deux lignes et aucune pastille n'est rognée.
4. **Placeholder POS raccourci :** `"Chercher un article ou code-barres..."` tient nettement sur `360 px` ([pos-light-360.png](./prototype/screenshots/pos-light-360.png)).
5. **`login-stage` mobile aligné vers le haut (`align-items: flex-start` sous `768 px`)** et ajout d'une icône SVG inline `<link rel="icon">` + `id="warehouse-select" name="warehouse"` sur les sélecteurs de dépôt (`0` erreur 404 dans Chrome).
6. **Ajout de la capture [pos-cart-light-360.png](./prototype/screenshots/pos-cart-light-360.png)** (`?demo=cart`) pour inspecter visuellement les compteurs `− / +` et le ticket sur smartphone `360 px`.

---

## 2. Résultats des 6 contrôles obligatoires (sur l'Itération 2)

### Test 1 — Plissement des yeux (`GaussianBlur(radius=8)`)
- **Preuves inspectées :** `dashboard-light-1440-blur8.png`, `dashboard-light-360-blur8.png`, `pos-light-1440-blur8.png`, `login-light-1440-blur8.png` (générées dans le dossier `scratch/da-tests/`).
- **Constat observé :**
  - *Tableau de bord :* même flouté à 8 px, trois zones hiérarchisées se lisent dans l'ordre : le chiffre épais `1 284 750` à gauche, le bouton ocre `Ouvrir la caisse` en haut à droite, la colonne des 3 actions à droite et la ligne montante de la courbe + pic ocre en dessous.
  - *Caisse :* le bloc droit se résume au gros nombre `14 311` et à la barre ocre d'encaissement, tandis que les tuiles ajoutées ressortent par leurs pastilles sombres à droite.
  - *Connexion :* le panneau mangrove gauche et la carte blanche centrée forment deux masses nettes sans bruit parasite.

### Test 2 — Niveaux de gris (`convert("L")`)
- **Preuves inspectées :** `dashboard-light-1440-gray.png`, `dashboard-dark-1440-gray.png`, `pos-light-1440-gray.png`.
- **Constat observé :**
  - Sur la courbe, la différence d'épaisseur (`2,75 px` plein vs `1,75 px` pointillé `5 4`) reste immédiatement distinguable sans aucune couleur.
  - Dans `À traiter maintenant`, les boutons et badges d'état restent lisibles par contraste de luminance et bordure.
  - En mode sombre (`dashboard-dark-1440-gray.png`), la hiérarchie entre surfaces (`#0D1513` vs `#131E1B`) et textes clairs tient intégralement.

### Test 3 — Test des 3 secondes (sans scroller)
- **`login.html` :** l'œil capte immédiatement *« Connexion — Email — Mot de passe — Se connecter »* sans être détourné par un faux bandeau d'erreur.
- **`dashboard.html` :** en 3 secondes : *« 1 284 750 FCFA aujourd'hui (+14,2 %), 3 urgences stock à traiter dont une rupture Ciment et Colle expirant dans 5 j, tendance en hausse cette semaine »*.
- **`pos.html` :** *« Articles quincaillerie avec prix en FCFA à gauche, Ciment ×2 et Fer ×1 déjà au ticket à droite, bouton ocre Encaisser 14 311 FCFA »*.

### Test 4 — Usage au pouce sur `360 × 800 px` (relevés Chrome réels `getBoundingClientRect()`)
- **`pos.html` (`360 × 800`) :**
  - Barre collante `.pos-mobile-dock` mesurée à **`top: 673 px`, `bottom: 738 px` (`hauteur: 65 px`)**, strictement dans le tiers inférieur naturel du pouce (`y >= 520 px`) au-dessus de la barre d'onglets (`738–800 px`).
  - Bouton `Encaisser →` du dock : **`128 × 48 px`** (`>= 48 px`).
  - Onglets `Articles / Ticket` et filtres catégories : **`48 px`** de haut.
  - Compteurs `−` / `+` dans le ticket : **`48 × 48 px`** mesurés.
  - Boutons `Espèces / Wave / Orange Money / Carte` dans la feuille d'encaissement : **`54 px`** de haut, tous sur 1 ligne sans retour disgracieux.
  - CTA `Confirmer 14 311 FCFA` et `Nouvelle vente` : **`56 px`** de haut.
- **`dashboard.html` (`360 × 800`) :**
  - Topbar alignée au pixel : sélecteur de dépôt **`44 px`**, cloche **`44 px`** (`deltaY = 0 px`).
  - `Ventes du jour` (`bottom: 353 px`) + les 3 urgences `À traiter maintenant` (`353 → 704 px`) entièrement visibles au-dessus du dock mobile (`738 px`).
- **`login.html` (`360 × 800`) :**
  - Bouton thème **`110 × 44 px`**, champs **`44 px`**, bouton œil **`44 × 44 px`**, CTA **`48 px`** (`bottom: 565 px`).

### Test 5 — Contrastes WCAG, focus clavier, zéro overflow & zéro `style=`
- **`scripts/check-design-tokens-contrast.py` :** **`48/48 paires conformes`** (clair + sombre ; bouton primaire sombre mangrove `#14635B` + blanc à **`7,08:1`**).
- **Débordement horizontal (`scrollWidth <= innerWidth`) :** **`overflow: false`** mesuré dans Chrome sur **tous** les écrans et résolutions :
  - `360 × 800` : `login 360/360`, `dashboard 360/360`, `pos 360/360`.
  - `768 × 1024` : `login 768/768`, `dashboard 753/768`, `pos 753/768`.
  - `1440 × 900` : `login 1440/1440`, `dashboard 1425/1440`, `pos 1440/1440`.
- **Focus clavier (`Tab` vérifié dans Chrome) :** `:focus-visible` actif avec anneau visible `1.6px solid rgb(19, 78, 74)` (`--focus-ring`) sur les liens, boutons, onglets et cases à cocher.
- **Styles inline :** `grep -n 'style='` = **`0` occurrence** sur tous les fichiers HTML du prototype et des variantes.

### Test 6 — Comparaison côte à côte avec les références (sans copie)
- **`dashboard.html` vs Stripe (`01, 02, 04, 05, 06`) & Polaris (`01, 02, 03, 06, 08`) :** atteint la sobriété numérique de Stripe (chiffre dominant, courbe comparée sans dégradé à axe droit, onglets soulignés) et la structure tabulaire Polaris (en-têtes en casse phrase, alignement à droite, sélection multiple, métriques à filets `1 px`) tout en gardant l'identité mangrove/latérite et le vocabulaire français terrain.
- **`pos.html` vs Square POS (`01, 02, 05, 06`) & Wave (`01, 02, 03, 04`) :** retrouve l'immédiateté caisse 2 colonnes dès la tablette `768 px`, la séparation panier/encaissement à fort contraste de Square, et l'épure/pouce/liste sans bordure de Wave tout en appliquant `RG-01` (`14 311 FCFA` à espace insécable plutôt que point).

---

## 3. Liste Avant / Après

| Élément modifié | Avant (prototype initial) | Après (Itération 2) | Gain concret |
| :--- | :--- | :--- | :--- |
| **Login — bruit technique & défauts** | Bandeau permanent `RFC 7807 · 423`, jauge `.pwd-meter`, `Liens prototype`, `API opérationnelle`, `Africa/Dakar (UTC+0)`, `autocomplete="username"`, bouton œil `32 px`, 18 `style="..."` inline | Carte épurée (erreur masquée tant que non déclenchée), 0 jauge, 0 lien prototype, `autocomplete="email"`, œil `44 × 44 px` fonctionnel, bouton thème hors carte avec icône d'état dynamique, mode sombre mangrove `#14635B` | Lecture immédiate en 3 s, zéro contradiction fonctionnelle, conformité tactile & CSS strict |
| **Login — promesse métier** | Jargon `FEFO`, `EAN-13`, `sans doublon`, `CUMP`, `piste d'audit` | 3 bénéfices en français simple de commerçant (encaissement rapide, prévention rupture/péremption, suivi dépôts/Wave) | Compréhensible sans formation technique |
| **Dashboard — KPI & ordre mobile** | 3 cartes quasi égales (`26 px`) avec CUMP en tête ; 0 alerte visible sur `360 px` ; 7 cartes et sous-boîtes `.priority-item` | Surface unique à filets `1 px` : CA du jour `1 284 750 FCFA` (`38 px`), 2 sous-métriques compactes (`22 px`), 3 urgences actionnables en rail direct remontées avant CUMP sur `360 px` | Hiérarchie claire à 3 s et urgences visibles sans défiler sur téléphone |
| **Dashboard — couleurs & badges** | **14 badges** en 6 teintes (dont `Réception` ambre puis vert et `18,4 %` en alerte) | **2 badges rouges** sur les urgences réelles + neutre ailleurs ; bouton primaire caisse en ocre latérite | La couleur retrouve sa valeur de signal d'alerte |
| **Dashboard — graphique** | Sans axe Y, sans étiquettes, dégradé `#caFill`, titre descriptif | Titre-conclusion (`+14 % · pic 1 412 800`), axe Y à droite sans chevauchement, étiquetage direct, pointillés neutres comparatifs, zéro dégradé | Courbe lisible seule, même en niveaux de gris |
| **Dashboard — tableau & bloc vide** | 3 lignes hétérogènes (`Stock bas` mêlé aux ventes) face à une carte géante `Aucun litige Wave sandbox` | Tableau pleine largeur homogène (calibré ensuite à **5 derniers mouvements + `Voir tout →`** en Itération 3 selon l'API réelle), en-têtes casse phrase, onglets soulignés, état vide filtré réel | Densité utile + alignement strict sur `GET /api/v1/stock/movements` |
| **Dashboard — topbar responsive** | `Rechercher produit, SK` coupé à `768 px` ; sélecteur `36 px` vs `44 px` à `360 px` | Label court `Rechercher...` sous `1024 px` ; tous les contrôles alignés à `44 px` (`deltaY = 0`) sur mobile | Fin des coupures et décalages visuels |
| **POS — ergonomie & mobile** | Double recherche, 4 tuiles sans contrôle `− / +` dans le panier, cibles `< 48 px`, vide à `768 px`, total caché sur `360 px`, aucun rendu de monnaie ni confirmation | Grille 2 colonnes dès `768 px` (1 col tuiles larges à `768 px`), 8 articles avec `× N`, steppers `48 × 48 px`, dock bas au pouce `y = 673–738`, feuille d'encaissement (`54 px` modes + billets rapides + monnaie) et confirmation Wave | Caisse réellement exploitable à une main et sans erreur |

---

## 4. Auto-critique honnête (ce qui reste faible avant les lots B et C)

1. **Redondance du dock bas sur `pos-cart-light-360.png` *(corrigé en Itération 3)* :** `.pos-mobile-dock` reste désormais masqué sur `< 768 px` lorsque l'onglet `Ticket` est actif (`cart-tab-active`), ne laissant qu'un seul CTA `Encaisser 14 311 FCFA`.
2. **Bandeau de catégories sur `pos-light-360.png` *(corrigé en Itération 3)* :** `.cat-strip-wrap::after` ajoute un fondu progressif sur le bord droit (`linear-gradient(to right, transparent, var(--bg-canvas) 88%)`) pour signaler le défilement horizontal.
3. **Visibilité du tableau à `1440 × 900` (`dashboard-light-1440.png`) :** en réduisant à 5 derniers mouvements et en retirant recherche texte/cases non supportées par l'API, l'en-tête, les onglets `Tout (5)`, les colonnes et les 2 premières lignes tiennent au-dessus de `900 px` ; le tableau complet vivra sur la page dédiée `/mouvements`.
4. **Écran de confirmation Wave extrapolé *(captures promotionnelles)* :** les 6 captures de `docs/design/references/wave/` sont promotionnelles (stores & `wave.com`). L'écran [pos-confirm-light-360.png](./prototype/screenshots/pos-confirm-light-360.png) sera révisé dès l'ajout des captures réelles de l'application mobile par l'utilisateur.
5. **États dynamiques non maquetés en HTML statique :** le bandeau hors-ligne (`PWA`), les squelettes de chargement tableau et l'autocomplete clavier `Ctrl+K` restent à implémenter dans `frontend/ui` et `frontend/app` (lots B et C) conformément à la [review-checklist.md](./review-checklist.md).

---

## 5. Itération 3 — Retours utilisateur (alignement API, hygiène démo & Variante C)

1. **Couverture API stricte ([api-coverage.md](./api-coverage.md) + `dashboard.html`) :** retrait des fonctions absentes de `docs/openapi.yaml` sur l'accueil (`#mov-search`, cases à cocher / `.bulk-bar`, menu `•••`, recherche texte de bons dans `Ctrl+K`, sous-libellé `142 articles`, pied paiements Wave fournisseurs). Tableau des mouvements ramené à **`5` lignes** avec lien **`Voir tout →`** et onglets alignés sur `movement_type`.
2. **Hygiène démo (zéro marque commerciale réelle) :** remplacement dans tout `docs/design/` des noms commerciaux par des libellés génériques (`Ciment 32,5 R 50 kg`, `Colle PVC 500 ml`, `Bon BC-2026-0042 · Cimenterie Sud`).
3. **Correctifs mobiles caisse (`pos.html` + `prototype.css`) :** masquage confirmé de `#mobile-dock` (`display: none`) sous l'onglet `Ticket` sur [pos-cart-light-360.png](./prototype/screenshots/pos-cart-light-360.png) et fondu droit du bandeau catégories sur [pos-light-360.png](./prototype/screenshots/pos-light-360.png).
4. **Contestation Variante A vs Variante C :** ajout de [dashboard-kpi-variant-c.html](./alternatives/dashboard-kpi-variant-c.html) (`Urgences en héros`), captures `360` & `1440 px`, et comparatif d'une page [dashboard-variant-c-vs-a.md](./alternatives/dashboard-variant-c-vs-a.md) soumis à arbitrage.
5. **Re-vérification technique post-retours :** `48/48` contrastes WCAG AA, `0` occurrence de `style=`, `0` marque réelle dans `docs/design/`, `0` débordement horizontal et `0` erreur console mesurés dans Chrome headless sur les pages mises à jour (`360 × 800` et `1440 × 900`).

---

## 6. Revue composant par composant — Lot B1 (`sunustock-ui`)

- **Captures vérifiées (après amendements B1) :**
  - Clair : [ui-base-light-360.png](./screenshots/lot-b-base/ui-base-light-360.png), [ui-base-light-768.png](./screenshots/lot-b-base/ui-base-light-768.png), [ui-base-light-1440.png](./screenshots/lot-b-base/ui-base-light-1440.png)
  - Sombre : [ui-base-dark-360.png](./screenshots/lot-b-base/ui-base-dark-360.png), [ui-base-dark-768.png](./screenshots/lot-b-base/ui-base-dark-768.png), [ui-base-dark-1440.png](./screenshots/lot-b-base/ui-base-dark-1440.png)
- **Contrôles automatisés associés (`frontend/e2e/verify-b1-a11y.mjs` & `frontend/app/tests/wasm_browser.rs`) :** `48/48` contrastes WCAG AA, `0` attribut `style=`, `0` débordement horizontal à `360`/`768`/`1440` et au zoom `200 %` (`720×450`, `640×400`), `:focus-visible >= 2 px`, `prefers-reduced-motion: reduce`, `forced-colors: active` (`border` + `outline`), `0` erreur console et `0` violation CSP.

| Composant / Famille | Évaluation (8 critères de la checklist) | 8 signes génériques absents | Preuve / Capture & notes |
| :--- | :--- | :--- | :--- |
| **`MoneyDisplay` & formatage `RG-01`** (`shared::money` + `ui/money.rs`) | Hiérarchie franche (`hero` vs `ui-currency-unit` atténuée), `tabular-nums`, zéro flottant (`i128`), séparateur fine `\u{202F}`, `Option<i64>` (`None` masque les coûts Vendeur). | Aucun chiffre rond bidon, aucune pastille décorative. | Section 1 de [ui-base-light-1440.png](./screenshots/lot-b-base/ui-base-light-1440.png) & [ui-base-dark-1440.png](./screenshots/lot-b-base/ui-base-dark-1440.png). |
| **`Button` / `IconButton`** (`ui/button.rs`) | Variantes `Primary`/`Secondary`/`Accent`/`Ghost`/`Danger` contrastées, cible `>= 44 px` sur mobile (`< 768 px`), largeur figée en `loading` (`delta < 0.5 px`), `aria-busy` & `aria-pressed` & `aria-label`. | Pas de dégradé ni d'ombre lourde. | Section 2 de [ui-base-light-360.png](./screenshots/lot-b-base/ui-base-light-360.png) & [ui-base-light-1440.png](./screenshots/lot-b-base/ui-base-light-1440.png). |
| **`Badge` / `StatusPill`** (`ui/badge.rs`) | Couleurs sémantiques strictes (`Success`, `Warning`, `Danger`, `Info`), texte explicite garanti (fallback `fallback_tone_label` si vide), point décoratif en `aria-hidden="true"`. | Jamais la couleur seule ; pas de pastille « Temps réel ». | Section 2 de [ui-base-light-1440.png](./screenshots/lot-b-base/ui-base-light-1440.png) & [ui-base-dark-1440.png](./screenshots/lot-b-base/ui-base-dark-1440.png). |
| **`TextField` / `NumberField` / `SearchField` / `Textarea`** (`ui/form.rs`) | `<label for>` + `aria-describedby` vers erreur RFC 7807 (`role="alert"`) et aide, `NumberField` aligné à droite (`tabular-nums`) avec suffixe `FCFA`, `>= 44 px`. | Libellés casse phrase sans jargon technique. | Section 3 de [ui-base-light-360.png](./screenshots/lot-b-base/ui-base-light-360.png) & [ui-base-light-1440.png](./screenshots/lot-b-base/ui-base-light-1440.png). |
| **`PasswordField`** (`ui/form.rs`) | `PasswordPurpose::SignIn` (connexion : aucune jauge) vs `PasswordPurpose::NewPassword` (jauge **indicative** explicite en texte + 4 barres), bascule œil `44×44 px` (`aria-pressed`). | Pas de fausse promesse de validation finale côté client. | Section 3 de [ui-base-light-1440.png](./screenshots/lot-b-base/ui-base-light-1440.png) & [ui-base-dark-360.png](./screenshots/lot-b-base/ui-base-dark-360.png). |
| **`Select`** (`ui/form.rs`) | `<select>` natif stylé accessible mobile/lecteur d'écran, hauteur `>= 44 px`, `aria-invalid` et `aria-describedby` liés, bordure conservée en `forced-colors`. | Pas de menu custom fragile hors standard. | Section 3 de [ui-base-light-768.png](./screenshots/lot-b-base/ui-base-light-768.png). |
| **`Switch` / `Checkbox` / `RadioGroup`** (`ui/controls.rs`) | `Switch` (`role="switch"`, `aria-checked`, `Space`/`Enter`), `Checkbox` (`<label for>`, `aria-describedby`), `RadioGroup` (`<fieldset>`, `role="radiogroup"`, `aria-labelledby`, variante tactile `>= 52 px` sur comptoir). | Aucune boîte imbriquée superflue. | Section 4 de [ui-base-light-360.png](./screenshots/lot-b-base/ui-base-light-360.png) & [ui-base-dark-1440.png](./screenshots/lot-b-base/ui-base-dark-1440.png). |
| **`Tabs` / `TabPanel`** (`ui/tabs.rs`) | Variantes `Underline` et `Segmented`, `aria-selected`, `aria-controls` ↔ `role="tabpanel"` (`aria-labelledby`), focus itinérant `←`/`→`/`Home`/`End` sautant les onglets désactivés, `>= 44 px` mobile. | Pas d'onglet purement décoratif ; compteur sobre en `tabular-nums`. | Section 4 de [ui-base-light-1440.png](./screenshots/lot-b-base/ui-base-light-1440.png) & [ui-base-light-360.png](./screenshots/lot-b-base/ui-base-light-360.png). |
| **`SurfacePanel` / `Divider` / `Skeleton` / `UrgencyEmptyLine`** (`ui/surface.rs`) | Filets `1 px`, élévation unique maîtrisée, `Skeleton` en `role="status"` + `.ui-sr-only` immobile sous `prefers-reduced-motion`, ligne calme « Rien à traiter ». | Aucune rangée KPI symétrique ni carte dans une carte. | Sections 1–5 de [ui-base-light-1440.png](./screenshots/lot-b-base/ui-base-light-1440.png) & [ui-base-dark-768.png](./screenshots/lot-b-base/ui-base-dark-768.png). |
| **`AlertBanner` / `OfflineBanner` / `EmptyState`** (`ui/feedback.rs`) | `role="alert"` (erreurs) vs `role="status"` (`OfflineBanner` `aria-live="polite"`), illustrations SVG bicolores mangrove/latérite (`aria-hidden="true"`), action contextuelle claire. | Zéro emoji en guise d'icône ; aucun halo/gradient. | Section 5 de [ui-base-light-1440.png](./screenshots/lot-b-base/ui-base-light-1440.png) & [ui-base-dark-360.png](./screenshots/lot-b-base/ui-base-dark-360.png). |
| **`Icon` & `SkipLink`** (`ui/icons.rs`, `ui/a11y.rs`) | Jeu de 24 icônes SVG trait uniforme `1.75 px`, `SkipLink` « Aller au contenu » focalisable vers `#main-content`. | Zéro mélange de jeux d'icônes ni emoji. | Vérifié par `verify-b1-a11y.mjs` et visible sur toutes les captures Lot B1. |

---

## 7. Revue composant par composant — Lot B2a (`Dialog`, `ConfirmDialog`, `Drawer`, `Toast`, `Tooltip`)

- **Captures vérifiées :**
  - Clair : [b2a-light-360.png](./screenshots/lot-b2a/b2a-light-360.png), [b2a-light-768.png](./screenshots/lot-b2a/b2a-light-768.png), [b2a-light-1440.png](./screenshots/lot-b2a/b2a-light-1440.png)
  - Sombre : [b2a-dark-360.png](./screenshots/lot-b2a/b2a-dark-360.png), [b2a-dark-768.png](./screenshots/lot-b2a/b2a-dark-768.png), [b2a-dark-1440.png](./screenshots/lot-b2a/b2a-dark-1440.png)
- **Contrôles automatisés associés (`frontend/e2e/verify-b2a.mjs` & `frontend/app/tests/wasm_browser.rs`) :** `role="dialog"` + `aria-modal="true"` + `aria-labelledby`, `[data-app-shell-root]` passé à `inert` à l'ouverture et restauré à la fermeture, piège à focus `Tab`/`Shift+Tab`, fermeture `Escape` sur l'overlay au sommet uniquement, restitution exacte du focus au déclencheur, régions `aria-live="polite"` et `aria-live="assertive"`, toast `Danger` persistant (`> 2,6 s` vérifié), action `Annuler`, `Tooltip` `aria-describedby` + `Escape`, `forced-colors: active`, zoom `200 %` sans overflow, `0` erreur console/panique et `0` violation CSP.

| Composant | Évaluation (8 critères de la checklist) | 8 signes génériques absents | Preuve / Capture & notes |
| :--- | :--- | :--- | :--- |
| **`Dialog` & `ConfirmDialog`** (`ui/overlay.rs`) | Hiérarchie claire (titre + description + corps + boutons alignés à droite), voile mangrove discret sans flou ni glassmorphism, bordure unique `1 px` et `--shadow-lg`, `submitting` désactive fermeture accidentelle et garde largeur bouton. | Pas de cartes imbriquées, pas d'animation gratuite ni de halo. | [b2a-light-1440.png](./screenshots/lot-b2a/b2a-light-1440.png), [b2a-light-768.png](./screenshots/lot-b2a/b2a-light-768.png), [b2a-dark-1440.png](./screenshots/lot-b2a/b2a-dark-1440.png). |
| **`Drawer`** (`ui/overlay.rs`) | Latéral droit (`420 px`) dès `>= 640 px`, bascule feuille basse pleine largeur sur `360 px` avec arrondi haut `--radius-xl`, boutons `>= 44 px` en zone basse du pouce, zéro overflow horizontal. | Aucun titre creux ; alertes internes sans pastille décorative. | [b2a-light-360.png](./screenshots/lot-b2a/b2a-light-360.png) & [b2a-dark-360.png](./screenshots/lot-b2a/b2a-dark-360.png). |
| **`ToastProvider` / `Toast`** (`ui/toast.rs`) | Haut centré sur mobile (`< 768 px`), bas-droite sur bureau (`>= 768 px`), distinction claire `polite` (`status`) vs `assertive` (`alert`), `Tone::Danger` jamais auto-fermé, bouton « Annuler » + fermer `×`, pile bornée à `4` préservant les erreurs. | Jamais la couleur seule (icône + bordure gauche + titre + action). | [b2a-light-1440.png](./screenshots/lot-b2a/b2a-light-1440.png) & [b2a-light-360.png](./screenshots/lot-b2a/b2a-light-360.png). |
| **`Tooltip`** (`ui/tooltip.rs`) | Texte bref non interactif uniquement, ouverture survol + `focusin`, `Escape` ferme sans perdre le focus, masqué par `display: none` au repos (aucun débordement sur `360 px`), bordure `CanvasText` en `forced-colors`. | Aucun contenu critique caché dans une infobulle tactile. | Vérifié par `wasm_browser.rs` et `verify-b2a.mjs`. |

---

## 8. Revue composant par composant — Lot B2b (`KpiCard`, `LineAreaChart`, `DataTable`)

- **Captures vérifiées :**
  - Clair : [b2b-light-360.png](./screenshots/lot-b2b/b2b-light-360.png), [b2b-light-768.png](./screenshots/lot-b2b/b2b-light-768.png), [b2b-light-1440.png](./screenshots/lot-b2b/b2b-light-1440.png)
  - Sombre : [b2b-dark-360.png](./screenshots/lot-b2b/b2b-dark-360.png), [b2b-dark-768.png](./screenshots/lot-b2b/b2b-dark-768.png), [b2b-dark-1440.png](./screenshots/lot-b2b/b2b-dark-1440.png)
- **Contrôles automatisés associés (`frontend/e2e/verify-b2b.mjs`, `frontend/app/tests/wasm_browser.rs`, `frontend/ui` tests hôte) :** `KpiCard` `Hero` avec filet latérite et `Money(None)` ne rendant jamais `0 FCFA`, `LineAreaChart` SVG pur avec `0` `<linearGradient>`, séparation verticale anti-collision et zéro chevauchement avec l'axe Y sur `768`/`1440 px`, focus clavier point + `Escape`, tableau HTML alternatif `.ui-sr-only`, `DataTable` ne triant jamais localement au clic (`on_sort` seul, ordre DOM inchangé), pagination par curseur, transformation CSS en cartes sous `768 px` à `360 px`, états `Loading`/`Empty`/`Error` (`Réessayer`), `forced-colors: active`, zoom `200 %`, `0` erreur console et `0` violation CSP.
- **Test visuel flou `8 px` & niveaux de gris :** la hiérarchie Variante A reste lisible au premier coup d'œil sous flou `8 px` (bloc dominant « Ventes du jour » en haut à gauche suivi du tracé linéaire et du tableau plein cadre) ; en niveaux de gris, la courbe primaire trait plein (`2.75 px`), la courbe de comparaison pointillée (`5 4`) et les flèches `↑`/`↓`/`→` conservent toute l'information sans perte.

| Composant | Évaluation (8 critères de la checklist) | 8 signes génériques absents | Preuve / Capture & notes |
| :--- | :--- | :--- | :--- |
| **`KpiCard`** (`ui/kpi.rs`) | Hiérarchie Variante A (`Hero` 38 px + filet latérite `24×3 px`, vs `Standard` 22 px séparés par un filet `1 px` devenant horizontal sous `900 px`), chiffres tabulaires `RG-01` sans flottant, `Money(None)` masqué sans afficher `0 FCFA`, delta vectoriel + signe + comparaison. | Aucune grille symétrique de 4 cartes identiques avec icônes en pastilles colorées ; couleur jamais seule. | [b2b-light-1440.png](./screenshots/lot-b2b/b2b-light-1440.png) & [b2b-light-360.png](./screenshots/lot-b2b/b2b-light-360.png). |
| **`LineAreaChart`** (`ui/chart.rs`) | SVG pur sans dépendance JS, valeurs exactes en centimes (`i64`), titre factuel + lecture interactive `aria-live="polite"`, étiquettes directes sans chevauchement sur `>= 640 px`, légende compacte et graduation lisible sur `360 px`, tableau `.ui-sr-only` complet et points focalisables au clavier. | Zéro `<linearGradient>`, zéro légende flottante sur bureau, zéro texte minuscule illisible, zéro courbe lissée trompeuse. | [b2b-light-1440.png](./screenshots/lot-b2b/b2b-light-1440.png), [b2b-dark-768.png](./screenshots/lot-b2b/b2b-dark-768.png), [b2b-light-360.png](./screenshots/lot-b2b/b2b-light-360.png). |
| **`DataTable`** (`ui/table.rs`) | Table sémantique (`<table>`, `<caption class="ui-sr-only">`, `<th scope="col">`, `aria-sort`), tri et pagination par curseur pilotés à 100 % par l'API, colonnes argent alignées à droite via `MoneyDisplay`, transformation CSS en cartes `data-label` sous `768 px` sans duplication DOM ni débordement horizontal, états explicites `Loading` / `Empty` / `Error`. | Pas de tableau trop aéré limité à 6 lignes factices, pas de tri client trompeur sur données paginées, pas d'en-têtes `ALL CAPS`. | [b2b-dark-1440.png](./screenshots/lot-b2b/b2b-dark-1440.png), [b2b-light-768.png](./screenshots/lot-b2b/b2b-light-768.png), [b2b-light-360.png](./screenshots/lot-b2b/b2b-light-360.png). |

---

## 9. Revue composant par composant — Lot B2c (`AppShell`, `routes.rs`, hook purge P17)

- **Captures vérifiées :**
  - Clair : [b2c-light-360.png](./screenshots/lot-b2c/b2c-light-360.png), [b2c-light-768.png](./screenshots/lot-b2c/b2c-light-768.png), [b2c-light-1440.png](./screenshots/lot-b2c/b2c-light-1440.png)
  - Sombre : [b2c-dark-360.png](./screenshots/lot-b2c/b2c-dark-360.png), [b2c-dark-768.png](./screenshots/lot-b2c/b2c-dark-768.png), [b2c-dark-1440.png](./screenshots/lot-b2c/b2c-dark-1440.png)
- **Contrôles automatisés associés (`frontend/e2e/verify-b2c.mjs`, `frontend/app/tests/wasm_browser.rs`, `frontend/app/src/routes.rs`) :** `Sidebar` Mangrove (`>= 1024 px`) repliable, tiroir de navigation tablette (`768 px`) appliquant `inert` sur `[data-app-shell-root]`, barre basse mobile (`< 768 px`) bornée à `4` entrées primaires sans troncature (`Accueil · Caisse · Stock · Alertes · Plus`, cibles `>= 44 px`), masquage par `MobileDockContext`, filtrage strict RBAC (`Admin` = 8, `StockManager` = 7 sans `/admin`, `Seller` = 5 sans coûts/BC/exports/admin, zéro entrée globale Paiements Wave), bandeau fail-closed `RG-23` sur `0` dépôt actif, `OfflineBanner` réactif aux événements `window.online`/`window.offline`, déclenchement effectif de `LogoutCleanupFn` à la déconnexion / perte de session, ordre mobile `StockManager` mettant « À traiter maintenant » avant « Ventes du jour », `forced-colors: active`, zoom `200 %`, `0` overflow horizontal, `0` erreur console et `0` violation CSP.
- **Test visuel flou `8 px` & niveaux de gris :** la silhouette en deux masses (barre latérale Mangrove ancrée à gauche + contenu clair/sombre aéré) structure immédiatement le poste de travail ; en niveaux de gris, l'item actif garde sa démarcation géométrique (`3 px` latéral + gras) et le compteur d'alertes reste lisible sans dépendre de la couleur.

| Élément | Évaluation (8 critères de la checklist) | 8 signes génériques absents | Preuve / Capture & notes |
| :--- | :--- | :--- | :--- |
| **`AppShell`** (`ui/shell.rs`) | Landmark complets (`SkipLink`, `aside` Navigation principale, `header`, `main#main-content`, `nav` Navigation secondaire), zéro marque dupliquée sur bureau, menu utilisateur `Escape`, `Drawer` mobile/tablette sans conflit `inert`, zéro débordement sur `360`/`768`/`1440 px` et zoom `200 %`. | Aucun halo/dégradé décoratif ; aucune `CommandPalette` hors périmètre ; cibles tactiles `>= 44 px`. | [b2c-light-1440.png](./screenshots/lot-b2c/b2c-light-1440.png), [b2c-light-768.png](./screenshots/lot-b2c/b2c-light-768.png), [b2c-light-360.png](./screenshots/lot-b2c/b2c-light-360.png), [b2c-dark-360.png](./screenshots/lot-b2c/b2c-dark-360.png). |
| **Routage RBAC & dépôts** (`app/routes.rs`, `app/layouts/mod.rs`) | Filtrage aligné 1:1 sur `api-coverage.md` (`8/7/5` routes), libellés courts mobiles dédiés, `StockManager` fail-closed `RG-23`, priorité urgences mobile par CSS pur (`Arbitrage 2`), connectivité branchée sur `navigator.onLine`. | Aucune entrée fictive ou écran non supporté par l'API. | Vérifié par `routes::tests`, `wasm_browser.rs` et `verify-b2c.mjs`. |
| **Hook purge P17** (`app/session/coordinator.rs`) | `LogoutCleanupFn` centralisé dans `clear_local_session` : couvre déconnexion locale, diffusion `BroadcastChannel` `LoggedOut` et perte `401` définitive, prêt pour le branchement IndexedDB P17. | Aucune fuite de session en `localStorage`/`sessionStorage` (`ALLOWED_STORAGE_KEYS` préservée). | Vérifié par `coordinator::tests` et `verify-b2c.mjs` (`b2c-cleanup-count`). |

---

## 10. Revue écran par écran — Lot C (`LoginPage`, `ChangePasswordDialog`, `AppShell` connecté, pages `403`/`404`/`500`)

- **Captures vérifiées :**
  - Connexion clair : [login-light-360.png](./screenshots/lot-c/login-light-360.png), [login-light-768.png](./screenshots/lot-c/login-light-768.png), [login-light-1440.png](./screenshots/lot-c/login-light-1440.png)
  - Connexion sombre : [login-dark-360.png](./screenshots/lot-c/login-dark-360.png), [login-dark-768.png](./screenshots/lot-c/login-dark-768.png), [login-dark-1440.png](./screenshots/lot-c/login-dark-1440.png)
  - Coquille `AppShell` clair : [shell-light-360.png](./screenshots/lot-c/shell-light-360.png), [shell-light-768.png](./screenshots/lot-c/shell-light-768.png), [shell-light-1440.png](./screenshots/lot-c/shell-light-1440.png)
  - Coquille `AppShell` sombre : [shell-dark-360.png](./screenshots/lot-c/shell-dark-360.png), [shell-dark-768.png](./screenshots/lot-c/shell-dark-768.png), [shell-dark-1440.png](./screenshots/lot-c/shell-dark-1440.png)
  - Pages d'erreur dédiées : [error-403-light-1440.png](./screenshots/lot-c/error-403-light-1440.png), [error-404-dark-1440.png](./screenshots/lot-c/error-404-dark-1440.png)
- **Contrôles automatisés associés (`frontend/e2e/verify-lot-c.mjs`, `frontend/e2e/run-lot-a-e2e.mjs`, `frontend/app/tests/wasm_browser.rs`, `router::tests`) :** aucune jauge de mot de passe sur `/login`, message d'erreur RFC 7807 sur identifiants invalides (`401`) et explication dédiée sur verrouillage (`423`), session `AppShell` branchée sur PostgreSQL (`GET /api/v1/warehouses`), `ChangePasswordDialog` avec jauge indicative (`PasswordPurpose::NewPassword`) + mention `indicatif` + fermeture `Escape`, `/design-system` absent en build prod (`404` applicative, `check-prod-no-design-system.py`), `/route-inconnue` → `404`, `/403` et Vendeur sur `/admin` & `/reports` → `403`, `/error` → `500` avec `Réessayer` + `Retour à l'accueil`, `zoom 200 %`, `forced-colors: active`, `0` violation CSP et `0` erreur console inattendue.
- **Corrections effectuées après vérification E2E / inspection visuelle :**
  1. **Débordement horizontal tablette `768 px` (`ui.css`) :** à `768 px`, le bouton menu tablette + la marque compacte + le libellé de recherche et le sélecteur d'entrepôt provoquaient un dépassement (`scrollWidth=785 > 768`). Masquage du texte `.ui-topbar-search-text` sous `1023 px` et bornage de `.ui-topbar-select` à `150 px` → débordement nul sur `360`/`768`/`1440 px`.
  2. **Libellé brut de filtre (`pages/workspace.rs`) :** remplacement de `"Sélection : all"` repéré sur `shell-light-1440.png` par `"Sélection : Tous les dépôts"` (ou nom du dépôt sélectionné).

| Écran | Évaluation (8 critères de la checklist) | 8 signes génériques absents | Preuve / Capture & notes |
| :--- | :--- | :--- | :--- |
| **`LoginPage`** (`pages/login.rs`) | Split asymétrique bureau (`440 px` Mangrove + trame géométrique d'inspiration casamançaise, en-tête compact sur mobile), hiérarchie directe vers e-mail / mot de passe / bouton `Se connecter` plein bloc `>= 44 px`, pas de jauge sur connexion, bascule thème conservant les contrastes. | Zéro dégradé criard, zéro titre creux (« Bienvenue »), zéro emoji, aucun style inline. | [login-light-1440.png](./screenshots/lot-c/login-light-1440.png), [login-dark-360.png](./screenshots/lot-c/login-dark-360.png). |
| **`AppShell` & `WorkspaceRouteView`** (`lib.rs`, `pages/workspace.rs`) | Entrepôts réels issus de PostgreSQL (`Entrepôt Central Tilène`, `Magasin Principal Boucotte`) sans aucun chiffre fictif avant les lots P16, horloge Africa/Dakar sans `chrono`, dock bas mobile propre (`360 px`) et barre tablette sans troncature (`768 px`). | Aucune carte KPI factice ni nombre inventé ; contenu 100 % appuyé sur l'API réelle (`api-coverage.md`). | [shell-light-1440.png](./screenshots/lot-c/shell-light-1440.png), [shell-light-768.png](./screenshots/lot-c/shell-light-768.png), [shell-light-360.png](./screenshots/lot-c/shell-light-360.png). |
| **`ChangePasswordDialog`** (`pages/change_password.rs`) | Ouverture depuis le menu utilisateur, jauge `indicatif` uniquement sur le nouveau mot de passe (`PASSWORD_METER_DISCLAIMER`), fermeture `Escape` et purge session via `complete_password_change_logout()` en cas de succès. | Aucun dialogue non modal ; gestion du focus et de l'état de soumission vérifiée. | Vérifié par `verify-lot-c.mjs` (`role="dialog"` + `.ui-pwd-meter` + `Escape`). |
| **`ForbiddenPage` / `NotFoundPage` / `ServerErrorPage`** (`pages/errors.rs`) | Pages illustrées dédiées (`EmptyIllustration::{Forbidden, NotFound, ServerError}`), badge de statut explicite (`Erreur 403`/`404`/`500`), actions claires (`Réessayer`, `Retour à l'accueil`), cohérentes en clair et en sombre. | Aucune page blanche brute ni message technique d'exception. | [error-403-light-1440.png](./screenshots/lot-c/error-403-light-1440.png), [error-404-dark-1440.png](./screenshots/lot-c/error-404-dark-1440.png). |

---

## 11. Revue écran par écran — P16A Tableau de bord (`/`)

- **Captures vérifiées :**
  - Administrateur : [dashboard-admin-light-360.png](./screenshots/p16a/dashboard-admin-light-360.png), [dashboard-admin-light-768.png](./screenshots/p16a/dashboard-admin-light-768.png), [dashboard-admin-light-1440.png](./screenshots/p16a/dashboard-admin-light-1440.png), [dashboard-admin-dark-1440.png](./screenshots/p16a/dashboard-admin-dark-1440.png)
  - Gestionnaire mobile (`< 768 px`, priorité urgences avant CA) : [dashboard-manager-light-360.png](./screenshots/p16a/dashboard-manager-light-360.png)
  - Vendeur (périmètre restreint sans coûts ni mouvements) : [dashboard-seller-light-1440.png](./screenshots/p16a/dashboard-seller-light-1440.png)
- **Contrôles automatisés associés (`frontend/e2e/verify-p16a.mjs`, `frontend/app/tests/wasm_browser.rs`, `pages::dashboard::tests`, `api::time::tests`) :** données 100 % réelles issues de `/api/v1/analytics/summary`, `/api/v1/analytics/sales`, `/api/v1/alerts`, `/api/v1/purchase-orders`, `/api/v1/stock/movements` et `/api/v1/reports/inventory.{pdf,xlsx}` ; annulation `AbortController` au changement de dépôt ou onglet ; distinction explicite du stock vendable (`AN6`, hors lots périmés) ; priorité CSS mobile pour `StockManager` (`urgBox.y < kpiBox.y` à `360 px`) ; zéro appel mouvements/BC/export et zéro `403` pour le Vendeur ; téléchargement PDF authentifié (`%PDF-`) ; acquittement alerte + toast + mise à jour compteur cloche topbar ; `0` violation CSP et `0` débordement horizontal sur `360`/`768`/`1440 px`.
- **Corrections effectuées après inspection visuelle :**
  1. **Onglets segmentés `ui-tabs--segmented` sur `360 px` (`ui.css`) :** à `360 px`, l'onglet « Ajustements » frôlait/dépassait le bord droit du panneau ; passage à `flex-wrap: wrap` + `box-sizing: border-box` sous `639 px`.
  2. **Positionnement captures E2E (`verify-p16a.mjs`) :** remise en haut de page (`window.scrollTo(0, 0)`) et captures effectuées avant le toast de téléchargement PDF afin d'éviter la barre sticky `.ui-topbar` et le toast en surimpression sur le graphique.

| Bloc P16A | Évaluation (8 critères de la checklist) | 8 signes génériques absents | Preuve / Capture & notes |
| :--- | :--- | :--- | :--- |
| **Bloc héros Variante A** (`pages/dashboard.rs`) | KPI Hero « Ventes du jour » dominant avec filet latérite, delta sur période et 2 secondaires (`Stock vendable` + `Marge estimée 30 j HT`) pour Admin/Gestionnaire ; bloc masqué sans `0 FCFA` pour le Vendeur ; rail « À traiter maintenant » prioritaire à `360 px` pour Gestionnaire uniquement. | Aucune grille symétrique de 4 KPI identiques ; aucune pastille décorative. | [dashboard-admin-light-1440.png](./screenshots/p16a/dashboard-admin-light-1440.png), [dashboard-manager-light-360.png](./screenshots/p16a/dashboard-manager-light-360.png). |
| **Courbe 7 j vs N-1** (`LineAreaChart`) | SVG pur sans gradient, valeurs exactes en centimes, comparaison semaine précédente en pointillé et lecture clavier `aria-live`. | Zéro `<linearGradient>`, zéro librairie JS de graphique. | [dashboard-admin-dark-1440.png](./screenshots/p16a/dashboard-admin-dark-1440.png), [dashboard-seller-light-1440.png](./screenshots/p16a/dashboard-seller-light-1440.png). |
| **5 derniers mouvements & Export** (`DataTable`, `Dialog`) | Filtrage par onglet côté API, montants entiers alignés à droite (`FCFA`), export PDF/XLSX authentifié via `Bearer` + `Blob` sans jeton en URL, absent pour le Vendeur. | Aucune colonne de coût ou CUMP exposée au Vendeur (`0` HTTP `403`). | [dashboard-admin-dark-1440.png](./screenshots/p16a/dashboard-admin-dark-1440.png), [dashboard-seller-light-1440.png](./screenshots/p16a/dashboard-seller-light-1440.png). |

---

## 12. Revue écran par écran — P16B Caisse comptoir (`/pos`)

- **Captures vérifiées :**
  - Bureau clair & sombre (`1440×900`) et tablette (`768×1024`) : [pos-seller-light-1440.png](./screenshots/p16b/pos-seller-light-1440.png), [pos-seller-dark-1440.png](./screenshots/p16b/pos-seller-dark-1440.png), [pos-seller-light-768.png](./screenshots/p16b/pos-seller-light-768.png)
  - Mobile `360×800` (onglet Articles avec `.pos-mobile-dock` puis onglet Ticket sans dock ni barre `AppShell`) : [pos-seller-light-360-catalog.png](./screenshots/p16b/pos-seller-light-360-catalog.png), [pos-seller-light-360-ticket.png](./screenshots/p16b/pos-seller-light-360-ticket.png)
  - Feuille d'encaissement Wave (Option a) : [pos-checkout-wave-1440.png](./screenshots/p16b/pos-checkout-wave-1440.png)
- **Contrôles automatisés associés (`frontend/e2e/verify-p16b.mjs`, `frontend/app/tests/wasm_browser.rs`, `pages::pos::tests`, `api::time::tests`) :** catalogue, catégories et alertes J-7 lus depuis l'API réelle sans donnée mockée ; recherche texte débouclée (`220 ms`, `AbortController`) ; scan code-barres EAN-13 (`6042026001139` + `Entrée`) ajoutant immédiatement au ticket ; steppers `>= 48 px`, remise plafonnée à `<= 10 %` pour le Vendeur (`RG-11`) ; cibles tactiles vérifiées (`#pos-search >= 48 px`, `.pos-cat-btn >= 48 px`, `.pos-sku-tile >= 96 px`, `.pos-stepper-btn >= 48 px`, `.pos-cart-remove-btn >= 44 px`) ; dock mobile visible sur `Articles` et masqué sur `Ticket` ; encaissement réel `POST /api/v1/stock/sales` (`201 Created`) avec `Idempotency-Key` générée une fois par panier et conservée sur rejeu, libellé strict **`Vente enregistrée · Espèces`** (jamais « paiement confirmé »), aucune vignette photo dans `.pos-sku-tile`, aucun CUMP, `0` HTTP `403`, `0` violation CSP et `0` débordement horizontal sur `360`/`768`/`1440 px`.

| Bloc P16B | Évaluation (8 critères de la checklist) | 8 signes génériques absents | Preuve / Capture & notes |
| :--- | :--- | :--- | :--- |
| **Grille catalogue & scan EAN-13** (`pages/pos.rs`) | Champ unique `#pos-search` (`48 px`), ruban catégories avec fondu horizontal, tuiles `>= 96 px` sans `<img>` (`Arbitrage 3`), quantité panier `× N` et statut stock/péremption explicite. | Aucune vignette photo sur tuiles, aucune mention CUMP, aucun mode dégradé fictif. | [pos-seller-light-1440.png](./screenshots/p16b/pos-seller-light-1440.png), [pos-seller-light-360-catalog.png](./screenshots/p16b/pos-seller-light-360-catalog.png). |
| **Ticket en cours & ergonomie pouce** (`PosCartPanel`, `PosMobileDock`) | Steppers `>= 48 px`, sélecteur remise borné par rôle, dock collant à `360 px` au-dessus de `.ui-bottom-nav`, masquage coordonné de `.pos-mobile-dock` et `.ui-bottom-nav` quand `Ticket` est actif. | Pas de double dock concurrent sur `Ticket`, zéro dépassement horizontal à `360`/`768 px`. | [pos-seller-light-360-catalog.png](./screenshots/p16b/pos-seller-light-360-catalog.png), [pos-seller-light-360-ticket.png](./screenshots/p16b/pos-seller-light-360-ticket.png). |
| **Feuille d'encaissement Option (a)** (`PosCheckoutDialog`) | Strictement 3 modes (`Espèces`, `Wave`, `Orange Money`), note `#recorded-pay-note` sur Mobile Money sans appel passerelle, préréglages FCFA + calcul monnaie à rendre, confirmation `Vente enregistrée · <Mode>` + `VNT-...`. | Aucun bouton `Carte`, aucun champ `#client-phone`, jamais « paiement confirmé ». | [pos-checkout-wave-1440.png](./screenshots/p16b/pos-checkout-wave-1440.png). |

---

## 13. Revue écran par écran — P16C Catalogue produits (`/products`)

- **Captures vérifiées :**
  - Administrateur bureau clair & sombre (`1440×900`) et mobile (`360×800`) : [products-admin-light-1440.png](./screenshots/p16c/products-admin-light-1440.png), [products-admin-dark-1440.png](./screenshots/p16c/products-admin-dark-1440.png), [products-admin-light-360.png](./screenshots/p16c/products-admin-light-360.png)
  - Modale création produit & tiroir fiche détaillée avec photo `Blob` : [products-create-dialog-1440.png](./screenshots/p16c/products-create-dialog-1440.png), [products-drawer-photo-1440.png](./screenshots/p16c/products-drawer-photo-1440.png)
  - Vendeur lecture seule sans CUMP (`1440×900`) : [products-seller-light-1440.png](./screenshots/p16c/products-seller-light-1440.png)
- **Contrôles automatisés associés (`frontend/e2e/verify-p16c.mjs`, `frontend/app/tests/wasm_browser.rs`, `pages::products::tests`) :** liste paginée par curseur et triée côté API (`DataTable`, `sort=price`/`name`), filtres catégorie / statut de stock / archivage (`Actifs` / `Archivés` / `Tous`) et recherche débouclée (`220 ms`, `AbortController`) ; création (`POST /api/v1/products` -> `201`) et édition (`PATCH /api/v1/products/{id}` -> `200`) avec validation EAN-13 et montants en centimes sans flottant ; upload photo multipart (`PUT /photo` -> `200`, plafond client `2 Mo`), téléchargement protégé (`Bearer` + `GET /photo` -> `200`, `URL.createObjectURL` révoqué au démontage/fermeture) et suppression (`DELETE /photo` -> `204`) ; archivage et restauration via `ConfirmDialog` (`POST /archive`, `POST /restore`) ; côté Vendeur : absence stricte de `CUMP` (tableau + tiroir), absence des contrôles `+ Nouvel article`, filtre `Archivés`, édition, archivage et upload/suppression photo, `0` HTTP `403`, `0` violation CSP et `0` débordement horizontal sur `360`/`1440 px`.
- **Écart seed backend constaté hors périmètre P16C (à corriger séparément côté backend/seed) :** plusieurs articles issus du seed conservent un chemin legacy `products.photo_url = '/media/products/sunu-XX-XXX.webp'` alors que `crates/infrastructure/src/media.rs::validate_storage_key` impose `products/<uuid>.(jpg|png|webp)` et rejette ce format avec `422 Unprocessable Entity`. L'interface P16C reste résiliente (elle replie sur l'état `Aucune photo`), mais l'ouverture d'un article seedé déclenche un `GET /photo` `422` en réseau tant que le seed/backend n'est pas assaini.

| Bloc P16C | Évaluation (8 critères de la checklist) | 8 signes génériques absents | Preuve / Capture & notes |
| :--- | :--- | :--- | :--- |
| **Barre de filtres & `DataTable` catalogue** (`pages/products.rs`) | Recherche `#products-search` débouclée, filtres par catégorie (arbre aplati Famille / Sous-famille), statut de stock et archivage (Admin/Gestionnaire uniquement), colonnes alignées avec montants tabulaires (`tnum`) à droite et bascule en cartes lisibles à `360 px`. | Zéro tableau générique non triable ; aucun CUMP exposé côté Vendeur. | [products-admin-light-1440.png](./screenshots/p16c/products-admin-light-1440.png), [products-admin-light-360.png](./screenshots/p16c/products-admin-light-360.png), [products-seller-light-1440.png](./screenshots/p16c/products-seller-light-1440.png). |
| **Tiroir fiche produit & photo `Blob`** (`Drawer`, `ApiClient`) | Prévisualisation chargée via `Bearer` + `Blob` URL (jamais de jeton en URL), liste de définitions complète, actions `Modifier la fiche` et `Archiver`/`Restaurer` masquées côté Vendeur. | Pas d'URL statique publique non authentifiée ; révocation systématique des `Blob` URL. | [products-drawer-photo-1440.png](./screenshots/p16c/products-drawer-photo-1440.png). |
| **Modale Création / Édition & `ConfirmDialog`** (`Dialog`, `ConfirmDialog`) | Champs structurés (identité, tarification FCFA sans flottant, unité/TVA/seuil, options fractionnaire/périssable), `ConfirmDialog` bloquant avant archivage/restauration. | Aucune soumission silencieuse d'archivage ; validation EAN-13 et FCFA centralisée côté domain/app. | [products-create-dialog-1440.png](./screenshots/p16c/products-create-dialog-1440.png). |

---

## 14. Passe transversale de reconstruction UX/UI (`refactor/frontend-ux-ui`)

- **Référentiels mobilisés conjointement :** `ui-ux-pro-max` (`--design-system`, `--domain ux`, `--domain chart`, `--stack html-tailwind`) et `frontend-design` (suppression du bruit décoratif, voix active en français, hiérarchie typographique sans mimétisme).
- **Corrections visuelles & UX prouvées sur captures régénérées :**
  1. **Groupement lisible des montants FCFA (`money.rs`, `ui.css`, `dashboard.rs`, `pos.rs`) :** `Plus Jakarta Sans` rendant `U+202F` avec une chasse quasi nulle, ajout de `format_fcfa_readable` et normalisation visuelle vers `\u{00A0}` + `word-spacing: -0.05em` sur `.ui-ledger-number` (`113 060 975 FCFA`, `712 250 FCFA`, `2 500 FCFA`), tout en préservant la parité exacte `RG-01` dans `sunustock-shared::money`.
  2. **Graphique `LineAreaChart` (`chart.rs`) :** suppression du chevauchement `"Pic 0"` lorsque la semaine courante est à `0` et que seule la semaine précédente comporte des ventes, élargissement du tracé (`PLOT_RIGHT` `496 -> 556`) et ligne guide verticale de survol/clavier (`.ui-chart-hover-guide`).
  3. **Factorisation & fonctionnalités socle (`shell.rs`, `login.rs`, `lib.rs`) :** extraction de `BrandMark` partagé, raccordement du basculement de densité `Confort` / `Compact` persisté dans `sunustock.density` (menu utilisateur bureau uniquement), `scroll-padding-top/bottom` WCAG 2.2 AA (`Focus Not Obscured`), et suppression des styles morts `.lot-a-*` dans `app.css` (`-676 o` CSS brut).
  4. **Microcopie métier & écrans modules (`i18n.rs`, `workspace.rs`, `pos.rs`) :** suppression du jargon technique dans les pages d'erreur/modules, retrait de la flèche décorative `"Encaisser →"`, ajout des raccourcis directs vers la caisse et le catalogue sur les modules à venir, et hauteur réservée anti-CLS sur le cadre photo du tiroir catalogue.

---

## 15. Revue écran par écran — P16D Stock, Mouvements, Lots & Transferts (`/movements`)

- **Captures vérifiées :**
  - Niveaux & lots Administrateur (`1440×900` clair) : [stock-levels-admin-light-1440.png](./screenshots/p16d/stock-levels-admin-light-1440.png)
  - Tiroir lots FEFO tablette (`768×1024` clair) : [stock-batches-drawer-light-768.png](./screenshots/p16d/stock-batches-drawer-light-768.png)
  - Journal des mouvements (`1440×900` sombre & `360×800` clair cartes mobiles) : [stock-movements-dark-1440.png](./screenshots/p16d/stock-movements-dark-1440.png), [stock-movements-light-360.png](./screenshots/p16d/stock-movements-light-360.png)
  - Transferts inter-dépôts (`768×1024` sombre) : [stock-transfers-dark-768.png](./screenshots/p16d/stock-transfers-dark-768.png)
  - Niveaux Vendeur cloisonné (`1440×900` clair, sans CUMP ni onglets/écritures) : [stock-levels-seller-light-1440.png](./screenshots/p16d/stock-levels-seller-light-1440.png)
- **Contrôles automatisés associés (`frontend/e2e/verify-p16d.mjs`, `frontend/app/tests/wasm_browser.rs`, `pages::movements::tests`) :** consultation réelle `/api/v1/stock/levels`, `/api/v1/stock/movements` (pagination curseur), `/api/v1/transfers`, `/api/v1/stock/adjustments`, `/api/v1/stock/outputs` (en-tête `Idempotency-Key` vérifié) et `/api/v1/reports/stock-movements.xlsx` (plage 90 j Dakar, signature ZIP `PK` vérifiée) ; création et annulation de transfert (`in_transit` → `cancelled`) avec compensation des mouvements de test ; Vendeur strictement limité à ses dépôts affectés (`0` CUMP, `0` requête vers mouvements/transferts/exports, `0` HTTP `403`, `0` violation CSP, `0` débordement horizontal sur `360`/`768`/`1440`).
- **Corrections effectuées après inspection visuelle :**
  1. **Espacement tiroir lots (`movements.rs`) :** remplacement de `.products-drawer-head` par `.products-detail-head` et ajout du séparateur `·` entre le SKU et le nom du dépôt.
  2. **Barre d'outils & graisse titres (`app.css`, `movements.rs`) :** ajout de `.stock-toolbar`, `.stock-filters--compact`, `.stock-toolbar-actions` et `.products-cell-title` afin d'aligner filtre et bouton d'export/création sur une même ligne dès `640 px`.
  3. **Nettoyage toasts avant capture mobile (`verify-p16d.mjs`) :** fermeture des toasts accumulés avant la capture `360×800` pour laisser le titre de page visible.

| Bloc P16D | Évaluation (8 critères de la checklist) | 8 signes génériques absents | Preuve / Capture & notes |
| :--- | :--- | :--- | :--- |
| **Niveaux & tiroir lots FEFO** (`pages/movements.rs`, `Drawer`) | Recherche SKU/article, filtres catégorie/statut, colonnes Vendable / Stock total / Statut / Valeur CUMP (Admin/Gestionnaire uniquement), tiroir lots triés FEFO avec péremption et accès direct ajustement/casse. | Zéro CUMP exposé au Vendeur ; zéro flottant ; aucune carte uniforme décorative. | [stock-levels-admin-light-1440.png](./screenshots/p16d/stock-levels-admin-light-1440.png), [stock-batches-drawer-light-768.png](./screenshots/p16d/stock-batches-drawer-light-768.png), [stock-levels-seller-light-1440.png](./screenshots/p16d/stock-levels-seller-light-1440.png). |
| **Grand livre & Export XLSX** (`DataTable`, `CursorPagination`) | Dates `Africa/Dakar`, variation colorée +/-, solde après mouvement, montant FCFA tabulaire, pagination par curseur opaque, export `.xlsx` borné sur 90 jours via `Bearer` + `Blob`. | Pas de tri local trompeur sur pages curseur ; pas de jeton en URL. | [stock-movements-dark-1440.png](./screenshots/p16d/stock-movements-dark-1440.png), [stock-movements-light-360.png](./screenshots/p16d/stock-movements-light-360.png). |
| **Ajustements, Casse/Vol & Transferts** (`Dialog`, `ConfirmDialog`) | Une seule modale unifiée (`Adjustment`, `Output`, `NewTransfer`, `CancelTransfer`) avec validations `RG-17`, confirmation dédiée avant réception et annulation tracée. | Aucune dépendance directe sur `chrono` ; zéro écriture sans garde applicative. | [stock-transfers-dark-768.png](./screenshots/p16d/stock-transfers-dark-768.png). |

---

## 16. Revue écran par écran — P16E Alertes, Règles de seuils & File de notifications (`/alerts`)

- **Captures vérifiées :**
  - Alertes Administrateur (`1440×900` clair & `360×800` clair cartes mobiles) : [alerts-admin-light-1440.png](./screenshots/p16e/alerts-admin-light-1440.png), [alerts-mobile-light-360.png](./screenshots/p16e/alerts-mobile-light-360.png)
  - Tiroir détail d'alerte tablette (`768×1024` clair) : [alerts-drawer-light-768.png](./screenshots/p16e/alerts-drawer-light-768.png)
  - Règles d'alerte (`1440×900` sombre) : [alerts-rules-dark-1440.png](./screenshots/p16e/alerts-rules-dark-1440.png)
  - File d'envoi `notification_outbox` (`768×1024` sombre) : [alerts-notifications-dark-768.png](./screenshots/p16e/alerts-notifications-dark-768.png)
  - Alertes Vendeur lecture seule (`AL6`, `1440×900` clair) : [alerts-seller-light-1440.png](./screenshots/p16e/alerts-seller-light-1440.png)
- **Contrôles automatisés associés (`frontend/e2e/verify-p16e.mjs`, `frontend/app/tests/wasm_browser.rs`, `pages::alerts::tests`) :**
  - **RBAC strict sur 3 niveaux (`docs/permissions-matrix.md`) :**
    - `Admin` (`AlertBannerRead + AlertManage + NotificationsManage`) : 3 onglets (`Alertes`, `Règles d'alerte`, `File d'envoi`), filtrage statut/type, tiroir complet, acquittement `POST /api/v1/alerts/{id}/acknowledge` (`200`), CRUD règles `/api/v1/alert-rules` (`201`/`200`/`204`) avec avertissement explicite `Seuil à 0` (`AL5`) et cible mutuellement exclusive (`global` / `category` / `product`), supervision `GET /api/v1/notifications` (`200`) et bouton `Relancer` sur notifications `failed`.
    - `StockManager` (`AlertBannerRead + AlertManage`) : exactement 2 onglets (`Alertes`, `Règles d'alerte`), **0** onglet `File d'envoi`, **0** requête vers `/api/v1/notifications`, **0** HTTP `403`.
    - `Seller` (`AlertBannerRead`, amendement `AL6`) : titre `Alertes du dépôt` cloisonné aux `user_warehouses` (`RG-23`, repli fail-closed si vide), **0** onglet (`[role="tab"]` = 0), **0** bouton `Acquitter`, tiroir minimal sans SKU/lot/message interne, **0** requête vers `/alert-rules`, `/notifications` ou `/acknowledge`, **0** HTTP `403`.
  - **Métriques & CI vérifiées :** bundle release `1 326 467 B` brut / **`511 027 B` (`499.0 KiB`) `gzip-9`** / `389 276 B` (`380.2 KiB`) `brotli-11` (sous le plafond `512 000 B`), `67/67` tests unitaires (`just lint-frontend`), `31/31` tests navigateur `wasm_browser`, déterminisme Trunk (`check-trunk-determinism.sh`), `48/48` contrastes WCAG AA, `0` style inline, vitrine `/design-system` absente en prod, et **`7/7` suites E2E** (`run-lot-a-e2e.mjs` à `verify-p16e.mjs`) avec `0` erreur console, `0` violation CSP et `0` débordement horizontal (`360`/`768`/`1440 px`).

| Bloc P16E | Évaluation (8 critères de la checklist) | 8 signes génériques absents | Preuve / Capture & notes |
| :--- | :--- | :--- | :--- |
| **Flux d'alertes & tiroir détail** (`pages/alerts.rs`, `Drawer`) | Filtres statut/type, pastilles sémantiques `StatusPill`, acquittement `open → acknowledged` unitaire depuis le tableau ou le tiroir, dates `Africa/Dakar` tabulaires, bascule cartes lisibles à `360 px`, vue cloisonnée `AL6` pour le Vendeur. | Aucun coût ni donnée interne exposée au Vendeur (`0` HTTP `403`) ; aucune carte KPI décorative. | [alerts-admin-light-1440.png](./screenshots/p16e/alerts-admin-light-1440.png), [alerts-drawer-light-768.png](./screenshots/p16e/alerts-drawer-light-768.png), [alerts-mobile-light-360.png](./screenshots/p16e/alerts-mobile-light-360.png), [alerts-seller-light-1440.png](./screenshots/p16e/alerts-seller-light-1440.png). |
| **Règles d'alerte (`low_stock` / `expiry`)** (`Dialog`, `ConfirmDialog`) | Cible mutuellement exclusive (`global` / `category` / `product`), validation des fenêtres de péremption, bannière d'avertissement `AL5` si seuil = `0`, sélection des canaux et rôles habilités, confirmation destructrice dédiée. | Zéro destinataire libre hors rôles validés ; aucune soumission directe de suppression sans confirmation. | [alerts-rules-dark-1440.png](./screenshots/p16e/alerts-rules-dark-1440.png). |
| **File d'envoi `notification_outbox`** (`Admin` uniquement, `DataTable`) | Filtres par statut (`pending` / `processing` / `sent` / `failed`) et canal, badge explicite en cas de dépassement de quota SMS avec canal de repli, bouton `Relancer` réservé aux échecs définitifs. | Aucun appel `/notifications` côté Gestionnaire ou Vendeur (`0` HTTP `403`) ; pagination curseur côté API. | [alerts-notifications-dark-768.png](./screenshots/p16e/alerts-notifications-dark-768.png). |
