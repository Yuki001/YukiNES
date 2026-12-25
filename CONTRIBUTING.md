# Contributing to YukiNES

**English** | [简体中文](CONTRIBUTING_CN.md)

Thank you for your interest in contributing to YukiNES!  
To keep emulation accuracy high and the multi-platform codebase maintainable, **all pull requests must pass the test/lint gates and follow the core architectural rules below**.

---

## 1. Development Environment

All Rust crates live under `src/` (not the repository root). Run `cargo` commands from `src/`.

- **Rust toolchain**: Pinned to **1.88.0** via [`src/rust-toolchain.toml`](src/rust-toolchain.toml) (`rustfmt` and `clippy` included).
- **Desktop builds** also require **CMake** (for building static SDL3 from source):
  - **Windows**: MSVC Build Tools and Windows SDK
  - **macOS**: Xcode Command Line Tools
- **Linux**: Core, bridge, Libretro, and debug-runner crates build natively; the native desktop UI currently targets Windows and macOS.

### Workspace Layout

| Crate | Purpose |
|---|---|
| `src/yukines-core` | Pure-Rust NES / Famicom / VT01–VT369 emulation core (`#![forbid(unsafe_code)]`) |
| `src/yukines-bridge` | Host-facing session facade shared by Desktop and Libretro (`#![forbid(unsafe_code)]`) |
| `src/yukines-native-ui` | Platform UI, input, audio, system services, and SDL3 integration (Win32 / AppKit) |
| `src/yukines-desktop` | Platform-independent native desktop frontend (`#![forbid(unsafe_code)]`, wgpu DX12 / GL / Metal) |
| `src/yukines-libretro` | Standalone single-file Libretro core (`cdylib` + `.info`) |
| `src/yukines-tests` | All integration, hardware, accuracy, desktop, i18n, and architecture-guard tests |
| `src/yukines-debug-runner` | Headless ROM runner for debugging |

---

## 2. Mandatory Checks Before Opening a PR

Run these commands from `src/` before submitting or updating a pull request. Always keep `--locked` unless your PR intentionally updates dependencies in `src/Cargo.lock`.

### 1) Clippy Gate (Zero Warnings)

```sh
# Workspace-wide check (must have 0 warnings)
cargo clippy --workspace --all-targets --locked -- -D warnings
```

If you touch `yukines-desktop` or `yukines-native-ui`, also check the alternate graphics feature for your OS:

```sh
# Windows — OpenGL backend
cargo clippy -p yukines-desktop --no-default-features --features gl --all-targets --locked -- -D warnings

# macOS — Metal backend
cargo clippy -p yukines-desktop --no-default-features --features metal --all-targets --locked -- -D warnings
```

### 2) Full Test Suite

```sh
# Run all suites in yukines-tests
cargo test -p yukines-tests --locked
```

During development you can run a single suite or module (see [`src/yukines-tests/README.md`](src/yukines-tests/README.md)):

```sh
cargo test -p yukines-tests --locked -- --list
cargo test -p yukines-tests --locked --test desktop desktop_host::
cargo test -p yukines-tests --locked --test desktop_i18n
cargo test -p yukines-tests --locked --test emulation rust_invariants::
cargo test -p yukines-tests --locked --test sessions libretro_smoke::
```

### 3) Targeted Build & Runtime Verification

- **Libretro changes** (or core/bridge changes affecting Libretro):
  ```sh
  cargo build --release -p yukines-libretro --locked
  ```
- **Desktop UI / rendering / shader / skin changes**:
  Build the Release desktop binary and run the relevant built-in probes (e.g. `--probe-m0`, `--probe-sampling`, `--probe-avi`, `--probe-timing <rom>`, `--probe-skin`, `--probe-ui`, `--probe-slang`, `--probe-slang-poc`) and review the generated report and screenshots.

---

## 3. Core Architectural Rules

Many of these rules are enforced automatically by `yukines-tests` (`rust_invariants`, `desktop_host`, `desktop_i18n`). PRs that weaken or bypass these guards will not be accepted.

### Emulation Core (`yukines-core`) & Bridge (`yukines-bridge`)

- **No `unsafe` code**: Both crates enforce `#![forbid(unsafe_code)]`.
- **Strict tree ownership**: Do **not** use `Rc`, `RefCell`, `Arc<Mutex>`, `RwLock`, or `static mut` / process-global mutable state inside `yukines-core`. Components must never hold parent/sibling references; pass context explicitly via disjoint borrows or `Copy` context structs (`CpuBusCtx`, `PpuBusCtx`).
- **Thread safety & instance isolation**: `Emulator`, `Bus`, `MachineCore`, and `Cartridge` must remain `Send` with zero shared mutable state between instances (verified by `rust_invariants`).
- **Pure inspection paths**: Debugger/inspection APIs (`peek_cpu`, `peek_nt`, etc.) must not mutate emulator state or IRQ lines.
- **No inline tests in core**: Do **not** add `#[test]` or `#[cfg(test)]` blocks inside `src/yukines-core/src/`. All tests live in `src/yukines-tests/` and exercise the public API.

### Mappers & Save States

