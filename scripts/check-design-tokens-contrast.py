#!/usr/bin/env python3
"""Vérifie automatiquement les contrastes WCAG 2.1 AA de toutes les paires de tokens CSS SunuStock.

Usage :
  python3 scripts/check-design-tokens-contrast.py [chemin/vers/tokens.css]
"""

from __future__ import annotations

import pathlib
import re
import sys


def parse_theme_blocks(css_text: str) -> tuple[dict[str, str], dict[str, str]]:
    """Extrait les variables hexadécimales de :root (clair) et [data-theme="dark"] (sombre)."""
    root_match = re.search(r":root\s*\{(.*?)\}", css_text, re.DOTALL)
    dark_match = re.search(r'\[data-theme="dark"\]\s*\{(.*?)\}', css_text, re.DOTALL)
    if not root_match or not dark_match:
        raise ValueError("Blocs :root ou [data-theme=\"dark\"] introuvables dans tokens.css")

    var_re = re.compile(r"(--[a-z0-9-]+)\s*:\s*(#[0-9a-fA-F]{6})\s*;")
    light = {m.group(1): m.group(2).upper() for m in var_re.finditer(root_match.group(1))}
    dark = dict(light)
    dark.update({m.group(1): m.group(2).upper() for m in var_re.finditer(dark_match.group(1))})
    return light, dark


def rel_luminance(hex_color: str) -> float:
    h = hex_color.lstrip("#")
    rgb = [int(h[i : i + 2], 16) / 255.0 for i in (0, 2, 4)]
    lin = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in rgb]
    return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]


def contrast_ratio(fg: str, bg: str) -> float:
    l1, l2 = sorted([rel_luminance(fg), rel_luminance(bg)], reverse=True)
    return (l1 + 0.05) / (l2 + 0.05)


