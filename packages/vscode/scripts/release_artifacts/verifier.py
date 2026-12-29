"""Manifest, directory, checksum, and per-binary validation for TSP releases."""

from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

from .archives import ArchiveChecks
from .formats import FormatChecks
from .specs import (
    CLI_CROSS_ONLY_TARGETS,
    CLI_NATIVE_SMOKE_TARGETS,
    RELEASE_TARGETS,
    TARGETS,
    VSIX_PLATFORMS,
)
from .tools import (
    cli_archive_suffix,
    cli_filename,
    lsp_filename,
    runtime_member,
    staged_release_assets,
)

KNOWN_NON_RELEASE_ARTIFACTS = frozenset({"rust-coverage-report"})


class Verifier(ArchiveChecks, FormatChecks):
    """Aggregate every release artifact check and collect its errors."""

    def load_manifest(self) -> dict[str, list[str]]:
        try:
            manifest = json.loads(self.manifest_path.read_text())
        except (OSError, json.JSONDecodeError) as error:
            self.error(f"cannot read {self.manifest_path}: {error}")
            return {}
        if not isinstance(manifest, dict):
            self.error(f"{self.manifest_path}: root must be an object")
            return {}

        expected_keys = {"cli", "vsix", "vscode_targets"}
        if set(manifest) != expected_keys:
            self.error(
                f"{self.manifest_path}: expected keys {sorted(expected_keys)}, "
                f"got {sorted(manifest)}"
            )

        for kind, expected, prefix in (
            ("cli", len(RELEASE_TARGETS), "tsp-cli-"),
            ("vsix", len(VSIX_PLATFORMS), "vsix-"),
        ):
            value = manifest.get(kind)
            if not isinstance(value, list):
                self.error(f"{kind}: must be a JSON list")
                continue
            if len(value) != expected:
                self.error(
                    f"{kind}: expected {expected} artifact names, got {len(value)}"
                )
            if len(set(value)) != len(value):
                self.error(f"{kind}: artifact names must be unique")
            for name in value:
                if (
                    not isinstance(name, str)
                    or not name.startswith(prefix)
                    or len(name) == len(prefix)
                ):
                    self.error(f"{kind}: invalid artifact name {name!r}")

        targets = manifest.get("vscode_targets")
        if not isinstance(targets, dict):
            self.error("vscode_targets: must be a JSON object")
        else:
            if len(targets) != 9:
                self.error(f"vscode_targets: expected 9 entries, got {len(targets)}")
            if len(set(targets)) != len(targets):
                self.error("vscode_targets: target names must be unique")
            for target, rust_target in targets.items():
                if not isinstance(target, str) or not isinstance(rust_target, str) or not target or not rust_target:
                    self.error(f"vscode_targets: invalid mapping {target!r}: {rust_target!r}")

        return manifest

    def verify_manifest(self) -> None:
        manifest = self.load_manifest()
        if not manifest:
            return

        expected_cli = {f"tsp-cli-{target}" for target in RELEASE_TARGETS}
        expected_vsix = {f"vsix-{target}" for target in VSIX_PLATFORMS}
        self.require(len(RELEASE_TARGETS) == 25, "release target table must contain 25 targets")
        self.require(
            len(set(RELEASE_TARGETS)) == len(RELEASE_TARGETS),
            "release target table must not contain duplicates",
        )
        native_smoke = set(CLI_NATIVE_SMOKE_TARGETS)
        cross_only = set(CLI_CROSS_ONLY_TARGETS)
        self.require(
            len(native_smoke) == 9,
            "cli native smoke table must contain 9 targets",
        )
        self.require(
            len(cross_only) == 16,
            "cli cross-only smoke table must contain 16 targets",
        )
        self.require(
            not native_smoke & cross_only,
            "cli smoke tables must not overlap",
        )
        self.require(
            native_smoke | cross_only == set(RELEASE_TARGETS),
            "cli smoke tables must cover every CLI target",
        )
        self.require(
            "universal-apple-darwin" in RELEASE_TARGETS,
            "release target table must include universal-apple-darwin",
        )
        self.require(
            {"wasm32-wasip1-threads", "wasm32-wasip1"} <= set(RELEASE_TARGETS),
            "release target table must include both WASI targets",
        )
        self.require(
            len(VSIX_PLATFORMS) == 9,
            "VSIX target table must contain 9 platforms",
        )

        for kind, expected in (
            ("cli", expected_cli),
            ("vsix", expected_vsix),
        ):
            actual = set(manifest.get(kind, []))
            missing = sorted(expected - actual)
            unexpected = sorted(actual - expected)
            if missing:
                self.error(f"{kind}: missing artifact names: {', '.join(missing)}")
            if unexpected:
                self.error(
                    f"{kind}: unexpected artifact names: {', '.join(unexpected)}"
                )

        for target in RELEASE_TARGETS:
            self.require(target in TARGETS, f"no target metadata for {target}")

    def verify_downloaded(self, root: Path) -> None:
        manifest = self.load_manifest()
        if not manifest:
            return
        self.verify_manifest()

        expected = {
            *manifest.get("cli", []),
            *manifest.get("vsix", []),
        }
        actual = {entry.name for entry in root.iterdir() if entry.is_dir()}
        missing = sorted(expected - actual)
        unexpected = sorted(actual - expected - KNOWN_NON_RELEASE_ARTIFACTS)
        if missing:
            self.error(f"downloaded artifacts: missing directories: {', '.join(missing)}")
        if unexpected:
            self.error(
                f"downloaded artifacts: unexpected directories: {', '.join(unexpected)}"
            )

        for artifact in manifest.get("cli", []):
            target = artifact.removeprefix("tsp-cli-")
            directory = root / artifact
            filename = cli_filename(target)
            lsp_name = lsp_filename(target)
            runtime = runtime_member(target)
            expected_entries = sorted([filename, lsp_name, runtime])
            if directory.is_dir():
                entries = sorted(
                    entry.relative_to(directory).as_posix()
                    for entry in directory.rglob("*")
                    if entry.is_file() or entry.is_symlink()
                )
                if entries != expected_entries:
                    self.error(
                        f"{artifact}: expected only {expected_entries}, "
                        f"got {entries}"
                    )
            path = directory / filename
            self.verify_binary(
                path,
                target,
                f"{artifact}/{path.name}",
                check_glibc=True,
                cli=True,
            )
            lsp_path = directory / lsp_name
            self.verify_binary(
                lsp_path,
                target,
                f"{artifact}/{lsp_path.name}",
                check_glibc=True,
                expected_name=lsp_name,
            )
            library_path = directory / runtime
            self.verify_runtime_archive(
                library_path,
                target,
                f"{artifact}/{runtime}",
            )

        for artifact in manifest.get("vsix", []):
            directory = root / artifact
            if not directory.is_dir():
                self.error(f"{artifact}: missing artifact directory")
                continue
            files = sorted(
                entry
                for entry in directory.iterdir()
                if entry.is_file() and entry.suffix == ".vsix"
            )
            if len(files) != 1:
                self.error(f"{artifact}: expected exactly one .vsix, got {len(files)}")
                continue
            self.verify_vsix(files[0], artifact.removeprefix("vsix-"))

    def verify_staged(self, root: Path, require_checksum: bool) -> None:
        manifest = self.load_manifest()
        if not manifest:
            return
        self.verify_manifest()

        expected = staged_release_assets(manifest)
        expected_files = set(expected)
        if require_checksum:
            expected_files.add("SHA256SUMS")

        actual = {entry.name for entry in root.iterdir() if entry.is_file()}
        missing = sorted(expected_files - actual)
        unexpected = sorted(actual - expected_files)
        if missing:
            self.error(f"staged release: missing files: {', '.join(missing)}")
        if unexpected:
            self.error(f"staged release: unexpected files: {', '.join(unexpected)}")

        for artifact in manifest.get("cli", []):
            target = artifact.removeprefix("tsp-cli-")
            suffix = cli_archive_suffix(target)
            archive_path = root / f"{artifact}{suffix}"
            if not archive_path.is_file():
                continue
            if suffix == ".zip":
                self.verify_cli_zip(archive_path, target, artifact)
            else:
                self.verify_cli_tar(archive_path, target, artifact)

        for artifact in manifest.get("vsix", []):
            target = artifact.removeprefix("vsix-")
            path = root / f"tsp-vscode-{target}.vsix"
            if path.is_file():
                self.verify_vsix(path, target)

        if require_checksum:
            self.verify_checksum_manifest(root, expected)

    def verify_checksum_manifest(
        self, root: Path, expected_assets: set[str]
    ) -> None:
        path = root / "SHA256SUMS"
        label = "staged release/SHA256SUMS"
        if not self.verify_nonempty(path, label):
            return
        try:
            lines = path.read_text(encoding="utf-8").splitlines()
        except (OSError, UnicodeError) as error:
            self.error(f"{label}: cannot read: {error}")
            return

        entries: dict[str, str] = {}
        for line_number, line in enumerate(lines, 1):
            if not line:
                self.error(f"{label}:{line_number}: empty checksum line")
                continue
            match = re.fullmatch(r"([0-9a-fA-F]{64}) [ *](.+)", line)
            if match is None:
                self.error(f"{label}:{line_number}: malformed checksum line")
                continue
            digest, filename = match.groups()
            if (
                filename in {".", ".."}
                or "/" in filename
                or "\\" in filename
                or Path(filename).name != filename
            ):
                self.error(
                    f"{label}:{line_number}: unsafe checksum filename "
                    f"{filename!r}"
                )
                continue
            if filename in entries:
                self.error(f"{label}:{line_number}: duplicate checksum for {filename}")
                continue
            entries[filename] = digest.lower()

        missing = sorted(expected_assets - entries.keys())
        unknown = sorted(entries.keys() - expected_assets)
        if missing:
            self.error(
                f"{label}: missing checksums for release files: {', '.join(missing)}"
            )
        if unknown:
            self.error(
                f"{label}: checksums for unknown release files: {', '.join(unknown)}"
            )

        actual_assets = {
            entry.name
            for entry in root.iterdir()
            if entry.is_file() and entry.name != "SHA256SUMS"
        }
        missing_assets = sorted(expected_assets - actual_assets)
        unknown_assets = sorted(actual_assets - expected_assets)
        if missing_assets:
            self.error(
                "staged release: missing files for checksum manifest: "
                f"{', '.join(missing_assets)}"
            )
        if unknown_assets:
            self.error(
                "staged release: unknown files outside checksum manifest: "
                f"{', '.join(unknown_assets)}"
            )

        for filename, expected_digest in sorted(entries.items()):
            if filename not in expected_assets:
                continue
            asset = root / filename
            if not asset.is_file():
                self.error(f"{label}: checksummed release file is missing: {filename}")
                continue
            try:
                actual_digest = hashlib.sha256(asset.read_bytes()).hexdigest()
            except OSError as error:
                self.error(f"{label}: cannot hash {filename}: {error}")
                continue
            if actual_digest != expected_digest:
                self.error(f"{label}: checksum mismatch for {filename}")

    def verify_native_build(self, directory: Path) -> None:
        """Build and run a native binary without a Rust toolchain available.

        Copy the unpacked CLI into a clean temporary directory so the build
        must discover the packaged runtime archive next to the copied
        executable, rather than accidentally finding a Cargo workspace.
        """
        executable = "tsp.exe" if (directory / "tsp.exe").is_file() else "tsp"
        cli = directory / executable
        runtime_names = ("libtsp_runtime.a", "tsp_runtime.lib")
        runtime = next(
            (
                directory / "lib" / name
                for name in runtime_names
                if (directory / "lib" / name).is_file()
            ),
            None,
        )
        if not cli.is_file():
            self.error(f"native smoke: missing CLI executable {cli}")
            return
        if runtime is None:
            self.error(
                "native smoke: missing packaged lib/libtsp_runtime.a "
                "or lib/tsp_runtime.lib"
            )
            return

        try:
            with tempfile.TemporaryDirectory(prefix="tsp-native-smoke-") as tmp:
                clean_root = Path(tmp)
                clean_cli = clean_root / executable
                clean_runtime = clean_root / "lib" / runtime.name
                clean_runtime.parent.mkdir()
                shutil.copy2(cli, clean_cli)
                shutil.copy2(runtime, clean_runtime)
                clean_cli.chmod(clean_cli.stat().st_mode | 0o111)

                source = clean_root / "hello.tsp"
                source.write_text(
                    'import { Console } from "std/process"\n\n'
                    'function main(): void { Console.info("hello") }\n\n'
                    "main()\n",
                    encoding="utf-8",
                )
                output_name = "hello.exe" if executable.endswith(".exe") else "hello"
                output = clean_root / output_name
                environment = {
                    **{
                        key: value
                        for key, value in os.environ.items()
                        if key not in {"CARGO", "RUSTC", "TSP_RUNTIME_LIB"}
                    },
                    "CARGO": "/nonexistent",
                    "RUSTC": "/nonexistent",
                }

                build = subprocess.run(
                    [
                        str(clean_cli),
                        "build",
                        "hello.tsp",
                        "--target",
                        "native",
                        "-o",
                        output_name,
                    ],
                    cwd=clean_root,
                    env=environment,
                    capture_output=True,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    check=False,
                )
                if build.returncode != 0:
                    detail = (build.stderr or build.stdout).strip()
                    self.error(
                        "native smoke: tsp build --target native failed "
                        f"with exit {build.returncode}: {detail}"
                    )
                    return
                executable_output = output
                if not executable_output.is_file() and executable.endswith(".exe"):
                    executable_output = clean_root / "hello.exe"
                if not executable_output.is_file():
                    self.error(f"native smoke: tsp build did not create {output_name}")
                    return
                run = subprocess.run(
                    [str(executable_output)],
                    cwd=clean_root,
                    env=environment,
                    capture_output=True,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    check=False,
                )
                if run.returncode != 0:
                    detail = (run.stderr or run.stdout).strip()
                    self.error(
                        f"native smoke: {output_name} exited {run.returncode}: "
                        f"{detail}"
                    )
                elif (run.stdout or "").strip() != "hello":
                    self.error(
                        f"native smoke: {output_name} produced unexpected output: "
                        f"{(run.stdout or '').strip()!r}"
                    )
        except OSError as error:
            self.error(f"native smoke: cannot execute packaged CLI: {error}")

    def verify_binary(
        self,
        path: Path,
        target: str,
        label: str,
        *,
        check_glibc: bool,
        cli: bool = False,
        expected_name: str | None = None,
    ) -> None:
        spec = TARGETS.get(target)
        if spec is None:
            self.error(f"{label}: unknown target {target}")
            return
        if expected_name is None and cli:
            expected_name = cli_filename(target)
        if expected_name is not None and path.name != expected_name:
            self.error(
                f"{label}: expected filename {expected_name}, got {path.name}"
            )
        if spec.format == "wasm":
            self.verify_wasm(path, label)
            return
        if not self.verify_nonempty(path, label):
            return
        try:
            magic = path.read_bytes()[:8]
        except OSError as error:
            self.error(f"{label}: cannot read: {error}")
            return

        if spec.format == "elf":
            if not magic.startswith(b"\x7fELF"):
                self.error(f"{label}: expected ELF, got {magic[:4]!r}")
            else:
                self.verify_elf(path, spec, label, check_glibc, cli)
        elif spec.format == "pe":
            if not magic.startswith(b"MZ"):
                self.error(f"{label}: expected PE, got {magic[:2]!r}")
            else:
                self.verify_pe(path, spec, label, target)
        elif spec.format == "macho":
            self.verify_macho(path, spec, label)
        elif spec.format == "macho-universal":
            self.verify_macho_universal(path, spec, label)
        else:
            self.error(f"{label}: unsupported format {spec.format}")
