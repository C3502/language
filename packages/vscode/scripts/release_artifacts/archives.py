"""Archive checks for CLI tarballs, CLI zip files, and VSIX packages."""

from __future__ import annotations

import re
import tarfile
import tempfile
import zipfile
from pathlib import Path

from .base import VerifierBase
from .specs import TARGETS, VSIX_PLATFORMS
from .tools import lsp_filename, runtime_member


class ArchiveChecks(VerifierBase):
    """Validate the contents of packaged CLI archives and VSIX artifacts."""

    def verify_runtime_archive(self, path: Path, target: str, label: str) -> None:
        if not self.verify_nonempty(path, label):
            return
        try:
            magic = path.read_bytes()[:8]
        except OSError as error:
            self.error(f"{label}: cannot read: {error}")
            return
        if target == "universal-apple-darwin":
            universal = magic[:4] in {b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca"}
            if not universal:
                self.error(
                    f"{label}: expected universal Mach-O static archive, "
                    f"got {magic[:4]!r}"
                )
        elif not magic.startswith(b"!<arch>\n"):
            self.error(f"{label}: expected ar static archive, got {magic[:8]!r}")

    def verify_cli_zip(self, path: Path, target: str, label: str) -> None:
        binaries = ["tsp.exe", "tsp-lsp.exe"]
        runtime = runtime_member(target)
        filenames = [*binaries, runtime]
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
                    for filename in binaries:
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
                    library = Path(temporary) / runtime
                    library.parent.mkdir(parents=True, exist_ok=True)
                    library.write_bytes(archive.read(runtime))
                    self.verify_runtime_archive(
                        library, target, f"{label}/{runtime}"
                    )
        except (OSError, zipfile.BadZipFile) as error:
            self.error(f"{label}: cannot read ZIP: {error}")

    def verify_cli_tar(self, path: Path, target: str, label: str) -> None:
        if target.startswith("wasm32-wasi"):
            binaries = ["tsp.wasm", "tsp-lsp.wasm"]
        else:
            binaries = ["tsp", "tsp-lsp"]
        runtime = runtime_member(target)
        filenames = [*binaries, runtime]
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
                        is_binary = filename in binaries
                        if (
                            is_binary
                            and not filename.endswith(".wasm")
                            and (member.mode & 0o111) == 0
                        ):
                            self.error(f"{label}: {filename} is not executable")
                            continue
                        extracted = archive.extractfile(member)
                        if extracted is None:
                            self.error(f"{label}: cannot extract {filename}")
                            continue
                        destination = Path(temporary) / filename
                        destination.parent.mkdir(parents=True, exist_ok=True)
                        destination.write_bytes(extracted.read())
                        if is_binary:
                            self.verify_binary(
                                destination,
                                target,
                                f"{label}/{filename}",
                                check_glibc=True,
                                cli=filename in {"tsp", "tsp.exe", "tsp.wasm"},
                                expected_name=filename,
                            )
                        else:
                            self.verify_runtime_archive(
                                destination, target, f"{label}/{filename}"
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
