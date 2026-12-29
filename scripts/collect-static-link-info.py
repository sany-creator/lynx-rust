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
import shlex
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

SYSTEM_LIBS = {
    "c",
    "m",
    "dl",
    "pthread",
    "rt",
    "gcc_s",
    "stdc++",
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


def ninja_unescape(value: str) -> str:
    # Ninja escapes ':' as '$:', '$' as '$$' and spaces as '$ '.
    return value.replace("$:", ":").replace("$$", "$").replace("$ ", "\\ ")


def lex_ninja_list(value: str) -> list[str]:
    value = value.strip()
    if not value:
        return []
    lexer = shlex.shlex(value, posix=True)
    lexer.whitespace_split = True
    lexer.commenters = ""
    return list(lexer)


def parse_target_ninja(path: Path) -> dict[str, list[str]]:
    if not path.is_file():
        raise CollectError(f"target ninja file not found: {path}")
    variables: dict[str, list[str]] = {}
    lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    # Ninja target files contain the shared-library solink block plus stamp
    # blocks without link variables. Collect the first occurrence of each
    # link-related variable across the file.
    for line in lines:
        m = re.match(r"^\s{2}([A-Za-z0-9_]+) = ?(.*)$", line)
        if not m:
            continue
        name, value = m.group(1), ninja_unescape(m.group(2))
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
    if name.startswith("-l"):
        name = name[2:]
    if name.startswith("-l:"):
        name = name[3:]
    if name.lower().endswith(".lib"):
        name = name[:-4]
    return name


def parse_linux(
    variables: dict[str, list[str]],
    *,
    dynamic_lib: Path | None,
) -> tuple[dict, dict]:
    libs: list[str] = []
    ignored: list[str] = []
    seen = set()

    def add_lib(name: str) -> None:
        if name and name not in seen:
            seen.add(name)
            libs.append(name)

    for token in variables.get("libs", []):
        if token.startswith("-l"):
            add_lib(normalize_lib_name(token))
        elif token.endswith((".a", ".so")) or "/" in token:
            ignored.append(token)
        else:
            ignored.append(token)
    for token in variables.get("ldflags", []):
        if token == "-pthread":
            add_lib("pthread")
            ignored.append(token)
            continue
        if token.startswith("-l"):
            add_lib(normalize_lib_name(token))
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
                "-Wl,",
                "-L",
                "-pthread",
                "-remote",
            )
        ) or token.startswith(("-Xlinker", "-B")):
            ignored.append(token)
            continue
        if token in {"-o", "-Xlinker"}:
            ignored.append(token)
            continue
        raise CollectError(f"unclassified Linux linker flag: {token!r}")

    # Cross-check against DT_NEEDED when the dynamic library is available.
    if dynamic_lib and dynamic_lib.is_file():
        readelf = shutil.which("llvm-readelf") or shutil.which("readelf")
        if readelf:
            out = subprocess.check_output(
                [readelf, "-d", str(dynamic_lib)], text=True, errors="replace"
            )
            for line in out.splitlines():
                m = re.search(r"Shared library: \[(lib([^./]+)\.so[^\]]*)\]", line)
                if m:
                    soname = m.group(2)
                    if soname not in {"c", "gcc_s", "ld-linux-aarch64", "ld-linux-x86-64"}:
                        add_lib(soname)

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
    return link, requirements


def parse_macos(
    variables: dict[str, list[str]],
    *,
    dynamic_lib: Path | None,
) -> tuple[dict, dict]:
    libs: list[str] = []
    frameworks: list[str] = []
    weak_frameworks: list[str] = []
    framework_dirs: list[str] = []
    ignored: list[str] = []
    seen_libs = set()
    seen_fw = set()

    def add_lib(name: str) -> None:
        if name and name not in seen_libs:
            seen_libs.add(name)
            libs.append(name)

    def add_fw(name: str, weak: bool = False) -> None:
        target = weak_frameworks if weak else frameworks
        seen = (weak, name)
        if name and seen not in seen_fw:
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
            if token == "-F":
                if i + 1 < len(tokens):
                    framework_dirs.append(tokens[i + 1])
                    i += 2
                    continue
            if token in {"-target", "-isysroot", "-arch", "-syslibroot"}:
                ignored.append(token)
                if i + 1 < len(tokens):
                    ignored.append(tokens[i + 1])
                    i += 2
                else:
                    i += 1
                continue
            if token.startswith("-F"):
                framework_dirs.append(token[2:])
                i += 1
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
                    "-f",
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
                add_fw(fw.removesuffix(".framework"))
        for fw in weak_framework_tokens:
            if fw:
                add_fw(fw.removesuffix(".framework"), weak=True)

    if dynamic_lib and dynamic_lib.is_file():
        otool = shutil.which("otool")
        if otool:
            out = subprocess.check_output(
                [otool, "-L", str(dynamic_lib)], text=True, errors="replace"
            )
            for line in out.splitlines()[1:]:
                dep = line.strip().split(" ", 1)[0]
                m = re.search(r"/Frameworks/([^/]+)\.framework/", dep)
                if m:
                    add_fw(m.group(1))
                    continue
                m = re.search(r"/lib([^/.]+)\.(?:dylib|tbd)", dep)
                if m and m.group(1) not in {"System", "objc"}:
                    name = m.group(1)
                    if name == "c++":
                        add_lib("c++")
                    elif name not in {"System"}:
                        ignored.append(dep)

    if "c++" not in libs:
        add_lib("c++")
    if "objc" not in libs:
        add_lib("objc")

    link = {
        "libraries": libs,
        "library_dirs": [],
        "frameworks": frameworks,
        "weak_frameworks": weak_frameworks,
        "framework_dirs": [d for d in framework_dirs if not d.startswith("/")],
        "linker_args": [],
        "whole_archive_libraries": [],
    }
    requirements = {
        "crt_mode": None,
        "cpp_runtime": None,
        "bundled_libs": ["c++"],
        "rust_target_features": [],
    }
    return link, requirements


