//! Cheat support: CPU-RAM / Game Genie / Pro Action Rocky.
//!
//! Game Genie, Pro Action Replay, and RAM cheat codecs. Application model:
//! cheats are patched at CPU-read time.

mod import;
pub use import::CheatImport;

/// One cheat entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cheat {
    pub enabled: bool,
    pub description: String,
    /// CPU address (RAM $0000-$07FF, WRAM $6000-$7FFF, ROM $8000-$FFFF).
    pub address: u16,
    /// Replacement byte.
    pub value: u8,
    pub has_compare: bool,
    pub compare: u8,
}

impl Default for Cheat {
    /// Newly created cheats default to `enabled: true`.
    fn default() -> Self {
        Cheat {
            enabled: true,
            description: String::new(),
            address: 0,
            value: 0,
            has_compare: false,
            compare: 0,
        }
    }
}

impl Cheat {
    /// Newly constructed cheat templates default to enabled
    /// (`Enabled = true`) explicitly instead of relying on `Default`.
    pub fn new(address: u16, value: u8) -> Self {
        Cheat {
            enabled: true,
            address,
            value,
            ..Cheat::default()
        }
    }
}

/// Applies the active cheat list to a CPU read value.
pub struct CheatPatcher;

impl CheatPatcher {
    /// Returns the (possibly patched) value for `address`.
    pub fn apply(cheats: &[Cheat], address: u16, value: u8) -> u8 {
        let target = match address {
            0..=0x1fff => address & 0x7ff,
            0x2000..=0x5fff => return value,
            _ => address,
        };
        // Legacy WRAM offsets below $0800 are indistinguishable from RAM
        // cheats. They must only patch internal RAM, never both windows.
        let legacy_wram = (0x6800..0x8000).contains(&address);
        let mut value = value;
        for code in cheats {
            if !code.enabled {
                continue;
            }
            let matched = code.address == target || (legacy_wram && code.address == address - 0x6000);
            if matched && (!code.has_compare || code.compare == value) {
                value = code.value;
            }
        }
        value
    }
}

/// Game Genie codec.
pub struct GameGenie;

const GG_LETTERS: &[u8; 16] = b"APZLGITYEOXUKSVN";

impl GameGenie {
    /// Decodes a 6- or 8-letter Game Genie code. Returns `None` on error.
    pub fn decode(code: &str) -> Option<Cheat> {
        let trimmed = code.trim().to_ascii_uppercase();
        let chars: Vec<u8> = trimmed.bytes().collect();
        let n = chars.len();
        if n != 6 && n != 8 {
            return None;
        }

        // The third letter's bit 3 selects the 8-letter form; the loop reads
        // that letter before it truncates the length, so decode the prefix first.
        let mut codes = [0i32; 8];
        for i in 0..3 {
            codes[i] = GG_LETTERS.iter().position(|c| *c == chars[i])? as i32;
        }
        let len = if (codes[2] & 0x08) == 0 { 6 } else { n };
        for i in 3..len {
            codes[i] = GG_LETTERS.iter().position(|c| *c == chars[i])? as i32;
        }

        let mut cheat = Cheat {
            enabled: true,
            address: (0x8000
                | ((codes[4] & 0x01)
                    | (codes[4] & 0x02)
                    | (codes[4] & 0x04)
                    | (codes[3] & 0x08)
                    | ((codes[2] & 0x01) << 4)
                    | ((codes[2] & 0x02) << 4)
                    | ((codes[2] & 0x04) << 4)
                    | ((codes[1] & 0x08) << 4)
                    | ((codes[5] & 0x01) << 8)
                    | ((codes[5] & 0x02) << 8)
                    | ((codes[5] & 0x04) << 8)
                    | ((codes[4] & 0x08) << 8)
                    | ((codes[3] & 0x01) << 12)
                    | ((codes[3] & 0x02) << 12)
                    | ((codes[3] & 0x04) << 12))) as u16,
            value: ((codes[0] & 0x01)
                | (codes[0] & 0x02)
                | (codes[0] & 0x04)
                | ((codes[1] & 0x01) << 4)
                | ((codes[1] & 0x02) << 4)
                | ((codes[1] & 0x04) << 4)
                | ((codes[0] & 0x08) << 4)) as u8,
            ..Cheat::default()
        };

        if len == 8 {
            cheat.has_compare = true;
            cheat.value |= (codes[7] & 0x08) as u8;
            cheat.compare = ((codes[6] & 0x01)
                | (codes[6] & 0x02)
                | (codes[6] & 0x04)
                | (codes[5] & 0x08)
                | ((codes[7] & 0x01) << 4)
                | ((codes[7] & 0x02) << 4)
                | ((codes[7] & 0x04) << 4)
                | ((codes[6] & 0x08) << 4)) as u8;
        } else {
            cheat.has_compare = false;
            cheat.value |= (codes[5] & 0x08) as u8;
            cheat.compare = 0;
        }
        Some(cheat)
    }

