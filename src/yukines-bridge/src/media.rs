use yukines_core::rom::ConsoleKind;
use yukines_core::Machine;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaKind {
    #[default]
    None,
    Cartridge,
    Fds,
    StudyBox,
    Nsf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CartInfo {
    pub prg_len: usize,
    pub chr_len: usize,
    pub mapper_number: u16,
    pub submapper: u8,
    pub mirroring: u8,
    pub chr_is_ram: bool,
    pub battery: bool,
    pub trainer: bool,
    pub nes2: bool,
    pub input_device: u8,
    pub console_type: u8,
    pub console_kind: ConsoleKind,
    pub machine_kind: Machine,
    pub media_kind: MediaKind,
    pub rom_crc32: u32,
    pub fm2_rom_md5: Option<[u8; 16]>,
    pub rom_path: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FdsStatus {
    pub side_count: usize,
    pub current_side: i32,
    pub pending_side: i32,
    pub write_protected: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NsfInfo {
    pub total_songs: i32,
    pub current_song: i32,
    pub expansion_flags: u8,
    pub version: i32,
    pub features: u8,
    pub metadata: crate::NsfMetadata,
    pub playback: crate::NsfPlayback,
    pub elapsed_ms: u64,
    pub duration_ms: Option<u32>,
    pub fade_ms: u32,
    pub title: String,
    pub artist: String,
    pub copyright: String,
}
