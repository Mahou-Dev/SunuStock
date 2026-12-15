# Porte de qualité DA — Lots B et C (Checklist obligatoire)

> **Règle de validation :** aucun composant de `frontend/ui` (lot B) ni aucune page de `frontend/app` (lot C) n'est considéré terminé tant qu'il ne valide pas intégralement cette grille sur captures réelles (`360 × 800`, `768 × 1024`, `1440 × 900`, clair & sombre).

---

## 1. Grille des 8 critères (note minimale requise : `>= 4 / 5` partout)

- [ ] **1. Hiérarchie :** au test des 3 secondes et au test du plissement (`flou 8 px`), un élément dominant ressort immédiatement sans compétition ; sur `360 px`, l'action urgente ou l'action d'encaissement est atteignable sans parcourir d'abord des indicateurs secondaires.
- [ ] **2. Rythme et espacement :** strictement calé sur la grille `4 px` (`tokens.css`) ; proximité et filets `1 px` utilisés plutôt que des sous-cartes dans des cartes ; alignements verticaux stricts dans les barres (`deltaY = 0`).
- [ ] **3. Typographie :** franc contraste d'échelle entre chiffre dominant (`--text-hero` / `--text-total`), sous-chiffres (`--text-kpi`) et libellés (`--text-xs` / `--text-sm`) ; `Plus Jakarta Sans` avec `tabular-nums` unifié sur tous les montants ; unité `FCFA` atténuée et insécable (`white-space: nowrap`) ; en-têtes de tableaux et libellés KPI en casse phrase sobre (pas de `ALL CAPS`).
- [ ] **4. Couleur :** la couleur signale uniquement un état ou une action critique ; badges colorés limités aux urgences/anomalies réelles (jamais de pastille décorative sur un stock sain, un rôle ou un fuseau) ; lisible après conversion en **niveaux de gris** ; identité vert mangrove + ocre latérite conservée en mode sombre sans cyan néon.
- [ ] **5. Densité et données :** graphiques avec titre-conclusion, axe Y discret, zéro dégradé décoratif, étiquetage direct sans légende séparée et comparaison pointillée ; `5` dernières lignes avec lien « Voir tout » sur le tableau de bord, et tableaux denses (`6–8+` lignes) avec en-tête fixe, colonne principale mise en avant, alignement numérique à droite et vrai état vide filtré sur les pages de listes.
- [ ] **6. Contenu & microcopie :** langage de commerçant à Ziguinchor sans jargon serveur (`FEFO`, `EAN-13`, `CUMP`, `RFC 7807`, `UTC+0`, `sandbox` proscrits des libellés courants) ; montants entiers conformes à `RG-01` (`14 311 FCFA`, séparateur par espace) ; messages d'erreur indiquant clairement quoi faire.
- [ ] **7. États et interactions :** tous les états gérés (nominal, chargement squelette sans décalage, erreur RFC 7807 traduite, vide initial vs vide filtré, hors ligne, focus clavier visible, désactivé) ; cibles tactiles `>= 44 px` globales et **`>= 48 px`** en caisse comptoir ; barre d'encaissement dans la zone basse du pouce sur `360 px`.
- [ ] **8. Identité :** produit reconnaissable sans son logo grâce à la palette mangrove/latérite, à la typographie Grand-Livre FCFA et à la sobriété géométrique casamançaise sans surcharge.

---

## 2. Élimination stricte des 8 signes de design générique

- [ ] Aucune rangée de cartes KPI symétriques et identiques au même poids visuel.
- [ ] Aucune imbrication « boîtes dans des boîtes » (pas de sous-cartes arrondies dans une carte).
- [ ] Aucun dégradé décoratif sous courbe (`linearGradient`), ni glassmorphism, ni halo/blob, ni emoji en guise d'icône.
- [ ] Aucun badge/pastille purement décoratif (`Temps réel`, `18 ventes`, `Africa/Dakar`, stock sain en vert vif).
- [ ] Aucun titre creux (`Bienvenue`, `Vue d'ensemble`), nom bidon ou chiffre rond artificiel.
- [ ] Aucun graphique par défaut avec légende externe séparée ou axe invisible.
- [ ] Aucun tableau squelettique de 3 lignes vides de contexte ou mélangeant mouvements et alertes.
- [ ] Aucun état d'erreur ou d'état vide permanent/générique affiché sans action contextuelle.

---

## 3. Fidélité aux 4 références (principes uniquement, zéro copie)

- [ ] **Tableau de bord (`Stripe` + `Polaris`) :** chiffre principal net au-dessus des sous-métriques à filets fins, courbe épurée comparée sans gradient, tableau dense à onglets soulignés, recherche intégrée et état vide contextuel.
- [ ] **Caisse comptoir (`Square POS` + `Wave`) :** split 2 colonnes dès `>= 768 px`, zéro texte réglementaire au-dessus de la caisse, bouton portant le montant, steppers `>= 48 px`, séparation panier / feuille d'encaissement fort contraste / écran de confirmation net.
- [ ] **Listes mobiles (`Wave`) :** lignes sur fond continu séparées par filets `1 px`, intitulé + contexte à gauche, montant droit sans bordure parasite.
- [ ] **Cloisonnement & rôle :** aucun coût d'achat (`CUMP`), marge ni donnée de paiement fournisseur exposés sur les écrans Vendeur.

---

## 4. Contrôles techniques automatisés (bloquants avant merge)

- [ ] `python3 scripts/check-design-tokens-contrast.py` → **`48/48` PASS** (source unique `tokens.css`).
- [ ] Aucun attribut `style="..."` inline (`0` occurrence dans `frontend/` et `docs/design/prototype/`) ni mutation CSS inline sous CSP stricte (hors directives `style:` autorisées uniquement si validées sans violation CSP ; préférer classes/`[hidden]`/`data-*`).
- [ ] `scrollWidth <= innerWidth` vérifié sur `360 × 800`, `768 × 1024` et `1440 × 900`.
- [ ] Zéro erreur console et zéro violation CSP dans Chrome headless.
- [ ] Parcours complet clavier (`Tab` / `Entrée` / `Échap`) avec `:focus-visible` contrasté (`>= 3:1`).
- [ ] **Toute fonction affichée existe dans l'API** ([api-coverage.md](./api-coverage.md)) : chaque filtre, action, compteur ou champ affiché correspond à un endpoint réel dans `docs/openapi.yaml`, ou est explicitement classé « interface seulement » et validé.
- [ ] **Zéro marque commerciale réelle** dans les données de démonstration, jeux d'essai ou échantillons (noms génériques uniquement).
- [ ] Ergonomie mobile caisse (validée en Itération 3 prototype, obligatoire en lot C) : masquer `.pos-mobile-dock` sur mobile `< 768 px` quand l'onglet `Ticket` est déjà affiché (éviter deux CTA `Encaisser` simultanés), et conserver le fondu de bord droit sur `.cat-strip` lors du défilement horizontal des catégories.
