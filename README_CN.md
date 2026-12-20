<p align="center">
  <img src="docs/images/yukines-logo.png" alt="YukiNES 图标" width="160">
</p>
<h1 align="center">YukiNES</h1>

[English](README.md) | **简体中文**

**YukiNES** 是一款使用 **纯 Rust** 打造、注重硬件还原度与日常体验的 FC / NES（红白机）模拟器。**Windows 和 macOS 桌面端**共用 wgpu 和静态链接的 SDL3，分别采用 Win32 和 AppKit 原生界面。项目还提供面向 RetroArch 的 **独立单文件 Libretro 核心**（**首个支持 V.R. Technology VT / OneBus ROM 的 NES Libretro 核心**）。

YukiNES 通过了 AccuracyCoin（147/147）、`nestest` 及全套 blargg CPU/PPU/APU 精度测试，现已支持 **655 个 iNES / NES 2.0 卡带 Mapper 编号**（另含 FDS）、**245 个 UNIF 板名** 以及完整的 **V.R. Technology VT01–VT369（OneBus）整机硬件**（含原生 `512×480` HiRes 动态分辨率），在保证高精度的同时提供流畅低延迟的游玩体验。

> [!WARNING]
> *本项目大部分代码使用 AI Coding 完成，实际测试尚不充分。如在测试或游玩中发现任何问题，欢迎提交 Issue 反馈。*

<table>
  <tr>
    <td align="center" width="31%">
      <img src="docs/images/desktop-standard-64in1.png" alt="YukiNES Rust 桌面端标准窗口模式运行 64-in-1"><br>
      <sub><b>标准窗口（无皮肤）</b> — 64-in-1</sub>
    </td>
    <td align="center" width="37%">
      <img src="docs/images/famicom-girl-dreamgear.png" alt="YukiNES Rust 桌面端使用 Famicom Girl 皮肤，运行 dreamGEAR My Arcade DGUN-2561 的游戏选单"><br>
      <sub><b>桌面皮肤 + VT（OneBus）</b> — dreamGEAR My Arcade DGUN-2561</sub>
    </td>
    <td align="center" width="32%">
      <img src="docs/images/retroarch-thumbsup-240in1.png" alt="YukiNES Libretro 核心在 RetroArch 中运行 Thumbs-Up! 240-in-1 Mini Arcade Machine"><br>
      <sub><b>Libretro 核心 + VT（RetroArch）</b> — Thumbs-Up! 240-in-1 Mini Arcade Machine</sub>
    </td>
  </tr>
</table>

---

## 主要特性

### 高精度、多制式与完整硬件覆盖
- **高精度 Rust 核心**：通过 AccuracyCoin 全项（147/147）、`nestest` 及全套 blargg CPU/PPU/APU 测试验证（可自动化精度 ROM **155/155** 全部通过、0 失败）。
- **三制式与上电配置**：支持 **NTSC / PAL / Dendy**（默认按文件头自动识别，支持手动强制切换），并提供 CPU/PPU 上电对齐与初始 RAM 填充状态（`0x00` / `0xFF` / 随机）配置。
- **Mapper 与 UNIF 支持**　覆盖 **655 个 iNES / NES 2.0 卡带 Mapper 编号**（另含 FDS）及 **245 个 UNIF 板名**（含 9 个 UNIF 专属实现），支持 **OneBus / VT01–VT369 SoC**、**PIC16C54 单片机**、**93Cx6 / 24C04 串行 EEPROM**、**SST 39SF Flash** 与 **Game Doctor** 等特殊硬件。

