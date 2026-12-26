#!/usr/bin/env python3
"""Verify every #[contracterror] enum has stable, documented discriminants.

Checks performed:
  1. Every #[contracterror] enum variant has an explicit numeric discriminant.
  2. No duplicate discriminant numbers within an enum.
  3. The discriminants match the documented table in docs/ERRORS.md.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CONTRACTS_DIR = ROOT / "contracts"
DOCS_FILE = ROOT / "docs" / "ERRORS.md"

# Matches `pub enum Error { ... }` (the enum annotated with #[contracterror]).
enum_pattern = re.compile(r"pub\s+enum\s+Error\s*\{(.*?)\}", re.DOTALL)
# Matches a variant with an explicit numeric discriminant, e.g. `Foo = 3`.
explicit_value_pattern = re.compile(r"\b(\w+)\s*=\s*(\d+)\b")
# Matches any variant declaration (with or without a discriminant).
variant_pattern = re.compile(r"^\s*(\w+)\s*(?:=\s*([^,]+?))?\s*,?\s*$")

# Documented table rows: `| Variant | 3 |` or `| Variant | 3 | description |`
doc_row_pattern = re.compile(r"^\|\s*`?(\w+)`?\s*\|\s*(\d+)\s*\|")


def parse_docs() -> dict[str, dict[str, int]]:
    """Parse docs/ERRORS.md into {enum_name: {variant: discriminant}}."""
    documented: dict[str, dict[str, int]] = {}
    if not DOCS_FILE.exists():
        return documented

    current_enum: str | None = None
    for line in DOCS_FILE.read_text(encoding="utf-8").splitlines():
        heading = re.match(r"^#{2,6}\s+(.*)$", line.strip())
        if heading:
            title = heading.group(1).strip()
            enum_match = re.search(r"`?(\w+Error)`?", title)
            current_enum = enum_match.group(1) if enum_match else None
            if current_enum:
                documented.setdefault(current_enum, {})
            continue

        if current_enum is None:
            continue

        row = doc_row_pattern.match(line.strip())
        if row:
            variant, value = row.group(1), int(row.group(2))
            documented[current_enum][variant] = value

    return documented


def parse_variants(body: str) -> list[tuple[str, str | None]]:
    """Return [(variant_name, raw_discriminant_or_None)] for an enum body."""
    variants: list[tuple[str, str | None]] = []
    # Strip line comments and doc comments.
    cleaned = re.sub(r"//[^\n]*", "", body)
    for raw_line in cleaned.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        # Remove trailing attributes on the same line.
        line = re.sub(r"#\[[^\]]*\]", "", line).strip()
        if not line:
            continue
        match = variant_pattern.match(line)
        if match is None:
            continue
        name, raw_value = match.group(1), match.group(2)
        variants.append((name, raw_value.strip() if raw_value else None))
    return variants


def main() -> int:
    issues: list[str] = []
    count = 0
    documented = parse_docs()

    for path in sorted(CONTRACTS_DIR.glob("*/src/lib.rs")):
        text = path.read_text(encoding="utf-8")
        if "contracterror" not in text:
            continue

        match = enum_pattern.search(text)
        if match is None:
            continue

        count += 1
        rel = path.relative_to(ROOT)
        body = match.group(1)

        seen: dict[int, str] = {}
        variants = parse_variants(body)

        for name, raw_value in variants:
            if raw_value is None:
                issues.append(
                    f"{rel}: variant {name} has no explicit discriminant (implicit values are unstable)"
                )
                continue

            if not re.fullmatch(r"\d+", raw_value):
                issues.append(
                    f"{rel}: variant {name} has non-numeric discriminant {raw_value!r}"
                )
                continue

            value = int(raw_value)
            if value in seen:
                issues.append(
                    f"{rel}: {seen[value]} and {name} both use discriminant {value}"
                )
                continue
            seen[value] = name

        # Cross-check against the documented table.
        doc_entries = documented.get("Error")
        if doc_entries is None:
            issues.append(
                f"{rel}: no documented discriminant table found for Error in docs/ERRORS.md"
            )
            continue

        for name, value in seen.items():
            if name not in doc_entries:
                issues.append(
                    f"{rel}: variant {name} (discriminant {value}) is not documented in docs/ERRORS.md"
                )
            elif doc_entries[name] != value:
                issues.append(
                    f"{rel}: variant {name} has discriminant {value} but docs/ERRORS.md documents {doc_entries[name]}"
                )

        for name, value in doc_entries.items():
            if name not in seen:
                issues.append(
                    f"{rel}: docs/ERRORS.md documents {name} = {value} but it is not present in the Error enum"
                )

    if issues:
        print("Invalid #[contracterror] discriminants found:")
        for issue in issues:
            print(f"- {issue}")
        print(f"\nFound {len(issues)} issue(s) across {count} Error enums.")
        return 1

    print(
        f"Checked {count} Error enums. All discriminants are explicit, unique, and match docs/ERRORS.md."
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())