def main() -> int:
    css_path = pathlib.Path(
        sys.argv[1] if len(sys.argv) > 1 else "docs/design/prototype/tokens.css"
    )
    css_text = css_path.read_text(encoding="utf-8")
    light, dark = parse_theme_blocks(css_text)

    light_checks: list[tuple[str, str, str, float]] = [
        ("Light: text-primary on bg-canvas", "--text-primary", "--bg-canvas", 4.5),
        ("Light: text-primary on bg-surface", "--text-primary", "--bg-surface", 4.5),
        ("Light: text-secondary on bg-canvas", "--text-secondary", "--bg-canvas", 4.5),
        ("Light: text-secondary on bg-surface", "--text-secondary", "--bg-surface", 4.5),
        ("Light: text-muted on bg-canvas", "--text-muted", "--bg-canvas", 4.5),
        ("Light: text-muted on bg-surface", "--text-muted", "--bg-surface", 4.5),
        ("Light: text-muted on bg-subtle", "--text-muted", "--bg-subtle", 4.5),
        ("Light: border-strong on bg-surface (UI)", "--border-strong", "--bg-surface", 3.0),
        ("Light: border-strong on bg-canvas (UI)", "--border-strong", "--bg-canvas", 3.0),
        ("Light: primary-ink on color-primary", "--color-primary-ink", "--color-primary", 4.5),
        ("Light: primary-ink on color-primary-hover", "--color-primary-ink", "--color-primary-hover", 4.5),
        ("Light: primary-text on bg-surface", "--color-primary-text", "--bg-surface", 4.5),
        ("Light: primary-text on bg-canvas", "--color-primary-text", "--bg-canvas", 4.5),
        ("Light: primary-soft-text on primary-soft", "--color-primary-soft-text", "--color-primary-soft", 4.5),
        ("Light: accent-solid-ink on accent-solid", "--color-accent-solid-ink", "--color-accent-solid", 4.5),
        ("Light: accent-ink on color-accent", "--color-accent-ink", "--color-accent", 4.5),
        ("Light: accent-text on bg-surface", "--color-accent-text", "--bg-surface", 4.5),
        ("Light: accent-text on accent-soft", "--color-accent-text", "--color-accent-soft", 4.5),
        ("Light: success-ink on color-success", "--color-success-ink", "--color-success", 4.5),
        ("Light: success-text on success-soft", "--color-success-text", "--color-success-soft", 4.5),
        ("Light: warning-text on warning-soft", "--color-warning-text", "--color-warning-soft", 4.5),
        ("Light: danger-ink on color-danger", "--color-danger-ink", "--color-danger", 4.5),
        ("Light: danger-text on danger-soft", "--color-danger-text", "--color-danger-soft", 4.5),
        ("Light: info-ink on color-info", "--color-info-ink", "--color-info", 4.5),
        ("Light: info-text on info-soft", "--color-info-text", "--color-info-soft", 4.5),
    ]

    dark_checks: list[tuple[str, str, str, float]] = [
        ("Dark: text-primary on bg-canvas", "--text-primary", "--bg-canvas", 4.5),
        ("Dark: text-primary on bg-surface", "--text-primary", "--bg-surface", 4.5),
        ("Dark: text-secondary on bg-canvas", "--text-secondary", "--bg-canvas", 4.5),
        ("Dark: text-secondary on bg-surface", "--text-secondary", "--bg-surface", 4.5),
        ("Dark: text-muted on bg-canvas", "--text-muted", "--bg-canvas", 4.5),
        ("Dark: text-muted on bg-surface", "--text-muted", "--bg-surface", 4.5),
        ("Dark: text-muted on bg-subtle", "--text-muted", "--bg-subtle", 4.5),
        ("Dark: border-strong on bg-surface (UI)", "--border-strong", "--bg-surface", 3.0),
        ("Dark: border-strong-subtle on bg-subtle (UI)", "--border-strong-subtle", "--bg-subtle", 3.0),
        ("Dark: primary-ink on color-primary", "--color-primary-ink", "--color-primary", 4.5),
        ("Dark: primary-ink on color-primary-hover", "--color-primary-ink", "--color-primary-hover", 4.5),
        ("Dark: primary-text on bg-surface", "--color-primary-text", "--bg-surface", 4.5),
        ("Dark: primary-soft-text on primary-soft", "--color-primary-soft-text", "--color-primary-soft", 4.5),
        ("Dark: accent-ink on color-accent", "--color-accent-ink", "--color-accent", 4.5),
        ("Dark: accent-text on bg-surface", "--color-accent-text", "--bg-surface", 4.5),
        ("Dark: accent-text on accent-soft", "--color-accent-text", "--color-accent-soft", 4.5),
        ("Dark: success-ink on color-success", "--color-success-ink", "--color-success", 4.5),
        ("Dark: success-text on success-soft", "--color-success-text", "--color-success-soft", 4.5),
        ("Dark: warning-text on warning-soft", "--color-warning-text", "--color-warning-soft", 4.5),
        ("Dark: danger-ink on color-danger", "--color-danger-ink", "--color-danger", 4.5),
        ("Dark: danger-text on danger-soft", "--color-danger-text", "--color-danger-soft", 4.5),
        ("Dark: info-text on info-soft", "--color-info-text", "--color-info-soft", 4.5),
        ("Dark: info-ink on color-info", "--color-info-ink", "--color-info", 4.5),
    ]

    failed = 0
    total = len(light_checks) + len(dark_checks)

    for theme_name, palette, checks in (
        ("CLAIR", light, light_checks),
        ("SOMBRE", dark, dark_checks),
    ):
        for label, fg_var, bg_var, minimum in checks:
            fg = palette.get(fg_var)
            bg = palette.get(bg_var)
            if not fg or not bg:
                print(f"[FAIL] Variable manquante pour {label} ({fg_var}={fg}, {bg_var}={bg})")
                failed += 1
                continue
            ratio = contrast_ratio(fg, bg)
            status = "PASS" if ratio >= minimum else "FAIL"
            if status == "FAIL":
                failed += 1
            print(f"[{status}] ({theme_name}) {ratio:5.2f}:1 >= {minimum:.1f}:1 | {label} ({fg} / {bg})")

    print(f"\nRésumé WCAG 2.1 AA ({css_path}): {total - failed}/{total} paires conformes.")
    return 1 if failed > 0 else 0


if __name__ == "__main__":
    raise SystemExit(main())
