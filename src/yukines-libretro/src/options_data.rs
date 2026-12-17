use std::ffi::CStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionLocale {
    En,
    ZhCn,
    Ja,
}

#[derive(Clone, Copy)]
pub struct LocalizedText {
    pub en: &'static CStr,
    pub zh: &'static CStr,
    pub ja: &'static CStr,
}

impl LocalizedText {
    pub const fn new(en: &'static CStr, zh: &'static CStr, ja: &'static CStr) -> Self {
        Self { en, zh, ja }
    }

    pub const fn get(self, locale: OptionLocale) -> &'static CStr {
        match locale {
            OptionLocale::En => self.en,
            OptionLocale::ZhCn => self.zh,
            OptionLocale::Ja => self.ja,
        }
    }
}

#[derive(Clone, Copy)]
pub struct CategorySpec {
    pub key: &'static CStr,
    pub desc: LocalizedText,
    pub info: LocalizedText,
}

#[derive(Clone, Copy)]
pub struct ValueSpec {
    pub value: &'static CStr,
    pub label: LocalizedText,
}

#[derive(Clone, Copy)]
pub struct OptionSpec {
    pub key: &'static CStr,
    pub category_key: &'static CStr,
    pub desc: LocalizedText,
    pub info: LocalizedText,
    pub values: &'static [ValueSpec],
    pub default_value: &'static CStr,
}

const fn text(en: &'static CStr, zh: &'static CStr, ja: &'static CStr) -> LocalizedText {
    LocalizedText::new(en, zh, ja)
}

const fn val(
    value: &'static CStr,
    en: &'static CStr,
    zh: &'static CStr,
    ja: &'static CStr,
) -> ValueSpec {
    ValueSpec {
        value,
        label: text(en, zh, ja),
    }
}

const fn named(value: &'static CStr, label: &'static CStr) -> ValueSpec {
    val(value, label, label, label)
}

// Display order matches PALETTE_PRESETS. The final entry loads a user file.
pub const PALETTE_VALUES: &[ValueSpec] = &[
    val(c"default", c"Default", c"默认", c"標準"),
    val(c"sony_cxa2025", c"Sony CXA2025AS", c"Sony CXA2025AS", c"Sony CXA2025AS"),
    val(
        c"fbx_nostalgia",
        c"Firebrandx Nostalgia",
        c"Firebrandx Nostalgia",
        c"Firebrandx Nostalgia",
    ),
    val(c"fbx_yuv", c"Firebrandx YUV", c"Firebrandx YUV", c"Firebrandx YUV"),
    named(c"fbx_smooth_v2", c"FirebrandX Smooth V2"),
    named(c"wavebeam", c"Wavebeam"),
    named(c"royaltea", c"Royaltea (PVM-2530)"),
    val(c"arcade_rgb", c"Arcade RGB PPU", c"街机 RGB PPU", c"アーケード RGB PPU"),
    val(c"monochrome", c"Monochrome", c"黑白单色", c"モノクロ"),
    val(c"green", c"Green Phosphor", c"绿色荧光屏", c"グリーンモニター"),
    named(c"2c02_default", c"2C02 Default"),
    named(c"2c02g_j", c"NESdev 2C02G (Japan)"),
    named(c"2c02g_u", c"NESdev 2C02G (USA)"),
    named(c"2c07_pal", c"NESdev 2C07 (PAL)"),
    named(c"2c03_rgb", c"NESdev 2C03 (RGB)"),
    named(c"2c02g_ntsc", c"Pally 2C02G (NTSC)"),
    named(c"pally_2c07_pal", c"Pally 2C07 (PAL)"),
    named(c"persune_neutral", c"Persune Neutral"),
    named(c"2c05_99", c"2C05-99 (Famicom Titler)"),
    val(
        c"custom",
        c"Custom (system/yukines.pal)",
        c"自定义 (system/yukines.pal)",
        c"カスタム (system/yukines.pal)",
    ),
];
const _: () = assert!(PALETTE_VALUES.len() == yukines_bridge::tools::PALETTE_PRESETS.len() + 1);

const OFF_ON: &[ValueSpec] = &[
    val(c"disabled", c"Disabled", c"关闭", c"無効"),
    val(c"enabled", c"Enabled", c"开启", c"有効"),
];

const ON_OFF: &[ValueSpec] = &[
    val(c"enabled", c"Enabled", c"开启", c"有効"),
    val(c"disabled", c"Disabled", c"关闭", c"無効"),
];

const NSF_TRANSITION: &[ValueSpec] = &[
    val(c"0", c"0 s", c"0 秒", c"0 秒"),
    val(c"1", c"1 s", c"1 秒", c"1 秒"),
    val(c"2", c"2 s", c"2 秒", c"2 秒"),
    val(c"3", c"3 s", c"3 秒", c"3 秒"),
    val(c"5", c"5 s", c"5 秒", c"5 秒"),
    val(c"10", c"10 s", c"10 秒", c"10 秒"),
    val(c"15", c"15 s", c"15 秒", c"15 秒"),
    val(c"30", c"30 s", c"30 秒", c"30 秒"),
    val(c"60", c"60 s", c"60 秒", c"60 秒"),
];

const OVERSCAN_PX: &[ValueSpec] = &[
    val(c"0", c"0 px (None)", c"0 像素（不裁剪）", c"0 px（なし）"),
    val(c"4", c"4 px", c"4 像素", c"4 px"),
    val(c"8", c"8 px (Standard)", c"8 像素（标准）", c"8 px（標準）"),
    val(c"12", c"12 px", c"12 像素", c"12 px"),
    val(c"16", c"16 px", c"16 像素", c"16 px"),
];

