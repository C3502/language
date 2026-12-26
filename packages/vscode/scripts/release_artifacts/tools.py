"""External-tool discovery, filename rules, and small format predicates."""

from __future__ import annotations

import os
import re
import shutil
from pathlib import Path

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

def runtime_filename(target: str) -> str:
    return "tsp_runtime.lib" if "windows" in target else "libtsp_runtime.a"

def runtime_member(target: str) -> str:
    return f"lib/{runtime_filename(target)}"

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
