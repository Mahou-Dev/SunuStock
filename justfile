set dotenv-load := true

cov_min := env_var_or_default("COV_MIN_LINES", "60")

# Lance le serveur API SunuStock en local
run:
    cargo run -p sunustock-api

# Formate le code Rust du workspace
fmt:
    cargo fmt --all

# Vérifie formatage, lints Clippy et licences cargo-deny
lint:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo deny check

# Exécute tous les tests unitaires et d'intégration
test:
    cargo test --workspace

# Mesure la couverture de code (échec si < cov_min %)
cov:
    cargo llvm-cov --workspace --fail-under-lines {{cov_min}}

# Applique les migrations SQLx sur DATABASE_URL
migrate:
    sqlx migrate run
