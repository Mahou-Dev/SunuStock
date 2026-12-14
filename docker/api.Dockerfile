# syntax=docker/dockerfile:1.7

# ==============================================================================
# Stage 1 — Base cargo-chef sur Alpine (Rust 1.100.1 + toolchain musl)
# ==============================================================================
FROM lukemathwalker/cargo-chef:latest-rust-1.100.1-alpine AS chef
WORKDIR /app

# ==============================================================================
# Stage 2 — Calcul de la recette des dépendances (cache Docker optimal)
# ==============================================================================
FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY xtask ./xtask
RUN cargo chef prepare --recipe-path recipe.json

# ==============================================================================
# Stage 3 — Compilation des dépendances puis du binaire statique musl
# ==============================================================================
FROM chef AS builder
RUN apk add --no-cache musl-dev cmake gcc g++ make perl linux-headers

COPY --from=planner /app/recipe.json recipe.json

# Applique crt-static uniquement à la cible finale (préserve les proc-macros hôtes)
ENV CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-C target-feature=+crt-static"
ENV SQLX_OFFLINE="true"

# Pré-compilation des dépendances externes (couche mise en cache tant que Cargo.lock ne change pas)
RUN cargo chef cook --release --locked --target x86_64-unknown-linux-musl --recipe-path recipe.json

# Compilation du binaire sunustock-api
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY xtask ./xtask
COPY migrations ./migrations
COPY .sqlx ./.sqlx
RUN cargo build --release --locked --target x86_64-unknown-linux-musl --bin sunustock-api

# ==============================================================================
# Stage 4 — Image finale distroless statique, non-root, < 50 Mo
# ==============================================================================
FROM gcr.io/distroless/static-debian12:nonroot AS runtime

LABEL org.opencontainers.image.title="SunuStock API" \
      org.opencontainers.image.description="API SunuStock — Gestion intelligente des stocks (Axum + SQLx)" \
      org.opencontainers.image.source="https://github.com/Mahou-Dev/SunuStock"

WORKDIR /app

COPY --from=builder --chown=nonroot:nonroot \
    /app/target/x86_64-unknown-linux-musl/release/sunustock-api \
    /usr/local/bin/sunustock-api

ENV APP_HOST=0.0.0.0 \
    APP_PORT=8080 \
    LOG_FORMAT=json

EXPOSE 8080

USER nonroot:nonroot

HEALTHCHECK --interval=10s --timeout=3s --start-period=5s --retries=3 \
    CMD ["/usr/local/bin/sunustock-api", "--healthcheck"]

ENTRYPOINT ["/usr/local/bin/sunustock-api"]
