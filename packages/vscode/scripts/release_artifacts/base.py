"""Shared execution primitives for the release artifact verifier."""

from __future__ import annotations

import subprocess
from pathlib import Path

from .tools import find_tool


class VerifierBase:
    """Error collection and external-tool plumbing shared by all checks."""

    manifest_path: Path
    errors: list[str]
    file_tool: str | None
    readelf: str | None
    objdump: str | None
    lipo: str | None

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
