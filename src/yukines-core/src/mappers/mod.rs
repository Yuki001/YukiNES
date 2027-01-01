//! `Mapper` trait, dispatch contexts and modular board implementations.
//!
//! Rust has no class inheritance, so shared hardware chips become explicit
//! building blocks under [`common`], tightly-coupled multi-ID chip families
//! live under [`families`], UNIF-only boards live under [`unif`], and
//! individual mappers live in numbered ranges or [`private`].
//! Mappers never hold a reference to `Bus`/`Cartridge`: everything they need
//! arrives as `&CartData` plus a small `Copy` context value.

pub mod common;
pub mod families;
pub mod m000_099;
pub mod m100_199;
pub mod m200_255;
pub mod m256_399;
pub mod m400_499;
pub mod m500_640;
pub mod m700_799;
pub mod m800_899;
pub mod private;
pub mod registry;
pub mod unif;

use crate::audio::AudioChannel;
use crate::machine::Machine;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::vt::{VtChrAccess, VtRegFile};
use crate::EmuError;

/// Read-only bus snapshot handed to mappers on CPU-bus accesses.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuBusCtx {
    /// Current external data bus value (open bus).
    pub open_bus: u8,
    /// Region/timing mode of the running machine.
    pub machine: Machine,
    /// CPU cycle counter (`Cpu6502::cycle`).
    pub cpu_cycle: i64,
    /// VS System coin pulse state.
    pub vs_coin: bool,
    /// Host microphone input.
    pub mic_active: bool,
    /// Current cassette comparator level.
    pub tape_in: bool,
    /// Live first controller buttons, with A/B in bits 0/1.
    pub pad1: u8,
    /// VT369 parallel mouse X, Y and button byte.
    pub vt_mouse: [u8; 3],
}

/// Read-only PPU snapshot handed to mappers on PPU-bus accesses.
#[derive(Clone, Copy, Debug, Default)]
pub struct PpuBusCtx {
    /// Current scanline (`-1` on the pre-render line).
    pub scanline: i32,
    /// Current dot within the scanline.
    pub dot: i32,
    /// Background/sprite rendering enabled (`$2001` mask bits).
    pub render_enabled: bool,
    /// True on the pre-render scanline.
    pub is_pre_render_line: bool,
    /// True while the PPU is fetching background nametable/attribute/pattern data.
    pub bg_fetch: bool,
    /// True while the PPU is fetching sprite pattern data (MMC5 page select).
    pub sprite_fetch: bool,
    /// Extra display reads must not switch CHR banks or clock an IRQ.
    pub display_only: bool,
    /// Sprite size seen by the PPU, including writes to PPUCTRL mirrors.
    pub sprite_16: bool,
    /// Source of a VT CHR access.
    pub vt_access: VtChrAccess,
    /// Three-bit extended video address (EVA), from 0 to 7.
    pub vt_eva: u8,
    /// Selects the high 4bpp bitplanes.
    pub vt_plane_hi: bool,
    /// 16-bit video data bus enabled.
    pub vt_v16b_en: bool,
}

impl PpuBusCtx {
    pub(crate) const HBLANK_DOT: i32 = 260;

    /// One HBlank clock per visible rendered scanline for boards modeled with
    /// Per-scanline HBlank IRQ hook. A12-driven boards use the PPU address bus.
    #[inline]
    pub(crate) fn rendered_hblank(&self) -> bool {
        self.dot == Self::HBLANK_DOT && self.render_enabled && (0..240).contains(&self.scanline)
    }
}

/// Source for an immediate mapper-controlled block transfer.
#[derive(Clone, Copy)]
pub enum TransferSource {
    Cpu(u16),
    Ppu(u16),
    Fill(u8),
}

/// Direct bus addressing, independent of the CPU-facing PPU registers.
pub struct BusTransfer {
    pub source: TransferSource,
    pub target: u16,
    pub to_ppu: bool,
    pub length: u16,
    /// Skip pairs touching CPU I/O, board registers, or either bus boundary.
    pub memory_only: bool,
}

