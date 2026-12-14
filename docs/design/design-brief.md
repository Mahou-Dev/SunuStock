# SunuStock — Brief Design & Architecture Frontend (Casamance)

> **Branche** : `feature/frontend-foundation` (P15) · **Références** : [roadmap.md](../roadmap.md) · [user-stories.md](../user-stories.md) · [permissions-matrix.md](../permissions-matrix.md) · [openapi.md](../openapi.md)

---

## 1. Positionnement produit

**SunuStock** est l'outil de travail quotidien des commerces et grossistes de **Ziguinchor (Casamance)** — quincailleries, pharmacies, dépôts de matériaux et épiceries multi-points de vente.

Contrairement à un back-office générique conçu pour des bureaux climatisés en fibre optique, l'interface répond à quatre contraintes terrain indissociables :

1. **Lisibilité sous forte luminosité et en arrière-boutique sombre** : contrastes stricts **WCAG 2.1 AA** (≥ 4,5:1 pour le texte courant, ≥ 3:1 pour les bordures actives) en thème clair chaud (« Papier latérite / sable ») comme en thème sombre (« Nuit mangrove »).
2. **Smartphone d'entrée de gamme (`360 px`) en conditions 3G / coupures** : zéro défilement horizontal à `360 px`, zones tactiles ≥ `44 × 44 px`, saisie comptoir utilisable au pouce, poids WASM compressé maîtrisé, et architecture prête pour le mode hors-ligne PWA (P18).
3. **Poste comptoir et gestion sur PC (`1440 px`)** : navigation intégrale au clavier (`Ctrl+K` / `⌘K`), compatibilité douchette code-barres **EAN-13**, alignement tabulaire rigoureux des montants en **FCFA**.
4. **Identité territoriale assumée et sobre** : ancrée dans la Casamance — **vert mangrove profond** (`#134E4A`, déjà aligné sur `BRAND_MANGROVE_GREEN_RGB` des exports PDF P12) et **ocre latérite** (`#D97706` / `#B45309`, `BRAND_OCHRE_RGB`), portés par des neutres chauds pierre/sable sans aucun « bleu SaaS » générique.

---

## 2. Personas

### Persona 1 — Awa Diallo, Vendeuse au comptoir (`role: seller`)
- **Contexte d'usage** : comptoir de la *Boutique Centre Ziguinchor* sur smartphone Android `360 px` ou tablette/PC caisse avec douchette USB. Environnement bruyant, files d'attente aux heures de pointe.
- **Tâches critiques** : scanner un article (`EAN-13`) ou rechercher par nom avec fautes de frappe, appliquer une remise plafonnée à `10 %` (`RG-11`), choisir le mode de paiement (`Espèces`, `Wave`, `Orange Money`, `Carte`), encaisser vite sans jamais bloquer le comptoir.
- **Ce qu'elle ne doit jamais voir (`RG-23`, `AN6`, `P12`)** : aucun CUMP, aucune marge brute, aucun montant d'achat fournisseur, ni le stock des dépôts non affectés à son compte. Les alertes de stock apparaissent en bandeau minimaliste non financier sur ses dépôts.

### Persona 2 — Ousmane Sonko, Gestionnaire de stock (`role: stock_manager`)
- **Contexte d'usage** : entrepôt de *Boucotte* ou navette entre deux dépôts sur PC portable (`1280–1440 px`) et tablette (`768 px`).
- **Tâches critiques** : contrôler les écarts d'inventaire, suivre les lots périssables **J-30 / J-7 / expirés** (`FEFO`), réceptionner les bons de commande, lancer des transferts inter-dépôts, traiter les alertes et exporter les listes PDF / `.xlsx` sur ses dépôts affectés (`user_warehouses`, stratégie *fail-closed*).
- **Ce dont il a besoin** : tableaux denses basculables en mode **Compact**, filtres persistants par dépôt et statut, lecture en un coup d'œil des seuils bas (`low_stock`) vs stock vendable, zéro clic inutile.

