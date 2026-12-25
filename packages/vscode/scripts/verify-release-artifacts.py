#!/usr/bin/env python3
"""Validate TSP release artifacts without third-party Python dependencies."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from dataclasses import dataclass
from pathlib import Path


REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_MANIFEST = REPO_ROOT / ".github" / "release-artifacts.json"


@dataclass(frozen=True)
class TargetSpec:
    family: str
    format: str
    archs: tuple[str, ...]
    glibc: str | None = None
    static_required: bool = False
    crt_static: bool = False
    big_endian: bool = False


TARGETS: dict[str, TargetSpec] = {
    "aarch64-apple-darwin": TargetSpec(
        "darwin", "macho", ("arm64",)
    ),
    "x86_64-apple-darwin": TargetSpec(
        "darwin", "macho", ("x86_64",)
    ),
    "universal-apple-darwin": TargetSpec(
        "darwin",
        "macho-universal",
        ("x86_64", "arm64"),
    ),
    "x86_64-pc-windows-msvc": TargetSpec(
        "windows", "pe", ("x86_64",), crt_static=True
    ),
    "x86_64-pc-windows-gnu": TargetSpec(
        "windows", "pe", ("x86_64",), crt_static=True
    ),
    "aarch64-pc-windows-msvc": TargetSpec(
        "windows", "pe", ("arm64",), crt_static=True
    ),
    "i686-pc-windows-msvc": TargetSpec(
        "windows", "pe", ("x86",), crt_static=True
    ),
    "x86_64-unknown-linux-gnu": TargetSpec(
        "linux",
        "elf",
        ("x86_64",),
        glibc="2.17",
    ),
    "aarch64-unknown-linux-gnu": TargetSpec(
        "linux",
        "elf",
        ("arm64",),
        glibc="2.17",
    ),
    "armv7-unknown-linux-gnueabihf": TargetSpec(
        "linux",
        "elf",
        ("arm",),
        glibc="2.17",
    ),
    "powerpc64le-unknown-linux-gnu": TargetSpec(
        "linux",
        "elf",
        ("ppc64le",),
        glibc="2.19",
    ),
    "s390x-unknown-linux-gnu": TargetSpec(
        "linux",
        "elf",
        ("s390x",),
        glibc="2.17",
        big_endian=True,
    ),
    "riscv64gc-unknown-linux-gnu": TargetSpec(
        "linux",
        "elf",
        ("riscv64",),
        glibc="2.34",
    ),
    "loongarch64-unknown-linux-gnu": TargetSpec(
        "linux",
        "elf",
        ("loongarch64",),
        glibc="2.36",
    ),
    "x86_64-unknown-linux-musl": TargetSpec(
        "linux",
        "elf",
        ("x86_64",),
        static_required=True,
    ),
    "aarch64-unknown-linux-musl": TargetSpec(
        "linux",
        "elf",
        ("arm64",),
        static_required=True,
    ),
    "armv7-unknown-linux-musleabihf": TargetSpec(
        "linux",
        "elf",
        ("arm",),
        static_required=True,
    ),
    "x86_64-unknown-freebsd": TargetSpec(
        "freebsd", "elf", ("x86_64",)
    ),
    "aarch64-unknown-freebsd": TargetSpec(
        "freebsd", "elf", ("arm64",)
    ),
    "aarch64-linux-android": TargetSpec(
        "android", "elf", ("arm64",)
    ),
    "armv7-linux-androideabi": TargetSpec(
        "android", "elf", ("arm",)
    ),
    "aarch64-unknown-linux-ohos": TargetSpec(
        "ohos", "elf", ("arm64",)
    ),
    "x86_64-unknown-linux-ohos": TargetSpec(
        "ohos", "elf", ("x86_64",)
    ),
    "wasm32-wasip1-threads": TargetSpec("wasi", "wasm", ("wasm32",)),
    "wasm32-wasip1": TargetSpec("wasi", "wasm", ("wasm32",)),
}

RELEASE_TARGETS = (
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "universal-apple-darwin",
    "x86_64-pc-windows-msvc",
    "x86_64-pc-windows-gnu",
    "aarch64-pc-windows-msvc",
    "i686-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "armv7-unknown-linux-gnueabihf",
    "powerpc64le-unknown-linux-gnu",
    "s390x-unknown-linux-gnu",
    "riscv64gc-unknown-linux-gnu",
    "loongarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "armv7-unknown-linux-musleabihf",
    "aarch64-linux-android",
    "armv7-linux-androideabi",
    "aarch64-unknown-linux-ohos",
    "x86_64-unknown-linux-ohos",
    "x86_64-unknown-freebsd",
    "aarch64-unknown-freebsd",
    "wasm32-wasip1-threads",
    "wasm32-wasip1",
)

CLI_NATIVE_SMOKE_TARGETS = (
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "universal-apple-darwin",
    "x86_64-pc-windows-msvc",
    "x86_64-pc-windows-gnu",
    "aarch64-pc-windows-msvc",
    "i686-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
)

CLI_CROSS_ONLY_TARGETS = (
    "aarch64-unknown-linux-gnu",
    "armv7-unknown-linux-gnueabihf",
    "powerpc64le-unknown-linux-gnu",
    "s390x-unknown-linux-gnu",
    "riscv64gc-unknown-linux-gnu",
    "loongarch64-unknown-linux-gnu",
    "aarch64-unknown-linux-musl",
    "armv7-unknown-linux-musleabihf",
    "aarch64-linux-android",
    "armv7-linux-androideabi",
    "aarch64-unknown-linux-ohos",
    "x86_64-unknown-linux-ohos",
    "x86_64-unknown-freebsd",
    "aarch64-unknown-freebsd",
    "wasm32-wasip1-threads",
    "wasm32-wasip1",
)


VSIX_PLATFORMS: dict[str, str] = {
    "darwin-arm64": "aarch64-apple-darwin",
    "darwin-x64": "x86_64-apple-darwin",
    "linux-x64": "x86_64-unknown-linux-gnu",
    "linux-arm64": "aarch64-unknown-linux-gnu",
    "linux-armhf": "armv7-unknown-linux-gnueabihf",
    "alpine-x64": "x86_64-unknown-linux-musl",
    "alpine-arm64": "aarch64-unknown-linux-musl",
    "win32-x64": "x86_64-pc-windows-msvc",
    "win32-arm64": "aarch64-pc-windows-msvc",
}

WINDOWS_CRT_IMPORTS = re.compile(
    r"^(?:vcruntime|msvcp|ucrtbase|api-ms-win-crt|concrt|vccorlib|"
    r"msvcrt|libgcc_s|libstdc\+\+|libwinpthread)",
    re.IGNORECASE,
)

# windows-gnu uses the OS-provided msvcrt.dll as its C runtime. Rust's
# +crt-static still removes the MinGW runtime DLLs, so validate those
# separately instead of claiming that msvcrt itself is statically linked.
WINDOWS_GNU_RUNTIME_IMPORTS = re.compile(
    r"^(?:libgcc_s|libstdc\+\+|libwinpthread)",
    re.IGNORECASE,
)


class Verifier:
    def __init__(self, manifest_path: Path) -> None:
        self.manifest_path = manifest_path
        self.errors: list[str] = []
        self.file_tool = find_tool("file")
        self.readelf = find_tool("readelf", "llvm-readelf")
        self.objdump = find_tool("llvm-objdump")
        self.lipo = find_tool("lipo", "llvm-lipo")

    def error(self, message: str) -> None:
        self.errors.append(message)

    def require(self, condition: bool, message: str) -> bool:
        if not condition:
            self.error(message)
        return condition

    def run(self, command: list[str], label: str) -> str | None:
        try:
            result = subprocess.run(
                command,
                check=False,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
            )
        except OSError as error:
            self.error(f"{label}: cannot run {command[0]}: {error}")
            return None
        if result.returncode != 0:
            detail = (result.stderr or result.stdout).strip()
            self.error(
                f"{label}: {Path(command[0]).name} exited "
                f"{result.returncode}: {detail}"
            )
            return None
        return result.stdout

    def load_manifest(self) -> dict[str, list[str]]:
        try:
            manifest = json.loads(self.manifest_path.read_text())
        except (OSError, json.JSONDecodeError) as error:
            self.error(f"cannot read {self.manifest_path}: {error}")
            return {}
        if not isinstance(manifest, dict):
            self.error(f"{self.manifest_path}: root must be an object")
            return {}

        expected_keys = {"cli", "vsix"}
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
        unexpected = sorted(actual - expected)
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
            expected_entries = sorted([filename, lsp_name])
            if directory.is_dir():
                entries = sorted(entry.name for entry in directory.iterdir())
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

    def verify_cli_zip(self, path: Path, target: str, label: str) -> None:
        filenames = ["tsp.exe", "tsp-lsp.exe"]
        try:
            with zipfile.ZipFile(path) as archive:
                names = archive.namelist()
                if sorted(names) != sorted(filenames):
                    self.error(f"{label}: unexpected ZIP contents: {names}")
                    return
                if archive.testzip() is not None:
                    self.error(f"{label}: corrupt ZIP payload")
                    return
                with tempfile.TemporaryDirectory() as temporary:
                    for filename in filenames:
                        binary = Path(temporary) / filename
                        binary.write_bytes(archive.read(filename))
                        self.verify_binary(
                            binary,
                            target,
                            f"{label}/{filename}",
                            check_glibc=True,
                            cli=filename == "tsp.exe",
                            expected_name=filename,
                        )
        except (OSError, zipfile.BadZipFile) as error:
            self.error(f"{label}: cannot read ZIP: {error}")

    def verify_cli_tar(self, path: Path, target: str, label: str) -> None:
        if target.startswith("wasm32-wasi"):
            filenames = ["tsp.wasm", "tsp-lsp.wasm"]
        else:
            filenames = ["tsp", "tsp-lsp"]
        try:
            with tarfile.open(path, "r:gz") as archive:
                members = archive.getmembers()
                if sorted(member.name for member in members) != sorted(filenames):
                    self.error(
                        f"{label}: unexpected tar contents: "
                        f"{[member.name for member in members]}"
                    )
                    return
                by_name = {member.name: member for member in members}
                with tempfile.TemporaryDirectory() as temporary:
                    for filename in filenames:
                        member = by_name[filename]
                        if not member.isfile():
                            self.error(f"{label}: {filename} is not a regular file")
                            continue
                        if not filename.endswith(".wasm") and (member.mode & 0o111) == 0:
                            self.error(f"{label}: {filename} is not executable")
                            continue
                        extracted = archive.extractfile(member)
                        if extracted is None:
                            self.error(f"{label}: cannot extract {filename}")
                            continue
                        binary = Path(temporary) / filename
                        binary.write_bytes(extracted.read())
                        self.verify_binary(
                            binary,
                            target,
                            f"{label}/{filename}",
                            check_glibc=True,
                            cli=filename in {"tsp", "tsp.exe", "tsp.wasm"},
                            expected_name=filename,
                        )
        except (OSError, tarfile.TarError) as error:
            self.error(f"{label}: cannot read tar.gz: {error}")

    def verify_vsix(self, path: Path, target: str) -> None:
        rust_target = VSIX_PLATFORMS.get(target)
        if rust_target is None:
            self.error(f"{path}: unknown VSIX target {target!r}")
            return
        spec = TARGETS[rust_target]
        lsp_name = lsp_filename(rust_target)
        try:
            with zipfile.ZipFile(path) as archive:
                if archive.testzip() is not None:
                    self.error(f"{path}: corrupt ZIP payload")
                    return
                names = set(archive.namelist())
                transaction_files = sorted(
                    name
                    for name in names
                    if ".napi-rs-filesystem-transaction" in name
                )
                if transaction_files:
                    self.error(
                        f"{path}: contains napi filesystem transaction files: "
                        f"{', '.join(transaction_files)}"
                    )

                server_scripts = sorted(
                    name
                    for name in names
                    if re.fullmatch(
                        r"extension/server/language-server/[^/]+\.(?:cjs|mjs|js)",
                        name,
                    )
                )
                for script in server_scripts:
                    if b"@tsp/stdlib" in archive.read(script):
                        self.error(
                            f"{path}: {script} still requires "
                            "@tsp/stdlib at runtime"
                        )

                required = {
                    "extension.vsixmanifest",
                    "[Content_Types].xml",
                    "extension/package.json",
                    "extension/dist/extension.cjs",
                    "extension/language-configuration.json",
                    "extension/syntaxes/tsp.tmLanguage.json",
                    "extension/server/language-server/bin.cjs",
                    f"extension/server/language-server/{lsp_name}",
                    "extension/server/language-server/stdlib/std/index.d.tsp",
                    "extension/server/language-server/stdlib/std/operator.d.tsp",
                    "extension/server/language-server/stdlib/std/collections.d.tsp",
                    "extension/server/language-server/stdlib/std/async.d.tsp",
                    "extension/server/language-server/stdlib/std/math.d.tsp",
                    "extension/server/language-server/stdlib/std/time.d.tsp",
                    "extension/server/language-server/stdlib/std/encoding.d.tsp",
                    "extension/server/language-server/stdlib/std/ast.d.tsp",
                    "extension/server/language-server/stdlib/std/process.d.tsp",
                }
                missing = sorted(required - names)
                if missing:
                    self.error(f"{path}: missing files: {', '.join(missing)}")

                unexpected_server = sorted(
                    name
                    for name in names
                    if name.startswith("extension/server/")
                    and not name.startswith("extension/server/language-server/")
                )
                if unexpected_server:
                    self.error(
                        f"{path}: unexpected server files: "
                        f"{', '.join(unexpected_server)}"
                    )

                native_files = sorted(
                    name for name in names if name.endswith(".node")
                )
                if native_files:
                    self.error(
                        f"{path}: must not contain native .node files: "
                        f"{', '.join(native_files)}"
                    )

                manifest = archive.read("extension.vsixmanifest").decode(
                    "utf-8", errors="replace"
                )
                if f'TargetPlatform="{target}"' not in manifest:
                    self.error(
                        f"{path}: extension.vsixmanifest does not target {target}"
                    )

                if any(name.endswith(".debug.wasm") for name in names):
                    self.error(f"{path}: contains a debug WASM artifact")

                lsp_entry = f"extension/server/language-server/{lsp_name}"
                if lsp_entry in names:
                    with tempfile.TemporaryDirectory() as temporary:
                        binary = Path(temporary) / lsp_name
                        binary.write_bytes(archive.read(lsp_entry))
                        self.verify_binary(
                            binary,
                            rust_target,
                            f"{path.name}/{lsp_name}",
                            check_glibc=spec.glibc is not None,
                            expected_name=lsp_name,
                        )
        except (OSError, zipfile.BadZipFile) as error:
            self.error(f"{path}: cannot read VSIX: {error}")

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

    def verify_elf(
        self,
        path: Path,
        spec: TargetSpec,
        label: str,
        check_glibc: bool,
        cli: bool,
    ) -> None:
        if self.readelf is None:
            self.error(f"{label}: readelf/llvm-readelf is required for ELF checks")
            return
        header = self.run([self.readelf, "-h", str(path)], label)
        if header is None:
            return

        machine = match_value(header, r"Machine:\s*(.+)")
        expected_machine = {
            "x86_64": "Advanced Micro Devices X86-64",
            "arm64": "AArch64",
            "arm": "ARM",
            "ppc64le": "PowerPC64",
            "s390x": "IBM S/390",
            "riscv64": "RISC-V",
            "loongarch64": "LoongArch",
        }.get(spec.archs[0])
        if expected_machine is None:
            self.error(f"{label}: no ELF machine mapping for {spec.archs[0]}")
        elif expected_machine.lower() not in machine.lower():
            self.error(
                f"{label}: expected ELF machine {expected_machine}, got {machine}"
            )
        expected_endian = "big endian" if spec.big_endian else "little endian"
        if expected_endian not in header.lower():
            self.error(f"{label}: expected {expected_endian} ELF")

        program_headers = self.run([self.readelf, "-l", str(path)], label) or ""
        has_interpreter = "INTERP" in program_headers
        dynamic = self.run([self.readelf, "-d", str(path)], label) or ""
        needed = re.findall(r"\(NEEDED\).*?\[(.+?)\]", dynamic)

        if spec.static_required and cli:
            if has_interpreter or needed:
                self.error(
                    f"{label}: CLI musl artifact must be statically linked "
                    f"(interpreter={has_interpreter}, needed={needed})"
                )
            return

        if spec.family == "linux":
            allowed = re.compile(
                r"^(?:"
                r"libc\.so\.6|libm\.so\.6|libgcc_s\.so\.1|libpthread\.so\.0|"
                r"libdl\.so\.2|librt\.so\.1|libresolv\.so\.2|libutil\.so\.1|"
                r"libc\.so|libm\.so|libdl\.so|libpthread\.so|libgcc_s\.so|"
                r"ld-linux-[^/]+\.so\.\d+|ld64\.so\.\d+|"
                r"libc\.musl-[^/]+\.so\.\d+|ld-musl-[^/]+\.so\.\d+"
                r")$"
            )
            for library in needed:
                if not allowed.match(library):
                    self.error(
                        f"{label}: non-portable Linux dependency {library}"
                    )
            if check_glibc and spec.glibc:
                self.verify_glibc(path, label, spec.glibc)
        elif spec.family == "freebsd":
            allowed = re.compile(
                r"^(?:"
                r"libc\.so\.\d+|libm\.so\.\d+|libgcc_s\.so\.\d+|"
                r"libthr\.so\.\d+|libpthread\.so\.\d+|libutil\.so\.\d+|"
                r"libunwind\.so\.\d+"
                r")$"
            )
            for library in needed:
                if not allowed.match(library):
                    self.error(f"{label}: non-portable FreeBSD dependency {library}")

    def verify_glibc(self, path: Path, label: str, baseline: str) -> None:
        if self.readelf is None:
            return
        output = self.run(
            [self.readelf, "--version-info", str(path)],
            label,
        )
        if output is None:
            return
        versions = [
            tuple(int(part) for part in value.split("."))
            for value in re.findall(r"GLIBC_(\d+(?:\.\d+)+)", output)
        ]
        if not versions:
            return
        required = max(versions)
        allowed = tuple(int(part) for part in baseline.split("."))
        if required > allowed:
            self.error(
                f"{label}: requires GLIBC_{'.'.join(map(str, required))}, "
                f"baseline is {baseline}"
            )
        if "GLIBC_PRIVATE" in output:
            self.error(f"{label}: imports GLIBC_PRIVATE")
        if re.search(r"GLIBC_ABI_", output) and allowed < (2, 36):
            self.error(
                f"{label}: imports a GLIBC ABI marker newer than the {baseline} baseline"
            )

    def verify_pe(
        self, path: Path, spec: TargetSpec, label: str, target: str
    ) -> None:
        file_output = self.file_output(path, label)
        if file_output is None:
            return
        if "pe32" not in file_output.lower():
            self.error(f"{label}: expected PE32/PE32+, got {file_output}")
            return
        if not pe_arch_in_file_output(file_output, spec.archs[0]):
            self.error(
                f"{label}: expected PE architecture {spec.archs[0]}, "
                f"got {file_output}"
            )

        if self.objdump is None:
            self.error(f"{label}: llvm-objdump is required for PE import checks")
            return
        output = self.run([self.objdump, "-p", str(path)], label)
        if output is None:
            return

        imports = re.findall(r"DLL Name:\s*(\S+)", output, re.IGNORECASE)
        forbidden = (
            WINDOWS_GNU_RUNTIME_IMPORTS
            if spec.crt_static and target == "x86_64-pc-windows-gnu"
            else WINDOWS_CRT_IMPORTS
        )
        for library in imports:
            if forbidden.match(library):
                self.error(
                    f"{label}: non-static Windows runtime import {library}"
                )

    def verify_macho(self, path: Path, spec: TargetSpec, label: str) -> None:
        file_output = self.file_output(path, label)
        if file_output is None:
            return
        if "mach-o" not in file_output.lower():
            self.error(f"{label}: expected Mach-O, got {file_output}")
            return
        for arch in spec.archs:
            if not macho_arch_in_file_output(file_output, arch):
                self.error(f"{label}: Mach-O does not contain {arch}: {file_output}")
        self.verify_macho_dependencies(path, label, universal=False)

    def verify_macho_universal(
        self, path: Path, spec: TargetSpec, label: str
    ) -> None:
        try:
            magic = path.read_bytes()[:4]
        except OSError as error:
            self.error(f"{label}: cannot read: {error}")
            return
        if magic not in {b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca"}:
            self.error(f"{label}: expected Mach-O universal binary")
            return

        found: set[str] = set()
        if self.objdump:
            output = self.run(
                [self.objdump, "--macho", "--universal-headers", str(path)],
                label,
            )
            if output:
                found = {
                    arch.strip()
                    for arch in re.findall(r"^architecture\s+(.+)$", output, re.M)
                }
        if not found and self.file_tool:
            output = self.file_output(path, label) or ""
            found = {
                arch
                for arch in spec.archs
                if macho_arch_in_file_output(output, arch)
            }
        expected = set(spec.archs)
        if found != expected:
            self.error(
                f"{label}: expected universal architectures {sorted(expected)}, "
                f"got {sorted(found)}"
            )
        if self.lipo:
            for arch in spec.archs:
                if self.run(
                    [self.lipo, str(path), "-verify_arch", arch],
                    label,
                ) is None:
                    self.error(f"{label}: lipo -verify_arch {arch} failed")
        self.verify_macho_dependencies(path, label, universal=True)

    def verify_macho_dependencies(
        self, path: Path, label: str, *, universal: bool
    ) -> None:
        if self.objdump is None:
            self.error(f"{label}: llvm-objdump is required for Mach-O checks")
            return
        id_command = [self.objdump, "--macho", "--dylib-id"]
        if universal:
            id_command.append("--arch=all")
        id_command.append(str(path))
        id_output = self.run(id_command, label) or ""
        own_ids = {
            match.group(1)
            for match in re.finditer(r"^\s*(/[^\s]+)\s*$", id_output, re.M)
        }

        command = [self.objdump, "--macho", "--dylibs-used"]
        if universal:
            command.append("--arch=all")
        command.append(str(path))
        output = self.run(command, label)
        if output is None:
            return
        for line in output.splitlines():
            match = re.match(r"\s+(/[^ ]+)\s+\(compatibility", line)
            if match is None:
                continue
            library = match.group(1)
            if library in own_ids:
                continue
            if not (
                library.startswith("/usr/lib/")
                or library.startswith("/System/Library/")
            ):
                self.error(f"{label}: non-system Mach-O dependency {library}")

    def verify_wasm(self, path: Path, label: str) -> None:
        if not self.verify_nonempty(path, label):
            return
        try:
            data = path.read_bytes()[:8]
        except OSError as error:
            self.error(f"{label}: cannot read: {error}")
            return
        if not is_wasm(data):
            self.error(f"{label}: invalid WASM header {data[:4]!r}")

    def verify_nonempty(self, path: Path, label: str) -> bool:
        if not path.is_file():
            self.error(f"{label}: missing {path}")
            return False
        try:
            if path.stat().st_size == 0:
                self.error(f"{label}: empty {path}")
                return False
        except OSError as error:
            self.error(f"{label}: cannot stat {path}: {error}")
            return False
        return True

    def file_output(self, path: Path, label: str) -> str | None:
        if self.file_tool is None:
            self.error(f"{label}: file command is required")
            return None
        return self.run([self.file_tool, "-b", str(path)], label)


def find_tool(*names: str) -> str | None:
    for name in names:
        path = shutil.which(name)
        if path:
            return path
    common = [
        Path("/opt/homebrew/opt/llvm/bin"),
        Path("/usr/local/opt/llvm/bin"),
        Path("/usr/lib/llvm/bin"),
    ]
    common.extend(
        sorted(Path("/usr/lib").glob("llvm-*/bin"), reverse=True)
    )
    for directory in common:
        for name in names:
            candidate = directory / name
            if candidate.is_file() and os.access(candidate, os.X_OK):
                return str(candidate)
    return None


def match_value(text: str, pattern: str) -> str:
    match = re.search(pattern, text)
    return match.group(1).strip() if match else ""


def macho_arch_in_file_output(output: str, arch: str) -> bool:
    normalized = output.lower()
    if arch == "arm64":
        return bool(re.search(r"\b(?:arm64|aarch64)\b", normalized))
    if arch == "x86_64":
        return "x86_64" in normalized
    return arch.lower() in normalized


def pe_arch_in_file_output(output: str, arch: str) -> bool:
    normalized = output.lower()
    if arch == "x86_64":
        return "x86-64" in normalized or "x86_64" in normalized
    if arch == "arm64":
        return "aarch64" in normalized or "arm64" in normalized
    if arch == "x86":
        return (
            "intel 80386" in normalized
            or "i386" in normalized
            or "x86" in normalized and "x86-64" not in normalized
        )
    return arch.lower() in normalized


def is_wasm(data: bytes) -> bool:
    return len(data) >= 8 and data[:4] == b"\x00asm" and data[4:8] == b"\x01\x00\x00\x00"


def cli_filename(target: str) -> str:
    if target == "universal-apple-darwin":
        return "tsp-universal-apple-darwin"
    if "windows" in target:
        return "tsp.exe"
    if target.startswith("wasm32-wasi"):
        return "tsp.wasm"
    return "tsp"


def lsp_filename(target: str) -> str:
    if target == "universal-apple-darwin":
        return "tsp-lsp-universal-apple-darwin"
    if "windows" in target:
        return "tsp-lsp.exe"
    if target.startswith("wasm32-wasi"):
        return "tsp-lsp.wasm"
    return "tsp-lsp"


def cli_archive_suffix(target: str) -> str:
    return ".zip" if "windows" in target else ".tar.gz"


def staged_release_assets(manifest: dict[str, list[str]]) -> set[str]:
    expected: set[str] = set()
    for artifact in manifest.get("cli", []):
        target = artifact.removeprefix("tsp-cli-")
        expected.add(f"{artifact}{cli_archive_suffix(target)}")
    expected.update(
        f"tsp-vscode-{artifact.removeprefix('vsix-')}.vsix"
        for artifact in manifest.get("vsix", [])
    )
    return expected


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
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
    elif args.command is None:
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
    else:
        raise AssertionError(args.command)

    if verifier.errors:
        for error in verifier.errors:
            print(f"error: {error}", file=sys.stderr)
        return 1
    print("Artifact validation passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
