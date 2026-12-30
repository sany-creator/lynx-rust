#!/usr/bin/env bash
# Enforces the documented crate layering rules using `cargo metadata`.
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
readonly ROOT_DIR

metadata="$(cargo metadata --manifest-path "$ROOT_DIR/Cargo.toml" --no-deps --format-version 1 --locked)"
python3 - "$metadata" <<'PY'
import json
import sys

meta = json.loads(sys.argv[1])
pkgs = {pkg["name"]: pkg for pkg in meta["packages"]}

def deps(name):
    return {dep["name"] for dep in pkgs[name]["dependencies"]}

def require(cond, message):
    if not cond:
        print(f"architecture check failed: {message}", file=sys.stderr)
        raise SystemExit(1)

UI_FRAMEWORKS = {
    "lynx-dioxus",
    "lynx-leptos",
    "dioxus",
    "dioxus-core",
    "dioxus-html",
    "dioxus-hooks",
    "dioxus-signals",
    "leptos",
    "reactive_graph",
    "yew",
}
OS_WINDOWING = {
    "winit",
    "objc2",
    "objc2-app-kit",
    "softbuffer",
    "arboard",
    "wayland-client",
    "wayland-protocols-wlr",
}

require("lynx-renderer-sys" in pkgs, "missing lynx-renderer-sys package")
require("lynx-renderer" in pkgs, "missing lynx-renderer package")
require("lynx-dom" in pkgs, "missing lynx-dom package")
require("lynx-host" in pkgs, "missing lynx-host package")

# Layer 1: core FFI + safe renderer + DOM bridge must stay OS/UI-framework agnostic.
require(not deps("lynx-renderer-sys"), "lynx-renderer-sys must have no dependencies")
require(
    deps("lynx-renderer") <= {"lynx-renderer-sys"},
    f"lynx-renderer may only depend on lynx-renderer-sys, got {sorted(deps('lynx-renderer'))}",
)
require(
    deps("lynx-dom") <= {"lynx-renderer"},
    f"lynx-dom may only depend on lynx-renderer, got {sorted(deps('lynx-dom'))}",
)
for name in ("lynx-renderer-sys", "lynx-renderer", "lynx-dom"):
    require(
        not (deps(name) & (UI_FRAMEWORKS | OS_WINDOWING)),
        f"{name} must not depend on OS windowing or UI framework crates: {sorted(deps(name))}",
    )

# Layer 2: host stays framework-agnostic and peer page runtimes do not depend on each other.
require(
    not (deps("lynx-host") & UI_FRAMEWORKS),
    f"lynx-host must not depend on UI frameworks: {sorted(deps('lynx-host') & UI_FRAMEWORKS)}",
)
if "lynx-native-view" in pkgs:
    require(
        deps("lynx-native-view") <= {"lynx-host", "lynx-renderer"},
        f"lynx-native-view may only depend on lynx-host and lynx-renderer, got {sorted(deps('lynx-native-view'))}",
    )
    require(
        not (deps("lynx-native-view") & (UI_FRAMEWORKS | OS_WINDOWING)),
        f"lynx-native-view must not depend on OS windowing or UI framework crates: {sorted(deps('lynx-native-view'))}",
    )
require(
    "lynx-dioxus" not in deps("lynx-wasm") and "lynx-wasm" not in deps("lynx-dioxus"),
    "lynx-dioxus and lynx-wasm must remain peer page runtimes without cross-dependencies",
)
require(
    "lynx-dom" in deps("lynx-dioxus"),
    "lynx-dioxus must reuse the framework-agnostic lynx-dom bridge",
)
if "lynx-leptos" in pkgs:
    require(
        "lynx-dom" in deps("lynx-leptos"),
        "lynx-leptos must reuse the framework-agnostic lynx-dom bridge",
    )
    for peer in ("lynx-dioxus", "lynx-wasm"):
        require(
            peer not in deps("lynx-leptos") and "lynx-leptos" not in deps(peer),
            f"lynx-leptos and {peer} must remain peer page runtimes without cross-dependencies",
        )

# Only the host layer may own platform windowing dependencies.
for name in ("lynx-renderer-sys", "lynx-renderer", "lynx-dom", "lynx-dioxus", "lynx-leptos", "lynx-wasm"):
    if name not in pkgs:
        continue
    require(
        not (deps(name) & OS_WINDOWING),
        f"{name} must not depend on OS windowing crates: {sorted(deps(name) & OS_WINDOWING)}",
    )

print("architecture check passed")
PY