### Persona 3 — Mamadou Diatta, Admin / Directeur (`role: admin`)
- **Contexte d'usage** : bureau direction sur écran `1440 px` + consultation rapide sur mobile en déplacement.
- **Tâches critiques** : piloter la valorisation du stock au **CUMP**, suivre le CA et la marge HT multi-dépôts, valider ou arbitrer les règlements fournisseurs **Wave sandbox** (litiges, réconciliation, solde des BC), gérer les comptes utilisateurs, leurs affectations dépôts et auditer la piste immuable (`audit_logs`).
- **Ce qu'il attend** : des chiffres **infalsifiables** en police monospace tabulaire, la séparation nette des flux critiques (paiement / audit / litige), et des confirmations explicites avant toute action irréversible.

---

## 3. Principes de design et anti-modèles interdits

### 4 Principes directeurs

| Principe | Traduction concrète dans SunuStock |
| :--- | :--- |
| **1. Clarté immédiate** | Un écran = une intention principale. Titres nets, montants en **FCFA entier** (`RG-01`) alignés à droite avec espace insécable, libellés français sans jargon anglophone brut. |
| **2. Rapidité opérationnelle** | Raccourci global `Ctrl+K` / `⌘K` (navigation + recherche produit/SKU/EAN-13), mise en file transparente du refresh JWT sur erreur `401`, annulation automatique des requêtes obsolètes (`AbortController`). |
| **3. Confiance métier** | États métier explicites (`En attente`, `Payé`, `Litige`, `Stock bas`, `J-7`), séparation stricte des rôles visible dans l'interface (rappel : la sécurité réelle est appliquée côté `sunustock-api`), messages RFC 7807 traduits en actions concrètes. |
| **4. Densité maîtrisée** | Mode **Confort** par défaut (aéré, tactile ≥ `44 px` sur mobile) et mode **Compact** mémorisé pour les gestionnaires devant parcourir de longues listes de mouvements ou de lots sur desktop. |

### Anti-modèles explicitement interdits

- **Aucun tableau gris par défaut** : pas de bordures épaisses `#E5E7EB` ni de zébrage lourd ; surfaces hiérarchisées (`--bg-canvas` / `--bg-surface` / `--bg-subtle`) et séparateurs fins.
- **Aucune grille uniforme de cartes identiques** : les tableaux de bord combinent un bloc synthèse prioritaire, des KPI asymétriques avec tendance et des listes actionnables, plutôt qu'un mur de rectangles jumeaux.
- **Aucun « bleu SaaS » banal** (`#3B82F6` / `#2563EB` / `#6366F1`) : l'identité repose sur le vert mangrove (`#134E4A` / `#2EC4B6`) et l'ocre latérite (`#D97706` / `#F09B24`).
- **Aucune icône incohérente** : un jeu unique SVG inline `24×24`, `stroke-width="1.75"`, `stroke-linecap="round"`, `stroke-linejoin="round"` (style Lucide, licence ISC).
- **Aucune police système brute** : typographie auto-hébergée (`Plus Jakarta Sans` + `JetBrains Mono` en WOFF2 avec `font-display: swap`).
- **Aucune ombre lourde ni espacement approximatif** : élévations par bordure fine + ombre teintée très discrète ; tous les espacements et tailles dérivent d'une grille strictement multiple de `4 px`.

### 3 éléments identitaires propres à SunuStock (anti-modèle générique)

