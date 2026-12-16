#!/usr/bin/env python3
"""Garde CI (Amendement FE6 / A6) : vérifie le poids compressé du binaire WASM."""

from __future__ import annotations

import gzip
import json
import pathlib
import subprocess
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
DIST_DIR = REPO_ROOT / "frontend" / "dist"
BUDGET_FILE = REPO_ROOT / "frontend" / "wasm-budget.json"


def compress_brotli_size(wasm_path: pathlib.Path, raw_bytes: bytes) -> int | None:
    try:
        import brotli  # type: ignore[import-not-found]

        return len(brotli.compress(raw_bytes, quality=11))
    except ImportError:
        pass

    node_script = (
        'const fs=require("fs"),zlib=require("zlib");'
        'const buf=zlib.brotliCompressSync(fs.readFileSync(process.argv[1]),'
        '{params:{[zlib.constants.BROTLI_PARAM_QUALITY]:11}});'
        'process.stdout.write(String(buf.length));'
    )
    proc = subprocess.run(
        ["node", "-e", node_script, str(wasm_path)],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode == 0 and proc.stdout.strip().isdigit():
        return int(proc.stdout.strip())
    return None


def main() -> int:
    if not BUDGET_FILE.is_file():
        print(f"ERREUR: fichier budget introuvable : {BUDGET_FILE}", file=sys.stderr)
        return 1

    budget = json.loads(BUDGET_FILE.read_text(encoding="utf-8"))
    wasm_files = sorted(DIST_DIR.glob("*_bg.wasm"))
    if len(wasm_files) != 1:
        print(
            f"ERREUR: attendu exactement 1 fichier *_bg.wasm dans {DIST_DIR}, trouvé {len(wasm_files)}",
            file=sys.stderr,
        )
        return 1

    wasm_path = wasm_files[0]
    raw_bytes = wasm_path.read_bytes()
    raw_len = len(raw_bytes)
    gz_len = len(gzip.compress(raw_bytes, compresslevel=9))
    br_len = compress_brotli_size(wasm_path, raw_bytes)

    max_gz = int(budget["max_gzip_bytes"])
    target_gz = int(budget["target_gzip_bytes"])
    baseline_gz = int(budget["baseline_gzip_bytes"])
    max_reg_pct = float(budget["max_regression_pct"])
    allowed_gz = int(baseline_gz * (1.0 + max_reg_pct / 100.0))

    br_display = f"{br_len} B ({br_len / 1024:.1f} KiB)" if br_len is not None else "n/d"
    print(
        f"WASM {wasm_path.name} : brut={raw_len} B ({raw_len / 1024:.1f} KiB), "
        f"gzip-9={gz_len} B ({gz_len / 1024:.1f} KiB), brotli-11={br_display}"
    )
    print(
        f"Budget gzip : cible={target_gz} B (350 KiB), plafond={max_gz} B (500 KiB), "
        f"baseline={baseline_gz} B (+{max_reg_pct:.0f}% => max {allowed_gz} B)"
    )

    if gz_len > max_gz:
        print(f"ERREUR: WASM gzip {gz_len} B dépasse le plafond dur de {max_gz} B.", file=sys.stderr)
        return 1
    if gz_len > allowed_gz:
        print(
            f"ERREUR: régression WASM > +{max_reg_pct:.0f}% ({gz_len} B > {allowed_gz} B autorisés).",
            file=sys.stderr,
        )
        return 1

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
