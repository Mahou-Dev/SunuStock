# Index des références visuelles (Étude privée)

- **Projet :** SunuStock
- **Usage strict :** étude visuelle privée pour préparer la passe de direction artistique. **Aucune image de ce dossier ne doit être intégrée au produit, au dépôt Git ou aux livrables** (les captures `.png` sont exclues par `.gitignore`).
- **Date de capture :** `2026-12-15`
- **Conditions de capture :** navigateur Chrome réel sans authentification ni contournement, viewport bureau `1440 × 900 px` (largeur `>= 1200 px`), sans retouche ni recadrage trompeur.
- **Total retenu :** **31 captures** (`10` Polaris, `8` Stripe, `7` Square POS, `6` Wave).

---

## 1. Polaris (Shopify) — `polaris/` (10 captures)

> Note d'exploration : les anciennes URL `polaris-react.shopify.com` et `polaris.shopify.com/components/...` redirigent désormais officiellement vers la documentation unifiée `shopify.dev/docs/api/app-home/latest/...` (Polaris Web Components & Page Patterns), qui fournit des aperçus interactifs réels en modale étendue.

| Fichier | Écran / État représenté | URL source | Date | Résolution | Points d'analyse UI |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `polaris/01-data-table-stock-badges.png` | `Table` — tableau produits/stock avec badges de statut | `https://shopify.dev/docs/api/app-home/latest/web-components/layout-and-structure/table#configure-columns-for-mobile-list-layout` | 2026-12-15 | 1440 × 900 px | Hiérarchie d'en-tête gris pâle, pastilles sémantiques (`Active`, `Low stock`, `Out of stock`), alignement tabulaire des quantités et prix |
| `polaris/02-index-table-default.png` | `Index table` — état par défaut (recherche, tri, cases à cocher) | `https://shopify.dev/docs/api/app-home/latest/patterns/compositions/index-table` | 2026-12-15 | 1440 × 900 px | Barre recherche + bouton tri intégrés en tête de carte, miniatures produit, colonne numérique alignée à droite, statuts compacts |
| `polaris/03-index-table-selection.png` | `Index table` — état sélection active et barre d'actions groupées | `https://shopify.dev/docs/api/app-home/latest/patterns/compositions/index-table#confirm-bulk-actions-with-modal` | 2026-12-15 | 1440 × 900 px | Case d'en-tête mixte (`-`), surbrillance discrète des lignes cochées, barre `2 of 3 selected` avec actions `Bulk edit` et `Delete` critique |
| `polaris/04-table-loading.png` | `Table` — état de chargement (`loading`) | `https://shopify.dev/docs/api/app-home/latest/web-components/layout-and-structure/table#show-a-loading-state-while-fetching-data` | 2026-12-15 | 1440 × 900 px | Voile inerte léger conservant l'architecture des colonnes et évitant les sauts de mise en page |
| `polaris/05-empty-state-standalone.png` | `Empty state` — état vide autonome avec action primaire | `https://shopify.dev/docs/api/app-home/latest/web-components/feedback-and-status-indicators/empty-state#explain-an-empty-list-and-offer-the-first-action` | 2026-12-15 | 1440 × 900 px | Centrage aéré, icône sobre, titre d'action concret, texte explicatif court, bouton primaire unique |
| `polaris/06-table-empty-state.png` | `Empty state` dans un tableau filtré sans résultat | `https://shopify.dev/docs/api/app-home/latest/web-components/feedback-and-status-indicators/empty-state#show-an-empty-state-inside-a-table` | 2026-12-15 | 1440 × 900 px | Distinction claire entre tableau vide et recherche sans résultat (`No customers match those filters`), invitation à ajuster les filtres |
| `polaris/07-table-filters-search.png` | `Table` — champ de recherche dans le slot `filters` | `https://shopify.dev/docs/api/app-home/latest/web-components/layout-and-structure/table#add-a-search-filter-to-a-table` | 2026-12-15 | 1440 × 900 px | Intégration native du champ de recherche pleine largeur au-dessus de la ligne d'en-tête du tableau |
| `polaris/08-metrics-card-summary.png` | Composition `Metrics card` — ligne KPI à 3 indicateurs et deltas | `https://shopify.dev/docs/api/app-home/latest/patterns/compositions/metrics-card` | 2026-12-15 | 1440 × 900 px | Carte unique divisée par séparateurs verticaux fins, valeur nette + badge variation (`↑ 12%`, `0%`, `↓ 0.8%`) |
| `polaris/09-metrics-bar-sparklines.png` | Composant `Metrics bar` — 3 cartes KPI avec sparklines et comparaison | `https://shopify.dev/docs/api/app-home/latest/web-components/analytics/metrics-bar` | 2026-12-15 | 1440 × 900 px | Titre souligné en pointillés (aide contextuelle), gros montant + variation verte + mini courbe comparée à la période précédente en pointillés |
| `polaris/10-resource-index-template.png` | Modèle complet `Resource index` — page d'index complète | `https://shopify.dev/docs/api/app-home/latest/patterns/templates/resource-index` | 2026-12-15 | 1440 × 900 px | Articulation en-tête de page + boutons secondaires/primaire + état vide illustré + tableau index + lien d'aide en pied de section |

