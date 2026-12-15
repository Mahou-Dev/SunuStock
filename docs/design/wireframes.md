# SunuStock — Wireframes & Flux Écrans Clés

> Représentations structurelles des 5 écrans pivots aux points de rupture **`1440 px` (Desktop)**, **`768 px` (Tablette)** et **`360 px` (Mobile)**, avec leurs variations par rôle (**Vendeur**, **Gestionnaire**, **Admin**).

---

## Architecture de navigation globale (`AppShell`)

```mermaid
flowchart LR
    Login["/login (Public)"] -->|"JWT + /auth/me"| Guard{"Rôle & Gardes"}
    Guard -->|"Vendeur"| SellerNav["Vente comptoir / Catalogue / Alertes dépôt"]
    Guard -->|"Gestionnaire"| ManagerNav["Tableau de bord / Catalogue / Stock / Achats / Alertes / Exports"]
    Guard -->|"Admin"| AdminNav["Vue complète + Paiements Wave + Utilisateurs + Dépôts + Audit"]
    Guard -->|"Accès refusé"| Page403["403 Accès restreint"]
```

---

## 1. Connexion (`/login` & Changement de mot de passe)

### Desktop (`1440 px`) — Layout asymétrique 2 colonnes (45 % / 55 %)
```text
+----------------------------------+------------------------------------------+
|  PANNEAU IDENTITE CASAMANCE      |  CARTE FORMULAIRE CENTREE                |
|  Fond #134E4A + motif géométrique |  Liseré bicolore 3px (#134E4A / #D97706) |
|  5% opacite + filet #D97706      |  Fond #FFFFFF sur #F7F5F0                |
|                                  |                                          |
|  [Logo SunuStock]                |  [Bascule theme clair/sombre]            |
|  "Gerez vos stocks en toute      |  Connexion a votre espace                |
|   serenite a Ziguinchor."        |  Saisissez vos identifiants SunuStock.   |
|                                  |                                          |
|  * Ventes comptoir FEFO rapides  |  [ Banniere alerte / erreur si 401/423 ] |
|  * Alertes seuils & J-30 / J-7   |  Adresse email : [ admin@exemple.sn    ] |
|  * CUMP & paiements Wave suivis  |  Mot de passe  : [ ............  (Oeil) ] |
|                                  |                                          |
|  Indicateur etat API (/health)   |  [      Se connecter (Primaire)      ]   |
|  v0.1.0 - Africa/Dakar           |  Besoin d'aide ? Contactez votre Admin.  |
+----------------------------------+------------------------------------------+
```

### Mobile (`360 px`) & Tablette (`768 px`)
- **360 px** : panneau gauche masqué et remplacé par un bandeau compact `Logo SunuStock` + sous-titre en haut ; carte formulaire plein écran (`padding: 20px`), boutons hauteur `48 px`, zéro débordement horizontal.
- **États spéciaux obligatoires** :
  - **423 Compte verrouillé** : encart `Danger` explicite indiquant le motif et l'heure de fin de blocage (`locked_until` formaté en heure de Dakar).
  - **429 Limiteur de débit** : encart `Warning` utilisant l'en-tête `Retry-After`.
  - **Premier login / Changement de mot de passe** : modale ou écran dédié avec `PasswordField` et indicateur visuel + textuel de robustesse (`>= 10` caractères, complexité).

---

## 2. Tableau de bord (`/`)

