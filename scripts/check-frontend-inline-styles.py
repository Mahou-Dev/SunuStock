#!/usr/bin/env python3
"""Garde CI (Amendement 6) : interdit tout attribut HTML `style=...` inline dans frontend/.

Les styles passent exclusivement par les classes CSS (`tokens.css` / Tailwind) ou,
pour les valeurs dynamiques, par les directives Leptos `style:...=`.
"""

from __future__ import annotations

import pathlib
import re
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
SCAN_DIRS = [REPO_ROOT / "frontend" / "app", REPO_ROOT / "frontend" / "ui"]
EXCLUDED_DIRS = {"target", "dist", "node_modules", ".trunk"}
SCAN_EXTS = {".rs", ".html", ".js", ".mjs"}

INLINE_STYLE_ATTR_RE = re.compile(r"(?<![a-zA-Z0-9_:-])style\s*=", re.IGNORECASE)
SET_STYLE_ATTR_RE = re.compile(
    r"""(?:set_attribute|setAttribute)\(\s*["']style["']""",
    re.IGNORECASE,
)


def main() -> int:
    violations: list[str] = []

    for base in SCAN_DIRS:
        if not base.exists():
            continue
        for path in sorted(base.rglob("*")):
            if any(part in EXCLUDED_DIRS for part in path.parts):
                continue
            if not path.is_file() or path.suffix.lower() not in SCAN_EXTS:
                continue
            rel = path.relative_to(REPO_ROOT)
            for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
                if INLINE_STYLE_ATTR_RE.search(line) or SET_STYLE_ATTR_RE.search(line):
                    violations.append(f"{rel}:{lineno}: {line.strip()}")

    if violations:
        print("ERREUR: attribut style inline ou manipulation DOM d'attribut style interdit :", file=sys.stderr)
        for v in violations:
            print(f"  - {v}", file=sys.stderr)
        return 1

    print("OK: aucune occurrence d'attribut style inline détectée dans frontend/app et frontend/ui.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
