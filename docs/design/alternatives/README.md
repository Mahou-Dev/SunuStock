# Exploration des variantes — Tableau de bord & Caisse comptoir (Étape 3)

Avant de figer le raffinement du prototype (`docs/design/prototype/`), **deux architectures structurellement distinctes** ont été maquetées et capturées à `360 × 800 px` et `1440 × 900 px` pour chacune des deux zones les plus critiques de SunuStock.

---

## 1. Haut du tableau de bord (indicateurs clés)

### Trois variantes explorées
- **Variante A (proposition initiale) — « Chiffre dominant Grand-Livre + Rail urgences »** ([dashboard.html](../prototype/dashboard.html), captures [dashboard-kpi-a-1440.png](./screenshots/dashboard-kpi-a-1440.png) & [dashboard-kpi-a-360.png](./screenshots/dashboard-kpi-a-360.png)) :
  - Un seul bloc continu posé sur la surface : à gauche, un unique chiffre dominant (`Ventes du jour : 1 284 750 FCFA`, `38 px`) surplombant deux sous-indicateurs compacts (`Valeur du stock`, `Marge 30 j`, `22 px`) séparés par un filet `1 px`.
  - À droite sur bureau, et immédiatement sous le CA du jour sur mobile `360 px`, le rail `À traiter maintenant` (3 urgences actionnables sans sous-boîtes).
- **Variante B (écartée, archivée) — « Onglets-métriques pilotes du graphique »** ([dashboard-kpi-variant-b.html](./dashboard-kpi-variant-b.html), captures [dashboard-kpi-b-1440.png](./screenshots/dashboard-kpi-b-1440.png) & [dashboard-kpi-b-360.png](./screenshots/dashboard-kpi-b-360.png)) :
  - Bandeau de 3 onglets horizontaux cliquables (`Ventes du jour`, `Stock disponible`, `Marge estimée`) soudés au-dessus du graphique principal ; le bloc `À traiter maintenant` passe sous le panneau graphique.
- **Variante C (contestation archivée — supplantée par Variante A + règle mobile Gestionnaire) — « Urgences en héros + CA secondaire »** ([dashboard-kpi-variant-c.html](./dashboard-kpi-variant-c.html), captures [dashboard-kpi-c-1440.png](./screenshots/dashboard-kpi-c-1440.png) & [dashboard-kpi-c-360.png](./screenshots/dashboard-kpi-c-360.png)) :
  - Inverse la hiérarchie de A : **`3 actions prioritaires`** (`38 px`) et la liste actionnable complète occupent la zone héros (haut mobile + colonne principale desktop `1,45fr`), tandis que `Ventes du jour` (`22 px`), `Stock disponible` et `Marge 30 j` passent dans une bande secondaire subordonnée à droite.

