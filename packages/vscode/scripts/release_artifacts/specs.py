"""Target tables and manifest constants for TSP release artifact validation."""

from __future__ import annotations

import re
from dataclasses import dataclass
from pathlib import Path

# specs.py lives at <repo>/packages/vscode/scripts/release_artifacts/specs.py.
REPO_ROOT = Path(__file__).resolve().parents[4]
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
