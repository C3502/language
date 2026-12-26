#!/usr/bin/env python3
"""Validate that Cargo and npm package versions agree.

Without arguments the Cargo workspace version is the source of truth. With
``--tag`` the release tag is the source of truth, matching release workflow
semantics.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[3]
MANIFESTS = (
    "package.json",
    "packages/language-server/package.json",
    "packages/vscode/package.json",
)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--tag",
        help="release tag; validates v<semver> and compares it with every manifest",
    )
    parser.add_argument(
        "--print-version",
        action="store_true",
        help="print only the validated version (useful for workflow outputs)",
    )
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    try:
        cargo_text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    except OSError as error:
        print(f"Cannot read Cargo.toml: {error}", file=sys.stderr)
        return 1
    workspace_package = re.search(
        r"(?ms)^\[workspace\.package\]\s*(.*?)(?=^\[|\Z)",
        cargo_text,
    )
    cargo_version_match = (
        re.search(r'(?m)^\s*version\s*=\s*"([^"]+)"', workspace_package.group(1))
        if workspace_package
        else None
    )
    cargo_version = cargo_version_match.group(1) if cargo_version_match else None
    if not isinstance(cargo_version, str) or not cargo_version:
        print(
            "Cargo.toml must declare [workspace.package].version",
            file=sys.stderr,
        )
        return 1

    if args.tag is not None:
        match = re.fullmatch(
            r"v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?)",
            args.tag.strip(),
        )
        if match is None:
            print(
                f"Release tag must look like v<semver>, got: {args.tag!r}",
                file=sys.stderr,
            )
            return 1
        version = match.group(1)
        source = f"tag {args.tag.strip()}"
    else:
        version = cargo_version
        source = "Cargo workspace"

    errors = []
    if cargo_version != version:
        errors.append(f"Cargo workspace: {cargo_version!r}")
    for relative_path in MANIFESTS:
        try:
            manifest = json.loads((ROOT / relative_path).read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as error:
            errors.append(f"{relative_path}: cannot read: {error}")
            continue
        if manifest.get("version") != version:
            errors.append(f"{relative_path}: {manifest.get('version')!r}")

    if errors:
        print(
            f"{source} requires version {version!r} in every manifest:\n  "
            + "\n  ".join(errors),
            file=sys.stderr,
        )
        return 1

    if args.print_version:
        print(version)
    else:
        print(f"All manifests match {source} version {version}.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
