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

    @staticmethod
    def digest(value: bytes) -> str:
        return hashlib.sha256(value).hexdigest()


if __name__ == "__main__":
    unittest.main()