const PERCENT_SIGNED: &[ValueSpec] = &[
    val(c"-100", c"-100%", c"-100%", c"-100%"),
    val(c"-90", c"-90%", c"-90%", c"-90%"),
    val(c"-80", c"-80%", c"-80%", c"-80%"),
    val(c"-70", c"-70%", c"-70%", c"-70%"),
    val(c"-60", c"-60%", c"-60%", c"-60%"),
    val(c"-50", c"-50%", c"-50%", c"-50%"),
    val(c"-40", c"-40%", c"-40%", c"-40%"),
    val(c"-30", c"-30%", c"-30%", c"-30%"),
    val(c"-20", c"-20%", c"-20%", c"-20%"),
    val(c"-10", c"-10%", c"-10%", c"-10%"),
    val(c"0", c"0% (Default)", c"0%（默认）", c"0%（標準）"),
    val(c"10", c"+10%", c"+10%", c"+10%"),
    val(c"20", c"+20%", c"+20%", c"+20%"),
    val(c"30", c"+30%", c"+30%", c"+30%"),
    val(c"40", c"+40%", c"+40%", c"+40%"),
    val(c"50", c"+50%", c"+50%", c"+50%"),
    val(c"60", c"+60%", c"+60%", c"+60%"),
    val(c"70", c"+70%", c"+70%", c"+70%"),
    val(c"80", c"+80%", c"+80%", c"+80%"),
    val(c"90", c"+90%", c"+90%", c"+90%"),
    val(c"100", c"+100%", c"+100%", c"+100%"),
];

pub const CATEGORIES: &[CategorySpec] = &[
    CategorySpec {
        key: c"system",
        desc: text(c"System", c"系统", c"システム"),
        info: text(
            c"Region timing, overclocking, add-ons, and hardware initialization.",
            c"区域制式、超频、外设扩展卡与硬件初始化设置。",
            c"リージョン、オーバークロック、周辺拡張、ハードウェア初期化を設定します。",
        ),
    },
    CategorySpec {
        key: c"video",
        desc: text(c"Video", c"视频", c"ビデオ"),
        info: text(
            c"Color palette, aspect ratio, overscan cropping, and sprite limit.",
            c"调色板、画面宽高比、四边过扫描裁剪与精灵上限设置。",
            c"カラーパレット、アスペクト比、オーバースキャン、スプライト制限を設定します。",
        ),
    },
    CategorySpec {
        key: c"audio",
        desc: text(c"Audio", c"音频", c"オーディオ"),
        info: text(
            c"Stereo mixing, expansion audio, EPSM gain, and APU hardware quirks.",
            c"立体声混音、扩展音源、EPSM 音量与 APU 硬件特性设置。",
            c"ステレオ出力、拡張音源、EPSM 音量、APU ハードウェア特性を設定します。",
        ),
    },
    CategorySpec {
        key: c"input",
        desc: text(c"Input", c"输入", c"入力"),
        info: text(
            c"Controller wiring, expansion port peripherals, turbo speed, and D-pad rules.",
            c"控制器与多人模式、扩展口外设、连发速度与方向键规则。",
            c"コントローラー接続、拡張ポート周辺機器、連射速度、十字キー規則を設定します。",
        ),
    },
    CategorySpec {
        key: c"vt",
        desc: text(c"VT / OneBus", c"VT / OneBus", c"VT / OneBus"),
        info: text(
            c"Video palette and sound coprocessor options for V.R. Technology VT consoles.",
            c"V.R. Technology VT03/VT09/VT32/VT369 扩展主机的色彩与音频选项。",
            c"V.R. Technology VT03/VT09/VT32/VT369 互換機向けの映像・音声設定です。",
        ),
    },
];