---

## 2. Stripe — `stripe/` (8 captures)

> Toutes les captures Stripe proviennent de la documentation officielle (`docs.stripe.com`) et montrent de vrais écrans ou composants live du Dashboard Stripe, sans visuels marketing.

| Fichier | Écran / État représenté | URL source | Date | Résolution | Points d'analyse UI |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `stripe/01-payments-analytics-overview.png` | Vue `Payments analytics` (modale plein écran) | `https://docs.stripe.com/payments/analytics` | 2026-12-15 | 1440 × 900 px | Navigation par onglets, 3 cartes KPI sélectives (`Payment success rate`, `Accepted payments`, `Accepted volume`) avec deltas colorés, courbe temps réel vs période précédente en pointillés, bouton `Download` |
| `stripe/02-activity-breakdown-table.png` | Rapport `Activity breakdown` — tableau de réconciliation | `https://docs.stripe.com/reports/activity-breakdown` | 2026-12-15 | 1440 × 900 px | Fil d'Ariane, total principal net, bouton `Filter`, `Edit columns` et `Export`, colonnes monétaires alignées à droite et ligne de `Total` en pied de tableau |
| `stripe/03-invoicing-table-actions.png` | Tableau `Invoices` avec onglets de statut et menu d'actions | `https://docs.stripe.com/invoicing/dashboard` | 2026-12-15 | 1440 × 900 px | Onglets de filtrage rapide (`All invoices`, `Draft`, `Outstanding`, `Past due`, `Paid`), CTA primaire `+ Create invoice`, badges de statut lisibles, menu contextuel `•••` (`Download PDF`, `Duplicate`, `Delete` rouge) |
| `stripe/04-balances-summary.png` | Composant live `Soldes` (`Balances`) | `https://docs.stripe.com/connect/supported-embedded-components/balances` | 2026-12-15 | 1440 × 900 px | Carte synthétique haute lisibilité : montant principal fort (`1 370,10 $US`), sous-métriques secondaires (`Disponible`, `Prochain virement`), hiérarchie claire entre action primaire bleue et bouton secondaire |
| `stripe/05-reporting-chart-net-volume.png` | Composant live `Graphique de suivi` — Volume net de vente | `https://docs.stripe.com/connect/supported-embedded-components/reporting-chart` | 2026-12-15 | 1440 × 900 px | Tracé temporel épuré avec grille horizontale discrète, axe monétaire à droite (`-200 $US` à `800 $US`) et tolérance aux valeurs négatives |
| `stripe/06-payments-list-table.png` | Composant live `Payments` — liste filtrable et paginée | `https://docs.stripe.com/connect/supported-embedded-components/payments` | 2026-12-15 | 1440 × 900 px | Onglets `Tout / Litiges`, rangée de puces-filtres (`Montant`, `E-mail`, `Date`, `État`, `Moyen de paiement`), bouton `Exporter`, pastilles `Réussi / Contesté`, pagination `1-10 sur 88 résultats` |
| `stripe/07-payouts-overview-table.png` | Composant live `Virements` (`Payouts`) — KPI + tableau | `https://docs.stripe.com/connect/supported-embedded-components/payouts` | 2026-12-15 | 1440 × 900 px | Combinaison cohérente d'une zone synthèse de solde en tête et du tableau filtrable des virements dans un seul conteneur |
| `stripe/08-payment-details-drawer.png` | Composant live `Détails du paiement` (`Payment details`) | `https://docs.stripe.com/connect/supported-embedded-components/payment-details` | 2026-12-15 | 1440 × 900 px | Panneau latéral/tiroir avec montant fort en tête, actions pleine largeur empilées, grille clé-valeur alignée (`État`, `Date`, `Montant`, `Frais`, `Net`) |

