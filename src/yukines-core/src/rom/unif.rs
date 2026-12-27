//! UNIF (Universal NES Interceptor Format) loader.
//!
//! UNIF is an independent container: boards are identified by NAME and each
//! board is its own hardware description. This loader matches the board name
//! after trimming and stripping common license prefixes (`NES-`, `UNL-`,
//! `HVC-`, `BTL-`, `BMC-`), case-insensitively.
//!
//! Supported board table:
//!
//! * **238 boards** resolve to an iNES/NES 2.0 mapper number (plus the
//!   YukiNES aliases `MMC3`, `AMROM`, `AOROM`), with board metadata flags
//!   (`16KCHRR`/`32KCHRR`/`128KCHRR`/`256KCHRR` CHR-RAM sizing and `FORCE4`
//!   four-screen mirroring).
//! * **9 boards** have no iNES equivalent (`NO_INES`) and dispatch to a
//!   dedicated implementation in [`crate::mappers::unif`] through
//!   [`CartData::unif_board`].
//!
//! Chunk format: 32-byte file header followed by chunks of `id[4] + len[u32]`.
//! Each PRG/CHR chunk is one chip (any size) and chips are concatenated
//! **in file order**.

use crate::error::{EmuError, EmuResult};
use crate::ppu::Mirroring;
use crate::rom::cartridge::CartData;

pub use crate::mappers::unif::UnifCustomBoard;

/// How a UNIF board name maps onto the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoardKind {
    /// Board runs an existing iNES/NES 2.0 mapper: `(mapper, submapper)`.
    Mapped(u16, u8),
    /// Board has no iNES equivalent and owns a dedicated implementation.
    Custom(UnifCustomBoard),
}

/// One row of the `unif.c` `bmap[]` table plus the metadata it needs.
#[derive(Clone, Copy, Debug)]
pub struct BoardEntry {
    /// Board name as stored in `MAPR` (license prefixes already stripped).
    pub name: &'static str,
    pub kind: BoardKind,
    /// `BMCFLAG_*KCHRR` CHR-RAM size in KiB when the image has no CHR chunks
    /// .
    pub chr_ram_kb: u16,
    /// `BMCFLAG_FORCE4`: four independent nametables.
    pub four_screen: bool,
    /// WRAM size in KiB for the `fk23c.c` family (0 = not applicable).
    pub prg_ram_kb: u16,
}

/// A resolved UNIF board: mapper routing plus board metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnifBoard {
    pub kind: BoardKind,
    pub chr_ram_kb: u16,
    pub four_screen: bool,
    pub prg_ram_kb: u16,
}

impl UnifBoard {
    /// iNES mapper number for this board (`0` for the UNIF-only boards, whose
    /// hardware has no iNES equivalent).
    pub fn mapper_number(&self) -> u16 {
        match self.kind {
            BoardKind::Mapped(mapper, _) => mapper,
            BoardKind::Custom(_) => 0,
        }
    }

    /// Submapper carrying the board's PCB variant.
    pub fn submapper(&self) -> u8 {
        match self.kind {
            BoardKind::Mapped(_, submapper) => submapper,
            BoardKind::Custom(_) => 0,
        }
    }

    /// Dedicated implementation for the `NO_INES` boards.
    pub fn custom(&self) -> Option<UnifCustomBoard> {
        match self.kind {
            BoardKind::Custom(board) => Some(board),
            BoardKind::Mapped(_, _) => None,
        }
    }
}

/// A parsed UNIF image, ready to be turned into a cartridge.
#[derive(Clone, Debug)]
pub struct UnifImage {
    /// Board name as stored in the `MAPR` chunk (trailing NULs/spaces trimmed).
    pub board_name: String,
    /// Resolved board family.
    pub board: UnifBoard,
    /// Board-level battery flag (`BATR` chunk or board trait).
    pub battery: bool,
    pub prg: Vec<u8>,
    pub chr: Vec<u8>,
    pub mirroring: Mirroring,
    /// `TVCI`: 0 NTSC, 1 PAL.
    pub tv_system: u8,
    pub path: String,
}

/// True when the image starts with a UNIF header.
pub fn is_unif(data: &[u8]) -> bool {
    data.len() >= 32 && &data[0..4] == b"UNIF"
}

