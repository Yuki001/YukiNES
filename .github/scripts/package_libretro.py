"""Run from the repository root. Only the final ZIP files enter release-assets/."""

import hashlib
import os
from pathlib import Path
import re
import sys
import tomllib
import zipfile


RUST = Path(os.environ["RUST_DIR"])
INFO = RUST / "yukines-libretro/info/yukines_libretro.info"
LICENSE = Path("LICENSE") if Path("LICENSE").is_file() else Path("LICENSES.md")
OUT = Path("release-assets")
BINARIES = {
    "win64": "yukines_libretro.dll",
    "linux-x86_64": "yukines_libretro.so",
    "linux-aarch64": "yukines_libretro.so",
    "android-arm64-v8a": "yukines_libretro_android.so",
    "android-armeabi-v7a": "yukines_libretro_android.so",
    "macos-universal": "yukines_libretro.dylib",
}


def resolve_toolchain():
    with (RUST / "rust-toolchain.toml").open("rb") as manifest:
        channel = str(tomllib.load(manifest)["toolchain"]["channel"]).strip()
    if not re.fullmatch(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$", channel):
        raise SystemExit(f"Invalid Rust toolchain channel: {channel!r}")
    return channel


def resolve_version():
    version = os.environ.get("VERSION", "").strip()
    if os.environ["GITHUB_REF"].startswith("refs/tags/"):
        tag = os.environ["GITHUB_REF_NAME"]
        if version and version != tag:
            raise SystemExit("The requested version must match the selected tag")
        version = tag
    if not version:
        with (RUST / "Cargo.toml").open("rb") as manifest:
            cargo = tomllib.load(manifest)["workspace"]["package"]["version"]
        version = f"v{cargo}-dev-{os.environ['GITHUB_SHA'][:8]}"
    if (
        not re.fullmatch(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$", version)
        or ".." in version
        or version.endswith(".")
        or version.endswith(".lock")
    ):
        raise SystemExit(
            "Invalid version/tag (expected 1-64 ASCII letters, digits, dots, "
            "underscores or hyphens; no '/', '..', trailing '.' or '.lock')"
        )
    return version


def archive(platform):
    return OUT / f"YukiNES-{VERSION}-{platform}-libretro.zip"


def pack(platform, binary):
    if LICENSE.name != "LICENSE":
        print("::notice::No root LICENSE found. Including LICENSES.md instead.")
    OUT.mkdir(exist_ok=True)
    # Explicit names also exclude Finder metadata, resource forks and runtime files.
    with zipfile.ZipFile(archive(platform), "w", zipfile.ZIP_DEFLATED) as z:
        z.write(binary, BINARIES[platform])
        z.write(INFO, INFO.name)
        z.write(LICENSE, LICENSE.name)


def summarize():
    expected = {archive(platform): name for platform, name in BINARIES.items()}
    actual = set(OUT.iterdir())
    if actual != expected.keys():
        raise SystemExit(f"Missing or unexpected release files: {actual ^ expected.keys()}")

    checksums = []
    rows = ["| Archive / 压缩包 | Core bytes / 核心字节 | ZIP bytes / 包字节 | SHA-256 |",
            "|---|---:|---:|---|"]
    # All filenames are ASCII, so lexical order is identical to LC_ALL=C sort.
    for path, binary in sorted(expected.items()):
        with zipfile.ZipFile(path) as z:
            if sorted(z.namelist()) != sorted([binary, INFO.name, LICENSE.name]):
                raise SystemExit(f"Unexpected contents of {path}: {z.namelist()}")
            if any(not entry.file_size for entry in z.infolist()) or z.testzip() is not None:
                raise SystemExit(f"Empty or corrupt entry in {path}")
            size = z.getinfo(binary).file_size
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        checksums.append(f"{digest}  {path.name}\n")
        rows.append(f"| `{path.name}` | {size:,} | {path.stat().st_size:,} | `{digest}` |")

    sums = "".join(checksums)
    (OUT / "SHA256SUMS.txt").write_text(sums, encoding="ascii")
    table = "\n".join(rows)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
        print(f"## YukiNES {VERSION} Libretro\n\n{table}", file=summary)
    notes = f"""## YukiNES {VERSION}

### Highlights / 更新亮点
- Standalone Libretro core for Windows, Linux, Android and macOS.
  - 适用于 Windows、Linux、Android 和 macOS 的独立 Libretro 核心。

### Fixes & Improvements / 修复与改进
- Build `{os.environ['GITHUB_SHA']}` passed export checks on all targets and native ABI checks on Windows, Linux x64 and macOS.
  - 全部目标均通过导出符号检查，Windows、Linux x64 和 macOS 另通过本机 ABI 检查。

### Downloads / 下载说明
- Windows x64 (static CRT), Linux x86_64 / aarch64 (glibc 2.28+), Android API 21+ (arm64-v8a / armeabi-v7a) and macOS 11+ Universal (Intel / Apple Silicon).
  - Windows x64 静态链接 CRT，Linux 需要 glibc 2.28 或更高版本，Android 支持 API 21 及以上（arm64-v8a / armeabi-v7a），macOS 通用包支持 macOS 11 及以上（Intel 和 Apple Silicon）。
- Install the library in RetroArch's cores directory and the .info file in its info directory.
  - 将动态库放入 RetroArch 的 cores 目录，将 .info 文件放入 info 目录。

{table}

### SHA-256 Checksums
```text
{sums}```
"""
    Path("release-notes.md").write_text(notes, encoding="utf-8")


if __name__ == "__main__":
    VERSION = resolve_version()
    command = sys.argv[1]
    if command == "version":
        toolchain = resolve_toolchain()
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as outputs:
            print(f"version={VERSION}", file=outputs)
            print(f"toolchain={toolchain}", file=outputs)
    elif command == "pack":
        pack(sys.argv[2], Path(sys.argv[3]))
    elif command == "summarize":
        summarize()
    else:
        raise SystemExit(f"Unknown command: {command}")
