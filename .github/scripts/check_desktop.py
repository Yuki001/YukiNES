"""Verify packaged Windows and macOS desktop builds before uploading."""

import os
from pathlib import Path
import re
import subprocess
import sys


MINIMUM_MACOS = "11.0"
SKINS = ("famicom-girl", "snow-girl", "contra-girl")
FORBIDDEN_WIN_DLL_PREFIXES = (
    "vcruntime140",
    "msvcp140",
    "ucrtbase",
    "api-ms-win-crt",
    "concrt140",
    "vcomp140",
    "sdl3",
    "yukines_ffi",
)
FORBIDDEN_NAMES = {"config.json", "save", ".ds_store"}
FORBIDDEN_SUFFIXES = {".sav", ".state", ".cht", ".nes", ".tmp", ".avi", ".wav", ".pdb"}
REQUIRED_ASSETS = (
    "Shaders/display.wgsl",
    "Shaders/slang_layer.wgsl",
    "Shaders/slangp/xbrz.slangp",
    "Locales/en.json",
    "Locales/ja.json",
    "Locales/zh.json",
    "LICENSES.md",
    *(f"Skins/{skin}/{name}" for skin in SKINS for name in ("skin.json", "skin.png")),
)


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def output(*args):
    return subprocess.check_output(
        args,
        text=True,
        env={**os.environ, "LC_ALL": "C"},
        creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
    )


def check_windows_binary(variant, path):
    require(variant in ("win64-dx", "win64-gl"), f"Unexpected Windows variant: {variant}")
    require(path.is_file() and path.stat().st_size > 0, f"Missing Windows binary: {path}")

    info = output("llvm-readobj", "--file-headers", "--coff-imports", "--coff-resources", str(path))
    require("IMAGE_FILE_MACHINE_AMD64" in info, f"Expected an x64 EXE: {path}")
    require("IMAGE_SUBSYSTEM_WINDOWS_GUI" in info, f"Expected GUI subsystem EXE: {path}")
    require("Type: ICON (ID 3)" in info and "Type: GROUP_ICON (ID 14)" in info,
            f"Missing embedded icon resource in {path}")
    require("Type: MANIFEST (ID 24)" in info, f"Missing embedded manifest resource in {path}")

    imports = re.findall(r"^\s*Name: (\S+\.dll)\s*$", info, re.I | re.M)
    require(imports, f"Could not read DLL imports from {path}")
    lowered = {name.lower() for name in imports}
    print(f"{variant} DLL imports:", sorted(lowered))

    for name in sorted(lowered):
        for forbidden in FORBIDDEN_WIN_DLL_PREFIXES:
            require(not name.startswith(forbidden), f"Forbidden DLL import in {variant}: {name}")

    if variant == "win64-dx":
        require("dxgi.dll" in lowered, "DX12 binary is missing dxgi.dll import")
        require("opengl32.dll" not in lowered, "DX12 binary unexpectedly imports opengl32.dll")
    else:
        require("opengl32.dll" in lowered, "OpenGL binary is missing opengl32.dll import")


def verify_macos_app(app, arches=("arm64", "x86_64"), require_root_license=False):
    app = Path(app)
    output("codesign", "--verify", "--deep", "--strict", "--verbose=2", str(app))
    output("plutil", "-lint", str(app / "Contents/Info.plist"))

    executable = app / "Contents/MacOS/YukiNES"
    require(executable.is_file(), f"Missing app executable: {executable}")
    actual_arches = set(output("lipo", "-archs", str(executable)).split())
    require(actual_arches == set(arches), f"Unexpected architectures: {sorted(actual_arches)}")

    for arch in arches:
        commands = output("otool", "-arch", arch, "-l", str(executable))
        require(
            any(line.split() == ["minos", MINIMUM_MACOS] for line in commands.splitlines()),
            f"Unexpected deployment target for {arch} (expected {MINIMUM_MACOS})",
        )
        libs = output("otool", "-arch", arch, "-L", str(executable)).splitlines()[1:]
        for line in libs:
            dep = line.strip()
            require(
                dep.startswith(("/usr/lib/", "/System/Library/")),
                f"Unexpected non-system dependency for {arch}: {dep}",
            )

    for entry in app.rglob("*"):
        require(not entry.is_symlink(), f"Unexpected symlink in bundle: {entry}")
        lower_name = entry.name.lower()
        require(
            lower_name not in FORBIDDEN_NAMES
            and not entry.name.startswith("._")
            and entry.suffix.lower() not in FORBIDDEN_SUFFIXES,
            f"Unexpected bundle entry: {entry}",
        )

    resources = app / "Contents/Resources"
    required = list(REQUIRED_ASSETS) + ["YukiNES.icns"]
    if require_root_license:
        required.append("LICENSE")
    for asset in required:
        asset_path = resources / asset
        require(asset_path.is_file() and asset_path.stat().st_size > 0, f"Missing asset: {asset}")


if __name__ == "__main__":
    mode, target = sys.argv[1], Path(sys.argv[2])
    print(f"Checking desktop {mode}: {target}")
    if mode in ("win64-dx", "win64-gl"):
        check_windows_binary(mode, target)
    elif mode == "macos-universal":
        verify_macos_app(target, require_root_license=Path("LICENSE").is_file())
    else:
        raise SystemExit(f"Unknown desktop check mode: {mode}")
