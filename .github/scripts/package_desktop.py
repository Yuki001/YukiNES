"""Package Windows and macOS desktop releases from the repository root."""

import os
from pathlib import Path
import plistlib
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile

from check_desktop import (
    FORBIDDEN_NAMES,
    FORBIDDEN_SUFFIXES,
    MINIMUM_MACOS,
    REQUIRED_ASSETS,
    SKINS,
    check_windows_binary,
    require,
    verify_macos_app,
)


RUST = Path(os.environ["RUST_DIR"])
DESKTOP = RUST / "yukines-desktop"
OUT = Path("release-assets")
APP_NAME = "YukiNES"
BUNDLE_ID = "org.yukines.desktop"
DESKTOP_SPECS = (
    ("win64-dx", "yukines-desktop-dx.exe", "windows", "Windows x64 (DirectX 12)"),
    ("win64-gl", "yukines-desktop-gl.exe", "windows", "Windows x64 (OpenGL)"),
    (
        "macos-universal",
        "YukiNES.app/Contents/MacOS/YukiNES",
        "macos",
        "macOS Universal (Apple Silicon + Intel, Metal)",
    ),
)


def resolve_skins_root():
    candidates = [
        DESKTOP / "Skins",
        Path("src/YukiNES.Desktop/Skins"),
    ]
    for candidate in candidates:
        if all((candidate / skin / "skin.json").is_file() for skin in SKINS):
            return candidate
    raise SystemExit(f"Could not locate desktop Skins directory in {candidates}")


def license_files():
    files = []
    if Path("LICENSE").is_file():
        files.append(Path("LICENSE"))
    else:
        print("::notice::No root LICENSE found. Including LICENSES.md only.")
    require(Path("LICENSES.md").is_file(), "Missing root LICENSES.md")
    files.append(Path("LICENSES.md"))
    return files


def iter_clean_files(root):
    for path in sorted(root.rglob("*")):
        if path.is_dir():
            continue
        require(not path.is_symlink(), f"Refusing symlink asset: {path}")
        if path.name == ".DS_Store" or path.name.startswith("._"):
            continue
        yield path


def archive_path(version, variant):
    return OUT / f"YukiNES-{version}-{variant}-standalone.zip"


def verify_windows_zip(zip_path, exe_name, require_root_license):
    with zipfile.ZipFile(zip_path) as z:
        require(z.testzip() is None, f"Corrupt ZIP archive: {zip_path}")
        names = set(z.namelist())
        require(exe_name in names, f"Missing {exe_name} at top level of {zip_path}")
        for info in z.infolist():
            if info.is_dir():
                continue
            require(info.file_size > 0, f"Empty entry in {zip_path}: {info.filename}")
            parts = Path(info.filename).parts
            for part in parts:
                lower = part.lower()
                require(
                    lower not in FORBIDDEN_NAMES
                    and not part.startswith("._")
                    and Path(part).suffix.lower() not in FORBIDDEN_SUFFIXES,
                    f"Unexpected entry in {zip_path}: {info.filename}",
                )
        required = list(REQUIRED_ASSETS)
        if require_root_license:
            required.append("LICENSE")
        for asset in required:
            require(asset in names, f"Missing required asset {asset} in {zip_path}")


def pack_windows(version, variant, binary):
    exe_name = {
        "win64-dx": "yukines-desktop-dx.exe",
        "win64-gl": "yukines-desktop-gl.exe",
    }.get(variant)
    require(exe_name is not None, f"Unknown Windows desktop variant: {variant}")

    check_windows_binary(variant, binary)
    skins_root = resolve_skins_root()
    licenses = license_files()

    OUT.mkdir(exist_ok=True)
    dest = archive_path(version, variant)
    with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(binary, exe_name)
        for folder in ("Shaders", "Locales"):
            src_root = DESKTOP / folder
            for path in iter_clean_files(src_root):
                arcname = (Path(folder) / path.relative_to(src_root)).as_posix()
                z.write(path, arcname)
        for skin in SKINS:
            src_root = skins_root / skin
            for path in iter_clean_files(src_root):
                arcname = (Path("Skins") / skin / path.relative_to(src_root)).as_posix()
                z.write(path, arcname)
        for lic in licenses:
            z.write(lic, lic.name)

    verify_windows_zip(dest, exe_name, require_root_license=Path("LICENSE").is_file())
    print(f"Packaged {dest} ({dest.stat().st_size:,} bytes)")


