# syntax=docker/dockerfile:1.7

FROM lukemathwalker/cargo-chef:latest-rust-1.100.1-alpine AS chef
WORKDIR /app

FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY xtask ./xtask
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
RUN apk add --no-cache musl-dev cmake gcc g++ make perl linux-headers

COPY --from=planner /app/recipe.json recipe.json

ENV CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-C target-feature=+crt-static"
ENV SQLX_OFFLINE="true"

RUN cargo chef cook --release --locked --target x86_64-unknown-linux-musl --recipe-path recipe.json

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY xtask ./xtask
COPY migrations ./migrations
COPY .sqlx ./.sqlx
RUN cargo build --release --locked --target x86_64-unknown-linux-musl --bin sunustock-worker

FROM gcr.io/distroless/static-debian12:nonroot AS runtime

LABEL org.opencontainers.image.title="SunuStock Worker" \
      org.opencontainers.image.description="Worker asynchrone SunuStock — Alertes seuils, péremption J-30/J-7 et notifications Email/SMS" \
      org.opencontainers.image.source="https://github.com/Mahou-Dev/SunuStock"

WORKDIR /app

COPY --from=builder --chown=nonroot:nonroot \
    /app/target/x86_64-unknown-linux-musl/release/sunustock-worker \
    /usr/local/bin/sunustock-worker

ENV LOG_FORMAT=json

USER nonroot:nonroot

ENTRYPOINT ["/usr/local/bin/sunustock-worker"]