---

## 3. Square POS — `square/` (7 captures)

| Fichier | Écran / État représenté | URL source | Date | Résolution | Points d'analyse UI |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `square/01-retail-mode-item-grid-cart.png` | Caisse Retail — grille d'articles, panier et encaissement | `https://squareup.com/us/en/point-of-sale` (onglet *Retail*) | 2026-12-15 | 1440 × 900 px | Écran comptoir en deux colonnes : recherche + scan code-barres + onglets catégories + grille de tuiles produits à gauche ; panier client, quantités, taxes, `Save cart` et gros CTA `Charge $244.19` à droite ; barre de navigation basse sombre |
| `square/02-standard-mode-checkout-payment.png` | Écran de paiement — total à encaisser et modes de paiement | `https://squareup.com/us/en/point-of-sale` (onglet *All businesses*) | 2026-12-15 | 1440 × 900 px | Vue sombre à fort contraste dédiée à l'encaissement (`Pay $59.13`), récapitulatif détaillé avec remises (`-$6.00`) et taxes, zone de sélection du moyen de paiement à droite (`Tap`, `Insert`) |
| `square/03-services-mode-invoices-list.png` | Écran tablette Factures — métriques + liste filtrée | `https://squareup.com/us/en/point-of-sale` (onglet *Services*) | 2026-12-15 | 1440 × 900 px | Barre latérale de statuts (`All sent`, `Outstanding`, `Paid`, `Draft`), bandeau de 3 totaux KPI en tête, recherche/date, lignes groupées par date avec statuts colorés discrets (`Paid`, `Unpaid`, `Overdue`) |
| `square/04-terminal-checkout-payment-prompt.png` | Terminal Square — invite de paiement (`Tap, Insert or Swipe`) | `https://developer.squareup.com/docs/terminal-api/additional-payment-checkout-features` | 2026-12-15 | 1440 × 900 px | Écran terminal dédié ultra lisible centré sur le montant (`$11.50`), picto sans contact clair, mention de frais optionnelle et retour visuel de lecture carte |
| `square/05-retail-stock-count-keypad.png` | Comptage d'inventaire Retail iPad avec scan et pavé tactile | `https://squareup.com/us/en/point-of-sale/retail` | 2026-12-15 | 1440 × 900 px | Flux comptoir/inventaire en 2 colonnes : flux caméra code-barres + liste SKU sélectionnable à gauche ; article actif + compteur `− 12 +` + gros pavé numérique tactile (`1-9`, `00`, `0`, effacer) et actions `Save draft / Next` à droite |
| `square/06-terminal-itemized-order-confirm.png` | Récapitulatif de commande détaillé avant paiement (`Confirm & Pay`) | `https://developer.squareup.com/docs/terminal-api/take-payments-for-orders` | 2026-12-15 | 1440 × 900 px | Ticket récapitulatif lisible sur fond sombre : montant total en tête, lignes articles + sous-détail remises/frais, bouton d'action unique pleine largeur en bas (`Confirm & Pay`) |
| `square/07-terminal-itemized-receipt.png` | Ticket / reçu détaillé client | `https://developer.squareup.com/docs/terminal-api/take-payments-for-orders` | 2026-12-15 | 1440 × 900 px | Structure typographique de ticket imprimé/numérique : en-tête marchand, référence reçu/autorisation, détail lignes + remises, `Subtotal`, `Total`, moyen de paiement et tableau de ventilation TVA (`Tax Rate / Net / Tax / Total`) |

---

## 4. Wave — `wave/` (6 captures)

> Captures collectées depuis les fiches officielles publiques Wave (Google Play Store Sénégal `hl=fr&gl=SN`, App Store Sénégal, `wave.com/fr/` et `wave.com/fr/business/`), sans aucune connexion à un compte. Note honnête : aucune capture publique des stores ou du site officiel ne montre l'écran post-validation de confirmation réussie ; les principes de confirmation s'appuient donc sur l'épure et la hiérarchie observées dans ces 6 écrans.

