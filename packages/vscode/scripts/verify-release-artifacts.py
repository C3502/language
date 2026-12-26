#!/usr/bin/env python3
"""Validate TSP release artifacts without third-party Python dependencies.

The implementation lives in the sibling ``release_artifacts`` package: target
tables in ``specs``, tool/name helpers in ``tools``, binary checks in
``formats``, archive checks in ``archives``, orchestration in ``verifier``,
and the CLI in ``cli``. This entry point keeps the historical script path and
module surface for CI workflows and tests that load the file directly.
"""

from __future__ import annotations

import sys
from pathlib import Path

_SCRIPTS_DIR = Path(__file__).resolve().parent
if str(_SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(_SCRIPTS_DIR))

from release_artifacts import (  # noqa: E402
    DEFAULT_MANIFEST,
    TARGETS,
    Verifier,
    main,
    parse_args,
    runtime_member,
)

__all__ = [
    "DEFAULT_MANIFEST",
    "TARGETS",
    "Verifier",
    "main",
    "parse_args",
    "runtime_member",
]

if __name__ == "__main__":
    sys.exit(main())
