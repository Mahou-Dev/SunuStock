# SunuStock — Design Tokens & Système Visuel Casamance

> Tous les ratios de contraste ci-dessous ont été calculés selon la formule **WCAG 2.1** de luminance relative.  
> **Source unique des tokens** : [`docs/design/prototype/tokens.css`](prototype/tokens.css) constitue la source de vérité unique consommée directement par `frontend/ui` (y compris via `@theme` Tailwind v4, **sans aucune duplication** de valeurs hexadécimales) et contrôlée en CI par [`scripts/check-design-tokens-contrast.py`](../../scripts/check-design-tokens-contrast.py).  
> Les couleurs primaires et d'accentuation s'alignent directement sur les constantes métier des exports PDF P12 ([crates/domain/src/reports.rs](../../crates/domain/src/reports.rs) : `BRAND_MANGROVE_GREEN_RGB = #134E4A`, `BRAND_OCHRE_RGB = #D97706`).

---

## 1. Palette sémantique & identité Casamance

### Thème clair (`:root`) — « Papier Latérite & Mangrove »

| Rôle du token | Variable CSS | Valeur Hex | Usage |
| :--- | :--- | :--- | :--- |
| **Fond canevas** | `--bg-canvas` | `#F7F5F0` | Fond général sable chaud (évite le blanc clinique fatigant) |
| **Surface carte / tableau** | `--bg-surface` | `#FFFFFF` | Cartes KPI, tableaux, champs, tiroirs, modales |
| **Surface secondaire** | `--bg-subtle` | `#EFECE4` | En-têtes de tableaux, zones hover douces, sélecteurs inactifs |
| **Surface enfoncée / rail** | `--bg-muted` | `#E5E0D5` | Séparateurs marqués, pistes de switch inactives |
| **Texte principal** | `--text-primary` | `#17211E` | Titres, valeurs FCFA, texte principal (encre vert-charbon profonde) |
| **Texte secondaire** | `--text-secondary` | `#475550` | Libellés de champs, sous-titres, métadonnées lisibles |
| **Texte discret** | `--text-muted` | `#596862` | Aides à la saisie, horodatages, colonnes secondaires |
| **Bordure douce** | `--border-subtle` | `#DDD7CA` | Séparateurs de lignes de tableaux, contours de cartes |
| **Bordure active / champ** | `--border-strong` | `#8A8275` | Bordures d'inputs et contrôles (≥ 3:1 WCAG UI) |
| **Primaire (Mangrove)** | `--color-primary` | `#134E4A` | Boutons d'action principale, éléments actifs, anneau de focus |
| **Primaire survol** | `--color-primary-hover` | `#0F3F3C` | État hover / active des boutons primaires |
| **Primaire texte** | `--color-primary-text` | `#134E4A` | Liens, icônes actives, texte accentué sur fond clair |
| **Primaire doux** | `--color-primary-soft` | `#E6F4F1` | Fond d'item de menu sélectionné, pilule active |
| **Primaire doux texte** | `--color-primary-soft-text` | `#0F4541` | Texte sur `--color-primary-soft` |
| **Accent (Ocre latérite)** | `--color-accent` | `#D97706` | Marqueurs identitaires, logo bicolore, CTA texte sombre (`#17211E`) |
| **Accent solide (texte blanc)** | `--color-accent-solid` | `#B45309` | Bouton accent texte blanc (`5,02:1`), indicateur prioritaire |
| **Accent texte** | `--color-accent-text` | `#9A4207` | Liens/chiffres d'emphase ocre sur fond clair |
| **Accent doux** | `--color-accent-soft` | `#FEF3DC` | Fond de badge ocre / alerte modérée |
| **Succès** | `--color-success` | `#166534` | Bouton/état positif (« Payé », « Soldé », « En stock ») |
| **Succès doux / texte** | `--color-success-soft` / `--color-success-text` | `#E8F7EE` / `#14532D` | Badges et bannières de confirmation |
| **Alerte / Seuil** | `--color-warning` / `-soft` / `-text` | `#B45309` / `#FDF2DC` / `#8C4105` | Stock bas, péremption `J-30`, litige ouvert |
| **Danger / Rupture** | `--color-danger` / `-soft` / `-text` | `#B91C1C` / `#FDECEC` / `#991B1B` | Rupture de stock, lot expiré, `J-7`, actions destructrices |
| **Info (Fleuve Casamance)** | `--color-info` / `-soft` / `-text` | `#0E5A6F` / `#E6F3F7` / `#0C4A5B` | Informations système, sync, brouillons (bleu-sarcelle minéral, zéro bleu SaaS) |