/// Cartridge board behaviour.
///
/// Capability flags describing optional mapper bus hooks
/// `MapperHasExpReads` reflection probe (`Bus.cs:86`); a mapper that decodes
/// `$4020-$5FFF` reads must return `true` from [`Mapper::has_exp_reads`].
pub trait Mapper: Send {
    /// False for boards whose PPU bus clock callback is always a no-op.
    /// The bus may cache this property for the lifetime of the cartridge.
    fn observes_ppu_bus(&self) -> bool {
        true
    }

    /// Set on boards whose selected circuit can change the clock requirements.
    /// The bus then checks the active circuit for each group of PPU dots.
    fn switches_ppu_clock(&self) -> bool {
        false
    }

    /// True when no PPU clock outside rendered HBlank has any effect.
    /// Fixed for the cartridge unless `switches_ppu_clock` is set.
    fn clocks_only_on_hblank(&self) -> bool {
        false
    }

    // ---- capability flags ----
    /// True when the board decodes `$4020-$5FFF` reads itself.
    fn has_exp_reads(&self) -> bool {
        false
    }
    /// Current IRQ line state.
    fn irq_line(&self) -> bool {
        false
    }
    /// True when the board needs a per-CPU-cycle tick.
    fn wants_cpu_tick(&self) -> bool {
        false
    }
    /// True when the board has expansion audio clocked once per CPU cycle.
    fn wants_audio_clock(&self) -> bool {
        false
    }
    /// True when the board's expansion audio needs APU frame-sequencer hooks.
    fn wants_audio_frame_clock(&self) -> bool {
        false
    }
    /// When false, `$6000-$7FFF` accesses bypass WRAM and hit the mapper.
    fn wram_enabled(&self) -> bool {
        true
    }
    /// True when the board provides its own nametable storage/mirroring.
    fn handles_nametables(&self) -> bool {
        false
    }
    /// Select a physical CIRAM byte, or use the board's nametable ports.
    /// Some chips supply A10 from the pattern bank registers for each page.
    fn ciram_index(&self, cart: &CartData, addr: u16) -> Option<usize> {
        (!self.handles_nametables()).then(|| cart.mirroring.ciram_index(addr))
    }
    /// A board can observe /RD even when CIRAM supplies the data.
    /// Debug reads and writes bypass this hook.
    fn begin_nt_read(&mut self, cart: &CartData, addr: u16) -> Option<usize> {
        self.ciram_index(cart, addr)
    }
    /// A nametable write can also clock address latches before CIRAM accepts data.
    fn begin_nt_write(&mut self, cart: &CartData, addr: u16) -> Option<usize> {
        self.ciram_index(cart, addr)
    }
    /// Connected address lines at the board's nametable input. Most boards
    /// mirror the lower 4 KiB at $3000, but some wire A12 to additional RAM.
    fn nametable_mask(&self) -> u16 {
        0x0FFF
    }
    /// True when the board replaces the CPU `$0800-$0FFF` RAM mirror.
    fn handles_cpu_ram_window(&self) -> bool {
        false
    }
    /// True when the board replaces the whole CPU `$0800-$1FFF` RAM area
    /// (FamicomBox `SSS-NROM-256`, whose `$0800/$1000/$1800` windows are three
    /// separate 2 KiB WRAM banks).
    fn handles_cpu_ram_window_2k(&self) -> bool {
        false
    }
    /// PEC-586 `PEC586Hack`: background pattern fetches ignore `$2000` bit 4 and
    /// take both bitplanes from the byte selected by the nametable address.
    fn pec586_bg_fetch(&self) -> bool {
        false
    }
    /// An extended background unit can supply both pattern planes and a
    /// two-bit palette for the tile about to enter the PPU's shifters.
    fn background_tile(
        &self,
        _cart: &CartData,
        _ciram: &[u8],
        _v: u16,
        _pattern_base: u16,
        _ctx: &PpuBusCtx,
    ) -> Option<[u8; 3]> {
        None
    }
    /// Host keyboard input for the `Transformer` cassette/teletype adapter.
    fn set_keyboard_key(&mut self, _key: u8, _pressed: bool) {}