def parse_windows(
    variables: dict[str, list[str]],
    *,
    crt_mode: str,
    dynamic_lib: Path | None,
) -> tuple[dict, dict]:
    libs: list[str] = []
    ignored: list[str] = []
    seen = set()
    cpp_runtime = "msvcprt" if crt_mode == "md" else "libcpmt"

    def add_lib(raw: str) -> None:
        name = normalize_lib_name(raw)
        if not name:
            return
        low = name.lower()
        if low in CRT_LIBS or low in {cpp_runtime.lower(), "msvcprt", "libcpmt"}:
            return
        if low not in WINDOWS_SYSTEM_LIBS:
            ignored.append(f"non-system lib: {raw}")
            return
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
            ignored.append(token)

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
            )
        ) or low.startswith(("/defaultlib:", "/nodefaultlib:")):
            if low.startswith("/nodefaultlib:"):
                ignored.append(f"nodefaultlib: {token}")
            ignored.append(token)
            continue
        if token.startswith(("-", "/")) and not token.lower().endswith(".lib"):
            ignored.append(token)
            continue
        if token.lower().endswith(".lib"):
            add_lib(token)
            continue
        ignored.append(token)

    # Dynamic imports are mostly captured by the GN libs list. Record them for
    # an audit, but do not add system DLLs the GN target does not link.
    if dynamic_lib and dynamic_lib.is_file():
        readobj = shutil.which("llvm-readobj")
        if readobj:
            out = subprocess.check_output(
                ["llvm-readobj", "--coff-imports", str(dynamic_lib)],
                text=True,
                errors="replace",
            )
            imports = []
            for line in out.splitlines():
                m = re.search(r"Name: (.*\.dll)", line)
                if m:
                    imports.append(m.group(1))
            for dll in imports:
                stem = dll[:-4].lower()
                if stem in WINDOWS_SYSTEM_LIBS and stem not in seen:
                    add_lib(stem)

    # d3d11.lib is needed by ANGLE/D3D shared image code for link-only
    # interfaces/GUIDs and may not appear as a DLL import in lite builds.
    if "d3d11" not in seen:
        add_lib("d3d11")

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
    return link, requirements


def discover_roots(archive: Path, platform: str) -> list[str]:
    nm = shutil.which("llvm-nm") or shutil.which("nm")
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
        # Windows CI validates the manifest through the host static link and
        # the dynamic import cross-check; a standalone probe needs the MSVC/SDK
        # lib paths and CRT selection and is covered by the build job's final
        # link test.
        return
    if not roots:
        raise CollectError("no lynx_* roots found for probe")
    compiler = cc or shutil.which("clang") or shutil.which("cc")
    if not compiler:
        raise CollectError("no C compiler found for static probe")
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
            for lib in manifest["link"]["libraries"]:
                cmd.append(f"-l{lib}")
        else:
            cmd.append("-Wl,-undefined,error")
            if arch:
                cmd.extend(["-arch", arch])
            if platform == "macos":
                sdk = os.environ.get("SDKROOT")
                if not sdk:
                    xcrun = shutil.which("xcrun")
                    if xcrun:
                        sdk = subprocess.check_output(
                            [xcrun, "--show-sdk-path"], text=True
                        ).strip()
                if sdk:
                    cmd.extend(["-isysroot", sdk])
            cmd.extend(["-L", str(archive.parent)])
            for lib in manifest["link"]["libraries"]:
                cmd.append(f"-l{lib}")
            for fw in manifest["link"]["frameworks"]:
                cmd.extend(["-framework", fw])
            for fw in manifest["link"]["weak_frameworks"]:
                cmd.extend(["-weak_framework", fw])
        subprocess.run(cmd, check=True)
        host_arch = host_platform.machine()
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
        link, requirements = parse_linux(variables, dynamic_lib=args.dynamic_lib)
    elif args.platform == "macos":
        link, requirements = parse_macos(variables, dynamic_lib=args.dynamic_lib)
    else:
        link, requirements = parse_windows(
            variables, crt_mode=args.crt_mode, dynamic_lib=args.dynamic_lib
        )

    if not args.manifest.is_file():
        raise CollectError(f"manifest does not exist: {args.manifest}")
    manifest = json.loads(args.manifest.read_text())
    manifest["schema"] = 1
    manifest["variant"] = "static"
    manifest["engine"] = args.engine
    manifest["platform"] = f"{args.platform}-{args.arch}"
    manifest["link"] = link
    manifest["requirements"] = requirements
    manifest["audit"] = {
        "source": target_ninja.name,
        "generated_by": "scripts/collect-static-link-info.py",
    }

    if args.probe and args.platform != "windows":
        roots = discover_roots(args.static_archive, args.platform)
        run_probe(
            platform=args.platform,
            arch=args.arch,
            archive=args.static_archive,
            manifest=manifest,
            roots=roots,
            cc=args.cc,
        )
        manifest["audit"]["probe_roots"] = len(roots)

    args.manifest.write_text(json.dumps(manifest, indent=2) + "\n")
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
