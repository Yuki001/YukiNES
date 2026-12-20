# YukiNES 桌面端 · macOS

桌面程序与 Windows 版共用模拟会话、输入路由、菜单和设置模型。原有静态 SDL3 负责窗口、事件、音频和手柄，AppKit 提供原生控件、系统菜单和文件面板，wgpu 通过 Metal 渲染。

## 构建和运行

在 macOS 安装 Xcode Command Line Tools、CMake 和 Rust 1.88.0。以下命令在 `src/` 下执行。

```sh
cargo +1.88.0 build --release --locked -p yukines-desktop --no-default-features --features metal
./target/release/yukines-desktop-mac
```

运行需要支持 Metal 的 GPU。保留可执行文件同目录下的 `Locales/`、`Shaders/` 和 `Skins/`。

## 手工验收

1. 启动桌面端。用 ⌘O、拖放或 Finder 的「打开方式」载入 ROM。用 X、Z、方向键、Return 和空格测试 1P，连接手柄后在输入设置中绑定按键。
2. 用 ⌘, 打开设置。切换语言并应用，检查菜单、标签页和状态栏。重新启动后确认设置仍然有效。
3. 用 ⌃⌘F 或 ⌥Return 进出全屏。切换皮肤，测试拖动、皮肤菜单、右键菜单、缩放和透明度，再次全屏并还原。将游戏透明度设为 50%，在浅色背景上来回拖动皮肤，确认游戏四边没有透出桌面的闪线。Retina 上的整数倍缩放以实际渲染像素计算。
4. 检查暂停、单帧、倒带、即时存读档、截图、AVI/WAV 录制、输入录像与回放。切换内置着色器和外部 Slang 预设，检查参数预览、取消和应用。
5. 如有多台显示器，可在不同缩放比例的屏幕间移动窗口，核对鼠标瞄准和状态栏布局。窗口被完全遮挡或显示器断开时，程序继续更新离屏纹理，重新可见时重绘。

## 配置和资源

应用包把配置放在 `~/Library/Application Support/YukiNES/config.json`。在设置中可以打开该目录。默认存档、即时存档和游戏配置位于该目录的 `Save/`，金手指默认沿用 ROM 旁的 `.cht` 文件。数据目录可在设置中更改。直接运行 Cargo 构建的裸程序时，配置与资源沿用可执行文件同级目录。

内置资源位于应用包的 `Contents/Resources/`。将自定义资源放在用户配置目录的以下相对路径，可以在更新应用时保留并保持应用签名有效。

- `Locales/<语言代码>.json`
- `Skins/<皮肤目录>/skin.json` 及图像
- `Shaders/*.display.wgsl`、`Shaders/slangp/*.slangp` 及预设所需文件

## 自检

### 后台运行

在已登录的 macOS 图形会话中运行构建出的可执行文件。下列两项探针创建隐藏的 SDL3 和 AppKit 窗口，在进程内发送事件，检查窗口可见性和应用激活状态，不移动系统鼠标。皮肤探针还需要可用的 Metal 设备。

```sh
app=./target/release/yukines-desktop-mac
"$app" --probe-ui --offscreen --out-dir target/mac-ui-offscreen
"$app" --probe-skin --offscreen --out-dir target/mac-skin-offscreen
```

- UI 探针检查英、中、日文的菜单、快捷键、对话框和嵌套模态交互。每页 PNG 由 AppKit 绘制，仅含窗口内容。为保留选中标签的文字，仅在离屏截图期间使用系统的平面高亮样式，截图后恢复原样并核对选中项。
- 皮肤探针在多个缩放倍率下检查拖动区域、菜单、视口坐标和接缝。隐藏窗口先由 AppKit 命中控件，再向该控件发送鼠标事件。拖动中逐像素检查视口内外各两像素的边框，并分别保存默认倍率下的皮肤层和 Metal 游戏层。

后台模式仍使用当前用户的图形会话，不创建独立桌面。它无法验证真实的窗口激活、系统鼠标分发、全屏切换和刷新时序。其他探针收到 `--offscreen` 会报错退出，以免误弹窗口。

### 可见窗口运行

运行图形探针时保持图形会话解锁，并让游戏窗口可见。M0 和皮肤探针会报告实际提交、上屏和离屏次数。皮肤探针还会在可取得本进程窗口合成图时检查拖动中的接缝。计时探针需要真正的上屏，AVI 的外部解码验证需要 PATH 中的 ffmpeg 和 ffprobe。

```sh
app=./target/release/yukines-desktop-mac
for test in m0 skin ui sampling filters slang slang-poc avi
do
    "$app" --probe-"$test" --out-dir "target/mac-$test" || break
done
"$app" --probe-timing yukines-tests/testroms/vbl_nmi_timing/1.frame_basics.nes --out-dir target/mac-timing
```