    /// Drains the two PC-95 parallel outputs ($4900 and $4901), if present.
    fn take_printer_output(&mut self) -> Option<[Vec<u8>; 2]> {
        None
    }
    /// True when the board decodes `$2010-$201F` itself (OneBus SoC boards).
    /// Non-OneBus mappers keep the standard `$2000-$3FFF` mirroring.
    fn handles_ppu_regs(&self) -> bool {
        false
    }
    /// True when the board snoops standard `$2000-$3FFF` CPU writes (including
    /// OAM DMA writes to `$2004`).
    fn observes_ppu_writes(&self) -> bool {
        false
    }
    /// CPU address before the PPU decodes its register mirrors.
    fn on_ppu_reg_write(&mut self, _addr: u16, _val: u8) {}
    /// A CPU read of $2002 (excluding mirrors) returned a set vblank flag.
    fn on_ppustatus_vblank_read(&mut self) {}
    /// True when the board wraps the `$4000-$401F` APU/IO registers.
    fn handles_apu_regs(&self) -> bool {
        false
    }
    /// True when the board rewrites CPU **opcode fetches** only.
    ///
    /// The hook is invoked after the fetch cycle for the instruction opcode
    /// and never for operand or data reads (OneBus opcode scrambling).
    fn has_opcode_fetch_hook(&self) -> bool {
        false
    }
    /// True when the board drives its own bus DMA engine
    /// ([`Mapper::bus_transfer`], [`Mapper::take_dma_request`] or [`Mapper::take_pcm_sample`]).
    fn has_bus_engine(&self) -> bool {
        false
    }
    /// Entry point used by copier/backup-unit bootstrap firmware on a hard reset.
    fn hard_reset_pc(&self, _cart: &CartData) -> Option<u16> {
        None
    }
    /// Firmware handoff through JMP ($FFFC), with PC past the operand.
    fn trainer_handoff(&mut self, _next_pc: u16) {}
    /// Recover an interrupted copier transfer. Return true only if the
    /// one-shot bootstrap must be re-entered after the CPU reset sequence.
    fn interrupt_trainer(&mut self, _cart: &mut CartData, _booting: bool, _copying: bool) -> bool {
        false
    }
    /// Selects the alternate MMC6/MMC3-rev-A IRQ revision (MMC3 boards only).
    fn set_mmc6_mode(&mut self, _on: bool) {}
    /// Optional 3.5-inch disk drive.
    fn floppy(&self) -> Option<&common::floppy::FloppyDrive> {
        None
    }
    fn floppy_mut(&mut self) -> Option<&mut common::floppy::FloppyDrive> {
        None
    }

    /// Inserts an FDS side (FDS boards only).
    fn insert_fds_disk(&mut self, _side: i32) -> Result<(), EmuError> {
        Err(EmuError::invalid_rom("Not an FDS image."))
    }
    /// Ejects the FDS disk (FDS boards only).
    fn eject_fds_disk(&mut self) {}
    /// Number of FDS sides (FDS boards only).
    fn side_count(&self) -> usize {
        0
    }
    /// `(current, pending)` FDS side indices.
    fn fds_side_state(&self) -> (i32, i32) {
        (-1, -1)
    }
    /// Current FDS write-protect switch state.
    fn fds_write_protected(&self) -> bool {
        false
    }
    /// Sets the FDS write-protect switch.
    fn set_fds_write_protected(&mut self, _value: bool) {}

    /// Whether the board has a barcode reader.
    fn has_barcode_reader(&self) -> bool {
        false
    }

