# 参与 YukiNES 贡献指南

[English](CONTRIBUTING.md) | **简体中文**

感谢你对 YukiNES 的关注与贡献！  
为保证模拟精度与跨平台代码库的可维护性，**所有 Pull Request 都必须通过测试与 lint 门禁，并遵守下方的核心架构规范**。

---

## 1. 开发环境准备

所有 Rust crate 位于 `src/` 目录下（并非仓库根目录）。请始终在 `src/` 下执行 `cargo` 命令。

- **Rust 工具链**：通过 [`src/rust-toolchain.toml`](src/rust-toolchain.toml) 固定为 **1.88.0**（已包含 `rustfmt` 和 `clippy`）。
- **编译桌面端**另需 **CMake**（用于从源码静态编译 SDL3）：
  - **Windows**：MSVC Build Tools 与 Windows SDK
  - **macOS**：Xcode Command Line Tools
- **Linux**：核心、连接外观层、Libretro 核心和无头调试运行器均可原生编译；原生桌面端目前支持 Windows 与 macOS。

### 工作区结构

| Crate | 说明 |
|---|---|
| `src/yukines-core` | 纯 Rust NES / Famicom / VT01–VT369 模拟核心（`#![forbid(unsafe_code)]`） |
| `src/yukines-bridge` | 桌面端与 Libretro 共用的宿主连接外观层（`#![forbid(unsafe_code)]`） |
| `src/yukines-native-ui` | 平台原生 UI、输入、音频、系统服务与 SDL3 集成（Win32 / AppKit） |
| `src/yukines-desktop` | 平台无关的纯 Rust 桌面前端（`#![forbid(unsafe_code)]`，wgpu DX12 / GL / Metal） |
| `src/yukines-libretro` | 独立单文件 Libretro 核心（`cdylib` + `.info`） |
| `src/yukines-tests` | 全部集成测试、硬件/精度测试、桌面端测试、i18n 测试与架构守卫测试 |
| `src/yukines-debug-runner` | 无头 ROM 调试运行器 |

---

## 2. 提交 PR 前必须运行的检查

提交或更新 PR 前，请在 `src/` 目录下运行以下命令。除非本次 PR 有意变更依赖并同步更新 `src/Cargo.lock`，否则请始终带上 `--locked`。

### 1）Clippy 门禁（零警告）

```sh
# 工作区全目标检查（必须零警告）
cargo clippy --workspace --all-targets --locked -- -D warnings
```

如修改了 `yukines-desktop` 或 `yukines-native-ui`，还需按当前系统额外校验其他图形后端 feature：

```sh
# Windows — OpenGL 后端
cargo clippy -p yukines-desktop --no-default-features --features gl --all-targets --locked -- -D warnings

# macOS — Metal 后端
cargo clippy -p yukines-desktop --no-default-features --features metal --all-targets --locked -- -D warnings
```

### 2）全量测试套件

```sh
# 运行 yukines-tests 全部测试套件
cargo test -p yukines-tests --locked
```

开发调试期间可按套件或模块定向运行（详见 [`src/yukines-tests/README.md`](src/yukines-tests/README.md)）：

```sh
cargo test -p yukines-tests --locked -- --list
cargo test -p yukines-tests --locked --test desktop desktop_host::
cargo test -p yukines-tests --locked --test desktop_i18n
cargo test -p yukines-tests --locked --test emulation rust_invariants::
cargo test -p yukines-tests --locked --test sessions libretro_smoke::
```

### 3）定向构建与运行时验证

- **涉及 Libretro（或影响 Libretro 的核心/桥接层改动）**：
  ```sh
  cargo build --release -p yukines-libretro --locked
  ```
- **涉及桌面 UI、渲染、着色器或皮肤改动**：
  构建 Release 桌面端并运行对应的内置探针（如 `--probe-m0`、`--probe-sampling`、`--probe-avi`、`--probe-timing <rom>`、`--probe-skin`、`--probe-ui`、`--probe-slang`、`--probe-slang-poc`），核对输出报告与截图。

---

## 3. 核心架构规范（红线）

以下多条规范已由 `yukines-tests` 中的自动化守卫测试（`rust_invariants`、`desktop_host`、`desktop_i18n`）强制校验，**不接受绕过或削弱守卫测试的 PR**。

### 模拟核心（`yukines-core`）与桥接层（`yukines-bridge`）

- **禁止 `unsafe` 代码**：两个 crate 均强制 `#![forbid(unsafe_code)]`。
- **严格树形所有权**：`yukines-core` 内禁止使用 `Rc`、`RefCell`、`Arc<Mutex>`、`RwLock` 以及 `static mut` 或进程级全局可变状态。子组件不得持有父级或兄弟引用，跨组件访问一律通过不相交字段借用或轻量的 `Copy` 上下文结构体（`CpuBusCtx`、`PpuBusCtx`）传递。
- **线程安全与实例隔离**：`Emulator`、`Bus`、`MachineCore`、`Cartridge` 必须保持 `Send`，多实例并行运行时不得串扰（由 `rust_invariants` 校验）。
- **只读窥探路径无副作用**：调试/查看接口（如 `peek_cpu`、`peek_nt`）不得修改机器状态或清除 IRQ 标志。
- **核心源码内不写单元测试**：禁止在 `src/yukines-core/src/` 中添加 `#[test]` 或 `#[cfg(test)]`。所有测试统一放在 `src/yukines-tests/`，通过公开 API 测试。

### Mapper 与即时存档