### V.R. Technology VT 系列主机（VT01–VT369 / OneBus）
- **全代际主机与 OneBus 板卡覆盖**：完整支持 NES 2.0 Extended Console Type `$05`–`$0A`（**VT01 STN**、**VT02**、**VT03**、**VT09**、**VT32**、**VT369**）及全部 **13 个 OneBus 家族 Mapper**（`256`、`270`、`296`、`407`、`408`、`419`、`423`、`424`、`425`、`426`、`427`、`436`、`496`），涵盖连续 4 KiB 内部 RAM（VT09/VT32/VT369）与 GPIO 串行外设（`SerialROM`、`InverterROM`、`24C04` EEPROM）。
- **增强型 VT 图形与原生 `512×480` HiRes**：内置全部四套硬件调色板（VT01 红青 STN、VT03 4096 色可选风格、VT32 12-bit RGB444 含去偏蓝开关、VT369 15-bit RGB555），支持 4bpp / 256 色模式、3-bit EVA、16 像素宽精灵与 VT369 原生 `512×480` HiRes 渲染；`256×240 ⇄ 512×480` 动态分辨率全链路贯通桌面 wgpu 渲染、过扫描裁剪/截图、自动分卷 AVI 录像与 Libretro（`SET_GEOMETRY`）。
- **VT 音频、硬件 ALU 与独立声音副 CPU**：支持 OneBus 双 APU 与 Raw PCM（VT02–VT09）、VT32 延迟指令解密、双声道 PCM/IMA-ADPCM 与硬件乘除 ALU，以及 VT369 3× CPU / 半速 PPU-APU 时钟组合、独立 **VT369 Sound CPU**（LLE 含 9 条自定义指令、Timer IRQ、硬件乘加与数据包 ADPCM，及可选 3/4 通道固件 HLE）与确定性 v14 即时存档。

### 视频、着色器与透明桌面皮肤
- **wgpu 硬件渲染**在 Windows 上使用 DirectX 12 或 OpenGL/WGL，在 macOS 上使用 Metal。DX12 版针对显存和内存占用做了优化。两个平台均支持 1×–6× 整数缩放、窗口自适应与全屏（Windows 用 `Alt+Enter`，macOS 用 `⌃⌘F`）、 1:1 / 8:7 / 5:4 / 11:8 宽高比、0°/90°/180°/270° 旋转与水平翻转、四边独立过扫描裁剪、像素覆盖率锐利缩放或双线性平滑、VSync、背景/精灵图层开关、解除精灵限制（关闭、自适应、无限制）与 PPU 超频扫描线。
- **内置与自定义 RetroArch Slang 预设及外置 WGSL 着色器**：DX12 与 OpenGL 两个版本均内置 7 套 `.slangp` 预设（`Shaders/slangp/` 下的 `Scanline`、`Scanline (Diffusion)`、`CRT`、`CRT (Diffusion)` 以及纯 GPU 像素缩放预设 **Scale2x**、**hq2x**、**xBRZ**），并支持后台异步加载外部 `.slangp` 预设、嵌套 `#reference`、外部 LUT、历史帧、pass 反馈以及原生 `Shader Parameters` 调参窗口；同时仍支持向 `Shaders/` 目录添加自定义单 pass `*.display.wgsl` 着色器（支持 8 层 `#include` 与无损回退）。
- **调色板系统**：内置 Default、Sony CXA2025AS、Firebrandx Nostalgia / YUV、单色/绿屏等预设，支持导入导出外部 `.pal` 文件及内置 64 色调色板实时编辑与预览。
- **透明桌面皮肤**：支持无边框透明电视/角色皮肤（内置 `famicom-girl` 与 `snow-girl`），透明空洞支持跨进程点击穿透，GPU 缩放纹理采样，可自由拖动、35%–150% 缩放预设、独立调节皮肤与视口透明度（100% / 80% / 50% / 30%）、每皮肤独立配置与固定 PAR 锁定、全屏无损往返，并支持按 JSON v1 规范制作自定义皮肤。

### 音频与扩展音源
- **SDL3 音频管线与 12 声道独立混音**：支持自由选择音频输出设备、采样率（11.025–192 kHz）与缓冲延迟，支持全部 12 个内置与扩展声道的独立音量、静音开关与立体声声像设置，以及占空比交换和 DMC 反转选项。
- 在**设置 → 音频**中可选择 FC 主机音色预设、减轻 DMC 爆音、抑制三角波高频啸叫，或切换 Namco 163 净化混音与时分复用。可选耳机交叉馈送、房间混响和三段均衡器。后台音量、快进音量及垂直同步时的动态采样率仅影响播放。
- **全扩展音源支持**：完整支持 **VRC6**、**VRC7 (YM2413)**、**Namco 163**、**Sunsoft 5B**、**MMC5**、**FDS**、**Study Box** PCM 语音，以及 **EPSM（Yamaha YMF288 / OPN3L）**（6 通道 4-Op FM、3 通道 SSG、6 通道 ADPCM-A 节奏音源与定时器 IRQ，支持 NES 2.0 扩展主机类型 `$04`）。
- **NSF、NSFe 与 NSF2 音乐播放器**按文件指定的曲序播放。GPU 频谱界面与曲目列表显示曲名、作者、播放进度、时长与淡出，支持鼠标点选与快捷切歌。支持 NSF2 定时器中断、非返回 INIT、禁用 PLAY 和尾部元数据。
  - 在**设置 > 音频**或 Libretro 音频选项中可调整默认值。未标时长的曲目默认播放 180 秒，连续静音 5 秒自动切歌。文件未指定淡出时默认淡出 5 秒。各项设为 0 可分别关闭。有明确时长的曲目按文件计时，最后一首播放完毕后从第一首循环。
