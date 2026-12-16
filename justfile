set dotenv-load := true

cov_min := env_var_or_default("COV_MIN_LINES", "60")

# Affiche la liste des recettes disponibles
default:
    @just --list

# Démarre la stack de développement (postgres, mailpit, api)
up:
    docker compose up -d --build

# Démarre la stack complète avec les outils d'administration (pgadmin)
up-tools:
    docker compose --profile tools up -d --build

# Arrête les conteneurs de la stack
down:
    docker compose down

# Affiche les logs en continu (option : `just logs api`)
logs service="":
    docker compose logs -f {{service}}

# Réinitialise totalement la base PostgreSQL (volumes supprimés) puis applique les migrations
db-reset:
    docker compose down -v
    docker compose up -d --wait postgres
    sqlx migrate run

# Applique les migrations SQLx sur DATABASE_URL
migrate:
    sqlx migrate run

# Injecte le jeu de données déterministe Quincaillerie SunuStock Ziguinchor
seed:
    docker compose exec -T postgres sh -c 'psql -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"' < scripts/seed.sql

# Génère le cache hors-ligne `.sqlx/` pour les vérifications compile-time en CI
sqlx-prepare:
    cargo sqlx prepare --workspace -- --all-targets

# Lance le serveur API SunuStock en local (hors Docker)
run:
    cargo run -p sunustock-api

# Lance le worker asynchrone SunuStock en local
run-worker:
    cargo run -p sunustock-worker

# Formate le code Rust du workspace
fmt:
    cargo fmt --all

# Vérifie formatage, Clippy (-D warnings), cargo-deny et cargo-audit
lint:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo deny check
    cargo audit --deny warnings --ignore RUSTSEC-2026-0543 --ignore RUSTSEC-2026-0555

# Exécute tous les tests unitaires et d'intégration du workspace
test:
    cargo test --workspace

# Mesure la couverture de lignes et échoue si < COV_MIN_LINES (défaut 60 %)
cov:
    cargo llvm-cov --workspace --fail-under-lines {{cov_min}}

# Régénère docs/openapi.yaml et la collection Postman de manière déterministe
api-docs:
    cargo xtask api-docs

# Vérifie que docs/openapi.yaml et la collection Postman sont à jour (sans modification)
api-docs-check:
    cargo xtask api-docs --check

# Compile le bundle frontend WASM optimisé + externalisation boot CSP et vérifie le budget
build-frontend:
    cd frontend && trunk build --release
    python3 scripts/check-wasm-budget.py

# Vérifie formatage, clippy wasm32, tests hôte, garde style=, contrastes et audit frontend
lint-frontend:
    cargo fmt --manifest-path frontend/Cargo.toml --all -- --check
    cargo clippy --manifest-path frontend/Cargo.toml --target wasm32-unknown-unknown --all-targets -- -D warnings
    cargo clippy --manifest-path frontend/Cargo.toml --features sunustock-app/design-system --target wasm32-unknown-unknown --all-targets -- -D warnings
    cargo test --manifest-path frontend/Cargo.toml
    python3 scripts/check-frontend-inline-styles.py
    python3 scripts/check-design-tokens-contrast.py
    cargo deny --manifest-path frontend/Cargo.toml check
    cargo audit --file frontend/Cargo.lock --deny warnings --ignore RUSTSEC-2026-0543 --ignore RUSTSEC-2024-0436
