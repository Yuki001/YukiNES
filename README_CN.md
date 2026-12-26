<p align="center">
  <img src="docs/images/yukines-logo.png" alt="YukiNES 图标" width="160">
</p>
<h1 align="center">YukiNES</h1>

[English](README.md) | **简体中文**

YukiNES 是一款用纯 Rust 编写的高精度 FC / NES 模拟器，提供 **Windows x64 和 macOS 原生桌面端**，以及**面向 RetroArch 的独立单文件 Libretro 核心**。

该核心是**首个支持 V.R. Technology VT（OneBus）ROM 的 NES Libretro 核心**。

| 原生桌面端 | Famicom Girl 皮肤 · VT | RetroArch · VT |
|:---:|:---:|:---:|
| ![64-in-1](docs/images/desktop-standard-64in1.png) | ![dreamGEAR DGUN-2561](docs/images/famicom-girl-dreamgear.png) | ![Thumbs-Up! 240-in-1](docs/images/retroarch-thumbsup-240in1.png) |

## 主要特性

- **超高准确性** — AccuracyCoin **147/147 满分**（零跳过），通过全套 blargg CPU、PPU、APU 精度测试
- **卡带兼容性** — 覆盖 665 个 iNES / NES 2.0 Mapper 编号和 250 个 UNIF 板名
- **原生桌面端** — Windows x64 可选 DX12 或 OpenGL，macOS 提供 Metal 通用版（Apple 芯片和 Intel）
- **RetroArch 着色器** — 桌面端可直接加载多遍渲染的 Slang 预设（`.slangp`），实时调节参数
- **自定义桌面皮肤** — 可用各种透明图片制作窗口皮肤，自由拖动窗口，随时更换皮肤
- **VT 支持** — 桌面端和 Libretro 核心均支持 VT01–VT369（OneBus）的多款 Plug and Play 大容量游戏合集，以及 VT369 原生 **512×480** 画面
- **完善的 NSF 播放器** — 支持 NSF、NSFe 和 NSF2，提供实时频谱、曲目列表和快捷键切歌

![YukiNES Mapper 编号覆盖图，含旧编号 731–753 和 755–767](docs/images/mapper-coverage.png)

## 兼容性

- **现代大容量卡带** — CoolBoy、CoolGirl、BlazePro、Pixel Games 和 Yhc（Mapper 500.0–500.7）等多合一卡带
- **复位合卡** — Mapper 374 支持按复位键轮换 4、8 或 16 款游戏
- **新型 Mapper** — 支持 Rainbow，并根据启动时的寄存器写入和存储布局区分共用 800.0 的 MXM-1 与 FlameCyclone
- **学习机** — 裕兴 D / 98 / F 型、PC-95、Bung MFC、小霸王 SB-2000
- **街机** — VS. System、PlayChoice-10（单屏模式）
- **键盘与鼠标** — 小霸王、步步高、裕兴键鼠，Family BASIC、东达 PEC-586、普泽 Bit-79 键盘
- **游戏外设** — Four Score 四人适配器、SFC 手柄、Zapper 光枪、Arkanoid 旋钮、Hori Track 轨迹球
- **专用外设** — FC 麦克风、Power Pad 脚垫、Oeka Kids 画板、Datach 和条码战士读码器
- **磁碟与磁带** — FDS 磁碟机、学习机软驱、Study Box、FC 磁带记录仪
- **音频** — VRC6、VRC7、Namco 163、EPSM 等扩展音源，12 声道独立混音

## 快速上手

### 桌面端

1. 启动 `yukines-desktop-dx.exe`（DirectX 12）、`yukines-desktop-gl.exe`（OpenGL）或 `YukiNES.app`（macOS）。
2. 选择 **File → Open ROM** 打开游戏，macOS 也可按 `⌘O`。
3. 在 **Options → Language** 切换简体中文、英文或日文。

| 功能 | 默认按键 |
|---|---|
| 移动 | 方向键 |
| A / B | `X` / `Z` |
| Start / Select | `Enter` / `Space` |
| 暂停 / 逐帧步进 | `P` / `.` |
| 快进 / 回退 | 按住 `Tab` / `Backspace` |
| 存档 / 读档 | `F5` / `F8` |
| 全屏 / 设置（Windows） | `Alt+Enter` / `F12` |
| 全屏 / 设置（macOS） | `⌃⌘F` / `⌘,` |

### RetroArch

1. 把 YukiNES 核心（Windows 下为 `yukines_libretro.dll`）放入 `cores/`。
2. 把 [yukines_libretro.info](src/yukines-libretro/info/yukines_libretro.info) 放入 `info/`。
3. 在「加载核心」中选择 YukiNES，再用「加载内容」打开游戏。

### 可选固件

固件需自行提供。桌面端在「设置 → 常规」指定路径，RetroArch 用户将文件放入 `system/` 目录。

- FDS — `disksys.rom`
- Study Box — `studybox.nes`
- Game Genie — `gamegenie.nes`
- VT369 — `VT369-00.BIN`
- EPSM — `ymf288_adpcm_rom.bin` 或 `ym2608_adpcm_rom.bin`

<details>
<summary>从源码编译</summary>

- 所有目标均需 Rust 1.88，桌面端另需 CMake
- Windows 需 MSVC Build Tools 和 Windows SDK
- macOS 需 Xcode Command Line Tools

在 `src/` 下按需执行以下命令，产物位于 `src/target/release/`。

```sh
# Windows · DirectX 12
cargo build --release -p yukines-desktop --locked
# Windows · OpenGL
cargo build --release -p yukines-desktop --no-default-features --features gl --locked
# macOS · Metal
cargo build --release -p yukines-desktop --no-default-features --features metal --locked
# Libretro
cargo build --release -p yukines-libretro --locked
```

直接运行桌面端编译产物时，请将 `Shaders/`、`Skins/` 和 `Locales/` 保留在可执行文件所在目录。

</details>

## 致谢与许可

- 硬件 — NESdev、[puNES](https://github.com/punesemu/puNES)、[Mesen](https://github.com/SourMesen/Mesen)、[MesenCE](https://github.com/nesdev-org/MesenCE)、[AprNes](https://github.com/erspicu/AprNes)
- Mapper 和 VT — [libretro-fceumm](https://github.com/libretro/libretro-fceumm)、[libretro-fceumm_next](https://github.com/negativeExponent/libretro-fceumm_next)、[NintendulatorNRS](https://www.qmtpro.com/~nes/nintendulator/)、[Furbtendulator](https://github.com/FurblandChannel/Furbtendulator)、[FCEUX-2.8.1-Yhc](https://github.com/Yhc-Studio/FCEUX-2.8.1-Yhc)
- 音频 — [ymfm](https://github.com/aaronsgiles/ymfm) (Aaron Giles)、[emu2413](https://github.com/digital-sound-antiques/emu2413) (Mitsutaka Okazaki)
- 缩放 — [xBRZ](https://sourceforge.net/projects/xbrz/) (Zenju)、hq2x (Maxim Stepin)
- Scanline 和 CRT 预设改编自 Roc-Y / 脑浆油条的《荧光点 v3.2》

[GPL-2.0-or-later](LICENSE) · [第三方许可与致谢](LICENSES.md) · [贡献指南](CONTRIBUTING_CN.md)

## 贡献者与特别感谢

特别感谢 [@Yhc-Studio](https://github.com/Yhc-Studio) 的持续贡献和宝贵反馈。
