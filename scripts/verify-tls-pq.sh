#!/usr/bin/env bash
# ==============================================================================
# SunuStock — Vérification du groupe TLS post-quantique hybride X25519MLKEM768
# ==============================================================================
# Usage :
#   1) Vérification locale autonome (démarre sunustock-api avec certificat éphémère) :
#        ./scripts/verify-tls-pq.sh
#   2) Audit d'un point d'entrée distant / reverse-proxy (Caddy, Nginx, Cloudflare) :
#        ./scripts/verify-tls-pq.sh api.sunustock.sn:443 api.sunustock.sn
#
# Prérequis : OpenSSL >= 3.5 (support natif du groupe hybride X25519MLKEM768).
# ==============================================================================

set -euo pipefail

if ! command -v openssl >/dev/null 2>&1; then
    echo "ERREUR : openssl introuvable dans le PATH." >&2
    exit 1
fi

OPENSSL_VER="$(openssl version)"
echo "Outil client : ${OPENSSL_VER}"

if ! openssl list -tls-groups 2>/dev/null | grep -q "X25519MLKEM768"; then
    echo "ERREUR : cette version d'OpenSSL (${OPENSSL_VER}) ne supporte pas X25519MLKEM768 (OpenSSL >= 3.5 requis)." >&2
    exit 1
fi

TARGET="${1:-}"
SERVERNAME="${2:-localhost}"
TMP_DIR=""
API_PID=""

cleanup() {
    if [[ -n "${API_PID}" ]] && kill -0 "${API_PID}" 2>/dev/null; then
        kill -TERM "${API_PID}" 2>/dev/null || true
        wait "${API_PID}" 2>/dev/null || true
    fi
    if [[ -n "${TMP_DIR}" && -d "${TMP_DIR}" ]]; then
        rm -rf "${TMP_DIR}"
    fi
}
trap cleanup EXIT

if [[ -z "${TARGET}" ]]; then
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
    TMP_DIR="$(mktemp -d -t sunustock-tls-pq.XXXXXX)"

    echo "Mode autonome : génération d'un certificat ECDSA P-256 éphémère pour localhost..."
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 \
        -nodes -days 1 \
        -subj "/CN=localhost" \
        -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" \
        -keyout "${TMP_DIR}/server.key" \
        -out "${TMP_DIR}/server.crt" 2>/dev/null

    # Choix d'un port TCP libre sur 127.0.0.1
    PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()')"
    TARGET="127.0.0.1:${PORT}"
    SERVERNAME="localhost"

    API_BIN="${REPO_ROOT}/target/debug/sunustock-api"
    if [[ ! -x "${API_BIN}" ]]; then
        echo "Compilation de sunustock-api..."
        (cd "${REPO_ROOT}" && SQLX_OFFLINE=true cargo build --bin sunustock-api)
    fi

    echo "Démarrage de sunustock-api en TLS natif sur https://${TARGET} ..."
    APP_ENV=development \
    APP_HOST=127.0.0.1 \
    APP_PORT="${PORT}" \
    DATABASE_URL="${DATABASE_URL:-postgres://sunustock:sunustock_dev_password_change_me@127.0.0.1:5434/sunustock}" \
    JWT_SECRET="sunustock-tls-verify-ephemeral-secret-at-least-32-chars" \
    JWT_ACTIVE_KID="k1" \
    TLS_CERT_PATH="${TMP_DIR}/server.crt" \
    TLS_KEY_PATH="${TMP_DIR}/server.key" \
    LOG_FORMAT=pretty \
    RUST_LOG=info,sunustock_api=debug \
    "${API_BIN}" >"${TMP_DIR}/api.log" 2>&1 &
    API_PID=$!

    for _ in $(seq 1 40); do
        if python3 -c "import socket; s=socket.create_connection(('127.0.0.1', ${PORT}), 0.2); s.close()" 2>/dev/null; then
            break
        fi
        if ! kill -0 "${API_PID}" 2>/dev/null; then
            echo "ERREUR : sunustock-api s'est arrêté prématurément :" >&2
            cat "${TMP_DIR}/api.log" >&2
            exit 1
        fi
        sleep 0.1
    done
fi

echo ""
echo "=== Handshake TLS 1.3 (openssl s_client -groups X25519MLKEM768) vers ${TARGET} ==="
HANDSHAKE_OUTPUT="$(
    printf 'GET /health HTTP/1.1\r\nHost: %s\r\nConnection: close\r\n\r\n' "${SERVERNAME}" \
    | openssl s_client \
        -connect "${TARGET}" \
        -servername "${SERVERNAME}" \
        -tls1_3 \
        -groups X25519MLKEM768 \
        -ign_eof 2>&1
)"

echo "${HANDSHAKE_OUTPUT}" | grep -E "^(Connecting|CONNECTED|New,|Protocol|Cipher|Server Temp Key|Negotiated TLS1\.3 group|Peer signature type|Peer Temp Key|HTTP/1\.1|\{\"status\")" || true
echo "================================================================================"

if ! echo "${HANDSHAKE_OUTPUT}" | grep -q "X25519MLKEM768"; then
    echo "ÉCHEC : le groupe hybride X25519MLKEM768 n'a pas été négocié !" >&2
    echo "${HANDSHAKE_OUTPUT}" >&2
    exit 1
fi

if ! echo "${HANDSHAKE_OUTPUT}" | grep -q "TLSv1\.3"; then
    echo "ÉCHEC : TLSv1.3 n'a pas été négocié !" >&2
    exit 1
fi

echo "SUCCÈS : TLSv1.3 + échange hybride post-quantique X25519MLKEM768 confirmé sur ${TARGET}."