- Follow the existing directory layout under `src/yukines-core/src/mappers/`: `common/`, `families/`, `unif/`, `m000_099/`..`m800_899/`, and `registry.rs`.
- Every mapper addition or behavior fix must include automated tests in `yukines-tests`, covering:
  - Expected bank-switching / IRQ / mirroring / expansion behavior (and declarative case updates in `src/yukines-tests/cases/` when applicable)
  - **Save-state round-trip** preservation (`StateWriter` / `StateReader`)
  - Power-cycle / reset behavior where relevant
- Do not break existing save-state deserialization compatibility without bumping state versioning cleanly.

### Desktop Frontend (`yukines-desktop`) & Native UI (`yukines-native-ui`)

- **Strict platform isolation**: `yukines-desktop` must remain completely platform- and GPU-backend-agnostic (`#![forbid(unsafe_code)]`, no `#[cfg(windows)]`, `#[cfg(target_os = ...)]`, `windows-sys`, `objc2`, `sdl3-sys`, `raw-window-handle`, `HWND`, `NSWindow`, etc.). All platform-specific code and `unsafe` calls belong in `yukines-native-ui`. Enforced by `desktop_host::desktop_including_probes_is_platform_independent`.
- **One-way dependency**: `yukines-desktop` depends on `yukines-native-ui`; `yukines-native-ui` must **never** depend on `yukines-desktop`, `yukines-core`, or `yukines-bridge`. Enforced by `desktop_host::platform_dependencies_are_one_way`.
- **Cross-host API parity**: Public methods of shared host types (`PseudoModalDialog`, `MenuBarHost`, `MenuHandle`, `RawMouse`, `NormalHost`, `SkinHostWindow`) must stay identical between `src/yukines-native-ui/src/win32/` and `src/yukines-native-ui/src/macos/`. Enforced by `desktop_host::backend_window_and_control_apis_match_on_both_hosts`.
- **UI thread affinity**: Native UI handles and window tokens must remain `!Send + !Sync`. Enforced by `desktop_host::thread_affinity`.
- **Declarative layout only**: Do not hardcode pixel coordinates or fixed dialog heights. Use `yukines-native-ui`'s two-phase Measure → Arrange layout and native scroll containers so dialogs scale cleanly across DPIs and languages.
- **Menus vs. Settings**: Keep the menu bar focused on direct actions and frequent toggles; place infrequent configuration options in the Settings dialog.
- **Internationalization (i18n)**: All user-facing strings live in external JSON catalogs under `src/yukines-desktop/Locales/` (`en.json`, `zh.json`, `ja.json`). Whenever you add, rename, or edit UI text, update **all three files** with identical keys, matching format placeholders, and non-conflicting menu mnemonics. Verified by `cargo test -p yukines-tests --locked --test desktop_i18n`.
- **External shaders & atomic config**: Keep WGSL shaders in `src/yukines-desktop/Shaders/` rather than embedding shader source in Rust code. Persist config files through `native_ui::system::atomic_write`.

### Libretro Core (`yukines-libretro`)

- Must build as a standalone single-file `cdylib` without requiring extra companion shared libraries.
- Keep [`src/yukines-libretro/info/yukines_libretro.info`](src/yukines-libretro/info/yukines_libretro.info) updated when core metadata or optional firmware entries change.

### Writing Tests (`yukines-tests`)

- Cargo auto-discovery is disabled (`autotests = false`). When adding a new test file `src/yukines-tests/tests/<module>.rs`, declare `mod <module>;` in **exactly one** suite entry (`emulation.rs`, `cartridges.rs`, `hardware.rs`, `desktop.rs`, or `sessions.rs`) and verify it appears in `cargo test -p yukines-tests --locked -- --list`.
- Tests inside a suite run concurrently. Always use `TempDirGuard` for temporary files, and guard/restore any process-global state on drop (or use a dedicated test binary like `desktop_i18n.rs`).
- Prefer `yukines_tests::synthetic_rom` or already-tracked open-source test ROMs.

---

## 4. Copyright, Licensing & Hygiene

- **License**: By submitting a pull request, you agree that your contribution is licensed under [**GPL-2.0-or-later**](LICENSE).
- **No copyrighted ROMs or firmware**: Never commit commercial game ROMs or copyrighted BIOS/firmware files (`disksys.rom`, `VT369-00.BIN`, etc.). Only permissively licensed / open-source test ROMs (properly attributed in [`LICENSES.md`](LICENSES.md)) may be added to `src/yukines-tests/testroms/`.
- **No runtime artifacts**: Do not commit `config.json`, `.sav`, `.state`, `target/`, or temporary probe output directories.
- **Dependencies**: Keep dependencies minimal. Any new crate or third-party asset must be compatible with GPL-2.0-or-later and documented in [`LICENSES.md`](LICENSES.md).
- **Comments**: Focus code comments on hardware behavior, invariants, and design intent.

---

## 5. Pull Request Guidelines

1. **Discuss large changes first**: For new subsystems, major refactors, or breaking UI/config changes, open an issue to align on design before writing a large patch.
2. **Keep PRs focused**: One logical fix or feature per PR makes review faster and safer.
3. **Commit messages**: Follow [Conventional Commits](https://www.conventionalcommits.org/) matching the repo history (for example: `feat(core): ...`, `fix(desktop): ...`, `test(cartridges): ...`, `docs: ...`).
4. **Complete the PR template**: Explain *what* changed and *why*, list the exact commands you ran (`clippy`, `test`, probes), and attach screenshots or probe summaries for UI/rendering changes.