/// Parses a UNIF image, resolving the board name to a supported family.
pub fn parse(data: &[u8], path: &str) -> EmuResult<UnifImage> {
    if !is_unif(data) {
        return Err(EmuError::invalid_rom("Not a UNIF image."));
    }

    const PAD: [char; 2] = ['\0', ' '];
    let mut board_raw = String::new();
    let mut prg_chips: Vec<Vec<u8>> = Vec::new();
    let mut chr_chips: Vec<Vec<u8>> = Vec::new();
    let mut mirroring_byte = 0u8;
    let mut tv_system = 0u8;
    let mut battery = false;

    let mut pos = 32usize;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let len =
            u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]) as usize;
        pos += 8;
        if len > data.len() - pos {
            break;
        }
        let payload = &data[pos..pos + len];

        if starts_with_ignore_case(id, b"PRG") {
            prg_chips.push(payload.to_vec());
        } else if starts_with_ignore_case(id, b"CHR") {
            chr_chips.push(payload.to_vec());
        } else if match_id(id, b"MAPR") && board_raw.is_empty() {
            board_raw = String::from_utf8_lossy(payload).to_string();
        } else if match_id(id, b"MIRR") && len >= 1 {
            mirroring_byte = payload[0];
        } else if match_id(id, b"TVCI") && len >= 1 {
            tv_system = payload[0];
        } else if match_id(id, b"BATR") {
            // reads one byte (`EnableBattery`); a zero-length chunk
            // keeps the legacy "BATR present means battery" behaviour.
            battery = if len == 0 { true } else { payload[0] > 0 };
        }
        pos += len;
    }

    if prg_chips.is_empty() {
        return Err(EmuError::invalid_rom("UNIF: no PRG chips."));
    }

    // Resolve BEFORE building: unknown boards fail loudly here.
    let prg_len = prg_chips.iter().map(Vec::len).sum();
    let board = resolve_board(&board_raw, prg_len)?;

    let mut prg = Vec::with_capacity(prg_len);
    for chip in &prg_chips {
        prg.extend_from_slice(chip);
    }
    let chr = if chr_chips.is_empty() {
        Vec::new()
    } else {
        let mut chr = Vec::with_capacity(chr_chips.iter().map(Vec::len).sum());
        for chip in &chr_chips {
            chr.extend_from_slice(chip);
        }
        chr
    };

    // `MIRR`: 0 H, 1 V, 2 one-screen `$2000`, 3 one-screen `$2400`,
    // 4 four-screen, 5 controlled by mapper hardware (falls back to
    // horizontal). `BMCFLAG_FORCE4` overrides every value.
    let mirroring = if board.four_screen {
        Mirroring::FourScreen
    } else {
        match mirroring_byte {
            1 => Mirroring::Vertical,
            2 => Mirroring::SingleLow,
            3 => Mirroring::SingleHigh,
            4 => Mirroring::FourScreen,
            _ => Mirroring::Horizontal,
        }
    };

    Ok(UnifImage {
        board_name: board_raw.trim_matches(PAD).to_string(),
        board,
        battery,
        prg,
        chr,
        mirroring,
        tv_system,
        path: path.to_string(),
    })
}

impl UnifImage {
    /// Builds the owned cartridge data (mapper instantiation happens in the registry).
    pub fn into_cart_data(self) -> CartData {
        let chr_ram = self.chr.is_empty();
        let chr_ram_size = if chr_ram {
            let kb = if self.board.chr_ram_kb == 0 {
                8
            } else {
                self.board.chr_ram_kb
            };
            usize::from(kb) * 1024
        } else {
            0
        };
        let chr = if chr_ram {
            vec![0u8; chr_ram_size]
        } else {
            self.chr
        };
        let chr_len = chr.len();
        let crc = crate::rom::patcher::crc32(&[&self.prg, if chr_ram { &[][..] } else { &chr[..] }]);
        let mirroring = power_on_mirroring(&self.board, self.mirroring);
        let mut cart = CartData {
            prg: self.prg,
            chr,
            chr_is_ram: chr_ram,
            chr_rom_size: if chr_ram { 0 } else { chr_len },
            chr_ram_size,
            prg_ram_size: usize::from(self.board.prg_ram_kb) * 1024,
            battery: self.battery,
            trainer: false,
            tv_system: self.tv_system,
            mirroring,
            mapper_number: self.board.mapper_number(),
            submapper: self.board.submapper(),
            from_unif: true,
            unif_board: self.board.custom(),
            rom_crc32: crc,
            rom_path: self.path,
            ..CartData::default()
        };
        if cart.mapper_number == 1 && self.board.prg_ram_kb == 16 {
            cart.resize_wram_from_header(cart.prg_ram_size);
            // Only the second of SOROM's two 8 KiB chips has a battery connection.
            if self.battery {
                cart.prg_ram_save_size = 8192;
                cart.prg_ram_size -= cart.prg_ram_save_size;
            }
        }
        cart
    }
}

