"""Command-line interface for validating TSP release artifacts."""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

from .specs import DEFAULT_MANIFEST
from .tools import staged_release_assets
from .verifier import Verifier


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Validate TSP release artifacts without third-party Python dependencies.",
    )
    parser.add_argument(
        "--manifest",
        type=Path,
        default=DEFAULT_MANIFEST,
        help=f"artifact manifest (default: {DEFAULT_MANIFEST})",
    )
    parser.add_argument(
        "--validate-manifest",
        action="store_true",
        help="validate only the release artifact manifest",
    )
    parser.add_argument(
        "--smoke-native-dir",
        type=Path,
        help="build and run a native program with an unpacked host CLI directory",
    )
    subparsers = parser.add_subparsers(dest="command")

    subparsers.add_parser("manifest", help="validate only the manifest")

    downloaded = subparsers.add_parser(
        "downloaded", help="validate an extracted CI artifact directory"
    )
    downloaded.add_argument("--root", type=Path, default=Path("ci-artifacts"))

    staged = subparsers.add_parser(
        "staged", help="validate staged release archives"
    )
    staged.add_argument("--root", type=Path, default=Path("release"))
    staged.add_argument(
        "--require-checksum",
        action="store_true",
        help="require SHA256SUMS in the staged directory",
    )

    checksums = subparsers.add_parser(
        "checksums", help="validate SHA256SUMS completeness and hashes"
    )
    checksums.add_argument("--root", type=Path, default=Path("release"))

    binary = subparsers.add_parser("binary", help="validate one CLI binary")
    binary.add_argument("--artifact", required=True)
    binary.add_argument("--path", type=Path, required=True)

    vsix = subparsers.add_parser("vsix", help="validate one VSIX package")
    vsix.add_argument("--target", required=True)
    vsix.add_argument("--path", type=Path, required=True)
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    verifier = Verifier(args.manifest.resolve())
    if args.validate_manifest:
        verifier.verify_manifest()
    elif args.command is None and args.smoke_native_dir is None:
        verifier.error("a subcommand or --validate-manifest is required")
    elif args.command == "manifest":
        verifier.verify_manifest()
    elif args.command == "downloaded":
        root = args.root.resolve()
        if not root.is_dir():
            verifier.error(f"downloaded artifact root is missing: {root}")
        else:
            verifier.verify_downloaded(root)
    elif args.command == "staged":
        root = args.root.resolve()
        if not root.is_dir():
            verifier.error(f"staged release root is missing: {root}")
        else:
            verifier.verify_staged(root, args.require_checksum)
    elif args.command == "checksums":
        root = args.root.resolve()
        if not root.is_dir():
            verifier.error(f"staged release root is missing: {root}")
        else:
            manifest = verifier.load_manifest()
            if manifest:
                verifier.verify_manifest()
                verifier.verify_checksum_manifest(
                    root, staged_release_assets(manifest)
                )
    elif args.command == "binary":
        target = args.artifact.removeprefix("tsp-cli-")
        verifier.verify_binary(
            args.path.resolve(),
            target,
            str(args.path),
            check_glibc=True,
            cli=True,
        )
    elif args.command == "vsix":
        verifier.verify_vsix(args.path.resolve(), args.target)
    elif args.command is not None:
        verifier.error(f"unknown subcommand: {args.command}")

    if args.smoke_native_dir is not None:
        directory = args.smoke_native_dir.resolve()
        if not directory.is_dir():
            verifier.error(f"native smoke directory is missing: {directory}")
        else:
            verifier.verify_native_build(directory)

    if verifier.errors:
        for error in verifier.errors:
            print(f"error: {error}", file=sys.stderr)
        return 1
    print("Artifact validation passed.")
    return 0