- **数据目录**位于 **设置 > 常规**，可分别指定电池存档、即时存档、单游戏配置、金手指、截图、AVI 录像和 WAV 录音的目录。留空沿用原有便携路径，相对路径以程序目录为起点。自动存档、单游戏配置与金手指目录在重新打开游戏后切换，已有文件保留在原处。
- **单游戏配置**记录视频、音频预设与混音、区域制式、手柄类型、扩展外设和 DIP 开关。先选择 **模拟 > 单游戏设置 > 为当前 ROM 保存单游戏配置**，再修改设置。清除该项即可恢复全局配置。按键映射、固件路径和数据目录始终全局共享。旧版视频设置与 DIP 记录仍可读取。

### 输入与外设
- **SDL3 手柄与键盘输入**：支持键盘与 SDL3 手柄全键位自定义，基于设备 GUID/路径持久记住手柄身份并支持热插拔自动认领，支持摇杆死区调节、Turbo 连发频率设置及方向键冲突过滤。
- **四人联机、SFC 手柄与麦克风**：支持 **NES Four Score** 与 **Famicom 4-Player 扩展口四人联机**、**SNES 16-bit 手柄**（支持 NES 2.0 `$2B` 自动挂载与双口独立手动选配，兼容键盘扩展键与 SDL 面键/肩键），以及 **Famicom 2P 麦克风**与 **Bandai Karaoke Studio 麦克风**（Mapper 188）。
- **光枪、旋钮、鼠标与轨迹球**：完整覆盖 **NES / Famicom / 双 Zapper 光枪**、**VS 街机光枪**、**City Patrolman 光枪**（VT/OneBus）、**NES / Famicom / 双 Arkanoid Vaus 旋钮**、**小霸王鼠标**（8 位 / 24 位 1P & 2P）、**SNES 鼠标** 与 **Hori Track 轨迹球**，自动适配画面旋转与翻转逆变换。
  - 选择自动识别时，NES 2.0 设备号 `$40` 和 `$46` 分别连接小霸王与步步高键盘及对应的 2 号口 PS/2 鼠标，`$48` 连接 2 号口 SNES 鼠标。`$43` 和 `$44` 连接 1 号口裕兴鼠标，`$44` 同时连接小霸王键盘。Mapper 169 自带板载键盘。可在 **设置 > 输入** 查看连接状态与键盘直通模式。端口和扩展设备各自以手动设置优先。
- **键盘、磁带机与外部存储盒**：支持 **Family BASIC**、**小霸王（Subor）**、**PEC-586**、**Bit-79** 与 **科达（Golden）** 扩展键盘并配备 `Scroll Lock` **键盘直通模式**；支持 **Famicom 磁带记录仪**与 **Sharp C1 磁带接口**（通过 `模拟 > 磁带记录仪` 播放/录制 `.tap` / `.wav`）；支持 **ASCII Turbo File**（8 KiB `.tf`）与 **IGS Battle Box**（512 B `.battlebox.sav`）外部电池存档自动持久化。
- **裕兴学习机（Mapper 169）和 Bung MFC（Mapper 761）** 共用软驱 A。打开固件后，从「模拟 → 裕兴 / Bung MFC 软驱 A」装盘、换盘、切换写保护或另存副本。SB-2000 使用软驱 B。裕兴还支持内置键盘和鼠标。Libretro 直接打开软盘时使用系统目录的 `YUXING.BIN`。使用 Bung MFC 时请先打开固件，再通过磁盘控制菜单插入软盘。固件和软盘需自行提供。
- **条码读取器与日系专用外设**：通过统一的 `模拟 > 条码读取器...` 弹窗同时支持 **Bandai Datach**（Mapper 157）与 **Sunsoft 条码战士（Barcode Battler）**；并支持 **NES Power Pad**、**Famicom Family Trainer**、**Oeka Kids 画板**、**Bandai Hyper Shot**、**Konami Hyper Shot**、**实战麻将**、**Party Tap**、**Exciting Boxing**、**Coconuts 柏青哥**、**Top Rider**、**Pokkun Moguraa** 与 **FC 网络系统控制器**——默认通过 NES 2.0 与内嵌 `nes20db` 自动识别，也可在 `F12 > 输入` 中自由手动选配。

