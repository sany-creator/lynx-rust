#!/usr/bin/env python3
"""Collect system link dependencies for a prebuilt static Lynx SDK.

The primary source is the GN-generated Ninja file for the matching shared
library target (for example ``obj/platform/linux/linux.ninja``).  That file
contains the fully resolved ``libs``, ``ldflags``, ``frameworks`` and
``lib_dirs`` variables after configs and transitive dependencies have been
evaluated, which is exactly what the static target's dependents must link.

The script filters shared-library-only flags, cross-checks the result against
the dynamic artifact's imports when available, optionally links an all-symbol
probe against the static archive using only the generated manifest, and
updates the SDK ``manifest.json`` in place.
"""

from __future__ import annotations

import argparse
import json
import os
import platform as host_platform
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

CRT_LIBS = {
    "msvcrt",
    "libcmt",
    "libcpmt",
    "msvcprt",
    "libucrt",
    "ucrt",
    "libvcruntime",
    "vcruntime",
    "oldnames",
    "delayimp",
}

WINDOWS_SYSTEM_LIBS = {
    "advapi32",
    "bcrypt",
    "bcryptprimitives",
    "comctl32",
    "comdlg32",
    "crypt32",
    "dbghelp",
    "dnsapi",
    "dwmapi",
    "dxgi",
    "dxguid",
    "d3d9",
    "d3d11",
    "setupapi",
    "fontsub",
    "gdi32",
    "imm32",
    "iphlpapi",
    "kernel32",
    "msimg32",
    "ntdll",
    "odbc32",
    "odbccp32",
    "ole32",
    "oleaut32",
    "opengl32",
    "psapi",
    "rpcrt4",
    "shell32",
    "shlwapi",
    "user32",
    "userenv",
    "usp10",
    "uxtheme",
    "uuid",
    "version",
    "wininet",
    "winmm",
    "winspool",
    "ws2_32",
}


class CollectError(RuntimeError):
    pass


def lex_ninja_list(value: str) -> list[str]:
    """Tokenize a Ninja variable value while preserving backslashes.

    Handles Ninja ``$:``/``$$``/``$ `` escapes in one pass and shell-style
    quoting. Single backslashes are literal characters so Windows paths such as
    ``obj\third_party\foo.lib`` survive intact.
    """
    tokens: list[str] = []
    buf: list[str] = []
    quote: str | None = None
    i = 0
    while i < len(value):
        char = value[i]
        if char == "$":
            if i + 1 >= len(value):
                raise CollectError("trailing `$` escape in Ninja value")
            nxt = value[i + 1]
            if nxt == ":":
                buf.append(":")
            elif nxt == "$":
                buf.append("$")
            elif nxt == " ":
                buf.append(" ")
            elif nxt == "\n":
                pass
            else:
                raise CollectError(f"unsupported Ninja escape `${nxt}` in {value!r}")
            i += 2
            continue
        if quote is not None:
            if char == quote:
                quote = None
            else:
                buf.append(char)
            i += 1
            continue
        if char in "\"'":
            quote = char
            i += 1
            continue
        if char.isspace():
            if buf:
                tokens.append("".join(buf))
                buf = []
            i += 1
            continue
        buf.append(char)
        i += 1
    if quote is not None:
        raise CollectError(f"unterminated quote in Ninja value: {value!r}")
    if buf:
        tokens.append("".join(buf))
    return tokens