/// Mirroring the board installs on power-up.
///
/// applies `MooMirroring` from the `MIRR` chunk first and then runs the
/// board's power handler, which overwrites the soft H/V modes:
///
/// * `GenMMC3Power` (`mmc3.c`) calls `setmirror(1)` (vertical),
/// * `GenMMC1Power` → `MMC1CMReset` calls `setmirror(MI_0)` (one-screen low).
///
/// Single-screen (`MIRR` 2/3) and four-screen requests are installed with
/// `mirrorhard = 1`, so the board cannot override them.
fn power_on_mirroring(board: &UnifBoard, mirroring: Mirroring) -> Mirroring {
    if board.four_screen || matches!(mirroring, Mirroring::SingleLow | Mirroring::SingleHigh | Mirroring::FourScreen)
    {
        return mirroring;
    }
    match board.mapper_number() {
        // `GenMMC3Power`-based boards.
        4 | 12 | 37 | 44 | 45 | 47 | 49 | 52 | 74 | 76 | 114 | 115 | 118 | 119 | 165 | 192 | 194
        | 196 | 197 | 198 | 205 | 215 | 245 | 249 | 250 | 254 | 287 => Mirroring::Vertical,
        // `GenMMC1Power`-based boards.
        1 => Mirroring::SingleLow,
        _ => mirroring,
    }
}