### 原生界面、异步录制与实用工具
- **Win32 和 AppKit 原生界面**提供多语言菜单、puNES 式分段状态栏、支持高 DPI 的对话框（6 页设置、按键配置、金手指、调色板编辑器、12 声道立体声设置、iNES / NES 2.0 文件头编辑器、非模态日志、NSF 曲目列表），以及按游戏独立保存的 Per-Game 配置覆盖。界面文本从外置 `Locales/` JSON 资源包读取（内置 **English**、**简体中文**、**日本語**），支持在 `Options > Language` 或 `Settings > General` 中免重启实时切换。
- **即时存档与回退**：提供 10 个快速存档槽位（另支持任意文件另存/读取）、按住即用的实时回退（Rewind）、快进（按住或切换，2×–16× 或无上限）、逐帧步进与电池 `.sav` 自动保存。
- **补丁与金手指**：支持 `.ips` / `.ups` / `.bps` 补丁自动或手动应用；支持 **Game Genie**（含原版 Game Genie BIOS 启动透传）、**Pro Action Replay**、RAM 金手指与 `.cht` 金手指文件。
- **离屏异步录制与截图**：支持当前呈现画面或 1× 原始 PNG 截图、原生分辨率或 2× 最近邻缩放 AVI 录像（独立于屏幕着色器），以及单/双声道连续 WAV 录音。AVI 默认使用内置 ZMBV 无损压缩，可在“设置 > 视频 > AVI 编码”切换到未压缩的 RGB24。AVI 在 3.8 GB 或分辨率变化时自动分卷，窗口最小化或切换全屏/皮肤模式期间录制不中断。

---

## 兼容性

- **ROM 与媒体格式**：
  - 卡带：`.nes`（iNES / NES 2.0）、`.unf` / `.unif`（UNIF）
  - 磁碟机：`.fds`（带头或无头 Famicom Disk System 镜像，支持手动换面、写入保存与写保护）
  - 音乐与学习机：`.nsf` / `.nsfe`、`.studybox`（福武书店 Study Box 课程磁带，支持单声道 PCM WAV 音轨）
  - 压缩包：Rust 桌面端可打开 `.zip` 和 `.7z`，按包内顺序加载第一个受支持的媒体文件
- **Mapper 与板卡覆盖**：
  - **655 个 iNES / NES 2.0 卡带 Mapper 编号**（另含 Mapper 20 FDS），涵盖任天堂官方 MMC1–MMC5、Konami VRC1–VRC7、Namco 163、Sunsoft FME-7/5B、Bandai FCG、Tengen RAMBO-1、全部 13 个 OneBus / VT01–VT369 SoC 板卡、Game Doctor 以及海量第三方与多合一卡带。
  - **245 个 UNIF 板名**中，236 个映射到数字编号，9 个使用 UNIF 专属实现。该统计包含`libretro-fceumm` 的 213 块板。
  - 旧编号 740–753 和 755–767 可直接加载。800.0 按布局区分 FlameCyclone 与 MXM-1。767 按存储配置区分灵童和 FDS 转换测试卡。私有编号 3927.0 限 PRG 与 CHR ROM 各 512 KiB 的七合一卡。板型识别仍需更多原始样本验证。

![Rust 核心的 Mapper 编号覆盖。主表为 0–640，含 FDS 20。附表列出 682、740–753、755–767、800、801、3870、3872、3927。](docs/images/mapper-coverage.png)

---

## 使用说明

### Windows 桌面端（`yukines-desktop-dx.exe` / `yukines-desktop-gl.exe`）

全部三个 Windows x64 产物（`yukines-desktop-dx.exe`、`yukines-desktop-gl.exe` 与 `yukines_libretro.dll`）均已静态链接 MSVC CRT/C++ 运行库（`+crt-static`），仅依赖 Windows 系统内置 DLL，无需额外安装 Visual C++ Redistributable。