def parse_target_ninja(path: Path) -> dict[str, list[str]]:
    if not path.is_file():
        raise CollectError(f"target ninja file not found: {path}")
    variables: dict[str, list[str]] = {}
    raw_lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    # Ninja line continuations end with an odd number of `$`; join them before
    # matching variables.
    lines: list[str] = []
    pending = ""
    for raw in raw_lines:
        if pending:
            raw = raw.lstrip()
        trailing_dollars = len(raw) - len(raw.rstrip("$"))
        if trailing_dollars % 2 == 1:
            pending += raw[:-1]
            continue
        lines.append(pending + raw)
        pending = ""
    if pending:
        lines.append(pending)

    # Only collect link variables from the shared-library `solink`/`link` block;
    # stamp or compile blocks in the same target file must not contribute.
    current_rule: str | None = None
    for line in lines:
        if line.startswith("build "):
            _, _, rhs = line.partition(":")
            current_rule = rhs.strip().split(None, 1)[0] if rhs.strip() else None
            continue
        if current_rule not in {"solink", "link"}:
            continue
        m = re.match(r"^\s{2,}([A-Za-z0-9_]+) = ?(.*)$", line)
        if not m:
            continue
        name, value = m.group(1), m.group(2)
        if name in {
            "libs",
            "ldflags",
            "frameworks",
            "weak_frameworks",
            "lib_dirs",
            "swiftmodules",
        } and name not in variables:
            variables[name] = lex_ninja_list(value)
    if not variables:
        raise CollectError(f"no link variables found in {path}")
    return variables


def find_target_ninja(out_dir: Path, output_names: list[str]) -> Path:
    candidates = list((out_dir / "obj").rglob("*.ninja"))
    for candidate in candidates:
        text = candidate.read_text(encoding="utf-8", errors="replace")
        if any(f"build ./{name}" in text or f"build {name}" in text for name in output_names):
            return candidate
    raise CollectError(
        f"could not locate ninja target file for {output_names} under {out_dir / 'obj'}"
    )


def normalize_lib_name(raw: str) -> str:
    name = raw.strip()
    if name.startswith("-l:"):
        name = name[3:]
        for suffix in (".a", ".so", ".lib", ".dylib", ".tbd"):
            if name.lower().endswith(suffix):
                name = name[: -len(suffix)]
                break
        if name.startswith("lib") and len(name) > 3:
            name = name[3:]
    elif name.startswith("-l"):
        name = name[2:]
    if name.lower().endswith(".lib"):
        name = name[:-4]
    return name


def find_llvm_tool(name: str, llvm_bin: Path | None) -> str | None:
    if llvm_bin is not None:
        for candidate in (llvm_bin / name, llvm_bin / f"{name}.exe"):
            if candidate.is_file():
                return str(candidate)
    return shutil.which(name)


