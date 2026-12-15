#!/usr/bin/env python3
"""Hook post_build Trunk (ADR-0007) : externalise le script d'amorçage inline de index.html.

Trunk 0.22.2 injecte un <script type="module">...</script> inline dans index.html.
Ce script l'extrait de façon déterministe vers /boot-<sha256[:16]>.js (cache `immutable`),
ajoute son empreinte `integrity="sha384-..."`, conserve toutes les empreintes SRI
existantes des autres balises et échoue si un script inline subsiste.
"""

from __future__ import annotations

import base64
import hashlib
import os
import pathlib
import re
import sys


INLINE_SCRIPT_RE = re.compile(
    r"<script(?P<attrs>(?:\s+[^>]*)?)>(?P<body>.*?)</script>",
    re.IGNORECASE | re.DOTALL,
)
SRC_ATTR_RE = re.compile(r"\bsrc\s*=", re.IGNORECASE)


def main() -> int:
    staging_dir_env = os.environ.get("TRUNK_STAGING_DIR")
    if not staging_dir_env:
        print("ERREUR: TRUNK_STAGING_DIR absent (doit tourner en hook Trunk post_build).", file=sys.stderr)
        return 1

    staging_dir = pathlib.Path(staging_dir_env)
    index_path = staging_dir / "index.html"
    if not index_path.is_file():
        print(f"ERREUR: index.html introuvable dans {staging_dir}", file=sys.stderr)
        return 1

    original_html = index_path.read_text(encoding="utf-8")
    extracted_count = 0

    def replace_inline_script(match: re.Match[str]) -> str:
        nonlocal extracted_count
        attrs = match.group("attrs") or ""
        body = match.group("body") or ""

        if SRC_ATTR_RE.search(attrs):
            return match.group(0)

        normalized_js = body.replace("\r\n", "\n").strip() + "\n"
        js_bytes = normalized_js.encode("utf-8")
        digest_hex = hashlib.sha256(js_bytes).hexdigest()[:16]
        sri_sha384 = base64.b64encode(hashlib.sha384(js_bytes).digest()).decode("ascii")

        boot_filename = f"boot-{digest_hex}.js"
        (staging_dir / boot_filename).write_bytes(js_bytes)
        extracted_count += 1

        return (
            f'<script type="module" src="/{boot_filename}" '
            f'integrity="sha384-{sri_sha384}" crossorigin="anonymous"></script>'
        )

    updated_html = INLINE_SCRIPT_RE.sub(replace_inline_script, original_html)

    if extracted_count == 0:
        print("ERREUR: aucun <script> inline d'amorçage Trunk détecté dans index.html.", file=sys.stderr)
        return 1

    remaining_inline = [
        m.group(0)
        for m in INLINE_SCRIPT_RE.finditer(updated_html)
        if not SRC_ATTR_RE.search(m.group("attrs") or "")
    ]
    if remaining_inline:
        print(f"ERREUR: {len(remaining_inline)} script(s) inline subsiste(nt) dans index.html.", file=sys.stderr)
        return 1

    index_path.write_text(updated_html, encoding="utf-8", newline="\n")
    print(f"OK: {extracted_count} script(s) d'amorçage externalisé(s) de manière déterministe.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