pub const OPTIONS: &[OptionSpec] = &[
    // --- System (9) ---
    OptionSpec {
        key: c"yukines_region",
        category_key: c"system",
        desc: text(
            c"Region (Restart)",
            c"区域制式（需重启）",
            c"リージョン（再起動）",
        ),
        info: text(
            c"Select console timing standard. Auto detects from the ROM header and database.",
            c"选择主机电视制式。设为自动时将根据 ROM 头与内置数据库识别。",
            c"本体の映像方式を選択します。自動では ROM ヘッダとデータベースから判定します。",
        ),
        values: &[
            val(c"auto", c"Auto", c"自动", c"自動"),
            val(c"ntsc", c"NTSC (60 Hz)", c"NTSC (60 Hz)", c"NTSC (60 Hz)"),
            val(c"pal", c"PAL (50 Hz)", c"PAL (50 Hz)", c"PAL (50 Hz)"),
            val(c"dendy", c"Dendy (50 Hz)", c"Dendy (50 Hz)", c"Dendy (50 Hz)"),
        ],
        default_value: c"auto",
    },
    OptionSpec {
        key: c"yukines_overclock_before_nmi",
        category_key: c"system",
        desc: text(
            c"Overclock (Extra Scanlines Before NMI)",
            c"超频（NMI 前额外扫描线）",
            c"オーバークロック（NMI 前の追加走査線）",
        ),
        info: text(
            c"Insert extra idle CPU scanlines before VBlank/NMI to eliminate in-game logic slowdown without changing audio pitch or tempo.",
            c"在 VBlank/NMI 前插入额外 CPU 扫描线以消除游戏逻辑拖慢，同时保持音频音高与节拍不变。",
            c"VBlank/NMI の前に追加の CPU 走査線を挿入し、音程やテンポを変えずにゲームの処理落ちを軽減します。",
        ),
        values: &[
            val(c"0", c"Disabled", c"关闭", c"無効"),
            val(c"16", c"+16 lines", c"+16 行", c"+16 ライン"),
            val(c"32", c"+32 lines", c"+32 行", c"+32 ライン"),
            val(c"50", c"+50 lines", c"+50 行", c"+50 ライン"),
            val(c"64", c"+64 lines", c"+64 行", c"+64 ライン"),
            val(c"100", c"+100 lines", c"+100 行", c"+100 ライン"),
            val(c"200", c"+200 lines", c"+200 行", c"+200 ライン"),
            val(c"400", c"+400 lines", c"+400 行", c"+400 ライン"),
        ],
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_overclock",
        category_key: c"system",
        desc: text(
            c"Overclock (Extra VBlank Lines After NMI)",
            c"超频（NMI 后额外消隐行）",
            c"オーバークロック（NMI 後の追加 VBlank 行）",
        ),
        info: text(
            c"Add extra post-NMI VBlank CPU scanlines to extend VRAM update time while keeping per-frame audio output pacing matched to the host sample rate.",
            c"在 NMI 后增加额外消隐期 CPU 扫描线以延长 VRAM 更新窗口，并保持每帧音频输出采样节奏稳定。",
            c"NMI 後に追加の VBlank 走査線を挿入して VRAM 更新時間を確保し、フレーム当たりの音声出力レートを一定に保ちます。",
        ),
        values: &[
            val(c"0", c"Disabled", c"关闭", c"無効"),
            val(c"16", c"+16 lines", c"+16 行", c"+16 ライン"),
            val(c"32", c"+32 lines", c"+32 行", c"+32 ライン"),
            val(c"50", c"+50 lines", c"+50 行", c"+50 ライン"),
            val(c"64", c"+64 lines", c"+64 行", c"+64 ライン"),
            val(c"100", c"+100 lines", c"+100 行", c"+100 ライン"),
            val(c"200", c"+200 lines", c"+200 行", c"+200 ライン"),
            val(c"400", c"+400 lines", c"+400 行", c"+400 ライン"),
        ],
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_game_genie",
        category_key: c"system",
        desc: text(
            c"Game Genie Add-On (Restart)",
            c"Game Genie 金手指卡（需重启）",
            c"ゲームジーニー（再起動）",
        ),
        info: text(
            c"Boot cartridges through the Game Genie BIOS ('gamegenie.nes' in the system directory).",
            c"通过 Game Genie BIOS 启动卡带（需将 gamegenie.nes 放入 system 目录）。",
            c"system ディレクトリの gamegenie.nes を経由してカートリッジを起動します。",
        ),
        values: OFF_ON,
        default_value: c"disabled",
    },
    OptionSpec {
        key: c"yukines_fds_write_protect",
        category_key: c"system",
        desc: text(
            c"FDS Disk Write Protect",
            c"FDS 磁碟写保护",
            c"FDS ディスク書き込み保護",
        ),
        info: text(
            c"Prevent Famicom Disk System games from writing to the loaded disk image.",
            c"禁止 Famicom 磁碟机游戏向当前磁碟镜像写入数据。",
            c"ファミリーコンピュータ ディスクシステムでのディスク書き込みを禁止します。",
        ),
        values: OFF_ON,
        default_value: c"disabled",
    },
    OptionSpec {
        key: c"yukines_fds_auto_insert",
        category_key: c"system",
        desc: text(
            c"FDS Auto-Insert / Switch Disk Side",
            c"FDS 自动插盘与换面",
            c"FDS 自動ディスク切替",
        ),
        info: text(
            c"Automatically eject and insert the matching disk side when an FDS game requests a swap.",
            c"当 FDS 游戏提示换面时自动弹出并插入对应的磁碟盘面。",
            c"FDS ソフトが面切替を要求した際に対応するディスク面を自動で挿入します。",
        ),
        values: OFF_ON,
        default_value: c"disabled",
    },
    OptionSpec {
        key: c"yukines_floppy_boot",
        category_key: c"system",
        desc: text(c"Floppy Boot Firmware (Restart)", c"软盘启动固件（需重启）", c"フロッピー起動用ファームウェア（再起動）"),
        info: text(
            c"For IMG, IMA and DSK files, Auto looks for SB2000.BIN first, then YUXING.BIN in the system directory.",
            c"直接打开 IMG、IMA 或 DSK 时，自动模式依次查找系统目录中的 SB2000.BIN 和 YUXING.BIN。",
            c"IMG・IMA・DSK を開く場合、自動ではシステムディレクトリの SB2000.BIN、YUXING.BIN の順に探します。",
        ),
        values: &[
            val(c"auto", c"Auto", c"自动", c"自動"),
            val(c"sb2000", c"Subor SB-2000", c"小霸王 SB-2000", c"Subor SB-2000"),
            val(c"yuxing", c"Yuxing", c"裕兴", c"裕興"),
        ],
        default_value: c"auto",
    },
    OptionSpec {
        key: c"yukines_floppy_write_protect",
        category_key: c"system",
        desc: text(c"Floppy Write Protect", c"软盘写保护", c"フロッピー書き込み禁止"),
        info: text(
            c"Auto protects SB-2000 disks and allows Yuxing writes. Save states keep changes. The original file is never overwritten.",
            c"自动模式下小霸王 SB-2000 开启写保护，裕兴允许写入。即时存档保留修改，原始镜像文件保持不变。",
            c"自動では SB-2000 のみ書き込み禁止です。変更はステートに保存され、元のイメージは上書きされません。",
        ),
        values: &[
            val(c"auto", c"Auto", c"自动", c"自動"),
            val(c"enabled", c"Enabled", c"开启", c"有効"),
            val(c"disabled", c"Disabled", c"关闭", c"無効"),
        ],
        default_value: c"auto",
    },
    OptionSpec {
        key: c"yukines_initial_ram",
        category_key: c"system",
        desc: text(
            c"Initial RAM State (Restart)",
            c"初始 RAM 状态（需重启）",
            c"初期 RAM 状態（再起動）",
        ),
        info: text(
            c"Byte pattern used to fill internal RAM at power-on. Some games rely on non-zero or random RAM.",
            c"开机时填充主机内部 RAM 的初始模式，少数游戏依赖特定或随机初始值。",
            c"電源投入時の内蔵 RAM 初期値を選択します。一部ソフトはランダム値に依存します。",
        ),
        values: &[
            val(c"00", c"All 0x00", c"全 0x00", c"すべて 0x00"),
            val(c"ff", c"All 0xFF", c"全 0xFF", c"すべて 0xFF"),
            val(c"random", c"Random", c"随机", c"ランダム"),
        ],
        default_value: c"00",
    },
    OptionSpec {
        key: c"yukines_power_up_alignment",
        category_key: c"system",
        desc: text(
            c"Power-Up CPU/PPU Alignment (Restart)",
            c"上电 CPU/PPU 相位对齐（需重启）",
            c"電源投入時の CPU/PPU 位相（再起動）",
        ),
        info: text(
            c"Controls initial CPU/PPU clock alignment on power-on for hardware tests and timing-sensitive games.",
            c"控制上电时 CPU 与 PPU 的时钟相位对齐，用于硬件测试或对上电相位敏感的游戏。",
            c"電源投入時の CPU と PPU の位相を制御します。タイミング依存の検証に使用します。",
        ),
        values: &[
            val(c"default", c"Default", c"默认", c"標準"),
            val(c"random", c"Random", c"随机", c"ランダム"),
        ],
        default_value: c"default",
    },
    // --- Video (19) ---
    OptionSpec {
        key: c"yukines_palette",
        category_key: c"video",
        desc: text(c"Color Palette", c"调色板", c"カラーパレット"),
        info: text(
            c"Select the NES color palette. Custom loads a 192-byte (64-color) or 1536-byte (512-color) 'yukines.pal' from the system directory.",
            c"选择 NES 色彩调色板。选择自定义时将读取 system 目录下的 192 字节（64 色）或 1536 字节（512 色）yukines.pal 文件。",
            c"NES のカラーパレットを選択します。カスタムでは system/yukines.pal（192バイト/64色 または 1536バイト/512色）を読み込みます。",
        ),
        values: PALETTE_VALUES,
        default_value: c"default",
    },
    OptionSpec {
        key: c"yukines_composite_video",
        category_key: c"video",
        desc: text(
            c"Composite Video Simulation",
            c"复合视频信号模拟",
            c"コンポジット映像シミュレーション",
        ),
        info: text(
            c"Simulate real 2C02/2C07 NTSC or PAL composite/S-Video signal encoding at 512x240.",
            c"在 512x240 水平过采样下模拟真实 2C02/2C07 NTSC 或 PAL 复合/S-Video 视频信号。",
            c"512x240 の水平オーバーサンプリングで実機 2C02/2C07 の NTSC/PAL 映像信号を再現します。",
        ),
        values: &[
            val(c"off", c"Off (Clean RGB)", c"关闭（纯净 RGB）", c"オフ (RGB)"),
            val(c"auto", c"Auto (NTSC / PAL)", c"自动（NTSC / PAL）", c"自動 (NTSC / PAL)"),
            val(c"ntsc_composite", c"NTSC Composite", c"NTSC 复合视频", c"NTSC コンポジット"),
            val(c"ntsc_svideo", c"NTSC S-Video", c"NTSC S-Video", c"NTSC S端子"),
            val(c"pal_composite", c"PAL Composite", c"PAL 复合视频", c"PAL コンポジット"),
        ],
        default_value: c"off",
    },
    OptionSpec {
        key: c"yukines_composite_merge_fields",
        category_key: c"video",
        desc: text(
            c"Composite Merge Fields (Reduce Flicker)",
            c"复合视频场合并（减少点爬行闪烁）",
            c"コンポジットフィールド合成（ちらつき軽減）",
        ),
        info: text(
            c"Average adjacent subcarrier phases to reduce NTSC/PAL dot-crawl shimmer while keeping composite color blending.",
            c"平均相邻帧的副载波相位，在保留复合混色的同时减轻点爬行闪烁。",
            c"隣接フィールドの副搬送波位相を平均化し、にじみを保ちつつドットクロールのちらつきを抑えます。",
        ),
        values: OFF_ON,
        default_value: c"disabled",
    },
    OptionSpec {
        key: c"yukines_color_brightness",
        category_key: c"video",
        desc: text(c"Picture Brightness", c"画面亮度", c"画面の明るさ"),
        info: text(
            c"Adjust overall picture brightness (-100% to +100%). Applies to both RGB and composite video.",
            c"调整整体画面亮度（-100% 到 +100%），对 RGB 与复合视频同时生效。",
            c"画面全体の明るさを調整します（-100%〜+100%）。RGB・コンポジット双方に適用されます。",
        ),
        values: PERCENT_SIGNED,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_color_contrast",
        category_key: c"video",
        desc: text(c"Picture Contrast", c"画面对比度", c"画面のコントラスト"),
        info: text(
            c"Adjust picture contrast (-100% to +100%). Applies to both RGB and composite video.",
            c"调整画面对比度（-100% 到 +100%），对 RGB 与复合视频同时生效。",
            c"画面のコントラストを調整します（-100%〜+100%）。RGB・コンポジット双方に適用されます。",
        ),
        values: PERCENT_SIGNED,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_color_hue",
        category_key: c"video",
        desc: text(c"Picture Hue", c"画面色调", c"画面の色相"),
        info: text(
            c"Rotate chroma hue angle (-100% to +100% = -180 to +180 degrees). Applies to both RGB and composite video.",
            c"旋转画面色相角（-100% 到 +100% 对应 -180° 到 +180°），对 RGB 与复合视频同时生效。",
            c"色相角を調整します（-100%〜+100% = -180°〜+180°）。RGB・コンポジット双方に適用されます。",
        ),
        values: PERCENT_SIGNED,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_color_saturation",
        category_key: c"video",
        desc: text(c"Picture Saturation", c"画面饱和度", c"画面の彩度"),
        info: text(
            c"Adjust color saturation (-100% = grayscale, 0% = default, +100% = double). Applies to both RGB and composite video.",
            c"调整画面饱和度（-100% 为黑白，0% 为默认，+100% 为两倍），对 RGB 与复合视频同时生效。",
            c"彩度を調整します（-100% でモノクロ、0% が標準、+100% で2倍）。RGB・コンポジット双方に適用されます。",
        ),
        values: PERCENT_SIGNED,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_color_gamma",
        category_key: c"video",
        desc: text(c"Picture Gamma", c"画面伽马", c"画面のガンマ"),
        info: text(
            c"Adjust non-linear gamma curve (-100% darker to +100% brighter). Applies to both RGB and composite video.",
            c"调整非线性伽马曲线（-100% 更暗到 +100% 更亮），对 RGB 与复合视频同时生效。",
            c"非線形ガンマカーブを調整します（-100% で暗く、+100% で明るく）。RGB・コンポジット双方に適用されます。",
        ),
        values: PERCENT_SIGNED,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_composite_sharpness",
        category_key: c"video",
        desc: text(c"Composite Sharpness", c"复合信号锐度", c"コンポジットシャープネス"),
        info: text(
            c"Adjust horizontal luma edge sharpening/softening during composite or S-Video decoding.",
            c"调整复合视频或 S-Video 解码时的水平亮度边缘锐化与柔和程度。",
            c"コンポジット/S端子デコード時の水平輝度シャープネスを調整します。",
        ),
        values: PERCENT_SIGNED,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_composite_artifacts",
        category_key: c"video",
        desc: text(c"Composite Artifacts", c"复合信号伪影强度", c"コンポジットアーティファクト"),
        info: text(
            c"Scale luma/chroma crosstalk and rainbow artifact strength (-100% clean to +100% emphasized).",
            c"调节亮度/色度串扰与彩虹伪影强度（-100% 最干净，+100% 加强）。",
            c"輝度/色度クロストークやドット妨害の強度を調整します（-100% で抑制、+100% で強調）。",
        ),
        values: PERCENT_SIGNED,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_composite_bleed",
        category_key: c"video",
        desc: text(c"Composite Chroma Bleed", c"复合信号色度渗色", c"コンポジット色にじみ"),
        info: text(
            c"Control horizontal chroma bandwidth and color bleed (-100% crisp chroma to +100% heavy smear).",
            c"控制水平色度带宽与色彩渗色（-100% 更清晰，+100% 更强渗色）。",
            c"水平色度のにじみ量を調整します（-100% でくっきり、+100% で強いにじみ）。",
        ),
        values: PERCENT_SIGNED,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_composite_fringing",
        category_key: c"video",
        desc: text(c"Composite Color Fringing", c"复合信号边缘彩边", c"コンポジット色フリンジ"),
        info: text(
            c"Adjust high-contrast luma-edge color fringing (-100% suppressed to +100% emphasized).",
            c"调整高对比度亮度边缘的彩边强度（-100% 抑制，+100% 加强）。",
            c"高コントラスト境界の色フリンジを調整します（-100% で抑制、+100% で強調）。",
        ),
        values: PERCENT_SIGNED,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_composite_resolution",
        category_key: c"video",
        desc: text(c"Composite Resolution", c"复合信号水平清晰度", c"コンポジット水平解像度"),
        info: text(
            c"Control composite luma filter bandwidth (-100% softer RF/VCR look to +100% sharper).",
            c"控制复合信号亮度滤波带宽（-100% 更柔和，+100% 更清晰）。",
            c"コンポジット輝度フィルタの帯域幅を調整します（-100% でソフト、+100% で高精細）。",
        ),
        values: PERCENT_SIGNED,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_aspect_ratio",
        category_key: c"video",
        desc: text(c"Aspect Ratio", c"画面宽高比", c"アスペクト比"),
        info: text(
            c"Choose display aspect ratio: 4:3 CRT TV, authentic 8:7 pixel aspect ratio (PAR), or 1:1 square pixels.",
            c"选择输出比例：4:3 电视比例、硬件 8:7 像素宽高比（PAR）或 1:1 正方形像素。",
            c"画面比率を選択します：4:3 TV、実機 8:7 ピクセル比 (PAR)、または 1:1 正方ピクセル。",
        ),
        values: &[
            val(c"4:3", c"4:3 TV", c"4:3 电视比例", c"4:3 TV"),
            val(c"8:7", c"8:7 PAR", c"8:7 像素比例 (PAR)", c"8:7 PAR"),
            val(c"auto", c"1:1 Square Pixels", c"1:1 正方形像素", c"1:1 正方ピクセル"),
        ],
        default_value: c"4:3",
    },
    OptionSpec {
        key: c"yukines_unlimited_sprites",
        category_key: c"video",
        desc: text(
            c"Remove Sprite Limit",
            c"解除精灵数量上限",
            c"スプライト制限解除",
        ),
        info: text(
            c"Off keeps eight sprites per line. Adaptive reduces flicker while preserving likely masks. Unlimited draws all sprites.",
            c"关闭时每行最多显示 8 个精灵。自适应模式减轻闪烁，并保留疑似遮罩行的限制。无限制模式显示全部精灵。",
            c"オフは1行8個まで表示します。自動調整はマスクと推定した行の制限を保ち、ちらつきを軽減します。無制限ではすべて表示します。",
        ),
        values: &[
            val(c"disabled", c"Off", c"关闭", c"オフ"),
            val(c"adaptive", c"Adaptive", c"自适应", c"自動調整"),
            val(c"enabled", c"Unlimited", c"无限制", c"無制限"),
        ],
        default_value: c"disabled",
    },
    OptionSpec {
        key: c"yukines_overscan_top",
        category_key: c"video",
        desc: text(
            c"Crop Top Overscan",
            c"顶部过扫描裁剪",
            c"上端オーバースキャン",
        ),
        info: text(
            c"Number of pixels to crop from the top edge of the image (scaled automatically in VT369 hi-res mode).",
            c"从画面顶部裁剪的像素行数（在 VT369 高清模式下会自动按比例缩放）。",
            c"画面上端からトリミングするピクセル数です（VT369 高解像度時は自動倍率適用）。",
        ),
        values: OVERSCAN_PX,
        default_value: c"8",
    },
    OptionSpec {
        key: c"yukines_overscan_bottom",
        category_key: c"video",
        desc: text(
            c"Crop Bottom Overscan",
            c"底部过扫描裁剪",
            c"下端オーバースキャン",
        ),
        info: text(
            c"Number of pixels to crop from the bottom edge of the image.",
            c"从画面底部裁剪的像素行数。",
            c"画面下端からトリミングするピクセル数です。",
        ),
        values: OVERSCAN_PX,
        default_value: c"8",
    },
    OptionSpec {
        key: c"yukines_overscan_left",
        category_key: c"video",
        desc: text(
            c"Crop Left Overscan",
            c"左侧过扫描裁剪",
            c"左端オーバースキャン",
        ),
        info: text(
            c"Number of pixels to crop from the left edge (8 px hides horizontal scrolling artifacts in many games).",
            c"从画面左侧裁剪的像素列数（设为 8 像素可隐藏常见卷轴花边）。",
            c"画面左端からトリミングするピクセル数です（8 px で横スクロール端の乱れを隠せます）。",
        ),
        values: OVERSCAN_PX,
        default_value: c"0",
    },
    OptionSpec {
        key: c"yukines_overscan_right",
        category_key: c"video",
        desc: text(
            c"Crop Right Overscan",
            c"右侧过扫描裁剪",
            c"右端オーバースキャン",
        ),
        info: text(
            c"Number of pixels to crop from the right edge of the image.",
            c"从画面右侧裁剪的像素列数。",
            c"画面右端からトリミングするピクセル数です。",
        ),
        values: OVERSCAN_PX,
        default_value: c"0",
    },
    // --- Audio (10) ---
    OptionSpec {
        key: c"yukines_audio_profile",
        category_key: c"audio",
        desc: text(c"Console Profile", c"主机音色", c"本体の音色"),
        info: text(
            c"Match the console's output filter and expansion audio balance.",
            c"模拟主机输出滤波和扩展音源的混音比例。",
            c"本体の出力フィルターと拡張音源の音量バランスを再現します。",
        ),
        values: &[
            val(c"default", c"Default", c"默认", c"既定"),
            val(c"rf", c"Famicom (RF)", c"红白机（RF）", c"ファミコン (RF)"),
            val(c"rp2a03g", c"FC (RP2A03G)", c"红白机（RP2A03G）", c"ファミコン (RP2A03G)"),
            val(c"av", c"AV Famicom", c"AV 红白机", c"AV ファミコン"),
            val(c"twin", c"Twin Famicom", c"双子星红白机", c"ツインファミコン"),
        ],
        default_value: c"default",
    },
    OptionSpec {
        key: c"yukines_reduce_dmc_popping",
        category_key: c"audio",
        desc: text(c"Reduce DMC Popping", c"减轻 DMC 爆音", c"DMC のポップ音を軽減"),
        info: text(
            c"Reduce clicks from abrupt DMC output level changes.",
            c"降低 DMC 输出电平突变产生的爆音。",
            c"DMC の出力レベルが急変したときのノイズを抑えます。",
        ),
        values: OFF_ON,
        default_value: c"disabled",
    },
    OptionSpec {
        key: c"yukines_silence_triangle_high_freq",
        category_key: c"audio",
        desc: text(c"Suppress High Triangle Frequencies", c"抑制三角波高频", c"三角波の高周波を抑制"),
        info: text(
            c"Suppress aliasing when software silences the triangle by setting a very short period.",
            c"减少游戏用极短周期关闭三角波时产生的混叠声。",
            c"極端に短い周期で三角波を消音する際の折り返しノイズを抑えます。",
        ),
        values: ON_OFF,
        default_value: c"enabled",
    },
    OptionSpec {
        key: c"yukines_clean_n163",
        category_key: c"audio",
        desc: text(c"Clean Namco 163 Mixing", c"净化 N163 混音", c"N163 のミックスを改善"),
        info: text(
            c"Mix Namco 163 voices together to suppress multiplexing noise.",
            c"同时混合 N163 各声道，抑制分时复用产生的噪声。",
            c"N163 の各チャンネルを同時にミックスして時分割ノイズを低減します。",
        ),
        values: ON_OFF,
        default_value: c"enabled",
    },
    OptionSpec {
        key: c"yukines_nsf_duration",
        category_key: c"audio",
        desc: text(c"NSF Track Length", c"NSF 默认时长", c"NSF の再生時間"),
        info: text(
            c"Default length for tracks with no timing metadata. Set to 0 to play indefinitely.",
            c"未标注时长的曲目在此时长后淡出。设为 0 取消时长限制。",
            c"長さの指定がない曲の再生時間です。0 で時間制限を解除します。",
        ),
        values: &[
            val(c"0", c"0 s", c"0 秒", c"0 秒"),
            val(c"60", c"60 s", c"60 秒", c"60 秒"),
            val(c"90", c"90 s", c"90 秒", c"90 秒"),
            val(c"120", c"120 s", c"120 秒", c"120 秒"),
            val(c"150", c"150 s", c"150 秒", c"150 秒"),
            val(c"180", c"180 s", c"180 秒", c"180 秒"),
            val(c"240", c"240 s", c"240 秒", c"240 秒"),
            val(c"300", c"300 s", c"300 秒", c"300 秒"),
            val(c"600", c"600 s", c"600 秒", c"600 秒"),
        ],
        default_value: c"180",
    },
    OptionSpec {
        key: c"yukines_nsf_fade",
        category_key: c"audio",
        desc: text(c"NSF Fade-Out", c"NSF 默认淡出", c"NSF のフェードアウト"),
        info: text(
            c"Fade after the track ends unless the file specifies a fade time. Use 0 for immediate advance.",
            c"在未指定淡出时长时生效，0 表示直接切歌。",
            c"曲ごとの指定がない場合のフェード時間です。0 ですぐに次の曲へ進みます。",
        ),
        values: NSF_TRANSITION,
        default_value: c"5",
    },
    OptionSpec {
        key: c"yukines_nsf_silence",
        category_key: c"audio",
        desc: text(c"NSF Silence Timeout", c"NSF 静音切歌", c"NSF の無音スキップ"),
        info: text(
            c"Advance untimed tracks after sustained silence. Use 0 to disable silence detection.",
            c"未标注时长的曲目持续静音后自动切歌。设为 0 关闭静音检测。",
            c"長さの指定がない曲で無音が続くと次の曲へ進みます。0 で無効にします。",
        ),
        values: NSF_TRANSITION,
        default_value: c"5",
    },
    OptionSpec {
        key: c"yukines_audio_stereo",
        category_key: c"audio",
        desc: text(c"Stereo Audio", c"立体声输出", c"ステレオ音声"),
        info: text(
            c"Enable pseudo-stereo channel panning and optional right-channel delay.",
            c"启用伪立体声声道声像分离及可选右声道延迟效果。",
            c"チャンネルパンニングと右チャンネル遅延による擬似ステレオ出力を有効にします。",
        ),
        values: &[
            val(c"disabled", c"Mono", c"单声道", c"モノラル"),
            val(c"enabled", c"Pseudo-Stereo", c"伪立体声", c"擬似ステレオ"),
        ],
        default_value: c"disabled",
    },
    OptionSpec {
        key: c"yukines_stereo_delay_ms",
        category_key: c"audio",
        desc: text(c"Stereo Delay", c"立体声延迟", c"ステレオ遅延"),
        info: text(
            c"Right-channel delay in milliseconds when Stereo Audio is enabled.",
            c"启用立体声输出时施加在右声道的延迟时间（毫秒）。",
            c"ステレオ音声有効時に右チャンネルへ加える遅延時間（ミリ秒）です。",
        ),
        values: &[
            val(c"0", c"0 ms (Off)", c"0 ms（关闭）", c"0 ms（なし）"),
            val(c"5", c"5 ms", c"5 ms", c"5 ms"),
            val(c"10", c"10 ms", c"10 ms", c"10 ms"),
            val(c"15", c"15 ms", c"15 ms", c"15 ms"),
            val(c"20", c"20 ms", c"20 ms", c"20 ms"),
            val(c"30", c"30 ms", c"30 ms", c"30 ms"),
        ],
        default_value: c"15",
    },
    OptionSpec {
        key: c"yukines_expansion_audio",
        category_key: c"audio",
        desc: text(c"Expansion Audio", c"扩展音源", c"拡張音源"),
        info: text(
            c"Enable cartridge expansion sound chips (FDS, MMC5, VRC6, VRC7, Namco 163, Sunsoft 5B, EPSM).",
            c"启用卡带扩展音频芯片（FDS、MMC5、VRC6、VRC7、Namco 163、Sunsoft 5B、EPSM 等）。",
            c"カートリッジの拡張音源（FDS、MMC5、VRC6、VRC7、N163、5B、EPSM）を有効にします。",
        ),
        values: ON_OFF,
        default_value: c"enabled",
    },
    OptionSpec {
        key: c"yukines_epsm_volume",
        category_key: c"audio",
        desc: text(
            c"EPSM (YMF288) Volume",
            c"EPSM (YMF288) 音量",
            c"EPSM (YMF288) 音量",
        ),
        info: text(
            c"Relative output gain for the EPSM YMF288 FM/SSG/ADPCM expansion sound module.",
            c"调节 EPSM (YMF288) 扩展音源模块的相对输出音量（100% 为参考电平）。",
            c"EPSM (YMF288) 拡張音源モジュールの出力音量を調整します（100% が基準）。",
        ),
        values: &[
            val(c"0", c"Muted (0%)", c"静音 (0%)", c"ミュート (0%)"),
            val(c"50", c"50%", c"50%", c"50%"),
            val(c"75", c"75%", c"75%", c"75%"),
            val(c"100", c"100% (Reference)", c"100%（基准）", c"100%（基準）"),
            val(c"125", c"125%", c"125%", c"125%"),
            val(c"150", c"150%", c"150%", c"150%"),
        ],
        default_value: c"100",
    },
    OptionSpec {
        key: c"yukines_swap_duty_cycles",
        category_key: c"audio",
        desc: text(
            c"Swap Square Duty Cycles",
            c"交换方波占空比",
            c"矩形波デューティ比入替",
        ),
        info: text(
            c"Swap 25% and 50% square-wave duty cycles to mimic early Famiclone / Dendy APU chips.",
            c"交换方波 25% 与 50% 占空比，模拟早期组装机/Dendy 的音色特征。",
            c"矩形波の 25% と 50% デューティ比を入れ替え、初期互換機/Dendy の音色を再現します。",
        ),
        values: OFF_ON,
        default_value: c"disabled",
    },
    OptionSpec {
        key: c"yukines_reverse_dmc_bits",
        category_key: c"audio",
        desc: text(
            c"Reverse DMC Sample Bits",
            c"反转 DPCM 采样位序",
            c"DMC ビット順反転",
        ),
        info: text(
            c"Reverse the bit playback order of DPCM audio samples (hardware quirk / novelty effect).",
            c"反转 DPCM 采样字节的播放位序（部分克隆机怪癖/趣味效果）。",
            c"DPCM サンプルの再生ビット順を反転します（互換機特性・特殊効果）。",
        ),
        values: OFF_ON,
        default_value: c"disabled",
    },
    // --- Input (4) ---
    OptionSpec {
        key: c"yukines_controller_mode",
        category_key: c"input",
        desc: text(
            c"Controller / Multitap Mode",
            c"控制器与多人模式",
            c"コントローラー・マルチタップ",
        ),
        info: text(
            c"Select controller wiring. Auto uses NES for 1-2P and Four Score for 3-4P. When Expansion Port Device is Auto, ROM headers declaring a Famicom 4P adapter take precedence (set Expansion Port Device to None to override). Famicom 4P requires Expansion Port Device set to Auto.",
            c"选择手柄总线模式。自动时双人用 NES、接 3/4P 用 Four Score；若扩展口为自动且 ROM 头声明 FC 四人适配器则以 ROM 头优先（如需强制覆盖请将扩展口设为无）。FC 四人适配器需扩展口为自动。",
            c"コントローラー接続方式を選択します。自動では 1-2P は NES、3-4P 時はフォー・スコア。拡張ポート「自動」時は ROM ヘッダの FC 4P 指定が優先されます（上書きするには拡張ポートを「なし」に設定）。FC 4P には拡張ポート「自動」が必要です。",
        ),
        values: &[
            val(c"auto", c"Auto", c"自动", c"自動"),
            val(c"nes", c"NES Standard", c"美版 NES 标准", c"NES 標準"),
            val(c"famicom", c"Famicom", c"日版 Famicom", c"ファミコン"),
            val(
                c"fourscore",
                c"NES Four Score (4P)",
                c"NES Four Score 四人分线器",
                c"NES フォー・スコア (4P)",
            ),
            val(
                c"famicom_4p",
                c"Famicom 4-Player Adapter",
                c"FC 四人扩展适配器",
                c"ファミコン 4人用アダプタ",
            ),
        ],
        default_value: c"auto",
    },
    OptionSpec {
        key: c"yukines_expansion_device",
        category_key: c"input",
        desc: text(
            c"Expansion Port Device",
            c"扩展口外设",
            c"拡張ポート周辺機器",
        ),
        info: text(
            c"Override the Famicom 15-pin expansion port device. Auto detects from the NES 2.0 header and database. For City Patrolman, set a controller port to Zapper (Lightgun) for aim, trigger, and reload.",
            c"手动指定 FC 15 针扩展口外设。自动时依据 NES 2.0 头与数据库挂载。使用 City Patrolman 光枪时，请将控制器端口设为 Zapper (Lightgun) 以支持瞄准、扳机与换弹。",
            c"ファミコン拡張ポートの周辺機器を指定します。自動では NES 2.0 ヘッダと DB から判別します。シティパトロールマン使用時はポートを Zapper (Lightgun) に設定してください（照準・トリガー・リロード対応）。",
        ),
        values: &[
            val(
                c"auto",
                c"Auto (Header / DB)",
                c"自动（按 ROM 头/数据库）",
                c"自動（ヘッダ / DB）",
            ),
            val(c"none", c"None", c"无", c"なし"),
            val(
                c"konami_hyper_shot",
                c"Konami Hyper Shot",
                c"Konami Hyper Shot",
                c"コナミ ハイパーショット",
            ),
            val(
                c"city_patrolman",
                c"City Patrolman Lightgun",
                c"City Patrolman 光枪",
                c"シティパトロールマン 光線銃",
            ),
            val(c"um6578_keyboard", c"UM6578 Keyboard + Serial Mouse", c"UM6578 键盘与串口鼠标", c"UM6578 キーボードとシリアルマウス"),
            val(c"um6578_mouse", c"UM6578 PS/2 Mouse", c"UM6578 PS/2 鼠标", c"UM6578 PS/2 マウス"),
            val(c"yuxing_keyboard", c"Yuxing Keyboard", c"裕兴键盘", c"裕興キーボード"),
        ],
        default_value: c"auto",
    },
    OptionSpec {
        key: c"yukines_turbo_period",
        category_key: c"input",
        desc: text(c"Turbo Fire Speed", c"连发速度", c"連射速度"),
        info: text(
            c"Toggle interval in frames for the X (Turbo A) and Y (Turbo B) buttons.",
            c"X（连发 A）与 Y（连发 B）按键的帧切换周期。",
            c"X（連射 A）および Y（連射 B）ボタンの連射間隔（フレーム）を設定します。",
        ),
        values: &[
            val(c"2", c"Very Fast (15 Hz)", c"极快 (15 Hz)", c"最速 (15 Hz)"),
            val(c"3", c"Fast (10 Hz)", c"较快 (10 Hz)", c"速い (10 Hz)"),
            val(c"4", c"Normal (7.5 Hz)", c"标准 (7.5 Hz)", c"標準 (7.5 Hz)"),
            val(c"6", c"Slow (5 Hz)", c"较慢 (5 Hz)", c"遅い (5 Hz)"),
            val(c"8", c"Very Slow (3.75 Hz)", c"很慢 (3.75 Hz)", c"最も遅い (3.75 Hz)"),
        ],
        default_value: c"4",
    },
    OptionSpec {
        key: c"yukines_allow_opposite_directions",
        category_key: c"input",
        desc: text(
            c"Allow Opposing Directions",
            c"允许同时按相反方向",
            c"同時反対方向入力を許可",
        ),
        info: text(
            c"Allow pressing Left+Right or Up+Down simultaneously. Keep disabled to prevent glitches in most games.",
            c"允许同时输入左+右或上+下。常规游玩建议保持关闭，防止游戏判定异常。",
            c"左右や上下の同時入力を許可します。通常は無効のままにしてください。",
        ),
        values: OFF_ON,
        default_value: c"disabled",
    },
    // --- VT / OneBus (3) ---
    OptionSpec {
        key: c"yukines_vt03_palette_style",
        category_key: c"vt",
        desc: text(
            c"VT03/VT09 Palette Curve",
            c"VT03/VT09 调色板曲线",
            c"VT03/VT09 パレット曲線",
        ),
        info: text(
            c"Select the Y/C color decoding curve used by VT03 and VT09 enhanced-color consoles.",
            c"选择 VT03 / VT09 增强色彩主机的 Y/C 色彩解码曲线。",
            c"VT03 / VT09 拡張カラー本体で使用する Y/C 色変換カーブを選択します。",
        ),
        values: &[
            val(c"ntsc", c"NTSC (Original)", c"NTSC（原始）", c"NTSC（標準）"),
            val(c"hardware", c"Hardware Capture", c"实机采集曲线", c"実機キャプチャ"),
            val(c"emuvt", c"EmuVT Mixed", c"EmuVT 混合曲线", c"EmuVT 混合"),
        ],
        default_value: c"ntsc",
    },
    OptionSpec {
        key: c"yukines_vt32_remove_blueish_cast",
        category_key: c"vt",
        desc: text(
            c"VT32 Color Cast Correction",
            c"VT32 偏蓝色彩修正",
            c"VT32 青み補正",
        ),
        info: text(
            c"Compensate for the red-channel attenuation on VT32 RGB444 hardware to remove the blueish tint.",
            c"补偿 VT32 RGB444 硬件的红色通道衰减，消除画面偏蓝现象。",
            c"VT32 RGB444 実機の赤チャンネル減衰を補正し、青みがかった色味を改善します。",
        ),
        values: &[
            val(
                c"enabled",
                c"Enabled (Remove Blueish Cast)",
                c"开启（消除偏蓝）",
                c"有効（青み補正）",
            ),
            val(
                c"disabled",
                c"Disabled (Raw RGB444)",
                c"关闭（原始 RGB444）",
                c"無効（生 RGB444）",
            ),
        ],
        default_value: c"enabled",
    },
    OptionSpec {
        key: c"yukines_vt369_sound_mode",
        category_key: c"vt",
        desc: text(
            c"VT369 Sound Engine",
            c"VT369 音频引擎",
            c"VT369 サウンドエンジン",
        ),
        info: text(
            c"Choose LLE to execute the VT369 sound CPU firmware directly, or HLE for high-level shared-RAM emulation.",
            c"选择 LLE 直接执行 VT369 音频协处理器固件，或选择 HLE 使用高层共享内存协议模拟。",
            c"LLE は VT369 音声 CPU ファームウェアを実行し、HLE は共有 RAM 経由で高レベル再現します。",
        ),
        values: &[
            val(
                c"lle",
                c"LLE (Sound CPU Firmware)",
                c"LLE（音频协处理器底层模拟）",
                c"LLE（音声 CPU 実行）",
            ),
            val(
                c"hle",
                c"HLE (Shared RAM Protocol)",
                c"HLE（高层共享内存模拟）",
                c"HLE（高レベル再現）",
            ),
        ],
        default_value: c"lle",
    },
];