| Fichier | Écran / État représenté | URL source | Date | Résolution | Points d'analyse UI |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `wave/01-personal-home-balance-qr.png` | Accueil Wave Personnel (Google Play FR) — solde, QR, accès rapides, historique | `https://play.google.com/store/apps/details?id=com.wave.personal&hl=fr&gl=SN` | 2026-12-15 | 1440 × 900 px | Solde géant dominant (`150.500F`) + œil, 3 accès rapides nets, liste d'opérations épurée sans boîtes ni badges colorés (`Retrait / Dépôt / À Fatou Diallo` + date discrète + montant aligné à droite) |
| `wave/02-personal-send-money-keypad.png` | Envoi d'argent avec pavé numérique tactile (Google Play FR) | `https://play.google.com/store/apps/details?id=com.wave.personal&hl=fr&gl=SN` (visuel 2) | 2026-12-15 | 1440 × 900 px | Un écran = une action (`← Envoyer de l'argent`), lignes minimalistes à filet bas, calcul direct envoyé/reçu, gros bouton pleine largeur `Envoyer` juste au-dessus du pavé tactile 1–9 |
| `wave/03-business-app-portal-sales.png` | Wave Business — portail marchand web & application mobile (`Vendu à Cheick`) | `https://www.wave.com/fr/business/` | 2026-12-15 | 1440 × 900 px | Solde `160.000F` / `560.500F`, CTA unique pleine largeur `SCANNER UN CODE`, liste des ventes terrain ultra lisible sans bordure superflue (`Vendu à Cheick · Jan 04 · Abibata` / `5.000F` à droite) |
| `wave/04-checkout-mobile-cart-pay.png` | Wave Checkout mobile — panier d'achat, choix du mode et bouton payer | `https://www.wave.com/fr/business/` (`checkout-app.svg`) | 2026-12-15 | 1440 × 900 px | Récapitulatif `Panier d'achat · 25.000F total`, lignes articles minimalistes, filet fin, sélecteur radio du moyen de paiement (`Wave`, `Visa/Mastercard`), ligne `Total` et gros bouton pill pleine largeur en bas |
| `wave/05-wave-fr-mobile-home.png` | Aperçu mobile accueil `wave.com/fr/` (`120.000F`) | `https://www.wave.com/fr/` | 2026-12-15 | 1440 × 900 px | Rapport au vide généreux, accès directs à 3 icônes (`TRANSFERT / PAIEMENTS / CRÉDIT`), historique à deux lignes nettes (`Retrait -1.000F / Dépôt 10.000F`) |
| `wave/06-appstore-four-flows-overview.png` | Vue comparée des 4 parcours iOS Wave (`Deposit`, `Send Money`, `Pay bills`, `Buy airtime`) | `https://apps.apple.com/sn/app/wave-mobile-money/id1523884528` | 2026-12-15 | 1440 × 900 px | Cohérence transversale entre écrans mobiles : recherche en tête, listes aérées par catégorie, zéro surcharge de bordures, gros bouton unique en bas |

---

## 5. Visuels et pages écartés (et motifs)

