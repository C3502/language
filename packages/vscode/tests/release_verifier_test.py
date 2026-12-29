#!/usr/bin/env python3
"""Regression tests for release artifact validation."""

from __future__ import annotations

import hashlib
import importlib.util
import io
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

PACKAGE_ROOT = Path(__file__).resolve().parents[1]
SCRIPT_PATH = PACKAGE_ROOT / "scripts" / "verify-release-artifacts.py"

spec = importlib.util.spec_from_file_location("verify_release_artifacts", SCRIPT_PATH)
if spec is None or spec.loader is None:
    raise RuntimeError(f"cannot load {SCRIPT_PATH}")
release_artifacts = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = release_artifacts
spec.loader.exec_module(release_artifacts)

from release_artifacts.tools import cli_filename, lsp_filename  # noqa: E402


class ReleaseVerifierTest(unittest.TestCase):
    def verifier(self) -> release_artifacts.Verifier:
        return release_artifacts.Verifier(release_artifacts.DEFAULT_MANIFEST)

    def test_universal_cli_tar_uses_archive_binary_name(self) -> None:
        verifier = self.verifier()
        payload = b"\xca\xfe\xba\xbe" + b"\0" * 16
        library_payload = b"\xca\xfe\xba\xbe" + b"\0" * 16
        with tempfile.TemporaryDirectory() as temporary:
            archive_path = Path(temporary) / "tsp-cli-universal-apple-darwin.tar.gz"
            with tarfile.open(archive_path, "w:gz") as archive:
                for name, data in (
                    ("tsp", payload),
                    ("tsp-lsp", payload),
                    ("lib/libtsp_runtime.a", library_payload),
                ):
                    info = tarfile.TarInfo(name)
                    info.size = len(data)
                    info.mode = 0o644 if name.startswith("lib/") else 0o755
                    archive.addfile(info, io.BytesIO(data))

            with mock.patch.object(
                verifier, "verify_macho_universal"
            ) as verify_universal:
                verifier.verify_cli_tar(
                    archive_path,
                    "universal-apple-darwin",
                    "tsp-cli-universal-apple-darwin",
                )

        self.assertEqual(verifier.errors, [])
        self.assertEqual(verify_universal.call_count, 2)
        for call in verify_universal.call_args_list:
            self.assertEqual(
                call.args[1],
                release_artifacts.TARGETS["universal-apple-darwin"],
            )
        labels = sorted(
            call.args[2].rsplit("/", 1)[-1]
            for call in verify_universal.call_args_list
        )
        self.assertEqual(labels, ["tsp", "tsp-lsp"])

    def test_universal_cli_tar_requires_runtime_static_archive(self) -> None:
        verifier = self.verifier()
        payload = b"\xca\xfe\xba\xbe" + b"\0" * 16
        with tempfile.TemporaryDirectory() as temporary:
            archive_path = Path(temporary) / "tsp-cli-universal-apple-darwin.tar.gz"
            with tarfile.open(archive_path, "w:gz") as archive:
                for name in ("tsp", "tsp-lsp"):
                    info = tarfile.TarInfo(name)
                    info.size = len(payload)
                    info.mode = 0o755
                    archive.addfile(info, io.BytesIO(payload))

            with mock.patch.object(verifier, "verify_macho_universal"):
                verifier.verify_cli_tar(
                    archive_path,
                    "universal-apple-darwin",
                    "tsp-cli-universal-apple-darwin",
                )

        self.assertTrue(
            any("unexpected tar contents" in error for error in verifier.errors),
            verifier.errors,
        )

    def test_cli_tar_rejects_invalid_runtime_static_archive(self) -> None:
        verifier = self.verifier()
        payload = b"!<arch>\n" + b"\0" * 16
        with tempfile.TemporaryDirectory() as temporary:
            archive_path = Path(temporary) / "tsp-cli-x86_64-unknown-linux-gnu.tar.gz"
            with tarfile.open(archive_path, "w:gz") as archive:
                for name, mode, data in (
                    ("tsp", 0o755, payload),
                    ("tsp-lsp", 0o755, payload),
                    ("lib/libtsp_runtime.a", 0o644, b"not an archive"),
                ):
                    info = tarfile.TarInfo(name)
                    info.size = len(data)
                    info.mode = mode
                    archive.addfile(info, io.BytesIO(data))

            verifier.verify_cli_tar(
                archive_path,
                "x86_64-unknown-linux-gnu",
                "tsp-cli-x86_64-unknown-linux-gnu",
            )

        self.assertTrue(
            any("expected ar static archive" in error for error in verifier.errors),
            verifier.errors,
        )
        self.assertEqual(
            release_artifacts.runtime_member("x86_64-pc-windows-msvc"),
            "lib/tsp_runtime.lib",
        )
        self.assertEqual(
            release_artifacts.runtime_member("x86_64-pc-windows-gnu"),
            "lib/tsp_runtime.lib",
        )

    def test_checksum_manifest_requires_each_asset_exactly_once(self) -> None:
        expected = {"a.tar.gz", "b.vsix"}
        valid_lines = [
            f"{self.digest(b'a')}  a.tar.gz",
            f"{self.digest(b'b')} *b.vsix",
        ]

        cases = {
            "valid": ([*valid_lines], []),
            "missing": (
                [valid_lines[0]],
                ["missing checksums for release files: b.vsix"],
            ),
            "duplicate": (
                [*valid_lines, valid_lines[0]],
                ["duplicate checksum for a.tar.gz"],
            ),
            "unknown": (
                [*valid_lines, f"{self.digest(b'c')}  extra.zip"],
                ["checksums for unknown release files: extra.zip"],
            ),
            "mismatch": (
                [f"{self.digest(b'x')}  a.tar.gz", valid_lines[1]],
                ["checksum mismatch for a.tar.gz"],
            ),
        }

        for name, (lines, expected_errors) in cases.items():
            with self.subTest(name=name), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                (root / "a.tar.gz").write_bytes(b"a")
                (root / "b.vsix").write_bytes(b"b")
                (root / "SHA256SUMS").write_text(
                    "\n".join(lines) + "\n", encoding="utf-8"
                )

                verifier = self.verifier()
                verifier.verify_checksum_manifest(root, expected)

                for expected_error in expected_errors:
                    self.assertTrue(
                        any(expected_error in error for error in verifier.errors),
                        verifier.errors,
                    )
                if name == "valid":
                    self.assertEqual(verifier.errors, [])

    def test_checksum_manifest_rejects_unlisted_release_file(self) -> None:
        expected = {"a.tar.gz", "b.vsix"}
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "a.tar.gz").write_bytes(b"a")
            (root / "b.vsix").write_bytes(b"b")
            (root / "extra.zip").write_bytes(b"extra")
            (root / "SHA256SUMS").write_text(
                "\n".join(
                    [
                        f"{self.digest(b'a')}  a.tar.gz",
                        f"{self.digest(b'b')}  b.vsix",
                    ]
                )
                + "\n",
                encoding="utf-8",
            )

            verifier = self.verifier()
            verifier.verify_checksum_manifest(root, expected)

        self.assertTrue(
            any(
                "unknown files outside checksum manifest: extra.zip" in error
                for error in verifier.errors
            ),
            verifier.errors,
        )

    def test_native_smoke_builds_with_packaged_runtime_and_no_rust(self) -> None:
        verifier = self.verifier()
        calls = []
        runtime_was_copied = []

        def run(command, **options):
            calls.append((command, options))
            if len(command) > 1 and command[1] == "build":
                runtime_was_copied.append(
                    (Path(options["cwd"]) / "lib" / "libtsp_runtime.a").is_file()
                )
                output = Path(options["cwd"]) / command[-1]
                output.write_bytes(b"native executable")
                output.chmod(0o755)
            return mock.Mock(returncode=0, stdout="hello\n", stderr="")

        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            (directory / "lib").mkdir()
            (directory / "tsp").write_bytes(b"packaged cli")
            (directory / "tsp").chmod(0o755)
            runtime = directory / "lib" / "libtsp_runtime.a"
            runtime.write_bytes(b"packaged runtime")

            with mock.patch.object(
                __import__("subprocess"), "run", side_effect=run
            ):
                verifier.verify_native_build(directory)

        self.assertEqual(verifier.errors, [])
        self.assertEqual(len(calls), 2)
        build_command, build_options = calls[0]
        clean_dir = Path(build_options["cwd"])
        self.assertNotEqual(clean_dir, directory)
        self.assertEqual(
            build_command,
            [
                str(clean_dir / "tsp"),
                "build",
                "hello.tsp",
                "--target",
                "native",
                "-o",
                "hello",
            ],
        )
        self.assertEqual(build_options["env"]["CARGO"], "/nonexistent")
        self.assertEqual(build_options["env"]["RUSTC"], "/nonexistent")
        self.assertNotIn("TSP_RUNTIME_LIB", build_options["env"])
        self.assertEqual(runtime_was_copied, [True])
        self.assertEqual(calls[1][0], [str(clean_dir / "hello")])

    def test_native_smoke_uses_exe_name_and_absolute_path_on_windows(self) -> None:
        verifier = self.verifier()
        calls = []

        def run(command, **options):
            calls.append((command, options))
            if len(command) > 1 and command[1] == "build":
                output = Path(options["cwd"]) / command[-1]
                output.write_bytes(b"native executable")
            return mock.Mock(returncode=0, stdout="hello\n", stderr="")

        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            (directory / "lib").mkdir()
            (directory / "tsp.exe").write_bytes(b"packaged cli")
            (directory / "lib" / "tsp_runtime.lib").write_bytes(b"packaged runtime")

            with mock.patch.object(
                __import__("subprocess"), "run", side_effect=run
            ):
                verifier.verify_native_build(directory)

        self.assertEqual(verifier.errors, [])
        self.assertEqual(len(calls), 2)
        build_command, build_options = calls[0]
        clean_dir = Path(build_options["cwd"])
        self.assertEqual(
            build_command,
            [
                str(clean_dir / "tsp.exe"),
                "build",
                "hello.tsp",
                "--target",
                "native",
                "-o",
                "hello.exe",
            ],
        )
        self.assertEqual(calls[1][0], [str(clean_dir / "hello.exe")])

    def test_native_smoke_requires_packaged_runtime(self) -> None:
        verifier = self.verifier()
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            (directory / "tsp").write_bytes(b"packaged cli")
            (directory / "tsp").chmod(0o755)
            verifier.verify_native_build(directory)

        self.assertTrue(
            any(
                "missing packaged lib/libtsp_runtime.a" in error
                for error in verifier.errors
            ),
            verifier.errors,
        )

    def test_downloaded_ignores_coverage_but_rejects_other_unexpected_artifacts(self) -> None:
        manifest = self.verifier().load_manifest()

        def populate(root: Path, extra: str) -> None:
            for artifact in manifest["cli"]:
                target = artifact.removeprefix("tsp-cli-")
                directory = root / artifact
                (directory / "lib").mkdir(parents=True)
                for name in (
                    cli_filename(target),
                    lsp_filename(target),
                    release_artifacts.runtime_member(target),
                ):
                    (directory / name).touch()
            for artifact in manifest["vsix"]:
                directory = root / artifact
                directory.mkdir(parents=True)
                (directory / f"{artifact.removeprefix('vsix-')}.vsix").touch()
            (root / extra).mkdir()

        for extra, expected_error in (
            ("rust-coverage-report", None),
            ("unrelated-artifact", "unexpected directories: unrelated-artifact"),
        ):
            with self.subTest(extra=extra), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                populate(root, extra)
                verifier = self.verifier()
                with (
                    mock.patch.object(verifier, "verify_binary"),
                    mock.patch.object(verifier, "verify_runtime_archive"),
                    mock.patch.object(verifier, "verify_vsix"),
                ):
                    verifier.verify_downloaded(root)

            if expected_error is None:
                self.assertEqual(verifier.errors, [])
            else:
                self.assertTrue(
                    any(expected_error in error for error in verifier.errors),
                    verifier.errors,
                )

    @staticmethod
    def digest(value: bytes) -> str:
        return hashlib.sha256(value).hexdigest()


if __name__ == "__main__":
    unittest.main()