### Thème sombre (`[data-theme="dark"]`) — « Nuit Mangrove »

| Rôle du token | Variable CSS | Valeur Hex | Notes |
| :--- | :--- | :--- | :--- |
| **Fond canevas** | `--bg-canvas` | `#0D1513` | Noir-vert profond reposant en arrière-boutique |
| **Surface carte / tableau** | `--bg-surface` | `#131E1B` | Surface élevée par luminance (sans ombres épaisses) |
| **Surface secondaire** | `--bg-subtle` | `#1A2824` | Survols, en-têtes de tableaux, champs surélevés |
| **Surface enfoncée** | `--bg-muted` | `#233530` | Rails, séparateurs épais |
| **Texte principal** | `--text-primary` | `#F2F0EA` | Blanc sable chaud (zéro halo agressif) |
| **Texte secondaire** | `--text-secondary` | `#BCC7C2` | Libellés et colonnes secondaires |
| **Texte discret** | `--text-muted` | `#93A69F` | Métadonnées, placeholders |
| **Bordure douce** | `--border-subtle` | `#263933` | Contours de cartes et séparateurs |
| **Bordure active / champ** | `--border-strong` | `#5F7B72` / `#6B887E` | Bordures d'inputs (≥ 3,7:1 sur surface et subtle) |
| **Primaire (Lagon mangrove)** | `--color-primary` / `-hover` | `#2EC4B6` / `#45D4C6` | Boutons primaires avec encre sombre `#08201E` |
| **Primaire texte / doux** | `--color-primary-text` / `-soft` / `-soft-text` | `#4FD6C7` / `#12332F` / `#7CE8DC` | Liens, focus ring, navigation active |
| **Accent (Ambre latérite)** | `--color-accent` / `-text` / `-soft` | `#F09B24` / `#F7B548` / `#32240E` | CTA secondaire avec encre `#1C1206`, badges accent |
| **Succès** | `--color-success` / `-soft` / `-text` | `#4ADE80` / `#132F1F` / `#6EE79E` | Encre sombre `#082112` sur bouton solide |
| **Alerte** | `--color-warning` / `-soft` / `-text` | `#F59E0B` / `#33250C` / `#FBC455` | Badges et bannières d'avertissement |
| **Danger** | `--color-danger` / `-soft` / `-text` | `#C81E1E` / `#3A171A` / `#FCA5A5` | Encre blanche sur bouton danger solide (`5,74:1`) |
| **Info** | `--color-info` / `-soft` / `-text` | `#4FC3DC` / `#122D36` / `#67D1E8` | Encre `#072029` sur badge solide |

---

## 2. Vérification mathématique des contrastes WCAG 2.1 AA

Seuils requis : **≥ 4,50:1** pour le texte normal (`AA`), **≥ 3,00:1** pour les composants d'interface / bordures de champs (`WCAG 1.4.11`).  
Cette table est **vérifiée automatiquement en script CI** (`python3 scripts/check-design-tokens-contrast.py`) qui lit les variables hexadécimales directement depuis le fichier `tokens.css` et échoue si l'une des **48 paires** passe sous le seuil.