fn starts_with_ignore_case(id: &[u8], prefix: &[u8]) -> bool {
    id.len() >= prefix.len() && id[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn match_id(id: &[u8], name: &[u8]) -> bool {
    id.len() >= name.len() && id[..name.len()].eq_ignore_ascii_case(name)
}

/// Resolves a raw board name to a supported board, stripping license prefixes.
fn resolve_board(raw_name: &str, prg_len: usize) -> EmuResult<UnifBoard> {
    const PAD: [char; 2] = ['\0', ' '];
    let mut name = raw_name.trim_matches(PAD).to_ascii_uppercase();
    for prefix in ["NES-", "UNL-", "HVC-", "BTL-", "BMC-"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest.to_string();
            break;
        }
    }

    if let Some(entry) = BOARDS.iter().find(|entry| entry.name == name) {
        return Ok(UnifBoard {
            kind: match entry.name {
                "SMB2J" if prg_len >= 80 * 1024 => BoardKind::Mapped(311, 0),
                _ => entry.kind,
            },
            chr_ram_kb: entry.chr_ram_kb,
            four_screen: entry.four_screen,
            prg_ram_kb: entry.prg_ram_kb,
        });
    }

    Err(EmuError::unsupported_board(format!(
        "UNIF board \"{raw_name}\" is not supported. Many UNIF boards use hardware \
         without an iNES mapper equivalent."
    )))
}

/// Every board of `unif.c`'s `bmap[]` plus the YukiNES aliases.
pub const BOARDS: &[BoardEntry] = &[
    BoardEntry { name: "10-24-C-A1", kind: BoardKind::Mapped(327, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "11160", kind: BoardKind::Mapped(299, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "12-IN-1", kind: BoardKind::Mapped(331, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "13IN1JY110", kind: BoardKind::Mapped(295, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "150IN1A", kind: BoardKind::Mapped(235, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "158B", kind: BoardKind::Mapped(258, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "190IN1", kind: BoardKind::Mapped(300, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "212-HONG-KONG", kind: BoardKind::Mapped(235, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "22026", kind: BoardKind::Mapped(271, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "22211", kind: BoardKind::Mapped(132, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "3D-BLOCK", kind: BoardKind::Mapped(355, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "411120-C", kind: BoardKind::Mapped(287, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "42IN1RESETSWITCH", kind: BoardKind::Mapped(233, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "43272", kind: BoardKind::Mapped(242, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "603-5052", kind: BoardKind::Mapped(238, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "60311C", kind: BoardKind::Mapped(289, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "64IN1NOREPEAT", kind: BoardKind::Mapped(314, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "70IN1", kind: BoardKind::Mapped(236, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "70IN1B", kind: BoardKind::Mapped(236, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "8-IN-1", kind: BoardKind::Mapped(333, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "80013-B", kind: BoardKind::Mapped(274, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "81-01-31-C", kind: BoardKind::Custom(UnifCustomBoard::Bmc810131c), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "810544-C-A1", kind: BoardKind::Mapped(261, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "8157", kind: BoardKind::Mapped(242, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "8203", kind: BoardKind::Mapped(583, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "820310-C", kind: BoardKind::Mapped(321, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "820436-C", kind: BoardKind::Mapped(579, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "820561C", kind: BoardKind::Mapped(377, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "820733C", kind: BoardKind::Mapped(315, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "82112C", kind: BoardKind::Mapped(540, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "8237", kind: BoardKind::Mapped(215, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "8237A", kind: BoardKind::Mapped(215, 1), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "830118C", kind: BoardKind::Mapped(348, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "830134C", kind: BoardKind::Mapped(315, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "830425C-4391T", kind: BoardKind::Mapped(320, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "830561C", kind: BoardKind::Mapped(377, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "830752C", kind: BoardKind::Mapped(396, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "830768C", kind: BoardKind::Mapped(448, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "831128C", kind: BoardKind::Mapped(528, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "891227", kind: BoardKind::Mapped(350, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "900218", kind: BoardKind::Mapped(524, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "971107-00G", kind: BoardKind::Mapped(462, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "A60AS", kind: BoardKind::Mapped(51, 1), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "A65AS", kind: BoardKind::Mapped(285, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "AB-G1L", kind: BoardKind::Mapped(428, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "AC08", kind: BoardKind::Mapped(42, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "ANROM", kind: BoardKind::Mapped(7, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "AX-40G", kind: BoardKind::Mapped(527, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "AX5705", kind: BoardKind::Mapped(530, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "BB", kind: BoardKind::Mapped(108, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "BJ-56", kind: BoardKind::Mapped(526, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "BS-110", kind: BoardKind::Mapped(444, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "BS-400R", kind: BoardKind::Mapped(422, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "BS-4040R", kind: BoardKind::Mapped(422, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "BS-5", kind: BoardKind::Mapped(286, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "BS-N032", kind: BoardKind::Mapped(61, 1), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "CC-21", kind: BoardKind::Mapped(27, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "CHINA_ER_SAN2", kind: BoardKind::Mapped(19, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "CITYFIGHT", kind: BoardKind::Mapped(266, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "CNROM", kind: BoardKind::Mapped(3, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "COOLBOY", kind: BoardKind::Mapped(268, 0), chr_ram_kb: 256, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "COOLGIRL", kind: BoardKind::Mapped(342, 0), chr_ram_kb: 256, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "CPROM", kind: BoardKind::Mapped(13, 0), chr_ram_kb: 16, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "CTC-09", kind: BoardKind::Mapped(335, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "CTC-12IN1", kind: BoardKind::Mapped(337, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "D1038", kind: BoardKind::Mapped(59, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "DANCE", kind: BoardKind::Mapped(256, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "DANCE2000", kind: BoardKind::Mapped(518, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "DG574B", kind: BoardKind::Mapped(445, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "DRAGONFIGHTER", kind: BoardKind::Mapped(292, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "DREAMTECH01", kind: BoardKind::Mapped(521, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "DRIPGAME", kind: BoardKind::Mapped(284, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "DS-07", kind: BoardKind::Mapped(439, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "EDU2000", kind: BoardKind::Mapped(329, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "EH8813A", kind: BoardKind::Mapped(519, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "EKROM", kind: BoardKind::Mapped(5, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "ELROM", kind: BoardKind::Mapped(5, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "ETROM", kind: BoardKind::Mapped(5, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "EWROM", kind: BoardKind::Mapped(5, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "F-15", kind: BoardKind::Mapped(259, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "FARID_SLROM_8-IN-1", kind: BoardKind::Mapped(323, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "FARID_UNROM_8-IN-1", kind: BoardKind::Mapped(324, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    // `fk23c.c`: BMCFK23C_Init -> subType 1/2 heuristic, 8 KiB WRAM.
    BoardEntry { name: "FC-28-5027", kind: BoardKind::Mapped(197, 1), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "FK23C", kind: BoardKind::Mapped(176, 0), chr_ram_kb: 256, four_screen: false, prg_ram_kb: 8 },
    BoardEntry { name: "FK23CA", kind: BoardKind::Mapped(176, 1), chr_ram_kb: 256, four_screen: false, prg_ram_kb: 8 },
    BoardEntry { name: "FS304", kind: BoardKind::Mapped(162, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "G-146", kind: BoardKind::Mapped(349, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "G631", kind: BoardKind::Mapped(226, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "GF-401CD", kind: BoardKind::Mapped(285, 1), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "GHOSTBUSTERS63IN1", kind: BoardKind::Mapped(226, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "GK-192", kind: BoardKind::Mapped(58, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "GKCXIN1", kind: BoardKind::Mapped(288, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "GN-23", kind: BoardKind::Mapped(458, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "GN-26", kind: BoardKind::Mapped(344, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "GOLDEN-16IN1-SPC001", kind: BoardKind::Mapped(396, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "GS-2004", kind: BoardKind::Mapped(283, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "GS-2013", kind: BoardKind::Mapped(283, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "H2288", kind: BoardKind::Mapped(123, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "HKROM", kind: BoardKind::Mapped(4, 1), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "HP2018-A", kind: BoardKind::Mapped(260, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "HP898F", kind: BoardKind::Mapped(319, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "HPXX", kind: BoardKind::Mapped(260, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "JC-016-2", kind: BoardKind::Mapped(205, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "JY4M4", kind: BoardKind::Mapped(537, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "JY88S", kind: BoardKind::Mapped(411, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3006", kind: BoardKind::Mapped(339, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3010", kind: BoardKind::Mapped(438, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3011", kind: BoardKind::Mapped(498, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3011-25", kind: BoardKind::Mapped(498, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3032", kind: BoardKind::Mapped(340, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3033", kind: BoardKind::Mapped(322, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3036", kind: BoardKind::Mapped(340, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3046", kind: BoardKind::Mapped(336, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3057", kind: BoardKind::Mapped(587, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3071", kind: BoardKind::Mapped(438, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    // `411120-c.c`: BMCK3088 has neither jumper nor DIP switch (submapper 1).
    BoardEntry { name: "K-3088", kind: BoardKind::Mapped(287, 1), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K-3102", kind: BoardKind::Mapped(458, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "K86B", kind: BoardKind::Mapped(439, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KG256", kind: BoardKind::Custom(UnifCustomBoard::Kg256), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KN-20", kind: BoardKind::Mapped(577, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KOF97", kind: BoardKind::Mapped(263, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KONAMI-QTAI", kind: BoardKind::Mapped(547, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS106C", kind: BoardKind::Custom(UnifCustomBoard::Ks106c), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7009", kind: BoardKind::Mapped(486, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7012", kind: BoardKind::Mapped(346, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7013B", kind: BoardKind::Mapped(312, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7016", kind: BoardKind::Mapped(306, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7017", kind: BoardKind::Mapped(303, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7021A", kind: BoardKind::Mapped(525, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7030", kind: BoardKind::Mapped(347, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7031", kind: BoardKind::Mapped(305, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7032", kind: BoardKind::Mapped(142, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7037", kind: BoardKind::Mapped(307, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "KS7057", kind: BoardKind::Mapped(302, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "L6IN1", kind: BoardKind::Mapped(345, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "LE05", kind: BoardKind::Custom(UnifCustomBoard::Le05), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "LH09", kind: BoardKind::Mapped(42, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "LH10", kind: BoardKind::Mapped(522, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "LH32", kind: BoardKind::Mapped(125, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "LH51", kind: BoardKind::Mapped(309, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "LH53", kind: BoardKind::Mapped(535, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "M2C52A", kind: BoardKind::Mapped(380, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "MALISB", kind: BoardKind::Mapped(325, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "MARIO1-MALEE2", kind: BoardKind::Mapped(55, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 2 },
    BoardEntry { name: "MHROM", kind: BoardKind::Mapped(66, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "MINDKIDS", kind: BoardKind::Mapped(268, 1), chr_ram_kb: 256, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "N49C-300", kind: BoardKind::Mapped(369, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "N625092", kind: BoardKind::Mapped(221, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "NEWSTAR-GRM070-8IN1", kind: BoardKind::Mapped(333, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "NOVELDIAMOND9999999IN1", kind: BoardKind::Mapped(201, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "NROM", kind: BoardKind::Mapped(0, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "NROM-128", kind: BoardKind::Mapped(0, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "NROM-256", kind: BoardKind::Mapped(0, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "NTBROM", kind: BoardKind::Mapped(68, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "NTD-03", kind: BoardKind::Mapped(290, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "ONEBUS", kind: BoardKind::Mapped(256, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "PEC-586", kind: BoardKind::Custom(UnifCustomBoard::Pec586), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "RESET-TXROM", kind: BoardKind::Mapped(313, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "RESETNROM-XIN1", kind: BoardKind::Custom(UnifCustomBoard::ResetNromXin1), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "RET-CUFROM", kind: BoardKind::Mapped(29, 0), chr_ram_kb: 32, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "RROM", kind: BoardKind::Mapped(0, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "RROM-128", kind: BoardKind::Mapped(0, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "RT-01", kind: BoardKind::Mapped(328, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "S-2009", kind: BoardKind::Mapped(434, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SA-002", kind: BoardKind::Mapped(136, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SA-0036", kind: BoardKind::Mapped(149, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SA-0037", kind: BoardKind::Mapped(148, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SA-009", kind: BoardKind::Mapped(160, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SA-016-1M", kind: BoardKind::Mapped(79, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SA-72007", kind: BoardKind::Mapped(145, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SA-72008", kind: BoardKind::Mapped(133, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SA-9602B", kind: BoardKind::Mapped(513, 0), chr_ram_kb: 32, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SA-NROM", kind: BoardKind::Mapped(143, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SA005-A", kind: BoardKind::Mapped(338, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SACHEN-74LS374N", kind: BoardKind::Mapped(150, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SACHEN-74LS374NA", kind: BoardKind::Mapped(150, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SACHEN-8259A", kind: BoardKind::Mapped(141, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SACHEN-8259B", kind: BoardKind::Mapped(138, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SACHEN-8259C", kind: BoardKind::Mapped(139, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SACHEN-8259D", kind: BoardKind::Mapped(137, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SAROM", kind: BoardKind::Mapped(1, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 8 },
    BoardEntry { name: "SB-5013", kind: BoardKind::Mapped(359, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SBROM", kind: BoardKind::Mapped(1, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SC-127", kind: BoardKind::Mapped(35, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SCROM", kind: BoardKind::Mapped(1, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SEROM", kind: BoardKind::Mapped(1, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SGROM", kind: BoardKind::Mapped(1, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SHERO", kind: BoardKind::Mapped(262, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SKROM", kind: BoardKind::Mapped(1, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 8 },
    BoardEntry { name: "SL12", kind: BoardKind::Mapped(116, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SL1632", kind: BoardKind::Mapped(14, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SL1ROM", kind: BoardKind::Mapped(1, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SLROM", kind: BoardKind::Mapped(1, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SMB2J", kind: BoardKind::Mapped(304, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SNROM", kind: BoardKind::Mapped(1, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 8 },
    BoardEntry { name: "SOROM", kind: BoardKind::Mapped(1, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 16 },
    BoardEntry { name: "SSS-NROM-256", kind: BoardKind::Custom(UnifCustomBoard::SssNrom256), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "STREETFIGTER-GAME4IN1", kind: BoardKind::Mapped(49, 1), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SUNSOFT_UNROM", kind: BoardKind::Mapped(93, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    // `fk23c.c`: Super24_Init (subType 0, 8 KiB CHR RAM, no WRAM).
    BoardEntry { name: "SUPER24IN1SC03", kind: BoardKind::Mapped(176, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SUPERHIK8IN1", kind: BoardKind::Mapped(45, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "SUPERVISION16IN1", kind: BoardKind::Mapped(53, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "T-227-1", kind: BoardKind::Custom(UnifCustomBoard::T2271), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "T-230", kind: BoardKind::Mapped(529, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "T-262", kind: BoardKind::Mapped(265, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "T3H53", kind: BoardKind::Mapped(59, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "T4A54A", kind: BoardKind::Mapped(134, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TBROM", kind: BoardKind::Mapped(4, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TC-U01-1.5M", kind: BoardKind::Mapped(147, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TEK90", kind: BoardKind::Mapped(90, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TEROM", kind: BoardKind::Mapped(4, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TF1201", kind: BoardKind::Mapped(298, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TF2740", kind: BoardKind::Mapped(428, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TFROM", kind: BoardKind::Mapped(4, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TGROM", kind: BoardKind::Mapped(4, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TH2131-1", kind: BoardKind::Mapped(308, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TJ-03", kind: BoardKind::Mapped(341, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TKROM", kind: BoardKind::Mapped(4, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TKSROM", kind: BoardKind::Mapped(118, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TL-8042", kind: BoardKind::Mapped(453, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TLROM", kind: BoardKind::Mapped(4, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TLSROM", kind: BoardKind::Mapped(118, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TQROM", kind: BoardKind::Mapped(119, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TR1ROM", kind: BoardKind::Mapped(4, 0), chr_ram_kb: 0, four_screen: true, prg_ram_kb: 0 },
    BoardEntry { name: "TRANSFORMER", kind: BoardKind::Custom(UnifCustomBoard::Transformer), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TSROM", kind: BoardKind::Mapped(4, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "TVROM", kind: BoardKind::Mapped(4, 0), chr_ram_kb: 0, four_screen: true, prg_ram_kb: 0 },
    BoardEntry { name: "UNROM", kind: BoardKind::Mapped(2, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "UNROM-512-16", kind: BoardKind::Mapped(30, 0), chr_ram_kb: 16, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "UNROM-512-32", kind: BoardKind::Mapped(30, 0), chr_ram_kb: 32, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "UNROM-512-8", kind: BoardKind::Mapped(30, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "UOROM", kind: BoardKind::Mapped(2, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "VRC7", kind: BoardKind::Mapped(85, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    // `fk23c.c`: WAIXINGFS005_Init (subType 2, 8 KiB CHR RAM, 32 KiB WRAM).
    BoardEntry { name: "WAIXING-FS005", kind: BoardKind::Mapped(176, 2), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 32 },
    BoardEntry { name: "WAIXING-FW01", kind: BoardKind::Mapped(227, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "WELL-NO-DG450", kind: BoardKind::Mapped(428, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "WS", kind: BoardKind::Mapped(332, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "WX-KB4K", kind: BoardKind::Mapped(134, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "YHC-A/B/UXROM-CART", kind: BoardKind::Mapped(502, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "YHC-AXROM-CART", kind: BoardKind::Mapped(501, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "YHC-MMC1-CART", kind: BoardKind::Mapped(500, 4), chr_ram_kb: 8, four_screen: false, prg_ram_kb: 8 },
    BoardEntry { name: "YHC-MMC3-CART", kind: BoardKind::Mapped(500, 5), chr_ram_kb: 8, four_screen: false, prg_ram_kb: 8 },
    BoardEntry { name: "YHC-MMC5-CART", kind: BoardKind::Mapped(500, 6), chr_ram_kb: 8, four_screen: false, prg_ram_kb: 64 },
    BoardEntry { name: "YHC-SMALLGAME-CART", kind: BoardKind::Mapped(500, 3), chr_ram_kb: 8, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "YHC-UNROM-CART", kind: BoardKind::Mapped(500, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "YHC-VRC-HYBRID-CART", kind: BoardKind::Mapped(500, 7), chr_ram_kb: 8, four_screen: false, prg_ram_kb: 64 },
    BoardEntry { name: "YOKO", kind: BoardKind::Mapped(264, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    // YukiNES aliases predating the full table (iNES board names that never
    // appear in `unif.c` but are accepted by the desktop front end).
    BoardEntry { name: "MMC3", kind: BoardKind::Mapped(4, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "AMROM", kind: BoardKind::Mapped(7, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
    BoardEntry { name: "AOROM", kind: BoardKind::Mapped(7, 0), chr_ram_kb: 0, four_screen: false, prg_ram_kb: 0 },
];
