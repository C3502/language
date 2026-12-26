"""Dependency-free validation of TSP release artifacts.

The package is split by concern: :mod:`specs` owns the target tables,
:mod:`tools` holds tool discovery and filename rules, :mod:`base` provides the
shared error/tool plumbing, :mod:`formats` checks executable binaries,
:mod:`archives` checks CLI archives and VSIX packages, :mod:`verifier` ties
them together, and :mod:`cli` exposes the command-line entry point.
"""

from __future__ import annotations

from .cli import main, parse_args
from .specs import (
    CLI_CROSS_ONLY_TARGETS,
    CLI_NATIVE_SMOKE_TARGETS,
    DEFAULT_MANIFEST,
    RELEASE_TARGETS,
    REPO_ROOT,
    TARGETS,
    VSIX_PLATFORMS,
    TargetSpec,
)
from .tools import (
    cli_archive_suffix,
    cli_filename,
    find_tool,
    is_wasm,
    lsp_filename,
    macho_arch_in_file_output,
    match_value,
    pe_arch_in_file_output,
    runtime_filename,
    runtime_member,
    staged_release_assets,
)
from .verifier import Verifier

__all__ = [
    "CLI_CROSS_ONLY_TARGETS",
    "CLI_NATIVE_SMOKE_TARGETS",
    "DEFAULT_MANIFEST",
    "RELEASE_TARGETS",
    "REPO_ROOT",
    "TARGETS",
    "VSIX_PLATFORMS",
    "TargetSpec",
    "Verifier",
    "cli_archive_suffix",
    "cli_filename",
    "find_tool",
    "is_wasm",
    "lsp_filename",
    "macho_arch_in_file_output",
    "main",
    "match_value",
    "parse_args",
    "pe_arch_in_file_output",
    "runtime_filename",
    "runtime_member",
    "staged_release_assets",
]