| Paire testée (Avant-plan / Arrière-plan) | Thème | Ratio mesuré | Seuil | Verdict |
| :--- | :---: | :---: | :---: | :---: |
| `#17211E` sur `#F7F5F0` (`text-primary` / `bg-canvas`) | Clair | **15,14:1** | 4,5:1 | ✅ AA / AAA |
| `#17211E` sur `#FFFFFF` (`text-primary` / `bg-surface`) | Clair | **16,50:1** | 4,5:1 | ✅ AA / AAA |
| `#475550` sur `#F7F5F0` (`text-secondary` / `bg-canvas`) | Clair | **7,18:1** | 4,5:1 | ✅ AA / AAA |
| `#475550` sur `#FFFFFF` (`text-secondary` / `bg-surface`) | Clair | **7,83:1** | 4,5:1 | ✅ AA / AAA |
| `#596862` sur `#F7F5F0` (`text-muted` / `bg-canvas`) | Clair | **5,38:1** | 4,5:1 | ✅ AA |
| `#596862` sur `#FFFFFF` (`text-muted` / `bg-surface`) | Clair | **5,86:1** | 4,5:1 | ✅ AA |
| `#596862` sur `#EFECE4` (`text-muted` / `bg-subtle`) | Clair | **4,97:1** | 4,5:1 | ✅ AA |
| `#8A8275` sur `#FFFFFF` / `#F7F5F0` (`border-strong` champs) | Clair | **3,80:1 / 3,48:1** | 3,0:1 | ✅ AA UI |
| `#FFFFFF` sur `#134E4A` / `#0F3F3C` (Bouton primaire) | Clair | **9,48:1 / 11,69:1** | 4,5:1 | ✅ AA / AAA |
| `#134E4A` sur `#FFFFFF` / `#F7F5F0` (`color-primary-text`) | Clair | **9,48:1 / 8,70:1** | 4,5:1 | ✅ AA / AAA |
| `#0F4541` sur `#E6F4F1` (Item actif menu / pilule) | Clair | **9,54:1** | 4,5:1 | ✅ AA / AAA |
| `#FFFFFF` sur `#B45309` (Bouton accent solide) | Clair | **5,02:1** | 4,5:1 | ✅ AA |
| `#17211E` sur `#D97706` (Encre sombre sur Ocre pur) | Clair | **5,18:1** | 4,5:1 | ✅ AA |
| `#9A4207` sur `#FFFFFF` / `#FEF3DC` (`accent-text` / `accent-soft`) | Clair | **6,65:1 / 6,04:1** | 4,5:1 | ✅ AA |
| `#FFFFFF` sur `#166534` / `#14532D` sur `#E8F7EE` (Succès) | Clair | **7,13:1 / 8,23:1** | 4,5:1 | ✅ AA / AAA |
| `#8C4105` sur `#FDF2DC` (Alerte) | Clair | **6,58:1** | 4,5:1 | ✅ AA |
| `#FFFFFF` sur `#B91C1C` / `#991B1B` sur `#FDECEC` (Danger) | Clair | **6,47:1 / 7,28:1** | 4,5:1 | ✅ AA / AAA |
| `#FFFFFF` sur `#0E5A6F` / `#0C4A5B` sur `#E6F3F7` (Info) | Clair | **7,75:1 / 8,63:1** | 4,5:1 | ✅ AA / AAA |
| `#F2F0EA` sur `#0D1513` / `#131E1B` (`text-primary` dark) | Sombre | **16,25:1 / 14,99:1** | 4,5:1 | ✅ AA / AAA |
| `#BCC7C2` sur `#0D1513` / `#131E1B` (`text-secondary` dark) | Sombre | **10,66:1 / 9,83:1** | 4,5:1 | ✅ AA / AAA |
| `#93A69F` sur `#0D1513` / `#131E1B` / `#1A2824` (`text-muted` dark) | Sombre | **7,23 / 6,67 / 5,97:1** | 4,5:1 | ✅ AA |
| `#5F7B72` sur `#131E1B` / `#6B887E` sur `#1A2824` (`border-strong` dark) | Sombre | **3,71:1 / 3,97:1** | 3,0:1 | ✅ AA UI |
| `#08201E` sur `#2EC4B6` / `#45D4C6` (Bouton primaire dark) | Sombre | **7,84:1 / 9,30:1** | 4,5:1 | ✅ AA / AAA |
| `#4FD6C7` sur `#131E1B` / `#7CE8DC` sur `#12332F` (Liens & nav active) | Sombre | **9,58:1 / 9,37:1** | 4,5:1 | ✅ AA / AAA |
| `#1C1206` sur `#F09B24` / `#F7B548` sur `#32240E` (Accent dark) | Sombre | **8,27:1 / 8,36:1** | 4,5:1 | ✅ AA / AAA |
| `#082112` sur `#4ADE80` / `#6EE79E` sur `#132F1F` (Succès dark) | Sombre | **9,75:1 / 9,34:1** | 4,5:1 | ✅ AA / AAA |
| `#FBC455` sur `#33250C` (Alerte dark) | Sombre | **9,31:1** | 4,5:1 | ✅ AA / AAA |
| `#FFFFFF` sur `#C81E1E` / `#FCA5A5` sur `#3A171A` (Danger dark) | Sombre | **5,74:1 / 8,40:1** | 4,5:1 | ✅ AA |
| `#072029` sur `#4FC3DC` / `#67D1E8` sur `#122D36` (Info dark) | Sombre | **8,15:1 / 8,16:1** | 4,5:1 | ✅ AA / AAA |

---

## 3. Typographie & chiffres tabulaires