1. **Motif « géométrie d'inspiration casamançaise »** : un liseré supérieur bicolore de `3 px` (`#134E4A` mangrove + `#D97706` ocre latérite) sur le panneau de marque et un motif vectoriel hairline discret à losanges imbriqués (`opacity: 0,04–0,06`, géométrie d'inspiration casamançaise) en arrière-plan du panneau d'accueil et en angle subtil de la carte KPI phare — jamais criard, toujours respectueux de la lisibilité.
2. **Illustrations SVG bicolores sur mesure** : au lieu d'icônes génériques agrandies, les états vides et écrans d'erreur (`403`, hors-ligne, catalogue vide) utilisent des illustrations trait fin bicolores (`vert mangrove` + `ocre latérite`) ancrées dans le métier local (sacs de chantier & faisceau EAN-13, pirogue/lanterne hors-ligne, portail d'entrepôt cadenassé).
3. **Traitement typographique « Grand-Livre FCFA » des chiffres clés** : chaque montant KPI ou total caisse associe des chiffres en `tnum` serrés (`letter-spacing: -0.025em`) à l'unité **`FCFA`** stylisée en petite capitale contrastée (`0.56em`, `font-weight: 600`, `letter-spacing: 0.08em`), soulignée sur la métrique phare par un filet ocre de `24 px` et une pilule de tendance vectorielle.

---

## 4. Ton éditorial en français

- **Registre** : professionnel, concis, direct, exempt d'anglicismes gratuits (*dépôt* au lieu de *warehouse*, *référentiel produits* plutôt que *items*, *acquitter* au lieu de *acknowledge*, *brouillon* au lieu de *draft*).
- **Chiffres et dates** :
  - Monnaie : séparateur de milliers par espace insécable fine/normale + `FCFA` entier (`465 000 FCFA`, jamais `465000.00 XOF` en affichage courant `RG-01`).
  - Quantités : entier si non fractionnable (`12 sacs`), décimal français à virgule si fractionnable (`2,5 kg`).
  - Dates : fuseau **Africa/Dakar (`UTC+0`)**, format court `14 déc. 2026` et horodaté `14/12/2026 14:35`.
- **Micro-copie des erreurs (RFC 7807 → message utilisateur actionnable)** :
  - `401 Unauthorized` : *« Session expirée. Reconnexion en cours… »* (puis redirection `/login` si le refresh échoue).
  - `403 Forbidden` : *« Accès réservé : votre rôle ne permet pas cette action sur ce dépôt. »*
  - `409 Conflict` : message métier précis (ex. *« Ce bon de commande a déjà été modifié ailleurs. Actualisez avant de réessayer. »*).
  - `422 Unprocessable Entity` : mise en surbrillance directe des champs issus de `ProblemDetails.errors[]`.
  - `423 Locked` (verrouillage de compte) : affichage clair de la cause et de l'heure exacte de déblocage en heure locale Dakar (*« Compte temporairement verrouillé après plusieurs tentatives. Réessayez après 14:45. »*).
  - `429 Too Many Requests` / `503 Service Unavailable` : prise en compte de `Retry-After` avec message temporisé (*« Trop de tentatives. Patientez quelques secondes avant de relancer. »*).

---

## 5. Choix technique vérifié (Rust/WASM + CSS)

### Versions exactes vérifiées (crates.io, Trunk local & GitHub Releases au 14 déc. 2026)

| Brique | Version retenue | Vérification réelle observée |
| :--- | :--- | :--- |
| **Compilateur & cible** | `rustc 1.100.1` (`wasm32-unknown-unknown`) | Installé localement |
| **Bundler WASM** | `trunk 0.22.2` | Installé localement (`/home/mahou-dev/.cargo/bin/trunk`) |
| **Framework UI** | `leptos 0.8.23` (CSR) | Dernière version stable (`0.9.0-rc2` en pré-version écartée) |
| **Routeur & Meta** | `leptos_router 0.8.17`, `leptos_meta 0.8.7` | Compatibles `leptos 0.8.x` |
| **Client HTTP / Web API** | `gloo-net 0.8.0`, `gloo-timers 0.4.1`, `gloo-storage 0.4.1`, `web-sys 0.3.107` | Support natif `RequestCredentials::Include` + `AbortSignal` (`reqwasm 0.5.0` abandonné depuis 2022) |
| **CSS Utility** | **Tailwind CSS v4** (`4.3.3` via Trunk `[tools]`, dernière release `v4.3.5`) | Intégration native `<link data-trunk rel="tailwind-css" href="tailwind.css" />` sans Node/npm requis au build |
| **Optimisation WASM** | `wasm-opt` (`version_131`), `wasm-bindgen 0.2.128` | Aligné avec `trunk tools show` (attention : verrouiller `wasm-bindgen = "=0.2.128"` dans le workspace frontend pour éviter tout décalage CLI/crate) |
| **Tests navigateur** | `wasm-bindgen-test 0.3.80` + Google Chrome `156.0` | Headless Chrome disponible localement |

### Justification : composants maison (`frontend/ui`) + Tailwind CSS v4 plutôt qu'une bibliothèque tierce

L'audit des bibliothèques de composants Leptos sur `crates.io` montre qu'aucune ne satisfait nos critères :
- **`thaw 0.4.8`** (dernière maj `2025-08-03`) : dépend de `leptos ^0.7.7` — **incompatible** avec `leptos 0.8.x` et impose un habillage visuel Fluent/Naive UI contraire à la direction artistique Casamance.
- **`leptonic 0.5.0`** (dernière maj `2024-02-01`) : bloqué sur `leptos ^0.6.5`, non maintenu.
- **`singlestage 0.4.1`** (9 129 téléchargements) : porte `leptos ^0.8` mais impose l'esthétique générique shadcn/Basecoat sans tokens Casamance natifs et ajoute un couplage externe pour des primitives simples.
- **`leptos-chartistry 0.2.3`** : dépend de `leptos-use ^0.18` (risque de duplication avec `leptos-use 0.20`), alors que des graphiques SVG inline maison (`Sparkline`, `BarChart`, `LineAreaChart`) restent < 15 Kio et héritent directement de nos tokens CSS et tableaux accessibles `sr-only`.

**Décision retenue** :
1. **`frontend/Cargo.toml`** en workspace frontend dédié (isolé du workspace serveur pour ne pas alourdir les builds backend ni bloquer `cargo sqlx` / `cargo deny` serveur — `trunk` reste autonome dans `frontend/`), comprenant :
   - `frontend/ui` (`sunustock-ui`) : design system pur, tokens CSS, icônes SVG inline, composants accessibles ARIA/clavier, zéro appel réseau.
   - `frontend/app` (`sunustock-app`) : client HTTP typé sur `sunustock-shared` (`default-features = false`), gestion du refresh JWT avec file d'attente anti-tempête de refresh, routeur et gardes RBAC, écrans du socle et `/design-system` (réservé `cfg!(debug_assertions)` ou bascule explicite de dev).
2. **`Tailwind CSS v4` en mode CSS-first (`@theme` + variables CSS)** : zéro configuration JS, scan Rust `@source`, taille CSS purgée minimale (< 15 Kio compressée).

---

## 6. Points d'arbitrage et écarts détectés avant implémentation (Étape 2)

Conformément à la règle P0 « signaler tout manque au lieu de décider en silence », voici les **6 points à valider** avant de coder l'étape 2 :

1. **`FE1` — Emplacement du workspace frontend (`frontend/Cargo.toml` séparé vs membres du `Cargo.toml` racine)** :
   - *Constat* : le `Cargo.toml` racine utilise `sqlx`/`utoipa`/`aws-lc-rs`/`printpdf` et `docker/api.Dockerfile` vérifie le workspace serveur. Placer `frontend/ui` et `frontend/app` dans un **workspace séparé `frontend/Cargo.toml`** référençant `sunustock-shared = { path = "../crates/shared", default-features = false }` garde les cibles WASM (flags `panic = "abort"`, `[profile.release]`, `wasm-bindgen = "=0.2.128"`) 100 % isolées du serveur tout en garantissant **zéro duplication de DTO** via `crates/shared`. Un job CI dédié `frontend-check` validera `fmt`, `clippy --target wasm32-unknown-unknown`, `wasm-bindgen-test` et `trunk build --release`.
2. **`FE2` — Flux Refresh Token JWT côté navigateur (`HttpOnly` cookie vs stockage mémoire + refresh token)** :
   - *Constat* : `POST /api/v1/auth/login` retourne `access_token` + `refresh_token` dans le JSON ET pose aussi le cookie `HttpOnly` ; `POST /api/v1/auth/refresh` accepte le cookie `HttpOnly` (`RefreshRequest { refresh_token: None }`) ou le corps JSON, et `CorsLayer` autorise `allow_credentials(true)`.
   - *Proposition sécurité (OWASP)* : conserver l'`access_token` **exclusivement en mémoire** (signal Leptos dans le client API, **jamais** dans `localStorage`), utiliser `RequestCredentials::Include` pour exploiter le cookie `HttpOnly` sur `/auth/refresh` et `/auth/logout` (avec possibilité de repli configurable en dev cross-origin si nécessaire, jamais en prod), sans exposer de jeton long terme dans le DOM/stockage web.
3. **`FE3` — Page `/design-system` réservée au développement** :
   - *Proposition* : n'enregistrer la route `/design-system` qu'en compilation debug (`#[cfg(debug_assertions)]` avec exclusion du bundle `--release` afin de protéger aussi le budget WASM en production), tout en permettant sa capture visuelle lors de l'étape 3 via `trunk serve` / `trunk build` debug et release mesuré séparément.
4. **`FE4` — Écart backend identifié : absence d'endpoint `GET /api/v1/warehouses`** :
   - *Constat vérifié dans [routes.rs](../../crates/api/src/routes.rs) et [permissions-matrix.md](../permissions-matrix.md)* : aucun endpoint `/api/v1/warehouses` n'existe encore sur `develop` (bien que `US-ADM-03` figure dans la roadmap et que l'en-tête P15 exige un **sélecteur de dépôt** dès la coquille applicative).
   - *Options* :
     - *(Recommandé)* Ajouter dès maintenant un endpoint léger **`GET /api/v1/warehouses`** dans `sunustock-api` + `WarehouseDto` dans `sunustock-shared` (avec test d'intégration + mise à jour `docs/openapi.yaml` & Postman via `cargo xtask api-docs`) : pour l'Admin, retourne tous les dépôts actifs ; pour le Gestionnaire et le Vendeur, retourne uniquement leurs dépôts affectés (`user_warehouses`, fail-closed) ;
     - *(Alternative)* Laisser le sélecteur sur un état vide « Dépôt par défaut » alimenté ultérieurement lors des écrans P16/P17 (ce qui appauvrirait la démonstration de la coquille).
5. **`FE5` — Accès à `SunuStock` API en développement & en production (`Trunk proxy` vs `CORS` / `nginx`)** :
   - *Constat* : Trunk sert par défaut sur `http://127.0.0.1:8080`, port identique au défaut `APP_PORT=8080` de `sunustock-api`.
   - *Proposition* : servir Trunk en dev sur **`127.0.0.1:3000`** avec `[[proxy]] rewrite = "/api/v1/" -> "http://127.0.0.1:8080/api/v1/"` dans `frontend/Trunk.toml` (même origine en dev = cookies `HttpOnly` + zéro problème CORS) et autoriser `API_BASE_URL` optionnel au build pour les déploiements séparés.
6. **`FE6` — Budget WASM et cible Lighthouse mobile** :
   - *Proposition* : viser **≤ 350 Kio compressé (gzip/brotli)** pour le binaire `.wasm` principal (hors polices auto-hébergées ~140 Kio au total pour `Plus Jakarta Sans` + `JetBrains Mono` en sous-ensembles `latin`/`latin-ext` chargées à la demande via `unicode-range`), et un score **Lighthouse mobile ≥ 90** sur *Performance* et *Accessibilité* sur `/login` et `/design-system`.