    /// Encodes a ROM-patch cheat back to a Game Genie code (`"-"` if not encodable).
    pub fn encode(c: &Cheat) -> String {
        if c.address < 0x8000 {
            return "-".to_string();
        }
        let len = if c.has_compare { 8 } else { 6 };
        let codes: [u8; 8] = [
            (c.value & 0x07) | ((c.value >> 4) & 0x08),
            ((c.value >> 4) & 0x07) | ((c.address >> 4) as u8 & 0x08),
            (((c.address >> 4) & 0x07) as u8) | if c.has_compare { 0x08 } else { 0x00 },
            (((c.address >> 12) & 0x07) as u8) | ((c.address & 0x08) as u8),
            ((c.address & 0x07) as u8) | (((c.address >> 8) & 0x08) as u8),
            (((c.address >> 8) & 0x07) as u8)
                | ((if c.has_compare { c.compare } else { c.value }) & 0x08),
            if c.has_compare {
                (c.compare & 0x07) | ((c.compare >> 4) & 0x08)
            } else {
                0
            },
            if c.has_compare {
                ((c.compare >> 4) & 0x07) | (c.value & 0x08)
            } else {
                0
            },
        ];
        let mut out = String::with_capacity(len);
        for code in codes.iter().take(len) {
            out.push(GG_LETTERS[*code as usize] as char);
        }
        out
    }
}

/// Pro Action Rocky codec.
pub struct ProActionRocky;

const ROCKY_KEY: u32 = 0xFCBD_D274;
const ROCKY_TABLE: [u8; 31] = [
    3, 13, 14, 1, 6, 9, 5, 0, 12, 7, 2, 8, 10, 11, 4, 19, 21, 23, 22, 20, 17, 16, 18, 29, 31, 24,
    26, 25, 30, 27, 28,
];

impl ProActionRocky {
    /// Decodes an 8-hex-digit Pro Action Rocky code. Returns `None` on error.
    pub fn decode(code: &str) -> Option<Cheat> {
        let trimmed = code.trim().to_ascii_uppercase();
        if trimmed.len() != 8 || !trimmed.is_ascii() {
            return None;
        }
        let chars: Vec<char> = trimmed.chars().collect();
        let mut input: u32 = 0;
        for i in 0..8 {
            let ch = chars[i ^ 7];
            let num = match ch {
                '0'..='9' => ch as u32 - '0' as u32,
                'A'..='F' => ch as u32 - 'A' as u32 + 0x0A,
                _ => return None,
            };
            input |= num << (i * 4);
        }

        let mut output: u32 = 0;
        let mut key = ROCKY_KEY;
        for i in (0..=30).rev() {
            if ((key ^ input) & 0x8000_0000) != 0 {
                output |= 1u32 << ROCKY_TABLE[i];
                key ^= 0xB830_9722;
            }
            key = key.wrapping_shl(1);
            input = input.wrapping_shl(1);
        }

        Some(Cheat {
            enabled: true,
            address: ((output & 0x7FFF) | 0x8000) as u16,
            has_compare: true,
            compare: ((output >> 16) & 0xFF) as u8,
            value: ((output >> 24) & 0xFF) as u8,
            description: String::new(),
        })
    }

    /// Encodes a cheat to a Pro Action Rocky code (`"-"` if not encodable).
    pub fn encode(c: &Cheat) -> String {
        if !c.has_compare || c.address < 0x8000 {
            return "-".to_string();
        }
        let input: u32 =
            (c.address as u32 & 0x7FFF) | ((c.compare as u32) << 16) | ((c.value as u32) << 24);
        let mut output: u32 = 0;
        let mut key = ROCKY_KEY;
        for i in (0..=30).rev() {
            let ctrl = (input >> ROCKY_TABLE[i]) & 0x1;
            output |= ((key >> 31) ^ ctrl) << (i + 1);
            if ctrl != 0 {
                key ^= 0xB830_9722;
            }
            key = key.wrapping_shl(1);
        }

        let mut chars = [0 as char; 8];
        for i in (0..8).rev() {
            let value = (output >> (i * 4)) & 0xF;
            chars[7 - i] = if value >= 0xA {
                (value - 0xA + 'A' as u32) as u8 as char
            } else {
                (value + '0' as u32) as u8 as char
            };
        }
        chars.iter().collect()
    }
}

/// `.cht` file line format:
/// `"enabled;address(hex);value(hex);compare(hex or -);description"`.
pub struct CheatFile;

impl CheatFile {
    /// Formats a cheat as one `.cht` line.
    pub fn format_line(c: &Cheat) -> String {
        format!(
            "{};{:X};{:02X};{};{}",
            u8::from(c.enabled),
            c.address,
            c.value,
            if c.has_compare {
                format!("{:02X}", c.compare)
            } else {
                "-".to_string()
            },
            c.description
        )
    }

    fn parse_native(line: &str) -> Option<Cheat> {
        let parts: Vec<&str> = line.splitn(5, ';').collect();
        if parts.len() < 4 || !matches!(parts[0], "0" | "1") {
            return None;
        }
        let address = u16::from_str_radix(parts[1], 16).ok()?;
        let value = u8::from_str_radix(parts[2], 16).ok()?;
        let has_compare = parts[3] != "-";
        let compare = if has_compare {
            u8::from_str_radix(parts[3], 16).ok()?
        } else {
            0
        };
        Some(Cheat {
            enabled: parts[0] == "1",
            description: parts.get(4).copied().unwrap_or("").to_string(),
            address,
            value,
            has_compare,
            compare,
        })
    }
}
