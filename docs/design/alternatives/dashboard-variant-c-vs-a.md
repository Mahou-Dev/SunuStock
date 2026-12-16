# Contestation : Variante A (« Chiffre dominant ») vs Variante C (« Urgences en héros »)

Cette page conteste directement notre propre choix initial (**Variante A**) en lui opposant une 3e direction sérieuse (**Variante C**, [dashboard-kpi-variant-c.html](./dashboard-kpi-variant-c.html)) où **les urgences prennent la place du héros** et le **chiffre d'affaires passe au second plan**.

- **Captures inspectées :**
  - Variante A : [dashboard-kpi-a-1440.png](./screenshots/dashboard-kpi-a-1440.png) · [dashboard-kpi-a-360.png](./screenshots/dashboard-kpi-a-360.png)
  - Variante C : [dashboard-kpi-c-1440.png](./screenshots/dashboard-kpi-c-1440.png) · [dashboard-kpi-c-360.png](./screenshots/dashboard-kpi-c-360.png)

---

## Comparatif honnête sur les 8 critères

| Critère | Variante A (`CA en héros`) | Variante C (`Urgences en héros`) | Avantage honnête |
| :--- | :--- | :--- | :--- |
| **1. Hiérarchie** | **`4,5/5`** — En 3 s sur `1440 px` : CA `1 284 750 FCFA` (`38 px`), puis les 3 urgences à droite. Sur `360 px`, la 3e urgence frôle la barre basse mobile (`dashboard-kpi-a-360.png`). | **`4,5/5` (actif) / `3/5` (calme)** — En 3 s sur `360 px` (`dashboard-kpi-c-360.png`), **`3 actions prioritaires`** et les **3 lignes avec boutons (`Suivre`, `Voir lot`, `Réceptionner`)** tiennent 100 % au-dessus du pli. En revanche, un mardi calme à **`0 action urgente`**, le héros affiche un grand `0` gris peu mobilisateur. | **C** sur mobile quand il y a du feu en rayon ; **A** en régime calme (`0` urgence). |
| **2. Rythme & espacement** | **`4,5/5`** — Les sous-métriques sous le CA permettent d'apercevoir les 2 premières lignes du tableau dès `1440×900`. | **`4/5`** — La colonne droite empilant CA (`22 px`), Stock et Marge rend le bloc haut légèrement plus vertical ; la courbe reste entière, mais le tableau passe juste sous `900 px`. | **A** (un peu plus compact en hauteur desktop). |
| **3. Typographie** | **`4,5/5`** — Saut franc `38 px → 22 px` entre le montant du jour et la valeur de stock/marge. | **`4/5`** — `3 actions prioritaires` (`38 px` + libellé `20 px` en casse phrase) domine réellement `Ventes du jour` (`22 px`), mais `1 284 750` perd son rang de chiffre signature du produit. | **A** sur la lecture comptable ; **C** pour ne pas noyer la gravité d'une alerte. |
| **4. Couleur** | **`4/5`** — Rouge discret sur `3 actions` et 2 pastilles ; majorité calme vert mangrove / encre neutre. | **`3,5/5`** — Rouge sur le chiffre `3` + sous-compteur + 2 pastilles : très visible, mais crée un ton anxiogène permanent même pour une alerte `low_stock` courante si le seuil est souvent frôlé. | **A** (moins de fatigue d'alerte). |
| **5. Densité & données** | **`4/5`** — Surface haute + courbe complète + entête + 2 lignes des 5 derniers mouvements visibles à `1440×900`. | **`4/5`** — Mêmes 3 blocs d'information sans perte ; la liste `À traiter maintenant` respire mieux sur desktop (`1,45fr` au lieu de `1fr`) et gagne un lien direct `Toutes les alertes →`. | Égalité (meilleure lisibilité des urgences en **C**, plus de tableau visible en **A**). |
| **6. Contenu** | **`4,5/5`** — Aligné sur `analytics/summary`, `alerts` et `purchase-orders` sans jargon. | **`4,5/5`** — Même source API exacte ; la phrase de synthèse (`1 rupture · 1 expire ≤ 7 j · 1 bon validé`) résume immédiatement la nature des 3 lignes. | Égalité. |
| **7. États & interactions** | **`4/5`** — Action directe sur chaque urgence, mais pas de raccourci `Toutes les alertes →` dans le rail. | **`4,5/5`** — Sur smartphone à une main (`360 px`), le Gestionnaire voit d'emblée toutes les actions sans défiler le CA, et accède directement à `Toutes les alertes →`. | **C** pour l'usage opérationnel mobile. |
| **8. Identité** | **`4,5/5`** — Fidèle au principe `stripe/04` (chiffre Grand-Livre dominant), très reconnaissable. | **`4/5`** — Fidèle au principe SunuStock `P1` (*« l'action qui prévient une perte prime sur le chiffre informatif »*), plus proche d'un outil d'atelier/dépôt que d'un dashboard Stripe financier. | **A** (signature financière) vs **C** (outil métier terrain). |

---

## Lecture par persona & décision ouverte

- **Pour Ousmane Sonko (Gestionnaire de stock, sur téléphone en rayon) :** **Variante C gagne.** Son travail du matin n'est pas de contempler `1 284 750 FCFA`, mais de traiter les ruptures, sortir les lots proches de la péremption et réceptionner le bon validé (`P1`).
- **Pour Mamadou Diatta (Gérant / Admin) :** **Variante A gagne.** Le Gérant ouvre d'abord SunuStock pour savoir combien la boutique a encaissé aujourd'hui et si la marge tient — tout en gardant les urgences au même niveau de ligne à droite.
- **Piste hybride possible :** conserver **Variante A** quand `open_alerts + pending_receptions == 0` (ou pour le rôle Admin), et promouvoir **Variante C** (ou inverser les deux colonnes) pour le **Gestionnaire** — ou adopter une seule disposition uniforme pour tout le monde.

> **Décision arrêtée avant le Lot B : Variante A retenue, Variante C archivée.**  
> Sur un même composant unifié `.dash-hero-grid`, pour le rôle **Gestionnaire (`stock_manager`) uniquement** sur mobile (`< 768 px`), le bloc `À traiter maintenant` passe avant `Ventes du jour` via un simple réordonnancement CSS (`grid-template-areas: "actions" "sales" "secondary"`). Lorsqu'il n'y a aucune urgence ouverte (`0`), le bloc se réduit à une ligne calme **`Rien à traiter`**.
