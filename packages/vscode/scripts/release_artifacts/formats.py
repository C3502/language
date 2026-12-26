"""Binary format checks for ELF, PE, Mach-O, and WASM release artifacts."""

from __future__ import annotations

import re
from pathlib import Path

from .base import VerifierBase
from .specs import (
    WINDOWS_CRT_IMPORTS,
    WINDOWS_GNU_RUNTIME_IMPORTS,
    TargetSpec,
)
from .tools import (
    is_wasm,
    macho_arch_in_file_output,
    match_value,
    pe_arch_in_file_output,
)


class FormatChecks(VerifierBase):
    """Inspect executable binaries for format, architecture, and dependencies."""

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