Les polices sont **auto-hébergées en local** en **4 fichiers WOFF2 variables strictement** (sous `docs/design/prototype/fonts/` puis `frontend/app/assets/fonts/`, zéro appel Google Fonts externe, total **`104 676` octets = `102,22 Kio`**) avec `font-display: swap` et sous-ensembles `latin` + `latin-ext` (support natif des accents français `é, è, ê, à, ç, œ, « »`).

| Fichier WOFF2 variable (SIL OFL 1.1) | Sous-ensemble | Axe variable | Taille exacte | Préchargement (`preload`) |
| :--- | :---: | :---: | :---: | :---: |
| `plus-jakarta-sans-latin-wght-normal.woff2` | `latin` | `wght 200..800` | **27 348 o (`26,71 Kio`)** | **Oui (seule police critique)** |
| `plus-jakarta-sans-latin-ext-wght-normal.woff2` | `latin-ext` | `wght 200..800` | 21 728 o (`21,22 Kio`) | Non (`unicode-range` navigateur) |
| `jetbrains-mono-latin-wght-normal.woff2` | `latin` | `wght 100..800` | 40 404 o (`39,46 Kio`) | Non (`unicode-range` / usage) |
| `jetbrains-mono-latin-ext-wght-normal.woff2` | `latin-ext` | `wght 100..800` | 15 196 o (`14,84 Kio`) | Non (`unicode-range` / usage) |
| **Total (4 fichiers)** | **`latin` + `latin-ext`** | **2 polices variables** | **`104 676 o` (`102,22 Kio`)** | **1 seule requête critique (`26,7 Kio`)** |

### Vérification réelle des chiffres tabulaires (`tnum`) dans les binaires WOFF2
- Inspection OpenType (`table GSUB` décompressée de `plus-jakarta-sans-latin-wght-normal.woff2`) : tags présents = `["calt","ccmp","dnom","frac","liga","locl","numr","pnum","tnum"]`.
- **Conclusion vérifiée** : **Plus Jakarta Sans** supporte nativement **`tnum` (`font-variant-numeric: tabular-nums`)** dans les tableaux, badges et cartes KPI. **JetBrains Mono** (à largeur fixe native) reste dédiée aux références techniques (`SKU`, codes-barres `EAN-13`, lots), aux badges clavier (`Ctrl+K`) et aux colonnes d'écritures financières denses de type grand-livre / caisse comptoir.

### Signature typographique « Grand-Livre FCFA »
Sur les montants phares (`KpiCard`, total caisse comptoir), les chiffres en `tabular-nums` serrés (`-0.025em`) sont suivis d'un élément `<span class="currency-unit">FCFA</span>` (`0.56em`, `font-weight: 600`, `letter-spacing: 0.08em`, couleur `--text-secondary`) et soulignés sur la carte KPI principale par un filet ocre de `24 px × 2 px`.

### Échelle typographique

| Token | Taille (`rem` / `px`) | Line-height | Weight | Letter-spacing | Usage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| `--text-display` | `1.875rem` (`30px`) | `1.18` | `700` | `-0.025em` | Accroche connexion / total caisse géant |
| `--text-h1` | `1.5rem` (`24px`) | `1.25` | `700` | `-0.02em` | Titres de pages |
| `--text-h2` | `1.125rem` (`18px`) | `1.33` | `600` | `-0.01em` | Sections, modales, tiroirs |
| `--text-h3` | `0.9375rem` (`15px`) | `1.4` | `600` | `0` | En-têtes de cartes KPI / blocs |
| `--text-body` | `0.875rem` (`14px`) | `1.5` | `400/500` | `0` | Corps, libellés de formulaires, cellules |
| `--text-sm` | `0.8125rem` (`13px`) | `1.45` | `400/500` | `0` | Tableaux denses, sous-lignes, métadonnées |
| `--text-xs` | `0.75rem` (`12px`) | `1.33` | `500/600` | `+0.01em` | Badges, aides, en-têtes de colonnes |
| `--text-kpi` | `1.625rem` (`26px`) | `1.15` | `700` | `-0.02em` | Valeurs KPI (`tabular-nums`) |

---

## 4. Espacements (grille `4 px`), densité, rayons & élévations

### Espacements
Échelle stricte multiple de `4 px` :
`--space-1: 4px`, `--space-2: 8px`, `--space-3: 12px`, `--space-4: 16px`, `--space-5: 20px`, `--space-6: 24px`, `--space-8: 32px`, `--space-10: 40px`, `--space-12: 48px`, `--space-16: 64px`.

