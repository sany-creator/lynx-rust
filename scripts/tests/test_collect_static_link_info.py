import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "collect-static-link-info.py"
SPEC = importlib.util.spec_from_file_location("collect_static_link_info", SCRIPT)
assert SPEC and SPEC.loader
collector = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = collector
SPEC.loader.exec_module(collector)


TARGET_NINJA = """\
target_output_name = libLynx
build ./libLynx.so: solink obj/a.o
  ldflags = -shared -fPIC -Wl,--version-script=../../exported.sym -Wl,-z,now -Wl,-z,relro -Wl,-z,defs -pthread --target=aarch64-linux-gnu -Wl,--undefined-version --sysroot=/work/sysroot -Wl,-O2 -Wl,--gc-sections -Wl,--as-needed -flto=thin -O2 -fuse-ld=lld -Wl,--icf=all -Wl,--build-id=sha1 -Wl,-soname,liblynx.so
  libs = -lepoxy -lrt -ldl -lfontconfig -lfreetype
  frameworks =
  lib_dirs = /work/sysroot/usr/lib
"""

MAC_NINJA = """\
build ./libLynx.dylib: solink obj/a.o
  ldflags = -Wl,-install_name,@rpath/libLynx.dylib -Wl,-exported_symbols_list,../../exported.sym -Wl,-dead_strip -target arm64-apple-macos10.13 -isysroot /Sdk -mmacosx-version-min=10.13
  libs = -lc++ -lobjc
  frameworks = QuartzCore.framework Cocoa.framework Foundation.framework
  weak_frameworks =
"""

WIN_NINJA = """\
build ./lynx.dll ./lynx.dll.lib: link obj/a.obj
  ldflags = /DLL /IMPLIB:./lynx.dll.lib /OUT:./lynx.dll /OPT$:REF /INCREMENTAL$:NO /MACHINE$:X64 /FIXED$:NO /ignore$:4199 /NXCOMPAT /DYNAMICBASE /DELAYLOAD$:dwmapi.dll /SUBSYSTEM$:CONSOLE,5.02 /LIBPATH:/sdk/lib
  libs = user32.lib msvcprt.lib dxguid.lib dxgi.lib d3d9.lib dwmapi.lib imm32.lib obj/third_party/angle/libEGL_static.lib obj\\third_party\\angle\\libGLESv2_static.lib
  frameworks =
"""


