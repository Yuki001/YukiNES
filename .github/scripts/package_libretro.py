"""Package a single Libretro core target into release-assets/."""

import os
from pathlib import Path
import sys
import zipfile


RUST = Path(os.environ["RUST_DIR"])
INFO = RUST / "yukines-libretro/info/yukines_libretro.info"
LICENSE = Path("LICENSE") if Path("LICENSE").is_file() else Path("LICENSES.md")
OUT = Path("release-assets")

# Ordered release layout: Windows -> Linux -> macOS -> Android.
LIBRETRO_SPECS = (
    ("win64", "yukines_libretro.dll", "Windows x64"),
    ("linux-x86_64", "yukines_libretro.so", "Linux x86_64"),
    ("linux-aarch64", "yukines_libretro.so", "Linux AArch64"),
    ("macos-universal", "yukines_libretro.dylib", "macOS Universal (Apple Silicon + Intel)"),
    ("android-arm64-v8a", "yukines_libretro_android.so", "Android arm64-v8a"),
    ("android-armeabi-v7a", "yukines_libretro_android.so", "Android armeabi-v7a"),
)
BINARIES = {platform: binary for platform, binary, _ in LIBRETRO_SPECS}


def archive_path(version, platform):
    return OUT / f"YukiNES-{version}-{platform}-libretro.zip"


def pack(version, platform, binary):
    if LICENSE.name != "LICENSE":
        print("::notice::No root LICENSE found. Including LICENSES.md instead.")
    OUT.mkdir(exist_ok=True)
    # Explicit names also exclude Finder metadata, resource forks and runtime files.
    with zipfile.ZipFile(archive_path(version, platform), "w", zipfile.ZIP_DEFLATED) as z:
        z.write(binary, BINARIES[platform])
        z.write(INFO, INFO.name)
        z.write(LICENSE, LICENSE.name)


if __name__ == "__main__":
    command = sys.argv[1]
    if command == "pack":
        pack(os.environ["VERSION"], sys.argv[2], Path(sys.argv[3]))
    else:
        raise SystemExit(f"Unknown command: {command}")