| Référence | URL / Visuel évalué | Motif précis du rejet |
| :--- | :--- | :--- |
| **Polaris** | `https://polaris-react.shopify.com/components/...` et `https://polaris.shopify.com/components/...` | Redirection permanente vers `https://shopify.dev/docs/api/polaris` ; captures réalisées sur la documentation officielle courante `shopify.dev/docs/api/app-home/latest/...` |
| **Stripe** | `https://docs.stripe.com/dashboard/basics`, `/stripe-reports`, `/payments/analytics/disputes`, `/payments/analytics/authentication`, `/payments/analytics/recommendations`, `/radar/analytics`, `/reports/balance`, `/reports/payout-reconciliation`, `/payments/balances`, `/payouts`, `/disputes`, `/tax/reports`, `/data/how-sigma-works`, `/billing/subscriptions/overview`, `/revenue-recognition/reports`, `/products-prices/manage-prices`, `/connect/dashboard`, `/radar/reviews`, `/billing/revenue-recovery/smart-retries` | Pages documentaires purement textuelles sans capture d'interface exploitable |
| **Stripe** | `https://docs.stripe.com/billing/analytics`, `https://docs.stripe.com/disputes/dashboard`, `https://docs.stripe.com/payments/dashboard`, `https://docs.stripe.com/revenue-recovery*`, `https://docs.stripe.com/get-started/account/connect-platforms` | Pages inexistantes (`404 Page not found`) |
| **Stripe** | `https://docs.stripe.com/payments/analytics/acceptance` et `/payments/analytics/payment-methods` | Ne contiennent qu'un bandeau de filtres isolé (1664 × 248 px / 2625 × 480 px), insuffisant pour illustrer un écran de tableau de bord |
| **Stripe** | `https://docs.stripe.com/payments/analytics/optimization` et `https://docs.stripe.com/workbench` | Vignettes encastrées trop petites par rapport à la colonne de prose (`optimization` sans modale zoom ; `workbench` visuel décoratif partiellement rogné sans chiffres exploitables) |
| **Stripe** | `https://docs.stripe.com/connect/supported-embedded-components/disputes-list` | Structure quasi identique à `06-payments-list-table.png` ; écarté pour éviter la redondance dans la limite de 8 captures |
| **Stripe** | `https://stripe.com/en-fr/payments`, `https://stripe.com/en-fr/billing`, `https://stripe.com/en-fr/radar`, `https://stripe.com/en-fr/sigma` | Pages marketing/produit : visuels promotionnels en vagues/dégradés, cartes promotionnelles clients, redondance avec `01-payments-analytics-overview.png`, ou zone graphique en état de chargement semi-transparent (`Building chart / Loading data` sur `sigma.png`) sans valeurs lisibles |
| **Square POS** | `https://squareup.com/us/en/point-of-sale` (section `PD07327-features-*`) | Photos lifestyle ou matériel posé en biais (`Take any payment`, `Sell anything`) avec interface minuscule/inclinée et illisible |
| **Square POS** | `https://squareup.com/us/en/point-of-sale` (onglets *Food & beverage* et *Beauty*) | Plan de salle restauration (`Tables`) et agenda de rendez-vous salon : hors périmètre commerce/quincaillerie de SunuStock |
| **Square POS** | `https://squareup.com/us/en/point-of-sale/retail` (`PD07350_-_USEN_SimplifyCheckout-Mobile.png`) | Affiche un écran système iOS Apple Pay / Tap to Pay générique plutôt que l'interface caisse/panier Square |
| **Square POS** | `https://squareup.com/us/en/point-of-sale/retail` (`PD07351` capture tardive) | Timeout Chrome lors de la capture de la section (probablement dû à une animation continue en page) ; les 7 captures déjà collectées couvrant l'ensemble des flux requis |
| **Square POS** | `https://squareup.com/help/us/en/article/6255-x2-accept-payments-on-your-square-register` | Contient uniquement des schémas de câblage/station d'accueil matériels (`X2b_Docked`), sans écran logiciel POS exploitable |
| **Square POS** | `https://squareup.com/help/us/en/article/5097-...`, `8334-set-up-item-grid`, `8238-build-your-customer-s-cart-...`, `https://developer.squareup.com/docs/terminal-api/advanced-features/issue-receipts`, `.../square-terminal-payments` | Articles purement textuels sans capture d'écran logiciel |
| **Square POS** | `https://apps.apple.com/us/app/square-for-retail-pos/id1163981557?platform=ipad` | Page inexistante (`404`) |
| **Square POS** | `https://apps.apple.com/us/app/square-point-of-sale-pos/id335393788?platform=ipad` | Fiche App Store avec gros titres promotionnels au-dessus des écrans ; les captures directes plus propres de `squareup.com` et `developer.squareup.com` ont été privilégiées |
| **Square POS** | `https://developer.squareup.com/docs/terminal-api/advanced-features/custom-workflows/confirmation` (`confirmation_screen_marcom`) | Écran plus haut que le viewport (`1026 × 1684 px`), rogné à l'écran et orienté consentement marketing plutôt que récapitulatif de commande |
| **Wave** | `https://www.wave.com/fr/business/` (section *Collecte*, `collections.png`) | Photographie lifestyle en guichet d'agent Wave, ne montrant aucune interface applicative exploitable |
| **Wave** | `https://www.wave.com/fr/business/` (section *Paiements en masse*, `business-portal-bulkpay.svg`) | Tableau skeleton/grisé de paiement en masse d'entreprise hors périmètre quincaillerie comptoir et données illisibles à cette échelle |