def write_icns(path):
    # app.ico already stores lossless PNG images with alpha; wrap them directly in ICNS.
    source = (DESKTOP / "app.ico").read_bytes()
    entries = struct.unpack_from("<H", source, 4)[0]
    types = {16: b"icp4", 32: b"icp5", 64: b"icp6", 128: b"ic07", 256: b"ic08"}
    icons = {}
    for w, h, _, _, _, _, size, offset in struct.iter_unpack("<BBBBHHII", source[6 : 6 + entries * 16]):
        data = source[offset : offset + size]
        if w == h and data.startswith(b"\x89PNG\r\n\x1a\n") and len(data) == size:
            icons[w or 256] = data
    contents = bytearray()
    for size, tag in types.items():
        data = icons[size]
        contents += struct.pack(">4sI", tag, len(data) + 8) + data
    path.write_bytes(struct.pack(">4sI", b"icns", len(contents) + 8) + contents)


def run(*args):
    subprocess.run(args, check=True)


def pack_macos(version, cargo_version, arm64_bin, x86_64_bin):
    require(arm64_bin.is_file(), f"Missing arm64 binary: {arm64_bin}")
    require(x86_64_bin.is_file(), f"Missing x86_64 binary: {x86_64_bin}")
    run("lipo", str(arm64_bin), "-verify_arch", "arm64")
    run("lipo", str(x86_64_bin), "-verify_arch", "x86_64")

    skins_root = resolve_skins_root()
    licenses = license_files()
    has_root_license = Path("LICENSE").is_file()
    short_version = version[1:] if version.startswith("v") and len(version) > 1 and version[1].isdigit() else version

    OUT.mkdir(exist_ok=True)
    dest = archive_path(version, "macos-universal")

    with tempfile.TemporaryDirectory(prefix="yukines-macos-") as temp:
        stage = Path(temp)
        app = stage / f"{APP_NAME}.app"
        contents = app / "Contents"
        resources = contents / "Resources"
        executable = contents / "MacOS" / APP_NAME
        resources.mkdir(parents=True)
        executable.parent.mkdir()

        run("lipo", "-create", str(arm64_bin), str(x86_64_bin), "-output", str(executable))

        ignore = shutil.ignore_patterns(".DS_Store", "._*")
        for folder in ("Shaders", "Locales"):
            shutil.copytree(DESKTOP / folder, resources / folder, copy_function=shutil.copy, ignore=ignore)
        for skin in SKINS:
            shutil.copytree(
                skins_root / skin,
                resources / "Skins" / skin,
                copy_function=shutil.copy,
                ignore=ignore,
            )
        for lic in licenses:
            shutil.copy(lic, resources / lic.name)
        write_icns(resources / "YukiNES.icns")

        info = {
            "CFBundleDevelopmentRegion": "en",
            "CFBundleLocalizations": ["en", "zh-Hans", "ja"],
            "CFBundleExecutable": APP_NAME,
            "CFBundleIdentifier": BUNDLE_ID,
            "CFBundleName": APP_NAME,
            "CFBundleDisplayName": APP_NAME,
            "CFBundleIconFile": "YukiNES.icns",
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": short_version,
            "CFBundleVersion": cargo_version,
            "LSMinimumSystemVersion": MINIMUM_MACOS,
            "NSHighResolutionCapable": True,
            "CFBundleDocumentTypes": [
                {
                    "CFBundleTypeName": "YukiNES media",
                    "CFBundleTypeExtensions": [
                        "nes",
                        "unf",
                        "unif",
                        "fds",
                        "qd",
                        "nsf",
                        "nsfe",
                        "studybox",
                        "bin",
                        "zip",
                        "7z",
                    ],
                    "CFBundleTypeRole": "Viewer",
                    "LSHandlerRank": "Alternate",
                }
            ],
        }
        plist = contents / "Info.plist"
        plist.write_bytes(plistlib.dumps(info))
        run("plutil", "-lint", str(plist))
        run("codesign", "--force", "--sign", "-", "--timestamp=none", str(app))

        verify_macos_app(app, require_root_license=has_root_license)

        staged_zip = stage / dest.name
        run("ditto", "-c", "-k", "--norsrc", "--noextattr", "--keepParent", str(app), str(staged_zip))

        with zipfile.ZipFile(staged_zip) as bundle:
            require(
                bundle.testzip() is None
                and all(name.startswith(f"{APP_NAME}.app/") for name in bundle.namelist()),
                f"Invalid macOS archive layout: {staged_zip}",
            )

        check_dir = stage / "解压 验证"
        run("ditto", "-x", "-k", str(staged_zip), str(check_dir))
        verify_macos_app(check_dir / app.name, require_root_license=has_root_license)

        shutil.copy2(staged_zip, dest)

    print(f"Packaged {dest} ({dest.stat().st_size:,} bytes)")


if __name__ == "__main__":
    command = sys.argv[1]
    version = os.environ["VERSION"]
    if command == "pack-win":
        pack_windows(version, sys.argv[2], Path(sys.argv[3]))
    elif command == "pack-macos":
        cargo_version = os.environ["CARGO_VERSION"]
        pack_macos(version, cargo_version, Path(sys.argv[2]), Path(sys.argv[3]))
    else:
        raise SystemExit(f"Unknown command: {command}")