### Comparatifs disponibles
- **Variante A vs Variante C (comparatif complet d'une page, décision ouverte) :** voir [`dashboard-variant-c-vs-a.md`](./dashboard-variant-c-vs-a.md).
- **Rappel comparatif initial (Variante A vs Variante B écartée) :**

| Critère | Variante A | Variante B (archivée) |
| :--- | :---: | :---: |
| **1. Hiérarchie** | **4,5/5** — Un seul chiffre crève l'écran (`38 px`) et les urgences restent au niveau 1 à côté. | **2,5/5** — Sur `dashboard-kpi-b-1440.png`, les 3 onglets mettent `1 284 750`, `48 612 300` et `8 942 600` au même corps (`24 px`), et les urgences descendent tout en bas. |
| **2. Rythme & espacement** | **4,5/5** — Surface unifiée, zéro carte flottante supplémentaire, grille CSS responsive ordonnée. | **3/5** — Sur `dashboard-kpi-b-360.png`, les 3 gros onglets empilés mangent ~420 px de hauteur avant le graphique. |
| **3. Typographie** | **4,5/5** — Vrai saut d'échelle `38 px` → `22 px` → `13 px`. | **3/5** — Trois chiffres à taille identique `24 px` dans les 3 onglets. |
| **4. Couleur** | **4,5/5** — Le vert signale le delta, le rouge les ruptures/péremptions réelles, l'ocre le CTA `Ouvrir la caisse`. | **3,5/5** — Sobre, mais la bordure supérieure d'onglet actif attire moins l'œil que les urgences cachées en bas. |
| **5. Densité & données** | **4,5/5** — Sur `1440×900`, synthèse + urgences + courbe + début du tableau restent tous visibles sans scroller. | **3/5** — Sur `dashboard-kpi-b-1440.png`, aucune ligne du tableau de mouvements ne tient sous le bloc onglets + graphique + urgences. |
| **6. Contenu** | **4,5/5** — Vocabulaire comptoir, chiffres réalistes. | **4,5/5** — Identique. |
| **7. États & interactions** | **4/5** — 3 boutons d'action directe visibles tout de suite sans clic préalable. | **3,5/5** — Exige de scroller sur mobile (`360 px`) pour découvrir s'il existe une rupture urgente. |
| **8. Identité** | **4,5/5** — Typo Grand-Livre FCFA affirmée, sans effet gabarit KPI symétrique. | **3/5** — Rappelle davantage une rangée classique de 3 boîtes de métriques alignées. |
| **Fidélité Stripe & Polaris** | Reprend l'unique grand chiffre dominant (`stripe/04`) + les sous-métriques séparées par filets (`polaris/08`), sans copier de grille de cartes. | Reprend les onglets de courbe (`stripe/01`), mais échoue pour un outil stock où l'urgence prime sur la comparaison analytique multi-séries. |

- **Statut :** **Variante A retenue ; Variantes B et C définitivement archivées** (voir [dashboard-variant-c-vs-a.md](./dashboard-variant-c-vs-a.md)). En Lot C, un simple changement d'ordre CSS sur mobile (`< 768 px`) remonte « À traiter maintenant » avant « Ventes du jour » pour le Gestionnaire uniquement, et le bloc se réduit à la ligne calme « Rien à traiter » en l'absence d'urgence.

---

## 2. Panier de la caisse comptoir (`pos.html`)

### Variantes comparées
- **Variante A (retenue) — « Ticket pur + Feuille d'encaissement dédiée + Dock pouce 360 px »** ([pos.html](../prototype/pos.html), captures [pos-cart-a-1440.png](./screenshots/pos-cart-a-1440.png), [pos-cart-a-360.png](./screenshots/pos-cart-a-360.png), [pos-checkout-light-360.png](../prototype/screenshots/pos-checkout-light-360.png) & [pos-confirm-light-360.png](../prototype/screenshots/pos-confirm-light-360.png)) :
  - Colonne droite épurée : lignes de ticket + gros compteurs tactiles `− / +` (`48 px`) + total géant (`34 px`) + **un seul bouton `Encaisser 14 311 FCFA`** (`56 px`).
  - L'encaissement bascule dans une feuille dédiée à fort contraste (`2 × 2` pavés de `54 px`, rendu de monnaie automatique) suivie d'un écran de confirmation épuré.
  - Sur `360 px`, barre collante ancrée au pouce (`3 articles au ticket · 14 311 FCFA` + `Encaisser →`).
- **Variante B (écartée, archivée) — « Panier tout-en-un avec paiement permanent en pied »** ([pos-cart-variant-b.html](./pos-cart-variant-b.html), captures [pos-cart-b-1440.png](./screenshots/pos-cart-b-1440.png) & [pos-cart-b-360.png](./screenshots/pos-cart-b-360.png)) :
  - Place en permanence les 4 modes de paiement (`44 px`), le champ `Espèces remises`, la monnaie rendue, le total et le bouton final directement dans la colonne du ticket.

### Comparatif sur les 8 critères + fidélité Square POS & Wave

| Critère | Variante A (retenue) | Variante B (archivée) |
| :--- | :---: | :---: |
| **1. Hiérarchie** | **4,5/5** — Pendant la saisie : seul le ticket et `Encaisser 14 311 FCFA` comptent. Au paiement : seul le montant et le mode de règlement comptent. | **2/5** — Sur `pos-cart-b-360.png`, l'empilement modes + espèces remises **pousse le Total et le bouton Encaisser hors de l'écran mobile** ! |
| **2. Rythme & espacement** | **4,5/5** — Ticket aéré sur filets fins, capable d'afficher 5–6 articles avant scroll. | **2,5/5** — Dès 2 articles, la colonne droite est déjà saturée jusqu'en bas de l'écran `1440×900` (`pos-cart-b-1440.png`). |
| **3. Typographie** | **4,5/5** — Total `34–38 px` dominant, police tabulaire unifiée. | **4/5** — Même typographie, mais écrasée sous les contrôles de caisse permanents. |
| **4. Couleur** | **4,5/5** — Ocre réservé à l'action d'encaissement finale ; confirmation verte franche. | **4/5** — Le bouton ocre devient invisible sans défilement sur mobile. |
| **5. Densité & données** | **4,5/5** — Offre à la fois saisie rapide, billets préremplis (`Exact / 15 000 / 20 000`), monnaie rendue et écran de confirmation. | **2,5/5** — Oblige à saisir les espèces au clavier virtuel sans boutons billets rapides et n'a pas de récapitulatif dédié. |
| **6. Contenu** | **4,5/5** — Clair et immédiat (`Ticket en cours`, `Montant à régler`, `Encaissement validé`). | **4/5** — Libellé `(tout-en-un)` technique inutile. |
| **7. États & interactions** | **4,5/5** — Toutes cibles `>= 48 px` (`54 px` sur les modes de paiement, `56 px` sur CTA), dock pouce `y = 673..738 px`. | **2/5** — Sur `pos-cart-b-360.png`, impossible d'encaisser d'un geste sans scroller tout le ticket. |
| **8. Identité** | **4,5/5** — Ressenti caisse dédiée rapide et fiable. | **3/5** — Ressemble encore à un formulaire web empilé. |
| **Fidélité Square POS & Wave** | Fidèle à `square/01`→`02`→`06` (séparer la composition du panier de l'étape paiement fort contraste) et à `wave/02`→`04` (une seule question par écran mobile, CTA au pouce). | Contredit Square (`02`) et Wave (`04`) en mélangeant édition de quantité et encaissement dans le même bloc serré. |

- **Décision :** **Variante A retenue.** Sur smartphone d'entrée de gamme `360 px` comme sur comptoir PC, séparer la construction du ticket de la feuille d'encaissement rend les cibles plus larges (`>= 48–56 px`), évite toute erreur de touche et reste lisible avec 6+ articles au panier (`P2`, `P4`).