def parse_linux(
    variables: dict[str, list[str]],
    *,
    dynamic_lib: Path | None,
    llvm_bin: Path | None = None,
) -> tuple[dict, dict, dict]:
    libs: list[str] = []
    ignored: list[str] = []
    seen = set()
    audit: dict = {"dynamic_imports_checked": False}

    def add_lib(name: str) -> None:
        if name and name not in seen:
            seen.add(name)
            libs.append(name)

    for token in variables.get("libs", []):
        if not token:
            continue
        if token.startswith("-l"):
            add_lib(normalize_lib_name(token))
        elif (
            token.endswith((".a", ".so"))
            or ".so." in token
            or "/" in token
            or "\\" in token
        ):
            ignored.append(token)
        else:
            raise CollectError(f"unclassified Linux library token: {token!r}")

    ldflags = variables.get("ldflags", [])
    i = 0
    while i < len(ldflags):
        token = ldflags[i]
        if token == "-Xlinker":
            if i + 1 >= len(ldflags):
                raise CollectError("missing argument after -Xlinker")
            argument = ldflags[i + 1]
            if argument.startswith("-l"):
                add_lib(normalize_lib_name(argument))
                ignored.extend(ldflags[i : i + 2])
                i += 2
                continue
            raise CollectError(f"unsupported Linux -Xlinker argument: {argument!r}")
        if token in {"-o", "-L"}:
            if i + 1 >= len(ldflags):
                raise CollectError(f"missing argument after {token}")
            ignored.extend(ldflags[i : i + 2])
            i += 2
            continue
        if token == "-pthread":
            add_lib("pthread")
            ignored.append(token)
            i += 1
            continue
        if token.startswith("-l"):
            add_lib(normalize_lib_name(token))
            i += 1
            continue
        if token.startswith(("-L", "-F")):
            ignored.append(token)
            i += 1
            continue
        if token.startswith("-Wl,"):
            allowed_wl = (
                r"^-Wl,--version-script=",
                r"^-Wl,--fatal-warnings$",
                r"^-Wl,-z,",
                r"^-Wl,-rpath-link=",
                r"^-Wl,-O\d*$",
                r"^-Wl,--gc-sections$",
                r"^-Wl,--as-needed$",
                r"^-Wl,--no-as-needed$",
                r"^-Wl,--undefined-version$",
                r"^-Wl,--build-id=",
                r"^-Wl,-soname,",
                r"^-Wl,--dynamic-list=",
                r"^-Wl,--exclude-libs=",
                r"^-Wl,--no-undefined$",
                r"^-Wl,--hash-style=",
                r"^-Wl,--start-group$",
                r"^-Wl,--end-group$",
                r"^-Wl,--whole-archive$",
                r"^-Wl,--no-whole-archive$",
                r"^-Wl,-u,",
                r"^-Wl,--icf=",
                r"^-Wl,--threads",
                r"^-Wl,--error-limit=",
                r"^-Wl,-plugin-opt=",
            )
            if not any(re.match(pattern, token) for pattern in allowed_wl):
                raise CollectError(f"unclassified Linux -Wl flag: {token!r}")
            ignored.append(token)
            i += 1
            continue
        if token.startswith(
            (
                "-shared",
                "-fPIC",
                "-fpic",
                "-fuse-ld=",
                "-flto",
                "-O",
                "-g",
                "-m",
                "-stdlib=",
                "-arch",
                "--target=",
                "--sysroot=",
                "-B",
                "-remote",
            )
        ):
            ignored.append(token)
            i += 1
            continue
        raise CollectError(f"unclassified Linux linker flag: {token!r}")

    # Cross-check against DT_NEEDED when the dynamic library is available.
    if dynamic_lib and dynamic_lib.is_file():
        readelf = find_llvm_tool("llvm-readelf", llvm_bin) or shutil.which("readelf")
        if readelf:
            out = subprocess.check_output(
                [readelf, "-d", str(dynamic_lib)], text=True, errors="replace"
            )
            needed = []
            for line in out.splitlines():
                m = re.search(r"Shared library: \[lib([^/\]]+?)\.so[^\]]*\]", line)
                if m:
                    soname = m.group(1)
                    needed.append(soname)
                    if soname not in {"c", "gcc_s"} and not soname.startswith("ld-linux"):
                        add_lib(soname)
            audit["dynamic_imports_checked"] = True
            audit["dynamic_needed"] = sorted(set(needed))
        else:
            print(
                "WARNING: readelf/llvm-readelf not found; skipping Linux DT_NEEDED cross-check",
                file=sys.stderr,
            )

    audit["ignored_entries"] = len(ignored)
    link = {
        "libraries": libs,
        "library_dirs": [],
        "frameworks": [],
        "weak_frameworks": [],
        "framework_dirs": [],
        "linker_args": [],
        "whole_archive_libraries": [],
    }
    requirements = {
        "crt_mode": None,
        "cpp_runtime": None,
        "bundled_libs": [],
        "rust_target_features": [],
    }
    return link, requirements, audit