直接运行 `yukines-desktop-dx.exe`（DirectX 12）或 `yukines-desktop-gl.exe`（OpenGL），通过 `File > Open ROM...` 打开游戏，或直接传入 ROM 路径：

```bash
yukines-desktop-dx.exe "path/to/game.nes"
# 或 OpenGL 版：
yukines-desktop-gl.exe "path/to/game.nes"
```

可选命令行参数：
- `--studybox <path/to/cassette.studybox>`：启动时直接插入指定 Study Box 磁带
- `--studybox-bios <path/to/bios.nes>`：临时指定 Study Box Mapper 186 BIOS ROM 路径

> Rust 桌面端读取可执行文件（`yukines-desktop-dx.exe` / `yukines-desktop-gl.exe`）同目录的 `config.json`。文件缺失时使用默认设置，配置变更时原子写入该文件。

#### 默认按键

| 功能 | 默认按键 |
|---|---|
| 方向键 (D-Pad) | `↑` `↓` `←` `→` |
| A / B | `X` / `Z` |
| Turbo A / Turbo B | `C` / `V` |
| Start / Select | `Enter` / `Space` |
| 暂停 / 逐帧步进 | `P` / `.` |
| 快进（按住 / 切换） | `Tab` / `` ` `` |
| 实时回退（按住） | `Backspace` |
| 软复位 / 硬复位 | `R` / `T` |
| 保存 / 读取即时存档 | `F5` / `F8` |
| 切换存档槽位 | `PageUp` / `PageDown` |
| 截图 | `F9` |
| Famicom 麦克风 | `M` |
| 切换键盘直通模式 | `Scroll Lock` |
| 窗口缩放（1×–6×） | `1` – `6` |
| 全屏切换 | `Alt + Enter` |
| 打开设置对话框 | `F12` |
| NSF 切换上一首 / 下一首 | `←` / `→`（播放 NSF 时） |

> 全部手柄按键与快捷键均可在 `Options > Input Settings` 或 `F12` 设置中修改。连接 Zapper 光枪或 Arkanoid 桨时，使用鼠标进行瞄准/移动与点击。在「F12 → 视频 → 光枪准星」中可选关闭（默认）、十字或圆点。准星只在连接光枪时显示，不会出现在截图或录像中。

> 在「F12 → 快捷键」中点击手柄按键框，按下按钮或扳机即可绑定。设置一号手柄的「热键使能键」后，可用 Back + RB 存档、Back + LT 倒带等组合。默认屏蔽组合中的按键直至松开，可关闭屏蔽。点击使能键框并按 Delete 恢复单键热键。

#### BIOS 配置（可选）

YukiNES 不附带任何受版权保护的 BIOS 文件。如需使用以下扩展硬件，请在 `F12 > General` 中指定你自备的 BIOS 路径：
- **Famicom Disk System (FDS)**：8 KiB 的 `disksys.rom`（未指定时会自动在镜像目录和程序目录查找）；换面操作位于 `Emulation > FDS`。
- **Study Box**：Mapper 186 BIOS `.nes`；配置后可直接打开 `.studybox` 磁带，换带位于 `Emulation > StudyBox`。
- **Game Genie**：原版 Game Genie BIOS `.nes`；启用后可先进入 Game Genie 输码界面再透传启动游戏。
- **VT369**：可选 4 KiB `VT369-00.BIN` 固件（用于未内嵌 4 KiB 固件块的 VT369 镜像）。VT03 调色板风格、VT32 去偏蓝校正与 VT369 声音模式（LLE / 固件 HLE）亦可在 `F12 > General` 中配置。
- **EPSM（YMF288）**：可选 8 KiB ADPCM-A 节奏 ROM（`ymf288_adpcm_rom.bin` 或 `ym2608_adpcm_rom.bin`；留空时依次自动查找程序 BIOS 目录与游戏同目录，缺失时节奏 ROM 自动零填充降级，不影响 FM 与 SSG 发声）。

#### 界面语言

YukiNES 首次启动默认使用 **English**，并将所选语言写入同目录 `config.json` 的 `Language` 字段，后续启动直接按配置加载。可通过顶部菜单 `Options > Language`（中文下为 `选项 > 语言`）或 `F12 > 常规 > 界面语言` 免重启实时切换。翻译以 UTF-8 JSON 形式保存在外置 `Locales/` 目录（`en.json`、`zh.json`、`ja.json`），放入自定义 `.json` 文件即可自动识别并切换。

#### 桌面皮肤

点击顶部菜单 `Skin` 即可切换内置皮肤（`famicom-girl` / `snow-girl`）或通过 `Custom...` 加载自定义皮肤。在皮肤模式下，点击显示器上的电源按钮或在皮肤区域右键可打开完整菜单，按 `Alt + Enter` 可临时切换全屏。

#### RetroArch 着色器预设

将 Slang 着色器包解压到程序目录下并保留原目录结构，通过 `Options > Shader > Load RetroArch Preset (.slangp)...` 选择预设。程序目录内的预设使用相对路径，最近记录和参数覆盖可随便携目录迁移。`Shader Parameters...` 支持预览，`config.json` 仅保存与解析后预设默认值不同的参数。

老旧驱动或个别预设无法运行 Slang 滤镜链时，YukiNES 会自动保留上一次可用的着色器，或回退到内置显示。`crt-royale` 等复杂多 pass 预设优先使用 DX12。

---

### RetroArch（Libretro 核心）

YukiNES 提供独立单文件 Libretro 核心，无需额外运行库，也是**首个支持 V.R. Technology VT（OneBus）ROM 的 NES Libretro 核心**：

1. 将 `yukines_libretro.dll` 复制到 RetroArch 的 `cores/` 目录。
2. 将 `yukines_libretro.info` 复制到 RetroArch 的 `info/` 目录。
3. （可选）如需运行 FDS、Study Box、Game Genie 或 EPSM 节奏音源，请将对应固件放入 RetroArch 的 `system/` 目录：
   - `disksys.rom`（FDS BIOS）
   - `studybox.nes`（Study Box BIOS）
   - `gamegenie.nes`（Game Genie BIOS）
   - `ymf288_adpcm_rom.bin` 或 `ym2608_adpcm_rom.bin`（8 KiB EPSM ADPCM-A 节奏 ROM）

升级时请同时替换核心与 `.info` 文件，让 RetroArch 识别成就内存映射和确定性存档。**音频**分类新增主机音色、减轻 DMC 爆音、抑制三角波高频和净化 N163 混音。N163 选项仅在载入对应内容并启用扩展音源时显示。

---

## 从源码编译

### 环境要求

- **Windows** 需要支持 DirectX 12 或 OpenGL 3.3+ 的显卡、Visual Studio Build Tools（MSVC）和 Windows SDK。
- **macOS** 需要支持 Metal 的 GPU 和 Xcode Command Line Tools。
- **Rust** 版本由 `src/rust-toolchain.toml` 固定为 1.88.0。
- **CMake**：编译 `yukines-desktop` 时用于通过 `sdl3-sys` 静态编入 SDL3

### 1. 编译并运行纯 Rust 桌面端（推荐）

#### macOS (Metal)

```sh
cd src
cargo +1.88.0 build --release -p yukines-desktop --no-default-features --features metal --locked
./target/release/yukines-desktop-mac "path/to/rom.nes"
```

用 `⌘O` 打开 ROM，`⌘,` 打开设置，`⌃⌘F` 切换全屏。请保留程序同级的 `Shaders/`、`Skins/` 和 `Locales/`。直接运行 Cargo 生成的程序时，配置保存在程序同级目录。应用包使用 `~/Library/Application Support/YukiNES/`。资源路径和自检命令见 [macOS 桌面指南](src/yukines-desktop/MACOS.md)。

#### Windows (DirectX 12 / OpenGL)

```powershell
# 在仓库根目录执行
Push-Location src
cargo build --release -p yukines-desktop --locked                                   # DirectX 12 -> yukines-desktop-dx.exe
cargo build --release -p yukines-desktop --no-default-features --features gl --locked # OpenGL     -> yukines-desktop-gl.exe
Pop-Location
```

按上述两条命令分别构建时，每个目标仅编入各自的图形后端（均静态链接 SDL3；注意 `--all-features` 或混合工作区构建会触发 Cargo feature 合并），构建脚本会自动将运行必需的外置 `Shaders/`、`Skins/` 与 `Locales/` 目录同步至 `src/target/release/`。

如需在仓库根目录分别组装 2 份干净的独立便携目录（先清理旧目录再拷贝，不依赖 `.NET` 或 `SDL3.dll`，可按后端单独分发）：

```powershell
Remove-Item "dist/yukines-desktop-dx", "dist/yukines-desktop-gl" -Recurse -Force -ErrorAction SilentlyContinue
foreach ($variant in @(
    @{ Dir = "dist/yukines-desktop-dx"; Exe = "yukines-desktop-dx.exe" },
    @{ Dir = "dist/yukines-desktop-gl"; Exe = "yukines-desktop-gl.exe" }
)) {
    New-Item -ItemType Directory -Force $variant.Dir | Out-Null
    Copy-Item "src/target/release/$($variant.Exe)" $variant.Dir -Force
    Copy-Item "src/target/release/Shaders" $variant.Dir -Recurse -Force
    Copy-Item "src/target/release/Skins" $variant.Dir -Recurse -Force
    Copy-Item "src/target/release/Locales" $variant.Dir -Recurse -Force
}
```

直接启动运行：

```bash
dist/yukines-desktop-dx/yukines-desktop-dx.exe "path/to/rom.nes"
dist/yukines-desktop-gl/yukines-desktop-gl.exe "path/to/rom.nes"
```

### 2. 编译独立 Libretro 核心

```bash
cd src
cargo build --release -p yukines-libretro --locked
```

编译产物位于 `src/target/release/yukines_libretro.dll`，配套信息文件位于 `src/yukines-libretro/info/yukines_libretro.info`。

### 3. 运行测试套件

```bash
cd src
cargo test -p yukines-tests --locked
```

---

## 参考模拟器与致谢

YukiNES 在开发过程中参考了 NESdev 社区硬件资料以及以下开源模拟器与项目：

- **[libretro-fceumm](https://github.com/libretro/libretro-fceumm)** 与 **[libretro-fceumm_next](https://github.com/negativeExponent/libretro-fceumm_next)** — iNES / NES 2.0 卡带 Mapper、UNIF 板卡、外设与硬件行为参考
- **[puNES](https://github.com/punesemu/puNES)** — PPU 开放总线衰减、APU 时序表、外设（Four Score、Arkanoid 旋钮桨、键盘、磁带机、Datach 条码）、调色板预设、过扫描默认值与桌面界面设计灵感
- **[Mesen](https://github.com/SourMesen/Mesen)** / **[MesenCE](https://github.com/nesdev-org/MesenCE)** — NES 硬件时序、Study Box 磁带协议、EPSM 扩展口接线，以及键盘、鼠标、磁带记录仪、Turbo File、Battle Box、条码读取器与多款专用外设协议参考
- **[NintendulatorNRS](https://www.qmtpro.com/~nes/nintendulator/)** / **[Furbtendulator](https://github.com/FurblandChannel/Furbtendulator)** — V.R. Technology VT01–VT369（OneBus）SoC 硬件、扩展 Mapper 与克隆学习机/专用外设参考
- **[AprNes](https://github.com/erspicu/AprNes)** — CPU/PPU/APU 周期精度行为参考
- **[ymfm](https://github.com/aaronsgiles/ymfm)**（Aaron Giles，BSD-3-Clause）— Yamaha YMF288（OPN3L）FM / SSG / ADPCM-A 音源合成算法（EPSM 纯 Rust 精简子集移植参考）
- **[emu2413](https://github.com/digital-sound-antiques/emu2413)**（Mitsutaka Okazaki）— YM2413（OPLL）/ VRC7 音源合成算法
- **[xBRZ](https://sourceforge.net/projects/xbrz/)**（Zenju）与 **hq2x**（Maxim Stepin）— 像素缩放滤镜算法
- **荧光点 v3.2（Phosphor Dot v3.2）**（Roc-Y / 脑浆油条）— 内置 Slang 着色器预设（`Shaders/slangp/` 下的 `Scanline`、`Scanline (Diffusion)`、`CRT`、`CRT (Diffusion)`）改编自该项目

---

## 开源许可

YukiNES 采用 **GNU General Public License v2.0 或更高版本 (GPL-2.0-or-later)** 许可协议，详见 [LICENSE](LICENSE)。第三方组件归属与测试 ROM 说明请查阅 [LICENSES.md](LICENSES.md)。
