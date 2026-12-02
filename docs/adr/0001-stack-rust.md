# ADR-0001 : Choix de la stack full-stack Rust (Axum, SQLx, PostgreSQL, Leptos, utoipa)

- **Statut** : Accepté
- **Date** : 2026-12-02
- **Décideurs** : Architecte, DBA, Product Owner (SunuStock)

---

## Contexte

SunuStock équipe des quincailleries, pharmacies et épiceries à Ziguinchor avec des exigences strictes :
- **Fiabilité financière et matière** : zéro erreur d'arrondi (FCFA en centimes), zéro stock négatif, détection stricte des bugs dès la compilation.
- **Empreinte matérielle réduite** : déploiement possible sur des serveurs locaux modestes ou VPS low-cost avec connexion internet intermittente.
- **Partage de contrats typés** entre l'API backend, le worker asynchrone et le client web PWA.
- **Respect des règles P0** imposant Axum, SQLx, Leptos, JWT, OpenAPI (`utoipa`) et une couverture de tests ≥ 60 %.

## Décision

Adopter une **stack unifiée en Rust** (édition 2024, toolchain épinglée via `rust-toolchain.toml`) :
- **API HTTP** : `Axum` sur runtime `Tokio`, middlewares `tower` / `tower-http`, logging structuré JSON via `tracing`.
- **Accès données** : **PostgreSQL** avec `SQLx` (driver `rustls`, requêtes SQL explicites vérifiées à la compilation, migrations versionnées dans `migrations/`).
- **Documentation OpenAPI** : `utoipa` (+ `utoipa-swagger-ui`) générant la spécification OpenAPI directement depuis les types Rust partagés.
- **Frontend PWA** : `Leptos` (compilé en `wasm32-unknown-unknown` avec `Trunk`) consommant directement les DTOs du crate `sunustock-shared`.
- **Worker asynchrone** : binaire dédié `sunustock-worker` sur `Tokio` pour les jobs de péremption (J-30 / J-7) et l'expédition Email/SMS.
- **Qualité & sécurité** : `rustfmt`, `clippy -D warnings` (interdiction `unsafe`, `unwrap`, `expect`, `panic` hors tests), `cargo-deny` et `cargo-llvm-cov` (seuil ≥ 60 %).

## Alternatives écartées

1. **Node.js / TypeScript (NestJS + Prisma) + React** :
   - *Écartée* : consommation mémoire supérieure, absence de typage fort sur l'arithmétique entière sans discipline manuelle, risques de dérive runtime, et non conforme au socle P0.
2. **Backend Rust (Actix-web + Diesel) + Frontend React/TypeScript** :
   - *Écartée* : `Axum` bénéficie d'une intégration native à l'écosystème `Tower` ; `SQLx` permet un contrôle SQL fin indispensable aux verrous `SELECT ... FOR UPDATE` et aux requêtes analytiques PostgreSQL (fenêtres, CUMP, agrégations) sans l'opacité d'un ORM comme Diesel ; dupliquer les types en TypeScript brise le partage natif via `sunustock-shared`.
3. **Base SQLite embarquée** :
   - *Écartée* : insuffisante pour les écritures concurrentes multi-caisses/multi-dépôts et dépourvue des verrous ligne granulaires (`FOR UPDATE SKIP LOCKED`), des triggers robustes et des index partiels avancés de PostgreSQL.

## Conséquences

### Positives
- **Sûreté mémoire et typage strict** : les invariants d'objets-valeurs (`Money`, `Barcode`, `Quantity`) sont vérifiés à la compilation.
- **Zéro dérive API ↔ Frontend** : `sunustock-shared` est compilé aussi bien en natif qu'en WASM.
- **Performance et faible coût d'hébergement** : binaires natifs légers (< 30 Mo en conteneur Docker multi-stage) et latence API très faible.
- **SQL explicite et auditable** : le DBA maîtrise totalement les plans d'exécution, contraintes `CHECK` et transactions ACID.

### Négatives et mitigations
- **Temps de compilation plus élevé** que des langages interprétés → *Mitigation* : découpage en 6 crates modulaires, cache Cargo dans CI et Docker (`cargo-chef` ou couches séparées).
- **Écosystème PDF/Excel Rust moins fourni que Python/Java** → *Mitigation* : sélection précoce de crates matures et maintenus (`rust_xlsxwriter` pour `.xlsx`, `printpdf` / `typst` ou moteur HTML→PDF léger validé en Sprint 5) audités via `cargo-deny`.
- **Courbe d'apprentissage Leptos/WASM** → *Mitigation* : isolation claire dans `frontend/` et prototypage du shell PWA dès le Sprint 3.