def parse_macos(
    variables: dict[str, list[str]],
    *,
    dynamic_lib: Path | None,
    llvm_bin: Path | None = None,
) -> tuple[dict, dict, dict]:
    libs: list[str] = []
    frameworks: list[str] = []
    weak_frameworks: list[str] = []
    ignored: list[str] = []
    seen_libs = set()
    seen_fw = set()
    audit: dict = {"dynamic_imports_checked": False}

    def add_lib(name: str) -> None:
        if name and name not in seen_libs:
            seen_libs.add(name)
            libs.append(name)

    def add_fw(name: str, weak: bool = False) -> None:
        name = name.removesuffix(".framework")
        if not name or name.startswith("-"):
            raise CollectError(f"invalid macOS framework name: {name!r}")
        target = weak_frameworks if weak else frameworks
        seen = (weak, name)
        if seen not in seen_fw:
            seen_fw.add(seen)
            target.append(name)

    def consume(tokens: list[str]) -> None:
        i = 0
        while i < len(tokens):
            token = tokens[i]
            if token in {"-framework", "-weak_framework"}:
                if i + 1 >= len(tokens):
                    raise CollectError(f"missing framework name after {token}")
                add_fw(tokens[i + 1], weak=token == "-weak_framework")
                i += 2
                continue
            if token.startswith("-Wl,-framework,"):
                add_fw(token.split(",", 2)[2])
                i += 1
                continue
            if token.startswith("-Wl,-weak_framework,"):
                add_fw(token.split(",", 2)[2], weak=True)
                i += 1
                continue
            if token == "-Xlinker":
                if i + 1 >= len(tokens):
                    raise CollectError("missing argument after -Xlinker")
                argument = tokens[i + 1]
                if argument.startswith("-l"):
                    add_lib(normalize_lib_name(argument))
                    ignored.extend(tokens[i : i + 2])
                    i += 2
                    continue
                if argument in {"-framework", "-weak_framework"}:
                    weak = argument == "-weak_framework"
                    if (
                        i + 3 < len(tokens)
                        and tokens[i + 2] == "-Xlinker"
                        and tokens[i + 3] not in {"-framework", "-weak_framework"}
                    ):
                        add_fw(tokens[i + 3], weak=weak)
                        ignored.extend(tokens[i : i + 4])
                        i += 4
                        continue
                    if i + 2 < len(tokens):
                        add_fw(tokens[i + 2], weak=weak)
                        ignored.extend(tokens[i : i + 3])
                        i += 3
                        continue
                    raise CollectError(f"missing framework name after {token} {argument}")
                raise CollectError(f"unsupported macOS -Xlinker argument: {argument!r}")
            if token in {"-target", "-isysroot", "-arch", "-syslibroot", "-o"}:
                ignored.append(token)
                if i + 1 >= len(tokens):
                    raise CollectError(f"missing argument after {token}")
                ignored.append(tokens[i + 1])
                i += 2
                continue
            if token == "-F" or token.startswith("-F"):
                if token == "-F":
                    if i + 1 >= len(tokens):
                        raise CollectError("missing argument after -F")
                    framework_dir = tokens[i + 1]
                    i += 2
                else:
                    framework_dir = token[2:]
                    i += 1
                raise CollectError(
                    f"macOS framework search path `{framework_dir}` is not supported in a static SDK manifest"
                )
            if token in {"-lazy_library", "-lazy_framework"}:
                if i + 1 >= len(tokens):
                    raise CollectError(f"missing argument after {token}")
                ignored.extend(tokens[i : i + 2])
                i += 2
                continue
            if token.startswith("-lazy_"):
                ignored.append(token)
                i += 1
                continue
            if token == "-l":
                if i + 1 >= len(tokens):
                    raise CollectError("missing library name after -l")
                add_lib(tokens[i + 1])
                i += 2
                continue
            if token.startswith("-l"):
                add_lib(normalize_lib_name(token))
                i += 1
                continue
            if token.startswith(
                (
                    "-dynamiclib",
                    "-Wl,-install_name",
                    "-Wl,-exported_symbols_list",
                    "-Wl,-rpath",
                    "-Wl,-dead_strip",
                    "-Wl,-filelist",
                    "-Wl,-object_path_lto",
                    "-Wl,-map",
                    "-Wl,-undefined",
                    "-Wl,-x",
                    "-Wl,-S",
                    "-Wl,-order_file",
                    "-Wl,--",
                    "-mmacosx-version-min=",
                    "-miphoneos-version-min=",
                    "-stdlib=",
                    "-fPIC",
                    "-fpic",
                    "-flto",
                    "-fuse-ld=",
                    "-fno-",
                    "-fvisibility=",
                    "-fobjc-",
                    "-fapplication-extension",
                    "-fembed-bitcode",
                    "-O",
                    "-g",
                    "-Wl,-no_",
                    "-Wl,-pie",
                    "-Wl,-headerpad",
                    "-Wl,-twolevel",
                    "-Wl,-keep_private_externs",
                    "-Wl,-search_paths_first",
                    "-Wl,-syslibroot",
                    "-Wl,-sectcreate",
                    "-Wl,-dead_strip_dylibs",
                    "-Wl,-no_deduplicate",
                    "-Wl,-no_pie",
                    "-Wl,-objc_abi_version",
                    "-Wl,-multiply_defined",
                    "-Wl,-allowable_client",
                    "-Wl,-umbrella",
                    "-Wl,-current_version",
                    "-Wl,-compatibility_version",
                    "-Wl,-init",
                    "-Wl,-seg1addr",
                    "-Wl,-stack_addr",
                    "-Wl,-stack_size",
                    "-pipe",
                    "-pthread",
                )
            ):
                ignored.append(token)
                i += 1
                continue
            if token.startswith(("-L", "-I", "-D")):
                ignored.append(token)
                i += 1
                continue
            if token.endswith((".a", ".o", ".dylib", ".tbd")) or "/" in token:
                ignored.append(token)
                i += 1
                continue
            raise CollectError(f"unclassified macOS linker flag: {token!r}")

    consume(variables.get("libs", []))
    consume(variables.get("ldflags", []))
    framework_tokens = variables.get("frameworks", [])
    weak_framework_tokens = variables.get("weak_frameworks", [])
    if any(t in {"-framework", "-weak_framework"} for t in framework_tokens + weak_framework_tokens):
        consume(framework_tokens)
        consume(weak_framework_tokens)
    else:
        for fw in framework_tokens:
            if fw:
                add_fw(fw)
        for fw in weak_framework_tokens:
            if fw:
                add_fw(fw, weak=True)

    if dynamic_lib and dynamic_lib.is_file():
        otool = shutil.which("otool")
        if otool:
            out = subprocess.check_output(
                [otool, "-L", str(dynamic_lib)], text=True, errors="replace"
            )
            deps = []
            for line in out.splitlines()[1:]:
                dep = line.strip().split(" ", 1)[0]
                if not dep.startswith("/"):
                    # Skip the library's own @rpath/@loader_path install name and
                    # bundled relative dependencies; only system paths are useful.
                    continue
                deps.append(os.path.basename(dep))
                m = re.search(r"/Frameworks/([^/]+)\.framework/", dep)
                if m and (True, m.group(1)) not in seen_fw:
                    add_fw(m.group(1))
                    continue
                m = re.search(r"/lib([^./]+)(?:\.[^/]*)?\.(?:dylib|tbd)$", dep)
                if m:
                    name = m.group(1)
                    if name != "System":
                        add_lib(name)
            audit["dynamic_imports_checked"] = True
            audit["dynamic_imports"] = sorted(set(deps))
        else:
            print(
                "WARNING: otool not found; skipping macOS dynamic dependency cross-check",
                file=sys.stderr,
            )

    # The static engine archive always contains Objective-C and C++ runtime references.
    if "c++" not in libs:
        add_lib("c++")
    if "objc" not in libs:
        add_lib("objc")

    audit["ignored_entries"] = len(ignored)
    link = {
        "libraries": libs,
        "library_dirs": [],
        "frameworks": frameworks,
        "weak_frameworks": weak_frameworks,
        "framework_dirs": [],
        "linker_args": [],
        "whole_archive_libraries": [],
    }
    requirements = {
        "crt_mode": None,
        "cpp_runtime": None,
        "bundled_libs": ["c++"],
        "rust_target_features": [],
    }
    return link, requirements, audit


