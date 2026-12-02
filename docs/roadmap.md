# SunuStock — Roadmap projet (6 sprints d'une semaine)

> **Durée totale** : 6 semaines (6 sprints d'une semaine)  
> **Socle technique P0** : Rust, Architecture hexagonale, Axum, SQLx (PostgreSQL), Leptos (WASM/PWA), JWT + RBAC, OpenAPI (`utoipa`), couverture de tests **≥ 60 %**, CI/CD & Docker.

---

## Vue d'ensemble des jalons

```text
Semaine 1 [Sprint 1] : Socle DevOps, Hexagonal, Auth JWT/RBAC, Dépôts & Audit
Semaine 2 [Sprint 2] : Catalogue (Catégories, Produits, EAN-13, Photos) & Fournisseurs
Semaine 3 [Sprint 3] : Approvisionnement (BC + Réceptions + CUMP) & Stock Multi-dépôts (Transferts, Casse/Vol, Inventaire)
Semaine 4 [Sprint 4] : Ventes Comptoir (FEFO, Remises, Retours) & Worker Alertes (Seuils + J-30/J-7 Email/SMS)
Semaine 5 [Sprint 5] : Paiements Wave Sandbox, Tableau de bord Analytique & Exports PDF/Excel
Semaine 6 [Sprint 6] : Frontend Leptos PWA Hors-ligne (IndexedDB, Sync, Conflits), Tests E2E & Livraison Prod
```

---

## Sprint 1 (Semaine 1) — Socle technique, Authentification, RBAC & Multi-dépôts

### Objectif
Disposer d'un workspace Rust hexagonal industrialisé (CI verte, Docker dev, migrations SQLx), sécurisé par JWT/RBAC, avec gestion des utilisateurs, dépôts et piste d'audit immuable.

### User Stories couvertes
- `US-ADM-01` (Auth JWT Access/Refresh + Argon2id)
- `US-ADM-02` (Gestion utilisateurs, rôles et affectations dépôts)
- `US-ADM-03` (CRUD & archivage dépôts)
- `US-ADM-04` (Socle `audit_logs` immuable + consultation Admin)

### Livrables
- Workspace Cargo 6 crates (`sunustock-domain`, `application`, `infrastructure`, `api`, `worker`, `shared`), `justfile`, `deny.toml`, `rust-toolchain.toml`, CI GitHub Actions (`fmt`, `clippy -D warnings`, `test`, `deny`, `llvm-cov ≥ 60 %`), `docker/compose.dev.yml` (PostgreSQL).
- Configuration typée + logging JSON (`tracing`) + endpoints `/health`, `/ready` et OpenAPI `/api-docs/openapi.json` (`utoipa`).
- Migrations initiales : `users`, `warehouses`, `user_warehouses`, `refresh_tokens`, `audit_logs` (+ trigger PostgreSQL anti-UPDATE/DELETE).
- Extracteur JWT Axum + `AuthorizationService` RBAC (`ADR-0003`) + compte Admin initial (seed configurable).

### Critères de fin de sprint (Definition of Done)
- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo deny check` passent sans erreur.
- [ ] Tests d'intégration sur `/health`, `/ready`, `/auth/login`, rotation refresh token, contrôle `403` par rôle et tentative d'UPDATE sur `audit_logs` bloquée par PostgreSQL.
- [ ] Couverture globale `cargo llvm-cov` **≥ 65 %** sur les crates livrés.
- [ ] Documentation OpenAPI accessible et à jour pour tous les endpoints du sprint.

---

## Sprint 2 (Semaine 2) — Catalogue Produits, Catégories & Fournisseurs

### Objectif
Livrer le référentiel métier complet (familles/sous-familles, produits avec objets-valeurs stricts `Money`, `Barcode` EAN-13, `Quantity`, TVA, conditionnements, photos) et la gestion des fournisseurs.

### User Stories couvertes
- `US-CAT-01` (Catégories 2 niveaux Famille / Sous-famille)
- `US-CAT-02` (CRUD fiches produits + TVA + conditionnement + périssable)
- `US-CAT-03` (Upload/affichage photo produit)
- `US-CAT-04` (Recherche rapide nom/catégorie + lookup EAN-13)
- `US-CAT-05` (Archivage soft-delete produit)
- `US-APP-01` (CRUD & archivage fournisseurs)

### Livrables
- Objets-valeurs du domaine : `Money`, `Barcode` (checksum EAN-13), `Quantity`, `VatRate`, `PackagingConversion`, `PhoneNumber`, `Email` avec tests unitaires exhaustifs.
- Migrations SQLx : `categories`, `products` (index unique partiel EAN-13 + index `pg_trgm` sur `name`), `suppliers`.
- Endpoints REST + schémas `utoipa` pour Catalogue, Upload média local/S3-compatible (abstraction `MediaStorage` port) et Fournisseurs.
- Amorçage du dossier `frontend/` Leptos + Trunk (layout de base, authentification, écran Catalogue connecté à `sunustock-shared`).

### Critères de fin de sprint (Definition of Done)
- [ ] 100 % des règles `RG-01` à `RG-05` et `RG-25` validées par tests unitaires et d'intégration (rejet EAN-13 invalide, rejet catégorie niveau 3, rejet fichier photo > 2 Mo).
- [ ] Recherche par scan code-barres mesurée `< 50 ms` en test sur jeu de données réaliste (1 000+ produits).
- [ ] Compilation WASM (`trunk build`) fonctionnelle sur le shell Leptos consommant `sunustock-shared`.
- [ ] Couverture de tests **≥ 65 %**, CI verte.

---

## Sprint 3 (Semaine 3) — Approvisionnement, Mouvements immuables & Multi-dépôts

### Objectif
Construire le cœur de la gestion matière : bons de commande avec machine à états stricte, réceptions totales/partielles avec recalcul du CUMP, grand livre immuable des mouvements, casse/vol/inventaire et transferts inter-dépôts atomiques.

### User Stories couvertes
- `US-APP-02`, `US-APP-03`, `US-APP-04`, `US-APP-05` (Cycle de vie complet du bon de commande + réceptions partielles + CUMP + annulation)
- `US-STK-01` (Consultation stock par dépôt et par lot)
- `US-STK-03` (Déclaration casse, vol et destruction périmés)
- `US-STK-04` (Ajustement d'inventaire physique)
- `US-STK-05` (Transfert inter-dépôts atomique)

### Livrables
- Migrations SQLx : `stock_batches` (`CHECK available_qty >= 0`), `stock_movements` (trigger anti-UPDATE/DELETE), `stock_transfers`, `purchase_orders`, `purchase_order_lines`, `goods_receipts`.
- Implémentation complète de la stratégie de verrouillage `ADR-0004` (`SELECT ... FOR UPDATE` en ordre canonique anti-deadlock).
- Moteur de calcul CUMP (`RG-10`) et conversion de conditionnement (`RG-05`) dans `sunustock-domain`.
- Écrans Leptos : Bons de commande, Réception, État des stocks multi-dépôts, Transferts & Inventaire.

### Critères de fin de sprint (Definition of Done)
- [ ] Tests unitaires prouvant toutes les transitions légales et illégales de `PurchaseOrder` (`RG-14`, `RG-15`).
- [ ] Tests d'intégration PostgreSQL prouvant l'atomicité d'un transfert (rollback complet si stock source insuffisant), l'immutabilité de `stock_movements` et l'exactitude du CUMP sur réceptions partielles successives.
- [ ] Test de concurrence (`tokio::join!` sur 10 tâches simultanées) sans deadlock ni violation `stock >= 0`.
- [ ] Couverture de tests **≥ 65 %**, CI verte.

---

## Sprint 4 (Semaine 4) — Ventes Comptoir (FEFO), Retours & Moteur d'Alertes (Worker)

### Objectif
Livrer l'encaissement comptoir complet (allocation FEFO automatique, blocage périmés, remises plafonnées par rôle, retours compensatoires) et rendre opérationnel `sunustock-worker` pour les alertes seuil minimum et péremption J-30 / J-7 par Email/SMS.

### User Stories couvertes
- `US-STK-02` (Vente comptoir FEFO + remises + idempotence)
- `US-STK-06` (Retour client / annulation compensatoire)
- `US-ALR-01` (Configuration règles d'alertes par produit × dépôt)
- `US-ALR-02` (Alerte seuil minimum temps réel via Outbox)
- `US-ALR-03` (Job quotidien péremption J-30, J-7 et lots expirés)
- `US-ALR-04` (Centre d'alertes & acquittement)

### Livrables
- Migrations SQLx : `sales`, `sale_lines`, `alert_rules`, `alert_notifications` (clé de déduplication unique).
- Algorithme **FEFO** pur dans `sunustock-domain` + verrouillage SQLx ordonné par `expiry_date ASC` (`RG-09`).
- Binaire `sunustock-worker` opérationnel :
  - Consommateur Outbox (`FOR UPDATE SKIP LOCKED`) vers ports `EmailSender` (SMTP / Mailhog en dev) et `SmsSender` (adaptateur sandbox/configurable).
  - Planificateur quotidien de scan péremption J-30 / J-7 / expirés (`RG-19`).
- Écran caisse comptoir Leptos (optimisé scan douchette + raccourcis clavier) & Centre d'alertes.

### Critères de fin de sprint (Definition of Done)
- [ ] Tests d'intégration validant le FEFO multi-lots, le refus de vente sur lot expiré (`RG-09`), le blocage remise > 10 % pour un Vendeur (`RG-11`), le rejeu idempotent (`RG-21`) et la non-duplication d'alerte seuil bas (`RG-18`).
- [ ] Démonstration de bout en bout : vente faisant passer sous le seuil → alerte générée → email reçu dans Mailpit/Mailhog local + SMS loggué par l'adaptateur sandbox.
- [ ] Couverture de tests **≥ 65 %**, CI verte.

---

## Sprint 5 (Semaine 5) — Paiements Wave Sandbox, Analytique & Exports PDF/Excel

### Objectif
Finaliser les fonctionnalités à forte valeur managériale : règlement fournisseur simulé Wave Sandbox, tableau de bord décisionnel complet et génération d'exports PDF et Excel (`.xlsx`).

### User Stories couvertes
- `US-PAY-01`, `US-PAY-02`, `US-PAY-03`, `US-PAY-04` (Initiation Wave sandbox, webhook HMAC idempotent, gestion litiges, historique)
- `US-APP-06` (Export PDF d'un bon de commande)
- `US-ANA-01` (Tableau de bord : valeur stock CUMP, CA jour/mois, Top 10, tendances)
- `US-ANA-02` (Journal filtrable des mouvements)
- `US-ANA-03` (Exports rapports PDF et Excel `.xlsx`)
- `US-ANA-04` (Analyse des pertes : casse, vol, périmés)

### Livrables
- Migration SQLx : `supplier_payments` (`en_attente`, `payé`, `litige`, `idempotency_key UNIQUE`).
- Adaptateur `WaveSandboxGateway` dans `sunustock-infrastructure` + simulateur/endpoint webhook signé HMAC-SHA256 (`POST /api/v1/webhooks/wave`).
- Requêtes analytiques SQL optimisées (indexation validée par `EXPLAIN ANALYZE`) exposées via `sunustock-api`.
- Générateurs d'exports serveur : `.xlsx` (`rust_xlsxwriter`) et `.pdf` (bons de commande, stock valorisé, mouvements, ventes).
- Écrans Leptos : Tableau de bord graphique, Démarque, Paiements fournisseurs (statuts & litiges), boutons d'export.

### Critères de fin de sprint (Definition of Done)
- [ ] Cycle complet testé : `BC reçu` → paiement Wave `en_attente` → webhook signé `succeeded` → `payé` + `BC soldé` (et scénario `litige → payé` + rejet signature HMAC invalide `401`).
- [ ] Cohérence comptable vérifiée par test : valeur stock dashboard == somme manuelle `qty × CUMP` ; totaux exports PDF/XLSX identiques à l'API.
- [ ] Fichiers `.xlsx` et `.pdf` générés vérifiés non corrompus en tests automatisés.
- [ ] Couverture de tests **≥ 65 %**, CI verte.

---

## Sprint 6 (Semaine 6) — PWA Hors-ligne, Stabilisation, Sécurité & Mise en production

### Objectif
Rendre SunuStock résilient aux coupures réseau de Ziguinchor (PWA hors-ligne + arbitrage des conflits), réaliser les tests de bout en bout et de charge, durcir la sécurité et packager le déploiement Docker complet.

### User Stories couvertes
- `US-STK-07` (Consultation cache & ventes comptoir hors-ligne PWA + synchronisation idempotente)
- `US-STK-08` (Interface d'arbitrage des conflits de stock offline)
- `US-CAT-06` *(Could — si capacité restante)* : Import CSV/XLSX initial du catalogue

### Livrables
- Migration SQLx : `offline_sync_conflicts` + endpoints `POST /api/v1/sales/sync` et arbitrage Gestionnaire/Admin (`ADR-0005`).
- Frontend Leptos PWA complet : `manifest.webmanifest`, Service Worker (Cache-First assets), couche IndexedDB (`catalog_cache`, `offline_sales_outbox`), bandeau d'état réseau + file de synchro visible.
- Packaging production Docker : `docker/Dockerfile.api` (`sunustock/api`), `docker/Dockerfile.worker` (`sunustock/worker`), `docker/Dockerfile.frontend` (`sunustock/frontend` Nginx/Caddy servant le WASM), `docker/compose.prod.yml` avec sauvegardes automatisées PostgreSQL (`pg_dump`).
- Audit final sécurité & qualité : `cargo-deny`, headers HTTP sécurisés (CORS strict, CSP), rate-limiting login, runbook d'exploitation et guide utilisateur commerce.

### Critères de fin de sprint (Livraison finale & critères de réussite du brief)
- [ ] **Scénario hors-ligne validé en conditions réelles** : coupure réseau → 5 ventes comptoir saisies offline → reconnexion → ventes valides synchronisées sans doublon et conflit de stock isolé en `PendingArbitration` sans jamais créer de stock négatif (`RG-06`, `RG-22`).
- [ ] **Conformité P0 intégrale** : architecture hexagonale stricte, Axum, SQLx, Leptos PWA, JWT + RBAC, OpenAPI `utoipa` 100 % documenté, couverture de tests automatisés **≥ 60 %** (cible ≥ 70 % sur `domain` et `application`).
- [ ] **Stack Docker complète** (`sunustock/api`, `sunustock/worker`, `sunustock/frontend`, PostgreSQL) démarre en une commande et passe `/health` et `/ready`.
- [ ] **Démo métier complète** couvrant les 3 typologies (quincaillerie, pharmacie, épicerie) : catalogue, BC → réception → Wave, vente FEFO → alerte seuil/péremption, transfert inter-dépôts, dashboard, exports PDF/Excel et audit trail.
