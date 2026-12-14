# SunuStock — Architecture Decision Records (ADR)

Ce dossier recense les décisions d'architecture majeures prises pour **SunuStock**. Chaque ADR documente le contexte, la décision retenue, les alternatives écartées et les conséquences opérationnelles.

| ADR | Titre | Statut |
| :--- | :--- | :---: |
| [0001-stack-rust.md](0001-stack-rust.md) | Choix de la stack full-stack Rust (Axum, SQLx, PostgreSQL, Leptos, utoipa) | Accepté |
| [0002-architecture-hexagonale.md](0002-architecture-hexagonale.md) | Architecture hexagonale (Ports & Adapters) et découpage workspace Cargo | Accepté |
| [0003-auth-jwt-rbac.md](0003-auth-jwt-rbac.md) | Authentification JWT (Access/Refresh) et autorisation RBAC multi-dépôts | Accepté |
| [0004-gestion-concurrence-stock.md](0004-gestion-concurrence-stock.md) | Gestion de la concurrence stock, intégrité FEFO et atomicité PostgreSQL | Accepté |
| [0005-offline-pwa.md](0005-offline-pwa.md) | Stratégie PWA hors-ligne (IndexedDB, synchronisation idempotente et arbitrage de conflits) | Accepté |
| [0006-agilite-cryptographique-et-post-quantique.md](0006-agilite-cryptographique-et-post-quantique.md) | Agilité cryptographique et préparation post-quantique (`X25519MLKEM768`, rotation `kid`, Argon2id versionné, `pq-experimental`) | Accepté |
| [0007-hebergement-frontend.md](0007-hebergement-frontend.md) | Hébergement mono-origine du frontend Leptos WASM via `sunustock-api` et politique CSP | Proposée |