### Desktop (`1440 px`) — Vue Gestionnaire / Admin (hiérarchie asymétrique)
```text
+------------------------------------------------------------------------------+
| [Sidebar] | TOPBAR: [Ctrl+K Rechercher...] [Depot: Tous v] [Cloche (3)] [M]  |
+-----------+------------------------------------------------------------------+
|           | [Bandeau Offline si hors-ligne]                                  |
| Accueil   | Tableau de bord  -  Ziguinchor           [Periode: 30 jours v]   |
| Catalogue |                                                                  |
| Comptoir  | +-------------------------------+  +--------------+ +----------+ |
| Stock     | | VALEUR STOCK (CUMP)           |  | CA DU JOUR   | | MARGE HT | |
| Achats    | | 48 650 000 FCFA   (+4,2%)     |  | 1 245 000    | | 18,4 %   | |
| Alertes   | | Sparkline 7j / 142 refs       |  | FCFA (18 vt) | | +214 500 | |
| Analytics | +-------------------------------+  +--------------+ +----------+ |
| Paiements |                                                                  |
| Exports   | +-----------------------------------+  +-----------------------+ |
| Admin     | | EVOLUTION CA & QUANTITES (MA7/30) |  | PRIORITES DU JOUR     | |
|           | | Graphique SVG ligne/aire FCFA     |  | [!] 2 Ruptures stock  | |
| [Replier] | | Legende + table accessible sr-only|  | [!] 1 Lot expire J-5  | |
|           | +-----------------------------------+  | [>] 3 BC a recevoir   | |
+-----------+----------------------------------------+-----------------------+-+
```

### Variations par rôle & breakpoints
- **Vendeur (`seller`)** : le grand bloc `Valeur Stock (CUMP)` et `Marge HT` **disparaissent complètement** ; remplacés par `Mes ventes du jour` (`scope = seller_own`), un bouton d'accès direct **`Ouvrir la caisse comptoir`**, et le bandeau d'alertes minimal de ses dépôts (zéro CUMP/marge).
- **Tablette (`768 px`)** : Sidebar repliée en icônes (`64 px`), carte principale `Valeur Stock` pleine largeur au-dessus des 2 KPI secondaires côte à côte, graphique et priorités empilés.
- **Mobile (`360 px`)** : En-tête condensé (`Sélecteur dépôt` + `Cloche` + `Menu`), KPI empilés en 1 colonne (valeurs tabulaires à gauche, delta à droite), barre d'onglets fixe en bas (`Accueil`, `Comptoir`, `Catalogue`, `Stock`, `Plus`).

---

## 3. Liste produits (`/catalog`)

```mermaid
flowchart TD
    Top["Barre d'outils : Recherche / Scan EAN-13 + Categorie + Statut + Depot + Densite"] --> Body{"Largeur ecran"}
    Body -->|">= 768 px"| Table["DataTable sticky : Photo | SKU / EAN-13 | Produit | Stock vendable | Seuil | Prix TTC | (CUMP) | Statut"]
    Body -->|"< 768 px"| Cards["Cartes empilees 360px : Nom + Badge statut / SKU + Categorie / Stock vendable + Prix FCFA"]
    Table -->|"Clic ligne / Entree"| Detail["/catalog/{id} Fiche produit"]
    Cards -->|"Tap carte"| Detail
```

### Règles visuelles & RBAC
- **Colonnes numériques** (`Stock`, `Seuil`, `Prix TTC`, `CUMP`) strictement alignées à droite en `JetBrains Mono` `tabular-nums`.
- **Colonne CUMP** : affichée uniquement pour `admin` et `stock_manager`, supprimée du tableau et des cartes pour `seller`.
- **Statuts** : pilule `Normal` (Vert), `Stock bas` (Alerte Ocre — quantité totale ≤ seuil), `Rupture` (Danger Rouge — quantité = 0).
- **Pagination** : curseur keyset (*« Afficher plus »* / *« Page suivante »*) sans saut de scroll.

---

## 4. Écran de vente comptoir / POS (`/sales/new`)

### Desktop (`1440 px`) — Split asymétrique `58 %` Catalogue / `42 %` Panier FEFO
```text
+----------------------------------------+-------------------------------------+
| CAISSE COMPTOIR  (Depot: Centre)       | PANIER COURANT (3 articles)         |
| [Scan code-barres EAN-13 / Nom (F2)]   |                                     |
| [Tous] [Ciment] [Peinture] [Quincaill.]| 1. Ciment 50kg (CEM II)      4 650  |
|                                        |    Lot B-09 (FEFO)   [- 2 +]  [0%]  |
| +----------------+ +-----------------+ |    Sous-total :          9 300 FCFA |
| | Ciment 50kg    | | Fer a beton 12  | |                                     |
| | 4 650 FCFA     | | 5 200 FCFA      | | 2. Fer a beton 12mm          5 200  |
| | Dispo: 42 sacs | | Dispo: 8 barres | |    Remise (max 10%) : [ 5 ] %       |
| +----------------+ +-----------------+ |                                     |
| +----------------+ +-----------------+ | ----------------------------------- |
| | Peinture 15L   | | Disque meule    | | Mode: [Cash] [Wave] [OM] [Carte]    |
| | 24 500 FCFA    | | 1 800 FCFA      | | TOTAL TTC :          14 240 FCFA    |
| | [Stock bas: 3] | | Dispo: 19 u     | | [  Encaisser (Ctrl+Enter)  ]        |
+----------------------------------------+-------------------------------------+
```