def parse_windows(
    variables: dict[str, list[str]],
    *,
    crt_mode: str,
    dynamic_lib: Path | None,
    llvm_bin: Path | None = None,
) -> tuple[dict, dict, dict]:
    libs: list[str] = []
    ignored: list[str] = []
    seen = set()
    cpp_runtime = "msvcprt" if crt_mode == "md" else "libcpmt"
    audit: dict = {"dynamic_imports_checked": False}

    def add_lib(raw: str) -> None:
        name = normalize_lib_name(raw)
        if not name:
            return
        low = name.lower()
        if low in CRT_LIBS or low in {cpp_runtime.lower(), "msvcprt", "libcpmt"}:
            return
        if low not in WINDOWS_SYSTEM_LIBS:
            raise CollectError(
                f"unsupported Windows library in static link metadata: {raw!r}"
            )
        if low not in seen:
            seen.add(low)
            libs.append(low)

    for token in variables.get("libs", []):
        if not token:
            continue
        if token.lower().endswith(".lib"):
            # Engine-internal archives are paths; system import libs are bare names.
            if "/" in token or "\\" in token:
                ignored.append(token)
                continue
            add_lib(token)
        else:
            raise CollectError(f"unclassified Windows library token: {token!r}")

    for token in variables.get("ldflags", []):
        if not token:
            continue
        low = token.lower()
        if low.startswith(
            (
                "/dll",
                "/out:",
                "/implib:",
                "/pdb:",
                "/debug",
                "/incremental:",
                "/machine:",
                "/fixed",
                "/ignore:",
                "/nxcompat",
                "/dynamicbase",
                "/delayload:",
                "/subsystem:",
                "/entry:",
                "/opt:",
                "/noentry",
                "/libpath:",
                "/manifest",
                "/largeaddressaware",
                "/maxilksize:",
                "/safeseh",
                "/release",
                "/ltcg",
                "/gl",
                "/mllvm:",
                "/version:",
                "/nologo",
                "/defaultlib:",
                "/nodefaultlib:",
            )
        ):
            ignored.append(token)
            continue
        if token.lower().endswith(".lib"):
            add_lib(token)
            continue
        raise CollectError(f"unclassified Windows linker flag: {token!r}")

    if dynamic_lib and dynamic_lib.is_file():
        readobj = find_llvm_tool("llvm-readobj", llvm_bin)
        if readobj:
            out = subprocess.check_output(
                [readobj, "--coff-imports", str(dynamic_lib)],
                text=True,
                errors="replace",
            )
            imports = []
            for line in out.splitlines():
                m = re.search(r"Name: (.*\.dll)", line)
                if m:
                    imports.append(m.group(1))
            # Cross-check is audit-only: Windows system DLLs such as
            # kernel32/ntdll/CRT API sets are supplied implicitly by the Rust
            # toolchain, and some do not have import libraries in the MSVC SDK
            # (for example bcryptprimitives.lib). Record unmatched engine DLLs
            # for diagnosis without mutating link directives.
            stems = {dll[:-4].lower() for dll in imports}
            audit["dynamic_imports_checked"] = True
            audit["dynamic_imports"] = sorted(set(imports))
            audit["unmatched_imports"] = sorted(stems - seen)
        else:
            print(
                "WARNING: llvm-readobj not found; skipping Windows import cross-check",
                file=sys.stderr,
            )

    audit["ignored_entries"] = len(ignored)
    link = {
        "libraries": libs,
        "library_dirs": [],
        "frameworks": [],
        "weak_frameworks": [],
        "framework_dirs": [],
        "linker_args": [],
        "whole_archive_libraries": [],
    }
    requirements = {
        "crt_mode": crt_mode,
        "cpp_runtime": cpp_runtime,
        "bundled_libs": [],
        "rust_target_features": [],
    }
    return link, requirements, audit