### Densité (`data-density="comfortable"` vs `"compact"`)

| Variable | Mode Confort (défaut) | Mode Compact (bureau dense) |
| :--- | :---: | :---: |
| `--density-row-py` (cellule tableau) | `12px` | `6px` |
| `--density-card-p` (padding carte) | `20px` | `14px` |
| `--density-control-h` (bouton / input desktop) | `40px` (`44px` sur `< 768 px`) | `34px` (`44px` sur `< 768 px`) |
| `--density-gap` (gouttière de grille) | `16px` | `12px` |

### Rayons
- `--radius-xs`: `4px` (badges, touches `Ctrl+K`)
- `--radius-sm`: `6px` (champs, petits boutons)
- `--radius-md`: `8px` (boutons standards, sous-cartes)
- `--radius-lg`: `12px` (cartes KPI, tableaux, modales)
- `--radius-xl`: `16px` (panneau connexion, tiroirs mobiles)
- `--radius-full`: `9999px` (pastilles, avatar, compteurs)

### Élévations subtiles (jamais d'ombres lourdes)
- **Clair** :
  - `--shadow-sm`: `0 1px 2px rgba(23, 33, 30, 0.05)` + bordure `1px solid var(--border-subtle)`
  - `--shadow-md`: `0 4px 12px -2px rgba(23, 33, 30, 0.08), 0 1px 3px rgba(23, 33, 30, 0.04)`
  - `--shadow-lg`: `0 16px 32px -8px rgba(23, 33, 30, 0.14)` (modales / command palette)
- **Sombre** : ombres réduites ; hiérarchie assurée par décalage de luminance (`#0D1513` → `#131E1B` → `#1A2824`) et bordures subtiles `#263933`.

---

## 5. Mouvements, points de rupture & icônes

### Mouvements & accessibilité motrice
- `--duration-fast`: `100ms` (états boutons, focus ring, survol ligne)
- `--duration-base`: `180ms` (tiroir, dropdown, bascule thème)
- `--duration-slow`: `260ms` (apparition modale, barre latérale)
- `--ease-standard`: `cubic-bezier(0.2, 0, 0, 1)`
- **Règle impérative** :
  ```css
  @media (prefers-reduced-motion: reduce) {
    *, *::before, *::after {
      animation-duration: 0.01ms !important;
      animation-iteration-count: 1 !important;
      transition-duration: 0.01ms !important;
      scroll-behavior: auto !important;
    }
  }
  ```

### Points de rupture (`mobile-first`)

| Breakpoint | Largeur min | Comportement de mise en page |
| :--- | :---: | :--- |
| **Base (Mobile)** | `360 px` | `0` scroll horizontal garanti, barre de navigation basse fixe, tableaux convertis en cartes empilées, cibles tactiles ≥ `44 × 44 px`. |
| **`sm`** | `640 px` | Grilles 2 colonnes pour formulaires et KPI secondaires. |
| **`md` (Tablette)** | `768 px` | Barre latérale repliée ou tiroir, champs filtres alignés, en-tête complet. |
| **`lg`** | `1024 px` | Coquille complète Sidebar rétractable + Zone de travail fluide (`max-w-[1440px]`). |
| **`xl` / `2xl`** | `1280 px` / `1440 px` | Vues fractionnées comptoir / fiches détaillées à pleine densité. |

### Jeu d'icônes unique
Un seul style pour toute l'application (zéro emoji UI dans les contrôles) : composants SVG inline dans `frontend/ui/src/icons.rs`, tracés sur grille `viewBox="0 0 24 24"`, `fill="none"`, `stroke="currentColor"`, `stroke-width="1.75"`, `stroke-linecap="round"`, `stroke-linejoin="round"` (inspirés de Lucide, géométrie homogène).

---

## 6. Intégration Tailwind CSS v4 (`@theme`)

```css
@import "tailwindcss";

@theme {
  --font-sans: "Plus Jakarta Sans", ui-sans-serif, system-ui, sans-serif;
  --font-mono: "JetBrains Mono", ui-monospace, monospace;
  --color-canvas: var(--bg-canvas);
  --color-surface: var(--bg-surface);
  --color-subtle: var(--bg-subtle);
  --color-primary: var(--color-primary);
  --color-accent: var(--color-accent);
  --color-success: var(--color-success);
  --color-warning: var(--color-warning);
  --color-danger: var(--color-danger);
  --color-info: var(--color-info);
  --radius-card: var(--radius-lg);
}
```