- 保持 `src/yukines-core/src/mappers/` 现有目录布局：`common/`、`families/`、`unif/`、`m000_099/`..`m800_899/` 及 `registry.rs`。
- 新增 Mapper 或修改 Mapper 行为时，必须在 `yukines-tests` 中补充自动化测试，至少覆盖：
  - 预期切页 / IRQ / 镜像 / 扩展音频等硬件行为（适用时同步补充 `src/yukines-tests/cases/` 声明式用例）
  - **存档与读档往返一致**（`StateWriter` / `StateReader`）
  - 相关的冷启动 / 复位行为
- 不得在未妥善升级存档版本号的情况下破坏既有存档兼容性。

### 桌面前端（`yukines-desktop`）与原生 UI（`yukines-native-ui`）

- **严格平台隔离**：`yukines-desktop` 必须完全保持平台无关与图形后端无关（强制 `#![forbid(unsafe_code)]`，禁止出现 `#[cfg(windows)]`、`#[cfg(target_os = ...)]`、`windows-sys`、`objc2`、`sdl3-sys`、`raw-window-handle`、`HWND`、`NSWindow` 等）。所有平台差异与 `unsafe` 调用必须封装在 `yukines-native-ui` 内（由 `desktop_host::desktop_including_probes_is_platform_independent` 校验）。
- **单向依赖**：仅允许 `yukines-desktop` 依赖 `yukines-native-ui`；`yukines-native-ui` **严禁**反向依赖 `yukines-desktop`、`yukines-core` 或 `yukines-bridge`（由 `desktop_host::platform_dependencies_are_one_way` 校验）。
- **跨平台宿主 API 一致**：共享宿主类型（`PseudoModalDialog`、`MenuBarHost`、`MenuHandle`、`RawMouse`、`NormalHost`、`SkinHostWindow`）在 `src/yukines-native-ui/src/win32/` 与 `src/yukines-native-ui/src/macos/` 中的公开方法签名必须保持完全一致（由 `desktop_host::backend_window_and_control_apis_match_on_both_hosts` 校验）。
- **UI 线程亲和性**：原生 UI 句柄与窗口令牌必须保持 `!Send + !Sync`（由 `desktop_host::thread_affinity` 校验）。
- **声明式排版**：禁止手写死坐标或固定对话框高度；统一使用 `yukines-native-ui` 的两阶段 Measure → Arrange 布局和原生滚动容器，确保各 DPI 与多语言下不裁切。
- **菜单与设置分工**：菜单栏仅放动作与高频切换；低频配置项统一放入「设置」对话框。
- **多语言（i18n）同步**：所有界面文案存放在外置 `src/yukines-desktop/Locales/`（`en.json`、`zh.json`、`ja.json`）。增改任何文案时，必须同步更新**全部三套语言文件**，保持键集合、占位符一致且菜单助记符无冲突（由 `cargo test -p yukines-tests --locked --test desktop_i18n` 校验）。
- **外置着色器与原子写配置**：WGSL 着色器统一放在 `src/yukines-desktop/Shaders/`，不得内嵌源码；配置文件变更必须经 `native_ui::system::atomic_write` 原子落盘。

### Libretro 核心（`yukines-libretro`）

- 必须保持独立单文件 `cdylib` 产物，不额外依赖外部配套动态库。
- 变更核心元数据或可选固件声明时，同步更新 [`src/yukines-libretro/info/yukines_libretro.info`](src/yukines-libretro/info/yukines_libretro.info)。

### 编写测试（`yukines-tests`）

- `yukines-tests` 已关闭 Cargo 自动发现（`autotests = false`）。新增 `src/yukines-tests/tests/<module>.rs` 后，必须在且仅在一个测试套件入口（`emulation.rs`、`cartridges.rs`、`hardware.rs`、`desktop.rs` 或 `sessions.rs`）中声明 `mod <module>;`，并用 `cargo test -p yukines-tests --locked -- --list` 确认已被纳入执行。
- 同一套件内的测试并发执行。临时文件一律使用 `TempDirGuard`；如涉及进程级状态，必须加锁并在 `Drop` 中恢复（或像 `desktop_i18n.rs` 一样使用独立测试目标）。
- 测试优先使用 `yukines_tests::synthetic_rom` 或仓库已跟踪的开源测试 ROM。

---

## 4. 版权、许可与仓库卫生

- **开源许可**：提交 PR 即表示你同意你的贡献按 [**GPL-2.0-or-later**](LICENSE) 协议发布。
- **严禁提交版权 ROM 或固件**：不得提交任何商业游戏 ROM 或受版权保护的 BIOS/固件文件（如 `disksys.rom`、`VT369-00.BIN` 等）。`src/yukines-tests/testroms/` 仅允许收录开源/宽松许可的测试 ROM，并须在 [`LICENSES.md`](LICENSES.md) 登记许可来源。
- **禁止提交运行时产物**：不要提交 `config.json`、`.sav`、`.state`、`target/` 或临时探针输出目录。
- **谨慎引入依赖**：尽量保持依赖精简；新增 crate 或第三方资源必须兼容 GPL-2.0-or-later 并在 [`LICENSES.md`](LICENSES.md) 中署名。
- **注释规范**：代码注释应聚焦硬件行为、约束条件与设计意图。

---

## 5. Pull Request 提交建议

1. **大型改动先沟通**：新增子系统、大范围重构或破坏性配置/UI 调整，请先提 Issue 对齐设计思路。
2. **保持 PR 聚焦**：每个 PR 只解决一个清晰的问题或需求，便于审查与回溯。
3. **提交信息**：沿用仓库现有的 [Conventional Commits](https://www.conventionalcommits.org/) 风格（如 `feat(core): ...`、`fix(desktop): ...`、`test(cartridges): ...`、`docs: ...`）。
4. **完整填写 PR 模板**：说明改动内容与原因、列出实际执行通过的检查命令（`clippy`、`test`、探针）；涉及 UI 或渲染改动时请附截图或探针报告摘要。
