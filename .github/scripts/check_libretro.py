"""Check the final Libretro ABI, including binaries we cannot load on this runner."""

import ctypes
import os
from pathlib import Path
import re
import subprocess
import sys


EXPORTS = set("""
retro_api_version retro_get_system_info retro_get_system_av_info
retro_init retro_deinit retro_set_environment retro_set_video_refresh
retro_set_audio_sample retro_set_audio_sample_batch retro_set_input_poll
retro_set_input_state retro_set_controller_port_device retro_load_game
retro_load_game_special retro_unload_game retro_reset retro_run
retro_serialize_size retro_serialize retro_unserialize retro_get_memory_data
retro_get_memory_size retro_get_region retro_cheat_reset retro_cheat_set
""".split())


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def output(*args):
    return subprocess.check_output(
        args, text=True, env={**os.environ, "LC_ALL": "C"},
        creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
    )


def check_exports(names):
    missing = EXPORTS.difference(names)
    require(not missing, f"Missing exports: {sorted(missing)}")


class SystemInfo(ctypes.Structure):
    _fields_ = [
        ("library_name", ctypes.c_char_p),
        ("library_version", ctypes.c_char_p),
        ("valid_extensions", ctypes.c_char_p),
        ("need_fullpath", ctypes.c_bool),
        ("block_extract", ctypes.c_bool),
    ]


def smoke(path):
    core = ctypes.CDLL(str(path.resolve()))
    check_exports(name for name in EXPORTS if hasattr(core, name))
    core.retro_api_version.argtypes = []
    core.retro_api_version.restype = ctypes.c_uint
    require(core.retro_api_version() == 1, "Unexpected Libretro API version")
    core.retro_get_system_info.argtypes = [ctypes.POINTER(SystemInfo)]
    core.retro_get_system_info.restype = None
    info = SystemInfo()
    core.retro_get_system_info(ctypes.byref(info))
    require(info.library_name == b"YukiNES", f"Unexpected core: {info.library_name!r}")
    print(f"YukiNES API 1, {len(EXPORTS)} exports, version {info.library_version!r}")


def check_windows(path):
    headers = output("llvm-readobj", "--file-headers", "--coff-imports", path)
    require("IMAGE_FILE_MACHINE_AMD64" in headers, "Expected an x64 DLL")
    imports = re.findall(r"^\s*Name: (\S+\.dll)\s*$", headers, re.I | re.M)
    require(imports, "Could not read DLL imports")
    print("DLL imports:", imports)
    for name in imports:
        require(not name.lower().startswith(("vcruntime140", "msvcp140", "ucrtbase", "api-ms-win-crt")),
                f"Dynamic CRT import: {name}")
    smoke(path)


def check_elf(platform, path):
    machine, bits = {
        "linux-x86_64": ("Advanced Micro Devices X86-64", 64),
        "linux-aarch64": ("AArch64", 64),
        "android-arm64-v8a": ("AArch64", 64),
        "android-armeabi-v7a": ("ARM", 32),
    }[platform]
    header = output("readelf", "-Wh", path)
    require(re.search(rf"Machine:\s+{machine}\s*$", header, re.M)
            and re.search(rf"Class:\s+ELF{bits}\b", header)
            and re.search(r"Type:\s+DYN\b", header), f"Wrong ELF for {platform}:\n{header}")
    symbols = output("readelf", "--wide", "--dyn-syms", path)
    check_exports(re.findall(r"\bFUNC\s+GLOBAL\s+DEFAULT\s+\d+\s+(retro_\w+)\b", symbols))

    if platform.startswith("linux-"):
        versions = re.findall(r"Name: GLIBC_(\S+)", output("readelf", "-WV", path))
        require(versions and all(re.fullmatch(r"\d+(?:\.\d+)+", v) for v in versions),
                f"Missing or unsupported glibc version requirements: {versions}")
        maximum = max(tuple(map(int, v.split("."))) for v in versions)
        print("Maximum GLIBC version:", ".".join(map(str, maximum)))
        require(maximum <= (2, 28), "Requires glibc newer than 2.28")
        if platform == "linux-x86_64":
            smoke(path)
    else:
        needed = set(re.findall(r"\(NEEDED\).*\[(.*?)\]", output("readelf", "-Wd", path)))
        allowed = {"libc.so", "libdl.so", "libm.so", "liblog.so", "libandroid.so"}
        print("Android dependencies:", sorted(needed))
        require("libc.so" in needed and needed <= allowed, "Unexpected Android dependencies")
        if platform == "android-arm64-v8a":
            lines = output("readelf", "-Wl", path).splitlines()
            alignments = [int(s.split()[-1], 0) for s in lines if s.lstrip().startswith("LOAD ")]
            require(alignments and min(alignments) >= 0x4000, f"Invalid PT_LOAD alignment: {alignments}")


def check_macos(path):
    archs = output("lipo", "-archs", path).split()
    require(set(archs) == {"x86_64", "arm64"}, f"Unexpected architectures: {archs}")
    output("codesign", "--verify", "--strict", "--verbose=2", path)
    for arch in archs:
        libs = output("otool", "-arch", arch, "-L", path).splitlines()[1:]
        names = [line.strip().split(" (", 1)[0] for line in libs]
        require(names and names[0] == "@rpath/yukines_libretro.dylib", f"Invalid install name: {names}")
        for name in names[1:]:
            require(name.startswith(("/usr/lib/", "/System/Library/")), f"Non-system dependency: {name}")
        exports = output("nm", "-arch", arch, "-gUj", path).split()
        check_exports(name[1:] for name in exports if name.startswith("_retro_"))
    smoke(path)


if __name__ == "__main__":
    platform, filename = sys.argv[1:]
    path = Path(filename)
    print(f"Checking {platform}: {path} ({path.stat().st_size:,} bytes)")
    if platform == "win64":
        check_windows(path)
    elif platform == "macos-universal":
        check_macos(path)
    else:
        check_elf(platform, path)
