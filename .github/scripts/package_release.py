"""Resolve release metadata, verify all archives, and write checksums and release notes."""

import hashlib
import os
from pathlib import Path
import re
import sys
import tomllib
import zipfile

from check_desktop import FORBIDDEN_NAMES, FORBIDDEN_SUFFIXES, REQUIRED_ASSETS
from package_desktop import DESKTOP_SPECS, archive_path as desktop_archive_path
from package_libretro import (
    INFO,
    LIBRETRO_SPECS,
    LICENSE,
    OUT,
    RUST,
    archive_path as libretro_archive_path,
)


def resolve_toolchain():
    with (RUST / "rust-toolchain.toml").open("rb") as manifest:
        channel = str(tomllib.load(manifest)["toolchain"]["channel"]).strip()
    if not re.fullmatch(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$", channel):
        raise SystemExit(f"Invalid Rust toolchain channel: {channel!r}")
    return channel


def resolve_cargo_version():
    with (RUST / "Cargo.toml").open("rb") as manifest:
        cargo = str(tomllib.load(manifest)["workspace"]["package"]["version"]).strip()
    if not re.fullmatch(r"^[0-9]+(?:\.[0-9]+){1,2}$", cargo):
        raise SystemExit(f"Invalid Cargo workspace version: {cargo!r}")
    return cargo


def resolve_version(cargo_version):
    version = os.environ.get("VERSION", "").strip()
    if os.environ.get("GITHUB_REF", "").startswith("refs/tags/"):
        tag = os.environ["GITHUB_REF_NAME"]
        if version and version != tag:
            raise SystemExit("The requested version must match the selected tag")
        version = tag
    if not version:
        version = f"v{cargo_version}-dev-{os.environ['GITHUB_SHA'][:8]}"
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


def resolve_targets():
    if os.environ.get("GITHUB_REF", "").startswith("refs/tags/"):
        return "all"
    targets = os.environ.get("TARGETS", "all").strip() or "all"
    if targets not in ("all", "desktop", "libretro"):
        raise SystemExit(f"Invalid build target scope: {targets!r}")
    create_release = os.environ.get("CREATE_RELEASE", "").strip().lower() == "true"
    if create_release and targets != "all":
        raise SystemExit("Refusing to create a partial draft release; select targets='all'")
    return targets


def check_desktop_archive(path, binary, kind):
    has_root_license = Path("LICENSE").is_file()
    with zipfile.ZipFile(path) as z:
        if z.testzip() is not None:
            raise SystemExit(f"Corrupt ZIP archive: {path}")
        names = set(z.namelist())
        if binary not in names:
            raise SystemExit(f"Missing primary binary {binary} in {path}")
        for entry in z.infolist():
            if entry.is_dir():
                continue
            if not entry.file_size:
                raise SystemExit(f"Empty entry in {path}: {entry.filename}")
            if kind == "macos" and not entry.filename.startswith("YukiNES.app/"):
                raise SystemExit(f"Unexpected top-level entry in {path}: {entry.filename}")
            for part in Path(entry.filename).parts:
                lower = part.lower()
                if (
                    lower in FORBIDDEN_NAMES
                    or part.startswith("._")
                    or Path(part).suffix.lower() in FORBIDDEN_SUFFIXES
                ):
                    raise SystemExit(f"Unexpected entry in {path}: {entry.filename}")

        prefix = "YukiNES.app/Contents/Resources/" if kind == "macos" else ""
        required = [f"{prefix}{asset}" for asset in REQUIRED_ASSETS]
        if kind == "macos":
            required.extend([
                "YukiNES.app/Contents/Info.plist",
                "YukiNES.app/Contents/Resources/YukiNES.icns",
            ])
        if has_root_license:
            required.append(f"{prefix}LICENSE")
        missing = [item for item in required if item not in names]
        if missing:
            raise SystemExit(f"Missing assets in {path}: {missing}")
        return z.getinfo(binary).file_size


def check_libretro_archive(path, binary):
    with zipfile.ZipFile(path) as z:
        if sorted(z.namelist()) != sorted([binary, INFO.name, LICENSE.name]):
            raise SystemExit(f"Unexpected contents of {path}: {z.namelist()}")
        if any(not entry.file_size for entry in z.infolist()) or z.testzip() is not None:
            raise SystemExit(f"Empty or corrupt entry in {path}")
        return z.getinfo(binary).file_size


def parse_flag(name, default):
    value = os.environ.get(name, "").strip().lower()
    if not value:
        return default
    return value == "true"


def release_link(version, filename):
    repo = os.environ.get("GITHUB_REPOSITORY", "").strip()
    if not repo:
        return f"`{filename}`"
    server = os.environ.get("GITHUB_SERVER_URL", "https://github.com").rstrip("/")
    return f"[{filename}]({server}/{repo}/releases/download/{version}/{filename})"


def summarize(version):
    include_desktop = parse_flag("BUILD_DESKTOP", False)
    include_libretro = parse_flag("BUILD_LIBRETRO", True)
    if not include_desktop and not include_libretro:
        raise SystemExit("Nothing to summarize: both BUILD_DESKTOP and BUILD_LIBRETRO are false")

    ordered = []
    if include_desktop:
        for variant, binary, kind, label in DESKTOP_SPECS:
            ordered.append(("desktop", desktop_archive_path(version, variant), binary, kind, label))
    if include_libretro:
        for platform, binary, label in LIBRETRO_SPECS:
            ordered.append(("libretro", libretro_archive_path(version, platform), binary, "libretro", label))

    expected_paths = {item[1] for item in ordered}
    actual_paths = set(OUT.iterdir()) if OUT.is_dir() else set()
    if actual_paths != expected_paths:
        raise SystemExit(f"Missing or unexpected release files: {actual_paths ^ expected_paths}")

    checksums = []
    rows = [
        "| Archive / 压缩包 | Binary bytes / 主程序字节 | ZIP bytes / 包字节 | SHA-256 |",
        "|---|---:|---:|---|",
    ]
    desktop_items = []
    libretro_items = []
    for group, path, binary, kind, label in ordered:
        if group == "desktop":
            size = check_desktop_archive(path, binary, kind)
            desktop_items.append(f"- {label} · {release_link(version, path.name)}")
        else:
            size = check_libretro_archive(path, binary)
            libretro_items.append(f"- {label} · {release_link(version, path.name)}")
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        checksums.append(f"{digest}  {path.name}\n")
        rows.append(f"| `{path.name}` | {size:,} | {path.stat().st_size:,} | `{digest}` |")

    sums = "".join(checksums)
    (OUT / "SHA256SUMS.txt").write_text(sums, encoding="ascii")
    table = "\n".join(rows)

    summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary_path:
        with open(summary_path, "a", encoding="utf-8") as summary:
            print(f"## YukiNES {version} Release\n\n{table}", file=summary)

    highlights = []
    checks = []
    download_sections = []

    if include_desktop:
        highlights.append(
            "- **Desktop** — Standalone builds for Windows x64 (DirectX 12 / OpenGL) and macOS 11+ Universal (Metal).\n"
            "  **桌面端** — 提供 Windows x64（DirectX 12 / OpenGL）与 macOS 11+ 通用版（Metal）独立程序。"
        )
        checks.append(
            "- **Desktop verification** — Passed static CRT / system library checks, resource integrity checks and archive verification.\n"
            "  **桌面端校验** — 已通过静态 CRT / 系统库依赖检查、资源完整性检查与压缩包校验。"
        )
        download_sections.append(
            "#### Desktop (Windows x64 / macOS Universal)\n\n"
            "For Windows x64, choose one build and extract the entire ZIP, keeping `Shaders`, `Skins` and `Locales` beside the executable. "
            "For macOS 11+ (Metal), extract `YukiNES.app`; it is ad-hoc signed without Apple notarization, so on first launch allow it in System Settings → Privacy & Security or run `xattr -cr YukiNES.app`.  \n"
            "Windows x64 请任选一个版本完整解压后运行，并将 `Shaders`、`Skins` 和 `Locales` 保留在可执行文件同级目录。"
            "macOS 11+（Metal）解压后运行 `YukiNES.app`；该应用使用临时签名且未经 Apple 公证，首次打开请在「系统设置 → 隐私与安全性」放行，或在终端执行 `xattr -cr YukiNES.app`。\n\n"
            + "\n".join(desktop_items)
        )

    if include_libretro:
        highlights.append(
            "- **Libretro** — Six core packages for Windows, Linux, macOS and Android.\n"
            "  **Libretro** — 提供覆盖 Windows、Linux、macOS 和 Android 的六个核心包。"
        )
        checks.append(
            f"- **Libretro verification** — Build `{os.environ['GITHUB_SHA']}` passed export checks on all targets and native ABI checks on Windows, Linux x64 and macOS.\n"
            "  **Libretro 校验** — 全部目标均通过导出符号检查，Windows、Linux x64 和 macOS 另通过本机 ABI 检查。"
        )
        download_sections.append(
            "#### Libretro Cores (RetroArch)\n\n"
            "Choose the package for your system and CPU. Each ZIP contains the core, `yukines_libretro.info` and the license.  \n"
            "按系统和处理器架构选择。每个压缩包包含核心、`yukines_libretro.info` 和许可证。\n\n"
            + "\n".join(libretro_items)
        )

    notes = (
        f"## YukiNES {version}\n\n"
        f"### Highlights / 更新亮点\n\n"
        f"{chr(10).join(highlights)}\n\n"
        f"### Fixes & Improvements / 修复与改进\n\n"
        f"{chr(10).join(checks)}\n\n"
        f"### Downloads / 下载说明\n\n"
        f"{(chr(10) * 2).join(download_sections)}\n\n"
        f"### SHA-256 Checksums\n\n"
        f"- SHA-256 · {release_link(version, 'SHA256SUMS.txt')}\n\n"
        f"```text\n"
        f"{sums}```\n"
    )
    Path("release-notes.md").write_text(notes, encoding="utf-8")


if __name__ == "__main__":
    cargo_version = resolve_cargo_version()
    version = resolve_version(cargo_version)
    command = sys.argv[1]
    if command == "version":
        toolchain = resolve_toolchain()
        targets = resolve_targets()
        build_desktop = str(targets in ("all", "desktop")).lower()
        build_libretro = str(targets in ("all", "libretro")).lower()
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as outputs:
            print(f"version={version}", file=outputs)
            print(f"cargo_version={cargo_version}", file=outputs)
            print(f"toolchain={toolchain}", file=outputs)
            print(f"build_desktop={build_desktop}", file=outputs)
            print(f"build_libretro={build_libretro}", file=outputs)
    elif command == "summarize":
        summarize(version)
    else:
        raise SystemExit(f"Unknown command: {command}")