def discover_roots(
    archive: Path, platform: str, llvm_bin: Path | None = None
) -> list[str]:
    nm = find_llvm_tool("llvm-nm", llvm_bin) or shutil.which("nm")
    if not nm:
        raise CollectError("nm/llvm-nm not found; cannot build static probe")
    out = subprocess.check_output(
        [nm, "-g", "--defined-only", str(archive)], text=True, errors="replace"
    )
    roots = []
    for line in out.splitlines():
        parts = line.split()
        if len(parts) >= 3 and parts[1] in "TDSBWV" and re.match(r"^_?lynx_", parts[2]):
            name = parts[2]
            if platform == "macos" and name.startswith("_"):
                name = name[1:]
            if not re.match(r"^[A-Za-z_][A-Za-z0-9_]*$", name):
                raise CollectError(f"invalid C identifier in probe root list: {name!r}")
            roots.append(name)
    return sorted(set(roots))


def run_probe(
    *,
    platform: str,
    arch: str,
    archive: Path,
    manifest: dict,
    roots: list[str],
    cc: str | None,
) -> None:
    if platform == "windows":
        # Windows validation is handled by the host static link smoke test; a
        # standalone probe requires MSVC/SDK lib path setup from the CI runner.
        return
    if not roots:
        raise CollectError("no lynx_* roots found for probe")
    if cc:
        compiler = cc
    elif platform == "macos" and Path("/usr/bin/clang").is_file():
        # Prefer the system toolchain so it uses Apple's linker/TAPI support.
        compiler = "/usr/bin/clang"
    elif platform == "linux":
        compiler = shutil.which("cc") or (
            "/usr/bin/cc" if Path("/usr/bin/cc").is_file() else None
        )
    else:
        compiler = shutil.which("clang") or shutil.which("cc")
    if not compiler:
        raise CollectError("no C compiler found for static probe")
    link = manifest["link"]
    with tempfile.TemporaryDirectory(prefix="lynx-static-probe-") as tmp:
        tmp_path = Path(tmp)
        probe_c = tmp_path / "probe.c"
        lines = ["extern void {0}(void);".format(name) for name in roots]
        lines.append("void *lynx_static_probe_refs[] = {")
        lines.extend("  (void *)&{0},".format(name) for name in roots)
        lines.append("};")
        lines.append("int main(void) { return lynx_static_probe_refs[0] == 0; }")
        probe_c.write_text("\n".join(lines) + "\n")
        probe_bin = tmp_path / "probe"
        cmd = [compiler, str(probe_c), str(archive), "-o", str(probe_bin)]
        if platform == "linux":
            cmd.append("-Wl,--no-undefined")
            for directory in link.get("library_dirs", []):
                cmd.append(f"-L{archive.parent / directory}")
            for lib in link["libraries"]:
                cmd.append(f"-l{lib}")
            for lib in link.get("whole_archive_libraries", []):
                cmd.extend(["-Wl,--whole-archive", f"-l{lib}", "-Wl,--no-whole-archive"])
        else:
            cmd.append("-Wl,-undefined,error")
            if arch:
                cmd.extend(["-arch", arch])
            sdk = (
                os.environ.get("SDKROOT")
                or os.environ.get("LYNX_MACOS_SDK_PATH")
            )
            if not sdk:
                xcrun = shutil.which("xcrun")
                if xcrun:
                    sdk = subprocess.check_output(
                        [xcrun, "--show-sdk-path"], text=True
                    ).strip()
            if sdk:
                cmd.extend(["-isysroot", sdk])
            deployment_target = (
                os.environ.get("LYNX_MACOS_DEPLOYMENT_TARGET")
                or os.environ.get("MACOSX_DEPLOYMENT_TARGET")
            )
            if deployment_target:
                cmd.append(f"-mmacosx-version-min={deployment_target}")
            cmd.extend(["-L", str(archive.parent)])
            for directory in link.get("library_dirs", []):
                cmd.extend(["-L", str(archive.parent / directory)])
            for lib in link["libraries"]:
                cmd.append(f"-l{lib}")
            for fw in link["frameworks"]:
                cmd.extend(["-framework", fw])
            for fw in link["weak_frameworks"]:
                cmd.extend(["-weak_framework", fw])
        subprocess.run(cmd, check=True)
        host_arch = {"aarch64": "arm64", "amd64": "x86_64"}.get(
            host_platform.machine(), host_platform.machine()
        )
        arch_aliases = {
            "x86_64": {"x86_64", "amd64"},
            "arm64": {"arm64", "aarch64"},
        }
        runnable = platform != "macos" or arch in arch_aliases.get(host_arch, {host_arch})
        if runnable:
            subprocess.run([str(probe_bin)], check=True)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--platform", required=True, choices=["linux", "macos", "windows"])
    parser.add_argument("--arch", required=True)
    parser.add_argument("--manifest", required=True, type=Path)
    parser.add_argument("--target-ninja", type=Path)
    parser.add_argument("--out-dir", type=Path)
    parser.add_argument("--output-name", default=None)
    parser.add_argument("--engine", required=True)
    parser.add_argument("--static-archive", required=True, type=Path)
    parser.add_argument("--dynamic-lib", type=Path)
    parser.add_argument("--crt-mode", choices=["md", "mt"], default="md")
    parser.add_argument("--llvm-bin", type=Path, default=None)
    parser.add_argument("--probe", action="store_true")
    parser.add_argument("--cc", default=None)
    args = parser.parse_args()

    target_ninja = args.target_ninja
    if target_ninja is None:
        if args.out_dir is None:
            raise CollectError("either --target-ninja or --out-dir is required")
        default_names = {
            "linux": ["liblynx.so"],
            "macos": ["libLynx.dylib"],
            "windows": ["lynx.dll"],
        }
        target_ninja = find_target_ninja(
            args.out_dir, [args.output_name] if args.output_name else default_names[args.platform]
        )

    variables = parse_target_ninja(target_ninja)
    if args.platform == "linux":
        link, requirements, audit = parse_linux(
            variables, dynamic_lib=args.dynamic_lib, llvm_bin=args.llvm_bin
        )
    elif args.platform == "macos":
        link, requirements, audit = parse_macos(
            variables, dynamic_lib=args.dynamic_lib, llvm_bin=args.llvm_bin
        )
    else:
        link, requirements, audit = parse_windows(
            variables,
            crt_mode=args.crt_mode,
            dynamic_lib=args.dynamic_lib,
            llvm_bin=args.llvm_bin,
        )

    if not args.manifest.is_file():
        raise CollectError(f"manifest does not exist: {args.manifest}")
    manifest = json.loads(args.manifest.read_text(encoding="utf-8"))
    manifest["schema"] = 1
    manifest["variant"] = "static"
    manifest["engine"] = args.engine
    manifest["platform"] = f"{args.platform}-{args.arch}"
    manifest["link"] = link
    manifest["requirements"] = requirements
    manifest["audit"] = {
        "source": target_ninja.name,
        "generated_by": "scripts/collect-static-link-info.py",
        **audit,
    }

    if args.probe and args.platform != "windows":
        roots = discover_roots(args.static_archive, args.platform, args.llvm_bin)
        run_probe(
            platform=args.platform,
            arch=args.arch,
            archive=args.static_archive,
            manifest=manifest,
            roots=roots,
            cc=args.cc,
        )
        manifest["audit"]["probe_roots"] = len(roots)

    temporary = args.manifest.with_name(f".{args.manifest.name}.{os.getpid()}.tmp")
    temporary.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    os.replace(temporary, args.manifest)
    print(
        f"==> Collected static link info for {manifest['platform']}: "
        f"{len(link['libraries'])} libs, {len(link['frameworks'])} frameworks"
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (CollectError, subprocess.CalledProcessError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        raise SystemExit(1)
