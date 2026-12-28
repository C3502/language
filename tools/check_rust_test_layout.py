#!/usr/bin/env python3
"""Inventory and guard the structure of the workspace's Rust tests.

This is intentionally dependency-free so it can run before Cargo builds the
workspace.  It measures test functions, test source files, inline test modules,
and the historical file names that the test-layout migration is retiring.

Examples:
    python3 tools/check_rust_test_layout.py
    python3 tools/check_rust_test_layout.py --write-baseline docs/rust-test-baseline.json
    python3 tools/check_rust_test_layout.py --check-baseline docs/rust-test-baseline.json
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
CRATES = ROOT / "crates"
TEST_ATTRIBUTE = re.compile(r"^\s*#\[(?:tokio::)?test\]\s*$", re.MULTILINE)
IGNORE_ATTRIBUTE = re.compile(r"^\s*#\[ignore(?:\([^]]*\))?\]\s*$", re.MULTILINE)
CFG_TEST_ATTRIBUTE = re.compile(r"#\[cfg\(test\)\]")
HISTORICAL_NAME = re.compile(
    r"(?:^|/)(?:round\d+[^/]*|wave[^/]*|[^/]*remediation[^/]*|[^/]*track\d+[^/]*)\.rs$",
    re.IGNORECASE,
)


def git_revision() -> str | None:
    try:
        return subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True, stderr=subprocess.DEVNULL
        ).strip()
    except (OSError, subprocess.CalledProcessError):
        return None


def is_external_test_file(path: Path) -> bool:
    return "tests" in path.parts


def inventory() -> dict[str, Any]:
    packages: dict[str, dict[str, Any]] = {}
    all_test_files: list[Path] = []
    all_external_files: list[Path] = []
    all_inline_files: list[Path] = []
    total_functions = 0
    total_ignored = 0

    for crate in sorted(path for path in CRATES.iterdir() if path.is_dir()):
        package = {
            "test_functions": 0,
            "ignored_tests": 0,
            "test_files": 0,
            "external_test_files": 0,
            "inline_test_files": 0,
            "test_source_lines": 0,
            "max_test_file_lines": 0,
            "historical_files": [],
            "test_targets": [],
        }
        crate_files = sorted(path for path in crate.rglob("*.rs") if "target" not in path.parts)
        for path in crate_files:
            text = path.read_text(encoding="utf-8", errors="replace")
            external = is_external_test_file(path)
            inline = path.name == "tests.rs" or bool(CFG_TEST_ATTRIBUTE.search(text))
            if not external and not inline:
                continue

            lines = len(text.splitlines())
            test_functions = len(TEST_ATTRIBUTE.findall(text))
            ignored_tests = len(IGNORE_ATTRIBUTE.findall(text))
            all_test_files.append(path)
            if external:
                all_external_files.append(path)
                package["external_test_files"] += 1
                target_path = path.relative_to(crate).as_posix()
                if path.parent == crate / "tests" and path.suffix == ".rs":
                    package["test_targets"].append(target_path)
            if inline:
                all_inline_files.append(path)
                package["inline_test_files"] += 1

            package["test_functions"] += test_functions
            package["ignored_tests"] += ignored_tests
            package["test_files"] += 1
            package["test_source_lines"] += lines
            package["max_test_file_lines"] = max(package["max_test_file_lines"], lines)
            if HISTORICAL_NAME.search(path.relative_to(crate).as_posix()):
                package["historical_files"].append(path.relative_to(crate).as_posix())

            total_functions += test_functions
            total_ignored += ignored_tests

        package["historical_files"].sort()
        package["test_targets"].sort()
        packages[crate.name] = package

    max_file = max(all_test_files, key=lambda path: len(path.read_text(encoding="utf-8", errors="replace").splitlines()), default=None)
    max_file_lines = 0
    max_file_path = None
    if max_file is not None:
        max_file_lines = len(max_file.read_text(encoding="utf-8", errors="replace").splitlines())
        max_file_path = max_file.relative_to(ROOT).as_posix()

    return {
        "schema_version": 1,
        "source_revision": git_revision(),
        "metrics": {
            "test_functions": total_functions,
            "ignored_tests": total_ignored,
            "test_files": len(all_test_files),
            "external_test_files": len(all_external_files),
            "inline_test_files": len(all_inline_files),
            "test_source_lines": sum(
                len(path.read_text(encoding="utf-8", errors="replace").splitlines())
                for path in all_test_files
            ),
            "max_test_file_lines": max_file_lines,
            "max_test_file": max_file_path,
            "historical_files": sorted(
                path.relative_to(ROOT).as_posix()
                for path in all_external_files
                if HISTORICAL_NAME.search(path.relative_to(ROOT).as_posix())
            ),
        },
        "packages": packages,
    }


def write_json(path: Path, data: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def print_inventory(data: dict[str, Any]) -> None:
    metrics = data["metrics"]
    print(
        "Rust test inventory: "
        f"{metrics['test_functions']} test functions, "
        f"{metrics['test_files']} test files, "
        f"{metrics['inline_test_files']} inline test files, "
        f"{metrics['test_source_lines']} source lines"
    )
    print(
        f"Largest test file: {metrics['max_test_file_lines']} lines "
        f"({metrics['max_test_file'] or 'none'})"
    )
    print(f"Historical test file names: {len(metrics['historical_files'])}")
    for name, package in data["packages"].items():
        print(
            f"  {name}: {package['test_functions']} tests, "
            f"{package['test_files']} files, "
            f"max {package['max_test_file_lines']} lines"
        )


def check_baseline(current: dict[str, Any], baseline_path: Path) -> int:
    baseline = json.loads(baseline_path.read_text(encoding="utf-8"))
    errors: list[str] = []
    current_metrics = current["metrics"]
    baseline_metrics = baseline["metrics"]

    for key in ("test_functions", "external_test_files"):
        if current_metrics[key] < baseline_metrics[key]:
            errors.append(
                f"{key} decreased from {baseline_metrics[key]} to {current_metrics[key]}"
            )
    if current_metrics["ignored_tests"] > baseline_metrics["ignored_tests"]:
        errors.append(
            "ignored_tests increased from "
            f"{baseline_metrics['ignored_tests']} to {current_metrics['ignored_tests']}"
        )

    for name, old_package in baseline.get("packages", {}).items():
        new_package = current["packages"].get(name)
        if new_package is None:
            errors.append(f"crate disappeared from inventory: {name}")
            continue
        if new_package["test_functions"] < old_package["test_functions"]:
            errors.append(
                f"{name} test_functions decreased from {old_package['test_functions']} "
                f"to {new_package['test_functions']}"
            )
        if new_package["ignored_tests"] > old_package["ignored_tests"]:
            errors.append(
                f"{name} ignored_tests increased from {old_package['ignored_tests']} "
                f"to {new_package['ignored_tests']}"
            )

    if errors:
        print("Rust test layout check failed:", file=sys.stderr)
        for error in errors:
            print(f"- {error}", file=sys.stderr)
        return 1

    print(
        "Rust test layout check passed: "
        f"{current_metrics['test_functions']} test functions retained, "
        f"largest file {current_metrics['max_test_file_lines']} lines"
    )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true", help="print the full inventory as JSON")
    parser.add_argument("--write-baseline", type=Path, help="write the inventory to this JSON file")
    parser.add_argument("--check-baseline", type=Path, help="check non-regression against this JSON file")
    args = parser.parse_args()

    data = inventory()
    print_inventory(data)
    if args.json:
        print(json.dumps(data, indent=2, ensure_ascii=False))
    if args.write_baseline:
        write_json((ROOT / args.write_baseline).resolve() if not args.write_baseline.is_absolute() else args.write_baseline, data)
        print(f"Wrote baseline: {args.write_baseline}")
    if args.check_baseline:
        baseline_path = (
            (ROOT / args.check_baseline).resolve()
            if not args.check_baseline.is_absolute()
            else args.check_baseline
        )
        return check_baseline(data, baseline_path)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
