#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FRONTEND_DIR="${REPO_ROOT}/frontend"
TMP_COPY="$(mktemp -d)"
trap 'rm -rf "${TMP_COPY}"' EXIT

build_and_capture() {
  local out_dir="$1"
  rm -rf "${FRONTEND_DIR}/dist"
  (cd "${FRONTEND_DIR}" && trunk build --release >/dev/null)
  mkdir -p "${out_dir}"
  cp -a "${FRONTEND_DIR}/dist/." "${out_dir}/"
}

check_boot_csp_hygiene() {
  local dist_dir="$1"
  python3 - "$dist_dir" <<'PY'
import pathlib, re, sys

dist_dir = pathlib.Path(sys.argv[1])
html = (dist_dir / "index.html").read_text(encoding="utf-8")

scripts = list(re.finditer(r"<script(?P<attrs>(?:\s+[^>]*)?)>(?P<body>.*?)</script>", html, re.I | re.S))
for m in scripts:
    attrs = m.group("attrs") or ""
    if not re.search(r"\bsrc\s*=", attrs, re.I):
        raise SystemExit(f"ERREUR: <script> inline interdit subsiste dans dist/index.html")

boot_scripts = [
    m for m in scripts
    if re.search(r'\bsrc\s*=\s*["\']?/boot-[0-9a-f]{16}\.js["\']?(?=\s|$)', m.group("attrs") or "", re.I)
]
if len(boot_scripts) != 1:
    raise SystemExit(f"ERREUR: attendu 1 balise /boot-<hash16>.js, trouvé {len(boot_scripts)}")

attrs = boot_scripts[0].group("attrs") or ""
if not re.search(r'\bintegrity\s*=\s*["\']?sha384-[A-Za-z0-9+/=]+["\']?', attrs):
    raise SystemExit("ERREUR: attribut integrity sha384 manquant sur /boot-<hash16>.js")

theme_scripts = [
    m for m in scripts
    if re.search(r'\bsrc\s*=\s*["\']?/theme-init\.js["\']?(?=\s|$)', m.group("attrs") or "", re.I)
]
if len(theme_scripts) != 1 or not (dist_dir / "theme-init.js").is_file():
    raise SystemExit("ERREUR: /theme-init.js manquant dans dist/")
PY
}

build_and_capture "${TMP_COPY}/build1"
check_boot_csp_hygiene "${TMP_COPY}/build1"
build_and_capture "${TMP_COPY}/build2"
check_boot_csp_hygiene "${TMP_COPY}/build2"

HASH1_HTML="$(sha256sum "${TMP_COPY}/build1/index.html" | awk '{print $1}')"
HASH2_HTML="$(sha256sum "${TMP_COPY}/build2/index.html" | awk '{print $1}')"
BOOT1_FILE="$(find "${TMP_COPY}/build1" -maxdepth 1 -name 'boot-*.js' | head -n 1)"
BOOT2_FILE="$(find "${TMP_COPY}/build2" -maxdepth 1 -name 'boot-*.js' | head -n 1)"
HASH1_BOOT="$(sha256sum "${BOOT1_FILE}" | awk '{print $1}')"
HASH2_BOOT="$(sha256sum "${BOOT2_FILE}" | awk '{print $1}')"
WASM1_FILE="$(find "${TMP_COPY}/build1" -maxdepth 1 -name '*_bg.wasm' | head -n 1)"
WASM2_FILE="$(find "${TMP_COPY}/build2" -maxdepth 1 -name '*_bg.wasm' | head -n 1)"
HASH1_WASM="$(sha256sum "${WASM1_FILE}" | awk '{print $1}')"
HASH2_WASM="$(sha256sum "${WASM2_FILE}" | awk '{print $1}')"

if [[ "${HASH1_HTML}" != "${HASH2_HTML}" ]]; then
  echo "ERREUR: dist/index.html non déterministe (${HASH1_HTML} != ${HASH2_HTML})" >&2
  exit 1
fi
if [[ "$(basename "${BOOT1_FILE}")" != "$(basename "${BOOT2_FILE}")" || "${HASH1_BOOT}" != "${HASH2_BOOT}" ]]; then
  echo "ERREUR: boot-*.js non déterministe" >&2
  exit 1
fi
if [[ "${HASH1_WASM}" != "${HASH2_WASM}" ]]; then
  echo "ERREUR: *_bg.wasm non déterministe (${HASH1_WASM} != ${HASH2_WASM})" >&2
  exit 1
fi

echo "OK: double build Trunk déterministe (index.html=${HASH1_HTML:0:16}, $(basename "${BOOT1_FILE}")=${HASH1_BOOT:0:16}, wasm=${HASH1_WASM:0:16})."
