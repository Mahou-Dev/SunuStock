# SunuStock — Inventaire des Composants (`frontend/ui`)

> Tous les composants résident dans le crate pur **`sunustock-ui`** (`frontend/ui`), sans couplage HTTP ni état métier global.  
> Règles transversales : focus visible (`outline: 2px solid var(--focus-ring); outline-offset: 2px`), navigation clavier intégrale, cibles tactiles ≥ `44 × 44 px` sur `< 768 px`, support natif clair/sombre et densité confort/compact.

---

## Synthèse des 17 familles de composants

| # | Composant(s) | Variantes / Tailles | États obligatoires | Contrat Accessibilité (ARIA / Clavier) |
| :---: | :--- | :--- | :--- | :--- |
| 1 | **`Button` / `IconButton`** | `Primary`, `Secondary`, `Accent`, `Ghost`, `Danger` · `Sm`, `Md`, `Lg` | `default`, `hover`, `focus-visible`, `active`, `disabled`, `loading` (spinner intégré sans saut de largeur) | `<button type="button\|submit">`, `aria-disabled` / `disabled`, `aria-busy` en chargement, `aria-label` obligatoire sur `IconButton` |
| 2 | **`TextField` / `NumberField` / `PasswordField` / `SearchField` / `Textarea`** | `Md`, `Lg` · préfixe/suffixe (`FCFA`, icône scan) | `default`, `focus`, `error` (message RFC 7807 lié), `disabled`, `readonly` | `<label for=...>`, `aria-invalid`, `aria-describedby` vers erreur/aide ; `PasswordField` propose bascule Afficher/Masquer (`aria-pressed`) + jauge de force 4 niveaux |
| 3 | **`Select` / `Combobox`** | Natif stylé (`Select`) + recherche filtrable clavier (`Combobox`) | `default`, `open`, `highlighted`, `selected`, `empty`, `error`, `disabled` | `Combobox` : `role="combobox"`, `aria-expanded`, `aria-activedescendant`, `↑`/`↓`/`Enter`/`Escape` |
| 4 | **`Switch` / `Checkbox` / `RadioGroup`** | Taille unique alignée grille `4 px` | `checked`, `unchecked`, `focus-visible`, `disabled` | `Switch` utilise `role="switch"` + `aria-checked`, déclenché par `Space`/`Enter` |
| 5 | **`Tabs`** | `Underline` (fiches produits, synthèses), `Segmented` (mobile comptoir / séries) | `active`, `inactive`, `hover`, `disabled` | `role="tablist"`, `role="tab"`, `role="tabpanel"`, `aria-selected`, navigation flèches `←`/`→`/`Home`/`End` |
| 6 | **`Badge` / `StatusPill`** | `Neutral`, `Primary`, `Accent`, `Success`, `Warning`, `Danger`, `Info` · `Sm`, `Md` | Statique ou avec point indicateur | Texte explicite toujours présent (jamais la couleur seule pour porter le sens, ex. `Stock bas`, `J-7`, `Litige`) |
| 7 | **`DataTable`** | En-tête sticky, colonnes triables, pagination par curseur, densité `Confort`/`Compact` | `ready`, `loading` (squelettes), `empty` (`EmptyState`), `error` | `<table>` sémantique (`<th scope="col">`, `aria-sort`), montants en `tabular-nums` alignés à droite ; **sous `768 px`**, bascule en pile de cartes structurées pour garantir `0` scroll horizontal |
| 8 | **`KpiCard`** | `Hero` (filet ocre identitaire `24 px`, motif de géométrie d'inspiration casamançaise subtil en coin), `Standard`, `Compact` | `ready`, `loading`, `error` | Traitement « Grand-Livre FCFA » (`tabular-nums` + petite capitale `FCFA` contrastée), delta coloré + flèche vectorielle (`↑`/`↓`) + texte lisible pour lecteurs d'écran |
| 9 | **`Sparkline` / `BarChart` / `LineAreaChart`** | SVG inline réactif (`viewBox` fluide), axes FCFA / jours Dakar | `ready`, `loading`, `empty` | `role="img"` + `aria-label` synthétique + infobulles clavier / survol + résumé textuel/table `sr-only` pour lecteurs d'écran |
| 10 | **`Dialog` / `ConfirmDialog`** | `Sm` (`420 px`), `Md` (`560 px`), `Lg` (`720 px`) · confirmation standard ou destructrice | `open`, `closing`, `submitting` | `role="dialog"`, `aria-modal="true"`, `aria-labelledby`, **piège à focus (`Tab`/`Shift+Tab`)**, fermeture `Escape`, restitution automatique du focus à l'élément déclencheur |
| 11 | **`Drawer`** | Latéral droit desktop (`400–480 px`), feuille basse sur mobile (`< 640 px`) | `open`, `closing` | Mêmes garanties de focus trap et `Escape` que `Dialog` ; utilisé pour filtres mobiles, panneau d'alertes rapides et fiche synthétique |
| 12 | **`ToastProvider` / `Toast`** | `Info`, `Success`, `Warning`, `Danger` (pile max 4 en bas à droite desktop / haut mobile) | `visible`, `dismissing` | `role="status"` (`aria-live="polite"`) pour Info/Succès, `role="alert"` (`aria-live="assertive"`) pour Erreur/Alerte ; bouton Fermer explicite |
| 13 | **`CommandPalette`** | Modale centrée déclenchée par `Ctrl+K` / `⌘K` ou bouton recherche en-tête | `closed`, `typing`, `results`, `empty` | Filtrage temps réel routes + recherche rapide catalogue/SKU/EAN-13 ; `↑`/`↓` pour naviguer, `Enter` pour ouvrir, `Escape` pour fermer |
| 14 | **`EmptyState`** | Compact (dans carte) ou Pleine page (`catalogue`, `hors-ligne`, `403`, `404`) | — | Illustrations SVG bicolores sur mesure (mangrove + ocre latérite : sacs & scanner, lanterne hors-ligne, portail verrouillé, `aria-hidden="true"`), titre clair, explication courte, 1 bouton d'action primaire |
| 15 | **`Skeleton`** | `Line`, `Circle`, `Card`, `TableRows(n)` | Animation douce pulsée | `aria-busy="true"` sur conteneur parent, animation arrêtée si `prefers-reduced-motion: reduce` |
| 16 | **`OfflineBanner`** | Bandeau persistant discret ambre/info | `online` (masqué), `offline` (visible), `syncing` | `role="status"` `aria-live="polite"` ; affiche statut réseau réel (`navigator.onLine` + événements navigateur) et compteur d'opérations en attente (prêt P18) |
| 17 | **`AppShell` / `PageErrorState`** | `Sidebar` rétractable desktop + `BottomTabBar` mobile (`4` entrées max + « Plus ») + `TopBar` | État sidebar replié/déplié mémorisé ; pages `403`, `404`, `500` | Lien d'évitement *« Aller au contenu principal »* (`SkipLink`), `<nav aria-label="Navigation principale">`, `<main id="main-content" tabindex="-1">`, en-tête structuré |

---

## Détails d'ergonomie clés

### 1. Adaptation automatique des `DataTable` sur mobile (`360 px`)
Plutôt que d'enfermer l'utilisateur mobile dans un tableau tronqué ou un scroll horizontal pénible :
- Dès `>= 768 px` : rendu `<table>` classique aligné à droite sur les nombres (`Qté`, `CUMP`, `Montant FCFA`), en-tête sticky.
- Sous `768 px` : chaque ligne devient une **carte d'information dense** en CSS Grid/Flex (`Nom + badge statut` en haut, `SKU / Dépôt` en ligne secondaire, `Quantité` et `Montant FCFA` en ligne inférieure alignée), sans aucune perte de colonne essentielle.

### 2. Saisie de mot de passe et verrouillage (`PasswordField`)
Lors du changement de mot de passe (`POST /api/v1/auth/change-password`) ou de la création utilisateur par l'Admin, `PasswordField` affiche en temps réel la conformité à la politique backend :
- ≥ `10` caractères, majuscule, minuscule, chiffre, caractère spécial, et absence de la partie locale de l'email.
- Restitution visuelle (4 barres colorées) **et** textuelle lisible (*« Niveau : Moyen — ajoutez un chiffre ou un caractère spécial »*) liée via `aria-describedby`.

### 3. Protection du secret financier côté interface (`RBAC` UI)
Le composant `MoneyDisplay` accepte `Option<i64>` :
- Si `None` (cas du Vendeur recevant `avg_purchase_price_centimes: None` de `sunustock-api`), le composant n'est pas rendu ou l'onglet/colonne est totalement masqué côté routeur/tableau. Aucun `"0 FCFA"` trompeur n'est jamais affiché à la place d'une donnée masquée.

### 4. Cloche d'alertes & Sélecteur de dépôt dans la `TopBar`
- **Sélecteur de dépôt** : affiché dès que l'utilisateur a accès à un ou plusieurs dépôts (`Tous les dépôts` possible pour l'Admin ; liste restreinte à ses dépôts affectés pour Gestionnaire / Vendeur). Si un Gestionnaire/Vendeur n'a aucun dépôt affecté (*fail-closed* `RG-23`), un état d'avertissement clair l'invite à contacter l'administrateur.
- **Cloche d'alertes** : ouvre un `Drawer` listant les alertes ouvertes (pour le Vendeur, uniquement le DTO minimal sans coût `SellerAlertBannerDto`) avec compteur badge `danger` si alertes critiques (`out_of_stock` / `expiry_j7` / `expired`).
