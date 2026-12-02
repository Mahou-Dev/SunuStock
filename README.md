# SunuStock

Plateforme de gestion intelligente des stocks pour quincailleries, pharmacies et épiceries de Ziguinchor.

## Architecture & Stack (P0)

- **Langage** : Rust (édition 2024, architecture hexagonale stricte)
- **API** : Axum + Tokio + `tracing` (logs JSON structurés) + OpenAPI (`utoipa`)
- **Base de données** : PostgreSQL 16 + SQLx (`rustls`, migrations dans `migrations/`)
- **Sécurité** : JWT (Access/Refresh) + RBAC (`Administrateur`, `Gestionnaire de stock`, `Vendeur`)
- **Frontend** : Leptos (WASM / PWA hors-ligne) réservé dans `frontend/`
- **Qualité** : `rustfmt`, `clippy -D warnings`, `cargo-deny`, `cargo-audit`, couverture ≥ 60 % (`cargo-llvm-cov`)

## Structure du workspace

| Crate / Dossier | Rôle |
| :--- | :--- |
| `crates/domain` (`sunustock-domain`) | Cœur métier pur (objets-valeurs, agrégats, invariants, ports) |
| `crates/application` (`sunustock-application`) | Cas d'usage et orchestration applicative |
| `crates/infrastructure` (`sunustock-infrastructure`) | Adaptateurs sortants (PostgreSQL/SQLx, config typée, tracing, Wave, notifications) |
| `crates/shared` (`sunustock-shared`) | Contrats DTO sérialisables partagés (compatible `wasm32-unknown-unknown`) |
| `crates/api` (`sunustock-api`) | Binaire serveur HTTP Axum (`/health`, `/ready`, `/api-docs/openapi.json`) |
| `crates/worker` (`sunustock-worker`) | Binaire tâches de fond (alertes seuils & péremption J-30 / J-7) |
| `frontend/` | Dossier réservé au frontend Leptos (WASM + Trunk) |
| `docs/` | User stories, modèle de domaine, UML Mermaid, ADR, matrice RBAC, roadmap |

## Documentation

- [User Stories](docs/user-stories.md)
- [Modèle de domaine & règles de gestion](docs/domain-model.md)
- [Diagrammes UML](docs/uml/README.md)
- [Architecture Decision Records (ADR)](docs/adr/README.md)
- [Matrice des permissions RBAC](docs/permissions-matrix.md)
- [Roadmap 6 sprints](docs/roadmap.md)

## Démarrage rapide

```bash
cp .env.example .env
just up        # Démarre PostgreSQL 16, Mailpit et SunuStock API via Docker Compose
just lint test cov
```