class CollectorTests(unittest.TestCase):
    def test_parse_target_ninja_and_linux_link_info(self):
        with tempfile.TemporaryDirectory() as tmp:
            ninja = Path(tmp) / "linux.ninja"
            ninja.write_text(TARGET_NINJA)
            variables = collector.parse_target_ninja(ninja)
            link, requirements, audit = collector.parse_linux(variables, dynamic_lib=None)
            self.assertEqual(
                link["libraries"],
                ["epoxy", "rt", "dl", "fontconfig", "freetype", "pthread"],
            )
            self.assertIsNone(requirements["crt_mode"])
            self.assertFalse(audit["dynamic_imports_checked"])
            self.assertGreater(audit["ignored_entries"], 0)

    def test_linux_unknown_flag_fails(self):
        variables = {"libs": [], "ldflags": ["-Wl,--mystery-option"]}
        with self.assertRaises(collector.CollectError):
            collector.parse_linux(variables, dynamic_lib=None)

    def test_linux_unknown_library_token_fails(self):
        variables = {"libs": ["surprise"], "ldflags": []}
        with self.assertRaises(collector.CollectError):
            collector.parse_linux(variables, dynamic_lib=None)

    def test_macos_framework_suffix_and_duplicates(self):
        with tempfile.TemporaryDirectory() as tmp:
            ninja = Path(tmp) / "mac.ninja"
            ninja.write_text(MAC_NINJA)
            variables = collector.parse_target_ninja(ninja)
            link, requirements, _ = collector.parse_macos(variables, dynamic_lib=None)
            self.assertEqual(
                link["frameworks"], ["QuartzCore", "Cocoa", "Foundation"]
            )
            self.assertEqual(link["frameworks"].count("QuartzCore"), 1)
            self.assertEqual(requirements["bundled_libs"], ["c++"])
            self.assertIn("c++", link["libraries"])
            self.assertIn("objc", link["libraries"])

    def test_macos_framework_dash_form_deduplicates(self):
        variables = {
            "libs": ["-framework", "QuartzCore.framework"],
            "ldflags": ["-Wl,-framework,QuartzCore"],
            "frameworks": ["QuartzCore.framework"],
        }
        link, _, _ = collector.parse_macos(variables, dynamic_lib=None)
        self.assertEqual(link["frameworks"], ["QuartzCore"])

    def test_macos_weak_frameworks_fail_closed(self):
        for variables in (
            {"libs": ["-weak_framework", "Metal"], "ldflags": []},
            {"libs": [], "ldflags": ["-Wl,-weak_framework,Metal"]},
            {"libs": [], "ldflags": [], "weak_frameworks": ["Metal"]},
        ):
            with self.assertRaises(collector.CollectError):
                collector.parse_macos(variables, dynamic_lib=None)

    def test_macos_framework_search_path_fails(self):
        variables = {"libs": [], "ldflags": ["-F", "/custom/frameworks"]}
        with self.assertRaises(collector.CollectError):
            collector.parse_macos(variables, dynamic_lib=None)

    def test_macos_lazy_flags_fail_closed(self):
        for variables in (
            {"libs": ["-lazy_framework", "Metal"], "ldflags": []},
            {"libs": [], "ldflags": ["-lazy_library", "foo"]},
            {"libs": [], "ldflags": ["-lazy_framework,QuartzCore"]},
        ):
            with self.assertRaises(collector.CollectError):
                collector.parse_macos(variables, dynamic_lib=None)

    def test_macos_xlinker_lazy_flags_fail_closed(self):
        for ldflags in (
            ["-Xlinker", "-lazy_framework", "-Xlinker", "Metal"],
            ["-Xlinker", "-lazy_library", "-Xlinker", "foo"],
            ["-Xlinker", "-lazy-foo"],
            ["-lazy-lfoo"],
        ):
            with self.assertRaises(collector.CollectError):
                collector.parse_macos({"libs": [], "ldflags": ldflags}, dynamic_lib=None)

    def test_macos_split_library_search_path_is_ignored(self):
        variables = {"libs": ["-L", "."], "ldflags": []}
        link, _, _ = collector.parse_macos(variables, dynamic_lib=None)
        self.assertIn("c++", link["libraries"])
        self.assertIn("objc", link["libraries"])

    def test_windows_link_info_and_unknown_lib_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            ninja = Path(tmp) / "win.ninja"
            ninja.write_text(WIN_NINJA)
            variables = collector.parse_target_ninja(ninja)
            link, requirements, _ = collector.parse_windows(
                variables, crt_mode="md", dynamic_lib=None
            )
            self.assertEqual(requirements["crt_mode"], "md")
            self.assertEqual(requirements["cpp_runtime"], "msvcprt")
            self.assertIn("user32", link["libraries"])
            self.assertNotIn("msvcprt", link["libraries"])
            self.assertNotIn("object", link["libraries"])
            bad = {"libs": ["v8_monolith.lib"], "ldflags": []}
            with self.assertRaises(collector.CollectError):
                collector.parse_windows(bad, crt_mode="md", dynamic_lib=None)

    def test_ninja_escapes_preserve_windows_backslashes(self):
        self.assertEqual(collector.lex_ninja_list("a$$ b"), ["a$", "b"])
        self.assertEqual(collector.lex_ninja_list("foo$ bar"), ["foo bar"])
        self.assertEqual(
            collector.lex_ninja_list(r"obj\third_party\angle\libEGL_static.lib"),
            [r"obj\third_party\angle\libEGL_static.lib"],
        )
        self.assertEqual(collector.lex_ninja_list("C$:"), ["C:"])
        self.assertEqual(
            collector.lex_ninja_list('"/LIBPATH$:C$:\\Program Files\\SDK"'),
            ["/LIBPATH:C:\\Program Files\\SDK"],
        )
        self.assertEqual(collector.lex_ninja_list("a$$"), ["a$"])
        with self.assertRaises(collector.CollectError):
            collector.lex_ninja_list("a$")

    def test_ninja_continuation_and_non_link_blocks_ignored(self):
        with tempfile.TemporaryDirectory() as tmp:
            ninja = Path(tmp) / "linux.ninja"
            ninja.write_text(
                "build obj/stamp.stamp: stamp a\n"
                "  libs = -lignored\n"
                "build ./libLynx.so: solink obj/a.o\n"
                "  ldflags = -shared -pthread $\n"
                "    -Wl,-z,relro\n"
                "  libs = -lepoxy $\n"
                "    -lrt\n",
                encoding="utf-8",
            )
            variables = collector.parse_target_ninja(ninja)
            self.assertEqual(variables["libs"], ["-lepoxy", "-lrt"])
            even = Path(tmp) / "even.ninja"
            even.write_text(
                "build ./libLynx.so: solink obj/a.o\n"
                "  libs = -lepoxy $$\n"
                "  frameworks =\n",
                encoding="utf-8",
            )
            variables = collector.parse_target_ninja(even)
            self.assertEqual(variables["libs"], ["-lepoxy", "$"])

    def test_linux_rejects_unknown_xlinker_argument(self):
        variables = {"libs": [], "ldflags": ["-Xlinker", "-Wl,--mystery"]}
        with self.assertRaises(collector.CollectError):
            collector.parse_linux(variables, dynamic_lib=None)

    def test_macos_rejects_force_load(self):
        variables = {"libs": [], "ldflags": ["-force_load", "libfoo.a"]}
        with self.assertRaises(collector.CollectError):
            collector.parse_macos(variables, dynamic_lib=None)

    def test_normalize_lib_name(self):
        self.assertEqual(collector.normalize_lib_name("-l:libfoo.a"), "foo")
        self.assertEqual(collector.normalize_lib_name("-lbar"), "bar")
        self.assertEqual(collector.normalize_lib_name("MSVCPRT.lib"), "MSVCPRT")

    def test_manifest_written_atomically_without_absolute_source(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            ninja = tmp_path / "linux.ninja"
            ninja.write_text(TARGET_NINJA)
            manifest_path = tmp_path / "manifest.json"
            manifest_path.write_text(json.dumps({"tag": "test"}), encoding="utf-8")
            archive = tmp_path / "libLynx.a"
            archive.write_bytes(b"")
            subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--platform",
                    "linux",
                    "--arch",
                    "arm64",
                    "--manifest",
                    str(manifest_path),
                    "--target-ninja",
                    str(ninja),
                    "--engine",
                    "libLynx.a",
                    "--static-archive",
                    str(archive),
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            self.assertEqual(manifest["audit"]["source"], "linux.ninja")
            self.assertNotIn(str(tmp_path), manifest_path.read_text(encoding="utf-8"))
            self.assertEqual(manifest["platform"], "linux-arm64")
            self.assertEqual(
                sorted(p.name for p in tmp_path.iterdir()),
                ["libLynx.a", "linux.ninja", "manifest.json"],
            )


if __name__ == "__main__":
    unittest.main()