### Mobile (`360 px`) & Tablette (`768 px`)
- **360 px** : barre de scan toujours collée en haut + onglets segmentés `[ Catalogue ] [ Panier (3) ]` + barre d'encaissement collée au-dessus de la navigation (`TOTAL : 14 240 FCFA` + bouton `Encaisser`) pour zéro scroll perdu.
- **Sécurité métier UX** : si `role == seller` saisit une remise `> 10 %` (`1000 bps`), le champ affiche immédiatement l'aide explicative `RG-11` (*« Plafond Vendeur : 10 % max »*) avant même l'envoi réseau. Un lot expiré n'est jamais sélectionnable.

---

## 5. Fiche produit (`/catalog/{id}`)

### Desktop (`1440 px`) & Tablette / Mobile
```text
+------------------------------------------------------------------------------+
| <- Catalogue / Ciment & Gros oeuvre                                          |
| [Photo 72x72] CIMENT PORTLAND CEM II 32.5R 50KG            [ Modifier ] [...] |
|               SKU: PRD-CIM-50KG | EAN: 4006381333931       (Badge: En stock) |
+------------------------------------------------------------------------------+
| Onglets: [Stock & Lots (FEFO)] [Mouvements] [Tarifs & Unites] [Alertes]      |
+------------------------------------------------------------------------------+
| Repartition par depot (cloisone selon role) :                                |
| - Boutique Centre :   42,00 sacs   (vendable)  |  Seuil alerte : 10 sacs     |
| - Entrepot Boucotte : 118,00 sacs  (vendable)  |  En commande   : 40 sacs     |
|                                                                              |
| Detail des lots actifs (si perissable) :                                     |
| Lot LOT-2026-01 | Expire 28 dec. 2026 | [Badge J-7] | Dispo : 8,00 u          |
+------------------------------------------------------------------------------+
| (Bloc visible Admin / Gestionnaire uniquement, absent pour Vendeur)          |
| Valorisation : CUMP 4 100 FCFA | Prix TTC 4 650 FCFA | TVA 18 % | Marge ~13% |
+------------------------------------------------------------------------------+
```

- **Mobile (`360 px`)** : l'en-tête empile la vignette + titre + SKU/EAN, les onglets défilent horizontalement dans leur propre conteneur `overflow-x-auto` (jamais la page entière), et les tableaux de lots/mouvements utilisent la vue carte dense.
- **Vendeur (`seller`)** : onglet `Alertes` en lecture/édition masqué (seul l'état de stock de son dépôt est consultable) et bloc `Valorisation / CUMP` totalement omis.

---

## 6. Intégration des 3 signatures visuelles Casamance & prototype

Le prototype HTML/CSS statique livré sous [`docs/design/prototype/`](prototype/) matérialise ces maquettes avec :
1. **Liseré & géométrie d'inspiration casamançaise** : barre supérieure bicolore `3 px` (`#134E4A` / `#D97706`) sur la carte de connexion et le panier comptoir, plus motif géométrique losangique discret sur le panneau d'accueil et l'angle de la carte KPI phare `Valeur du stock vendable`.
2. **Traitement « Grand-Livre FCFA »** : montants clés en `tabular-nums` serrés avec petite capitale `FCFA` (`0.54em`) et filet ocre (`28 px × 2 px`).
3. **Illustrations SVG bicolores** : état vide « Aucun litige de paiement ouvert » sur le tableau de bord.

Captures vérifiées dans [`docs/design/prototype/screenshots/`](prototype/screenshots/) en clair et sombre aux largeurs `360 px`, `768 px` et `1440 px`.