    /// Starts transferring an 8- or 13-digit barcode, if supported.
    fn set_barcode(&mut self, _code: &str) -> bool {
        false
    }
    /// Changes the FDS side after an observable ejection delay.
    fn change_fds_disk(&mut self, _side: i32) -> Result<(), EmuError> {
        Err(EmuError::invalid_rom("Not an FDS image."))
    }
    /// True while the FDS disk drive is actively reading/writing or cycling a disk change.
    fn fds_is_loading(&self) -> bool {
        false
    }
    /// True while the FDS disk drive is writing to the disk image.
    fn fds_is_writing(&self) -> bool {
        false
    }
    /// True when automatic FDS disk-side switching is enabled.
    fn fds_auto_insert(&self) -> bool {
        false
    }
    /// Enables or disables automatic FDS disk-side switching.
    fn set_fds_auto_insert(&mut self, _enabled: bool) {}
    /// Notifies the FDS mapper when the BIOS enters `$E445` (`CheckDiskHeader`)
    /// with the 10-byte expected header read from `($00)`.
    fn fds_observe_bios_header_check(&mut self, _expected: &[u8; 10]) {}
    /// Advances per-frame FDS auto-insert timers (outside the hardware cycle path).
    fn fds_end_frame(&mut self, _frame_count: u64) {}
    /// Clears transient host-side FDS auto-insert timers after a legacy save-state load.
    fn fds_reset_auto_insert_runtime(&mut self) {}
    /// Saves host-side FDS manual-eject / auto-insert runtime state.
    fn save_fds_auto_state(&self, _w: &mut StateWriter) {}
    /// Restores host-side FDS manual-eject / auto-insert runtime state.
    fn load_fds_auto_state(&mut self, _r: &mut StateReader<'_>) -> Result<(), EmuError> {
        Ok(())
    }
    /// Sets the machine mode a board may need for timing (FDS disk change).
    fn set_machine_hint(&mut self, _machine: Machine) {}
    /// Restores the FDS bank window from the header (NSF playback only).
    fn reset_nsf_fds_memory(&mut self) {}
    /// Mounts or ejects a Study Box cassette (mapper 186 only).
    fn insert_study_box_tape(&mut self, _tape: Option<crate::media::studybox::StudyBoxTape>) {}
    /// Currently mounted Study Box cassette, when any.
    fn study_box_tape(&self) -> Option<&crate::media::studybox::StudyBoxTape> {
        None
    }
    /// Live NSF data image, for tools that patch the music image in place.
    fn nsf_rom_mut(&mut self) -> Option<&mut Vec<u8>> {
        None
    }

    /// Returns true if a CPU read from `addr` currently polls a board-wired
    /// input peripheral (for lag-frame tracking).
    fn read_is_input_poll(&self, _cart: &CartData, _addr: u16) -> bool {
        false
    }

    // ---- lifecycle ----
    fn power_on(&mut self, _cart: &mut CartData) {}

    /// The copier firmware inhibits the APU frame interrupt before handing
    /// control to the trainer or the game.
    fn inhibit_frame_irq_on_boot(&self) -> bool {
        false
    }
    fn reset(&mut self, _cart: &mut CartData) {}

    /// Initializes shared OneBus registers after a board power-on or reset.
    fn reset_vt(&mut self, _cart: &mut CartData, _regs: &mut VtRegFile, _hard: bool) {}

    /// Rebuilds board state derived from the shared OneBus registers.
    fn sync_vt(&mut self, _cart: &mut CartData, _regs: &mut VtRegFile) {}

    fn save_vt_state(&self, _w: &mut StateWriter) {}

    fn load_vt_state(&mut self, _r: &mut StateReader<'_>) -> Result<(), EmuError> {
        Ok(())
    }

    fn save_vt369_state(&self, _w: &mut StateWriter) {}

    fn load_vt369_state(&mut self, _r: &mut StateReader<'_>) -> Result<(), EmuError> {
        Ok(())
    }

