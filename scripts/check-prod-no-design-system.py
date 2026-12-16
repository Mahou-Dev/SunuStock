#!/usr/bin/env python3
"""Garde CI (Amendement B1-1) : prouve que la vitrine /design-system est absente du build de production."""

from __future__ import annotations

import argparse
import pathlib
import re
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent


def extract_marker() -> str:
    preview_rs = REPO_ROOT / "frontend" / "app" / "src" / "design_system_preview.rs"
    text = preview_rs.read_text(encoding="utf-8")
    m = re.search(r'pub const DESIGN_SYSTEM_BUILD_MARKER:\s*&str\s*=\s*"([^"]+)"', text)
    if not m:
        raise SystemExit(
            f"ERREUR: DESIGN_SYSTEM_BUILD_MARKER introuvable dans {preview_rs}."
        )
    return m.group(1)


def check_dist(dist_dir: pathlib.Path, marker: str) -> None:
    if not dist_dir.is_dir():
        raise SystemExit(f"ERREUR: dossier dist introuvable : {dist_dir}")

    wasm_files = sorted(dist_dir.glob("*_bg.wasm"))
    js_files = sorted(dist_dir.glob("*.js"))
    if not wasm_files:
        raise SystemExit(f"ERREUR: aucun fichier *_bg.wasm dans {dist_dir}")

    forbidden_bytes = [
        marker.encode("utf-8"),
        "SunuStock — Design System".encode("utf-8"),
    ]
    for path in wasm_files + js_files:
        raw = path.read_bytes()
        for needle in forbidden_bytes:
            if needle in raw:
                raise SystemExit(
                    f"ERREUR: chaîne vitrine {needle!r} détectée dans l'artefact de prod {path}"
                )


def check_api_bin(api_bin: pathlib.Path, marker: str) -> None:
    if not api_bin.is_file():
        raise SystemExit(f"ERREUR: binaire API introuvable : {api_bin}")
    raw = api_bin.read_bytes()
    needle = marker.encode("utf-8")
    if needle in raw:
        raise SystemExit(
            f"ERREUR: marqueur vitrine {marker!r} trouvé dans le binaire API {api_bin}"
        )


def check_deploy_configs() -> None:
    for rel in ["docker/api.Dockerfile", "docker/worker.Dockerfile"]:
        path = REPO_ROOT / rel
        if path.is_file() and "design-system" in path.read_text(encoding="utf-8"):
            raise SystemExit(
                f"ERREUR: la feature design-system est référencée dans {rel}"
            )

    justfile_text = (REPO_ROOT / "justfile").read_text(encoding="utf-8")
    forbidden_recipes = {"up", "up-tools", "run", "run-worker", "build-frontend"}
    current_recipe: str | None = None
    for lineno, line in enumerate(justfile_text.splitlines(), start=1):
        m = re.match(r"^([a-zA-Z0-9_-]+)(?:\s+[^:]*)?:", line)
        if m and not line.startswith((" ", "\t")):
            current_recipe = m.group(1)
        elif current_recipe in forbidden_recipes and "design-system" in line:
            raise SystemExit(
                f"ERREUR: la recette de déploiement/build `{current_recipe}` (justfile:{lineno}) "
                "ne doit jamais activer `design-system`."
            )


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dist-dir", default=str(REPO_ROOT / "frontend" / "dist"))
    parser.add_argument("--api-bin", required=True)
    args = parser.parse_args()

    marker = extract_marker()
    check_dist(pathlib.Path(args.dist_dir), marker)
    check_api_bin(pathlib.Path(args.api_bin), marker)
    check_deploy_configs()
    print(
        f"OK: vitrine /design-system absente du WASM, du binaire API, des Dockerfiles et des recettes build/run ({marker})."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
