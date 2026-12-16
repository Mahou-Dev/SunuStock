# Références visuelles SunuStock — Arbitrages retenus (« Je retiens / Je refuse »)

Ce dossier constitue une **étude visuelle privée** destinée à guider la passe de direction artistique de SunuStock avant le développement des lots frontend B et C.

- **Catalogue complet et traçabilité :** voir [`INDEX.md`](./INDEX.md) (31 captures réelles).
- **Statut de relecture :** tous les arbitrages « Je retiens / Je refuse » ci-dessous sont marqués **`(à valider)`** dans l'attente de relecture et de validation par le porteur de projet.
- **Confidentialité & dépôt Git :** toutes les images (`.png`, `.jpg`, `.jpeg`, `.webp`, etc.) placées dans `docs/design/references/` sont automatiquement ignorées par `.gitignore` (seuls `README.md` et `INDEX.md` restent suivis). **Aucune capture de référence ne doit être reprise telle quelle ni intégrée dans le produit ou les livrables.**

---

## 1. Polaris (Shopify)

- **Dossier :** [`polaris/`](./polaris/) (10 captures — voir [`INDEX.md`](./INDEX.md#1-polaris-shopify--polaris-10-captures))
- **Je retiens (à valider) :** En-têtes de tableaux sobres en casse phrase (sans majuscules criardes), alignement strict à droite des quantités et prix tabulaires, bandeau de métriques unifié séparé par de fins traits verticaux `1 px` plutôt que plusieurs cartes isolées, champ de recherche intégré à l'en-tête du tableau sur les pages de listes, et distinction explicite entre liste vide initiale et recherche filtrée sans résultat (`polaris/01`, `02`, `06`, `08`).
- **Je refuse (à valider) :** Les badges vert fluo sur les produits sains (`Active`), les miniatures photo sur les tuiles de la caisse *(petite vignette acceptée sur la fiche et la liste du catalogue)*, le jargon e-commerce (`Draft`, canaux en ligne), les boutons noirs `#1A1A1A` et les illustrations ludiques type puzzle.

---

## 2. Stripe

- **Dossier :** [`stripe/`](./stripe/) (8 captures — voir [`INDEX.md`](./INDEX.md#2-stripe--stripe-8-captures))
- **Je retiens (à valider) :** Un chiffre principal nettement dominant accompagné de sous-métriques compactes sans sous-cadre, courbes épurées sans dégradé décoratif avec axe Y discret à droite et comparaison à la période précédente en pointillés neutres, tableaux denses de suivi avec onglets soulignés, ligne `Total` sur les bilans et tiroir de détail clé-valeur là où l'API expose un détail dédié (`stripe/01`, `02`, `04`, `05`, `08`).
- **Je refuse (à valider) :** Le jargon financier anglophone (`Gross amount`, `Fee amount`, `Authorization`), la profusion simultanée de filtres/colonnes configurables (`Edit columns`, `Give feedback`) qui alourdit la lecture mobile, et le bleu/violet électrique Stripe (`#635BFF`).

---

## 3. Square POS

- **Dossier :** [`square/`](./square/) (7 captures — voir [`INDEX.md`](./INDEX.md#3-square-pos--square-7-captures))
- **Je retiens (à valider) :** Espace caisse immédiat à 2 colonnes sans préambule administratif, gros bouton primaire affichant directement le montant à encaisser (`Charge $244.19`), bascule vers un écran/volet d'encaissement fort contraste séparé de l'édition du panier, commandes tactiles `− / +` et pavés numériques `>= 48 px`, et structure lisible du récapitulatif et du reçu (`square/01`, `02`, `05`, `06`, `07`).
- **Je refuse (à valider) :** Les vignettes photo dans les tuiles de la caisse *(petite vignette acceptée uniquement sur la fiche et la liste du catalogue)*, l'empilement de remises automatiques, pourboires et surcharges carte hors périmètre sénégalais, les modes restauration/beauté et le bleu vif Square (`#006AFF`).

---

## 4. Wave

- **Dossier :** [`wave/`](./wave/) (6 captures **promotionnelles** publiques — voir [`INDEX.md`](./INDEX.md#4-wave--wave-6-captures) ; *en attente de captures réelles de l'application mobile ajoutées par l'utilisateur, notamment l'écran de confirmation d'envoi*)
- **Je retiens (à valider) :** Montant/solde géant en tête avec respiration maximale autour, listes d'opérations et de ventes sur fond uni **sans boîtes imbriquées ni badges colorés** (intitulé + date ou lieu à gauche, montant aligné à droite), une seule question par écran d'encaissement (`Sélectionner le mode de paiement` puis `Total` + gros bouton pleine largeur positionné dans la zone du pouce au-dessus du clavier), et français direct compris au comptoir (`wave/01`, `02`, `03`, `04`).
- **Je refuse (à valider) :** Le cyan/violet de marque Wave et la mascotte pingouin, le bloc QR carte personnel sur les écrans d'administration, et le séparateur de milliers par point (`150.500F`) au profit du format officiel SunuStock `RG-01` avec espace et suffixe `FCFA` (`150 500 FCFA`).