    /// CPU RAM bytes the board overwrites when the reset button is pressed
    /// .
    fn reset_cpu_ram_pokes(&self) -> &'static [u16] {
        &[]
    }

    /// Host DIP-switch write (multicart menu boards). Returns false when the
    /// board has no accessible DIP field.
    fn set_dip_switch(&mut self, _cart: &mut CartData, _value: u8) -> bool {
        false
    }

    /// Clears a latched external IRQ line when the reset button is pressed
    /// (board counters and enable bits survive the reset).
    fn clear_irq_line(&mut self) {}

    /// Installs an iNES trainer into the board's CPU RAM window. Most boards
    /// expose ordinary PRG RAM at `$7000-$71FF`.
    fn load_trainer(&mut self, cart: &mut CartData, trainer: &[u8]) {
        let len = trainer.len().min(512);
        if cart.wram.len() >= 0x1000 + len {
            cart.wram[0x1000..0x1000 + len].copy_from_slice(&trainer[..len]);
        }
    }

    // ---- CPU bus ----
    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8;
    /// A PRG read can also clock a latch that changes CIRAM wiring.
    fn read_prg_bus(&mut self, cart: &mut CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.cpu_read(cart, addr, ctx)
    }
    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8;
    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, ctx: &CpuBusCtx);
    /// Reads through the VT register or PRG window with the full CPU address.
    fn cpu_read_vt(
        &mut self,
        cart: &CartData,
        addr: u16,
        ctx: &CpuBusCtx,
        regs: &VtRegFile,
    ) -> u8 {
        match addr {
            0x2010..=0x20FF => regs.reg2000[usize::from(addr & 0xFF)],
            0x4020..=0x5FFF if self.has_exp_reads() => self.cpu_read_exp(cart, addr, ctx),
            0x8000..=0xFFFF => self.cpu_read(cart, addr, ctx),
            _ => ctx.open_bus,
        }
    }

    /// Inspect the VT bus without clocking a GPIO or acknowledging a port.
    fn peek_cpu_vt(
        &self,
        cart: &CartData,
        addr: u16,
        ctx: &CpuBusCtx,
        regs: &VtRegFile,
    ) -> u8 {
        match addr {
            0x2010..=0x20FF => regs.reg2000[usize::from(addr & 0xFF)],
            0x4020..=0x5FFF if self.has_exp_reads() => self.peek_cpu_exp(cart, addr, ctx),
            0x8000..=0xFFFF => self.peek_cpu(cart, addr, ctx),
            _ => ctx.open_bus,
        }
    }

    /// Observes a VT register or PRG write and may update the shared registers.
    fn cpu_write_vt(
        &mut self,
        cart: &mut CartData,
        addr: u16,
        val: u8,
        ctx: &CpuBusCtx,
        regs: &mut VtRegFile,
    ) {
        match addr {
            0x2010..=0x20FF => regs.reg2000[usize::from(addr & 0xFF)] = val,
            0x4100..=0x41FF => regs.reg4100[usize::from(addr & 0xFF)] = val,
            _ => {}
        }
        match addr {
            0x2010..=0x201F if self.handles_ppu_regs() => {
                self.cpu_write_ppu_reg(cart, addr, val, ctx);
            }
            0x4020..=0x5FFF => self.cpu_write_exp(cart, addr, val, ctx),
            0x8000..=0xFFFF => self.cpu_write(cart, addr, val, ctx),
            _ => {}
        }
    }
    /// Expansion-area (`$4020-$5FFF`) read; default is open bus.
    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu_exp(cart, addr, ctx)
    }
    /// Decode the same window without clocking a port or acknowledging IRQ.
    /// Boards with destructive reads override the CPU path separately.
    fn peek_cpu_exp(&self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }
    fn cpu_write_exp(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}
    /// Read of `$6000-$7FFF` while [`Mapper::wram_enabled`] is false.
    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu_wram(cart, addr, ctx)
    }
    /// Decode the same window without clocking a port or acknowledging IRQ.
    /// Boards with destructive reads override the CPU path separately.
    fn peek_cpu_wram(&self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }
    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}
    /// True when the board samples CPU RAM on a bus read (mapper 292).
    fn wants_cpu_ram(&self) -> bool {
        false
    }

    /// CPU RAM snapshot for boards that latch data from the bus.
    fn set_cpu_ram(&mut self, _ram: &[u8]) {}

    /// Board-private `$0800-$0FFF` window (mapper 99 and friends).
    fn cpu_read_ram_window(&mut self, _cart: &CartData, _addr: u16) -> u8 {
        0xFF
    }
    fn cpu_write_ram_window(&mut self, _cart: &mut CartData, _addr: u16, _val: u8) {}
    /// True when the board replaces the `$4016`/`$4017` controller read path.
    /// Mapper 476 remaps the player-1 buttons into different readback bits.
    fn remaps_controller_ports(&self) -> bool {
        false
    }
    /// Board-specific `$4016`/`$4017` read; `pad1` is the live player-1 button
    /// mask (bit 0 = A ... bit 7 = Right). Only called when
    /// [`Mapper::remaps_controller_ports`] is true.
    fn cpu_read_controller(&mut self, _addr: u16, _pad1: u8) -> Option<u8> {
        None
    }
    /// CPU RAM bytes the board installs at power-on (copier trainers that load
    /// into `$0000-$07FF`). Applied once by `Bus::new`.
    fn power_on_ram_pokes(&mut self) -> &[(u16, u8)] {
        &[]
    }
    /// Hook for `$4016` writes (VS System DIP latch).
    fn cpu_write_4016(&mut self, _cart: &mut CartData, _val: u8) {}
    /// Board view of a `$4000-$401F` write.
    ///
    /// Returns the value the stock APU/IO handler must see, or `None` when the
    /// board consumed the write and the stock handler must be skipped.
    fn cpu_write_apu_reg(
        &mut self,
        _cart: &mut CartData,
        _addr: u16,
        val: u8,
    ) -> Option<u8> {
        Some(val)
    }
    /// Board post-processing of a `$4000-$401F` read result.
    fn cpu_read_apu_reg(&mut self, _cart: &CartData, _addr: u16, val: u8) -> u8 {
        val
    }
    /// Board view of a `$2010-$201F` write (`$2000-$2007` never reaches it).
    fn cpu_write_ppu_reg(
        &mut self,
        _cart: &mut CartData,
        _addr: u16,
        _val: u8,
        _ctx: &CpuBusCtx,
    ) {
    }
    /// Transform applied to a fetched instruction opcode.
    fn decrypt_opcode(&mut self, opcode: u8) -> u8 {
        opcode
    }
    /// Snapshot a transfer triggered by this CPU write, before the first byte moves.
    fn bus_transfer(&self, _trigger: u16) -> Option<BusTransfer> {
        None
    }
    /// Next `(base, count, ppu register)` byte-move the bus must perform.
    fn take_dma_request(&mut self) -> Option<(u16, u16, u8)> {
        None
    }
    /// Next PCM sample the bus must latch into the APU `$4011` register.
    fn take_pcm_sample(&mut self) -> Option<u8> {
        None
    }
    /// Notifies boards whose IRQ counter clocks on CPU writes.
    fn cpu_write_clock(&mut self) {}
    /// Called once per CPU cycle when [`Mapper::wants_cpu_tick`] is true.
    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {}

    // ---- PPU bus ----
    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8;
    /// Reads a pattern byte with the shared VT registers and extended CHR context.
    fn ppu_read_vt(
        &mut self,
        cart: &CartData,
        addr: u16,
        ctx: &PpuBusCtx,
        _regs: &VtRegFile,
    ) -> u8 {
        self.ppu_read(cart, addr, ctx)
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, ctx: &PpuBusCtx);
    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, _ctx: &PpuBusCtx) {}

    fn ppu_clock_vt(
        &mut self,
        cart: &mut CartData,
        addr_bus: u16,
        ctx: &PpuBusCtx,
        _regs: &VtRegFile,
    ) {
        self.ppu_clock(cart, addr_bus, ctx);
    }
    /// Nametable read through the board's mapping (`$2000-$3EFF`).
    fn read_nt(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        self.peek_nt(cart, addr, ctx)
    }
    /// Side-effect-free nametable read for debugging.
    fn peek_nt(&self, _cart: &CartData, _addr: u16, _ctx: &PpuBusCtx) -> u8 {
        0
    }
    fn write_nt(&mut self, _cart: &mut CartData, _addr: u16, _val: u8) {}

    // ---- expansion audio ----
    /// Clocked once per CPU cycle when [`Mapper::wants_audio_clock`] is true.
    fn audio_clock(&mut self, _machine: Machine) {}
    /// APU quarter-frame hook (envelopes).
    fn audio_quarter_frame(&mut self) {}
    /// APU half-frame hook (length counters).
    fn audio_half_frame(&mut self) {}
    /// Current expansion-audio level added to the APU mix.
    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        0.0
    }
    /// Mixer channel used by this board's expansion audio.
    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Count
    }
    /// Applies the user mixer gain after the board's fixed hardware calibration.
    fn mix_expansion_audio(&self, cart: &CartData, gains: &[f32]) -> f32 {
        let ch = self.expansion_audio_channel().index();
        if ch < gains.len() {
            self.expansion_audio_level(cart) * gains[ch]
        } else {
            0.0
        }
    }

    /// In-place PRG flash is stored after any mapper-specific battery blocks.
    fn persistent_prg(&self) -> bool {
        self.original_prg().is_some()
    }

    /// Immutable baseline for boards that program the cartridge PRG buffer directly.
    fn original_prg(&self) -> Option<&[u8]> {
        None
    }

    /// Initial CHR image when ROM data is loaded into writable copier DRAM.
    fn original_chr(&self) -> Option<&[u8]> {
        None
    }

    /// Currently selected bank at $6000, for hosts that need a stable copy
    /// of a switching CPU window. An empty slice denotes an unpopulated bank.
    fn banked_work_ram<'a>(&'a self, _cart: &'a CartData) -> Option<&'a [u8]> {
        None
    }

    /// On-board CPU RAM decoded separately from standard work RAM.
    fn extra_cpu_ram(&mut self) -> Option<(u16, &mut [u8])> {
        None
    }

    // ---- persistence ----
    /// Primary work RAM when the board owns the CPU window itself.
    fn private_wram(&self) -> Option<&[u8]> {
        None
    }
    fn private_wram_mut(&mut self) -> Option<&mut [u8]> {
        None
    }
    /// Pattern memory implemented separately from the cartridge CHR buffer.
    fn private_chr_ram(&self) -> Option<&[u8]> {
        None
    }
    fn private_chr_ram_mut(&mut self) -> Option<&mut [u8]> {
        None
    }
    /// On mixed ROM/RAM boards the extra chip only carries the declared
    /// CHR battery when the main pattern chip is ROM.
    fn private_chr_ram_is_auxiliary(&self) -> bool {
        false
    }
    /// Mapper-private battery regions appended to the `.sav` file after WRAM.
    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        Vec::new()
    }
    /// Number of private NSV1 blocks. If a writer is supplied, append
    /// those blocks with their length prefixes in the same order.
    fn write_battery_blocks(&self, writer: Option<&mut StateWriter>) -> usize {
        let blocks = self.get_battery_blocks();
        if let Some(w) = writer {
            for block in &blocks {
                w.write_sized_bytes(block);
            }
        }
        blocks.len()
    }
    /// Restores the mapper-private battery regions.
    fn set_battery_blocks(&mut self, _blocks: &[Vec<u8>]) {}
    /// All NSV1 block lengths have been checked. Boards with large
    /// nonvolatile images can consume the original slices directly.
    fn set_battery_slices(&mut self, blocks: &[&[u8]]) {
        let owned: Vec<_> = blocks.iter().map(|block| block.to_vec()).collect();
        self.set_battery_blocks(&owned);
    }
    /// Bytes guaranteed to be present in the current mapper snapshot.
    /// Count only unconditionally serialized data. An unknown size is zero.
    fn state_size_lower_bound(&self) -> usize {
        0
    }
    fn save_state(&self, _w: &mut StateWriter) {}
    fn load_state(
        &mut self,
        _cart: &mut CartData,
        _r: &mut StateReader<'_>,
        _version: i32,
    ) -> Result<(), EmuError> {
        Ok(())
    }
}

// A banked RAM chip has the same physical backing for the CPU/PPU,
// power cycling and battery I/O. Keep the shared buffers as a fallback
// for board variants with no separate chip populated.
macro_rules! private_ram {
    (wram) => {
        fn private_wram(&self) -> Option<&[u8]> {
            (!self.wram.is_empty()).then_some(self.wram.as_slice())
        }
        fn private_wram_mut(&mut self) -> Option<&mut [u8]> {
            (!self.wram.is_empty()).then_some(self.wram.as_mut_slice())
        }
    };
    (chr_ram) => {
        $crate::mappers::private_ram!(chr_ram, chr_ram);
    };
    (chr_ram, $field:ident) => {
        fn private_chr_ram(&self) -> Option<&[u8]> {
            (!self.$field.is_empty()).then_some(self.$field.as_slice())
        }
        fn private_chr_ram_mut(&mut self) -> Option<&mut [u8]> {
            (!self.$field.is_empty()).then_some(self.$field.as_mut_slice())
        }
    };
    (aux_chr_ram) => {
        $crate::mappers::private_ram!(chr_ram);
        fn private_chr_ram_is_auxiliary(&self) -> bool {
            true
        }
    };
}
pub(crate) use private_ram;
