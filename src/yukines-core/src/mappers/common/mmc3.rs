//! Shared MMC3 core and the board-variant strategy used by mapper 4 plus every
//! MMC3-compatible board.
//!
//! Shared MMC3 register file and scanline IRQ core.
//! Variant boards compose [`Mmc3Core`] with
//! [`Mmc3Variant`] (the overridable virtuals) wrapped by [`Mmc3Board`].

use crate::error::EmuResult;
use crate::mappers::common::ax5202p::Ax5202pIrq;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Shared MMC3 register/IRQ state machine.
#[derive(Clone, Debug)]
pub struct Mmc3Core {
    pub bank_select: i32,
    pub regs: [u8; 8],
    pub exp: [u8; 8],
    pub a000b: u8,
    pub a001b: u8,
    pub irq_latch: u8,
    pub irq_counter: u8,
    pub irq_reload: bool,
    pub irq_enabled: bool,
    pub(crate) ax5202p: Option<Ax5202pIrq>,
    pub irq_asserted: bool,
    pub ppu_cycle: i64,
    pub last_a12_high_cycle: i64,

    pub prg_and: i32,
    pub chr_and: i32,
    pub chr_ram: Option<Vec<u8>>,
    pub is_rev_b: bool,
    pub submapper: i32,

    fixed_mirroring: bool,
}

impl Mmc3Core {
    /// Creates the core for the given cartridge image.
    pub fn new(cart: &CartData) -> Mmc3Core {
        // Expanded iNES games use PRG A19 on the fixed pair and registers
        // 6/7. The usual six bank bits would read vectors from the first
        // 512 KiB of those images.
        let prg_mask = if !cart.nes2
            && matches!(cart.mapper_number, 74 | 165 | 195)
            && cart.prg.len() > 512 * 1024
            && cart.prg.len() <= 1024 * 1024
        {
            0x7F
        } else {
            0x3F
        };
        let mut core = Mmc3Core {
            bank_select: 0,
            regs: [0; 8],
            exp: [0; 8],
            a000b: u8::from(cart.mirroring == Mirroring::Horizontal),
            a001b: 0,
            irq_latch: 0,
            irq_counter: 0,
            irq_reload: false,
            irq_enabled: false,
            ax5202p: None,
            irq_asserted: false,
            ppu_cycle: 0,
            last_a12_high_cycle: -16,
            prg_and: prg_mask.min(bank_mask(i32::max(1, cart.prg.len() as i32 / 8192))),
            chr_and: i32::min(0xFF, bank_mask(i32::max(1, cart.chr.len() as i32 / 1024))),
            chr_ram: None,
            is_rev_b: !(cart.mapper_number == 4 && cart.nes2 && matches!(cart.submapper, 1 | 4)),
            submapper: i32::from(cart.submapper),
            fixed_mirroring: cart.mapper_number == 76
                || cart.mirroring == Mirroring::FourScreen
                || (cart.mapper_number == 4 && cart.nes2 && cart.submapper == 2),
        };
        core.reset_regs();
        core
    }

    /// Number of 8 KiB PRG banks.
    pub fn prg_banks8(&self, cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 8192)
    }

    /// Number of 1 KiB CHR banks.
    pub fn chr_banks1(&self, cart: &CartData) -> i32 {
        i32::max(1, cart.chr.len() as i32 / 1024)
    }

    /// Bank before outer address lines are applied. The fixed windows
    /// follow the capacity of the connected PRG chip, which can be RAM.
    pub(crate) fn prg_bank(&self, addr: u16, banks: i32) -> i32 {
        let slot = addr >> 13 & 3;
        let swap = (self.bank_select & 0x40) != 0;
        match slot {
            0 if !swap => i32::from(self.regs[6]),
            2 if swap => i32::from(self.regs[6]),
            1 => i32::from(self.regs[7]),
            3 => banks - 1,
            _ => banks - 2,
        }
    }

    pub(crate) fn chr_bank(&self, addr: u16) -> i32 {
        let slot = usize::from((addr >> 10) & 7) ^ ((self.bank_select as usize & 0x80) >> 5);
        if slot < 4 {
            i32::from(self.regs[slot / 2] & !1) | (slot as i32 & 1)
        } else {
            i32::from(self.regs[slot - 2])
        }
    }

    /// IRQ line state.
    pub fn irq_line(&self) -> bool {
        self.irq_asserted && self.irq_enabled
    }

    /// Resets the bank/IRQ registers (called on power-on and reset).
    pub fn reset_regs(&mut self) {
        self.bank_select = 0;
        self.regs = [0, 2, 4, 5, 6, 7, 0, 1];
        self.reset_irq();
    }

    fn reset_irq(&mut self) {
        self.irq_counter = 0;
        self.irq_latch = 0;
        self.irq_enabled = false;
        self.irq_asserted = false;
        self.irq_reload = false;
        self.ppu_cycle = 0;
        self.last_a12_high_cycle = -16;
    }

    /// External WRAM chip select and write protect on ordinary TxROM boards.
    pub(crate) fn wram_access(&self, cart: &CartData, write: bool) -> bool {
        let mask = if write { 0xC0 } else { 0x80 };
        cart.has_prg_ram() && self.a001b & mask == 0x80
    }

    /// Stock `$8000-$BFFF` register decode.
    pub fn default_cmd_write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xE001 {
            0x8000 => self.bank_select = i32::from(value),
            0x8001 => {
                let index = (self.bank_select & 7) as usize;
                self.regs[index] = value;
            }
            0xA000 => {
                self.a000b = value;
                self.set_mirroring(cart, value);
            }
            0xA001 => self.a001b = value,
            _ => {}
        }
    }

    /// `$A000` mirroring latch (`$E000.7`/four-screen aware).
    pub fn set_mirroring(&self, cart: &mut CartData, value: u8) {
        if !self.fixed_mirroring {
            cart.mirroring = if (value & 1) != 0 {
                Mirroring::Horizontal
            } else {
                Mirroring::Vertical
            };
        }
    }

    /// Re-applies mirroring after a state load.
    pub fn apply_mirroring_after_load(&self, cart: &mut CartData) {
        self.set_mirroring(cart, self.a000b);
    }

    /// `$C000-$FFFF` IRQ register decode.
    pub fn irq_write(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0xC000 => self.irq_latch = value,
            0xC001 => {
                if let Some(irq) = &mut self.ax5202p {
                    irq.request(&mut self.irq_counter);
                } else {
                    self.irq_reload = true;
                }
            }
            0xE000 => {
                self.irq_asserted = false;
                self.irq_enabled = false;
            }
            0xE001 => self.irq_enabled = true,
            _ => {}
        }
    }

    /// A12 edge filter feeding the scanline counter.
    pub fn ppu_clock(&mut self, addr_bus: u16) {
        if let Some(irq) = &mut self.ax5202p {
            if irq.clock(addr_bus, &mut self.irq_counter, self.irq_latch, &mut self.irq_reload)
                && self.irq_enabled
            {
                self.irq_asserted = true;
            }
            return;
        }
        self.ppu_cycle += 1;
        if (addr_bus & 0x1000) != 0 {
            if self.ppu_cycle - self.last_a12_high_cycle >= 16 {
                self.clock_counter();
            }
            self.last_a12_high_cycle = self.ppu_cycle;
        }
    }

    /// Clocks the scanline IRQ counter once (one clock per PPU line).
    pub fn clock_counter(&mut self) {
        self.clock_counter_with_zero_reload(self.is_rev_b || self.irq_reload);
    }

    pub(crate) fn clock_counter_with_zero_reload(&mut self, irq_on_zero_reload: bool) {
        let old_counter = self.irq_counter;
        if old_counter == 0 || self.irq_reload {
            self.irq_counter = self.irq_latch;
            self.irq_reload = false;
        } else {
            self.irq_counter = self.irq_counter.wrapping_sub(1);
        }

        if (old_counter != 0 || irq_on_zero_reload)
            && self.irq_counter == 0
            && self.irq_enabled
        {
            self.irq_asserted = true;
        }
    }

    /// Serializes the core in canonical save-state order.
    pub fn save_state(&self, w: &mut StateWriter) {
        w.write_i32(self.bank_select);
        w.write_bytes(&self.regs);
        w.write_bytes(&self.exp);
        w.write_u8(self.a000b);
        w.write_u8(self.a001b);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_counter);
        w.write_bool(self.irq_reload);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.irq_asserted);
        w.write_i64(self.ppu_cycle);
        w.write_i64(self.last_a12_high_cycle);
        match &self.chr_ram {
            Some(ram) => {
                w.write_i32(ram.len() as i32);
                w.write_bytes(ram);
            }
            None => w.write_i32(0),
        }
        if let Some(irq) = &self.ax5202p {
            irq.save(w);
        }
    }

    /// Restores the state written by [`Mmc3Core::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.bank_select = r.read_i32()?;
        r.read_into(&mut self.regs)?;
        r.read_into(&mut self.exp)?;
        self.a000b = r.read_u8()?;
        self.a001b = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_counter = r.read_u8()?;
        self.irq_reload = r.read_bool()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_asserted = r.read_bool()?;
        self.ppu_cycle = r.read_i64()?;
        self.last_a12_high_cycle = r.read_i64()?;
        let chr_ram = r.read_sized_bytes()?;
        if !chr_ram.is_empty() {
            self.chr_ram = Some(chr_ram.to_vec());
        }
        if let Some(irq) = &mut self.ax5202p {
            irq.load(r, self.irq_reload)?;
        }
        Ok(())
    }
}

/// Board-specific hooks for MMC3 variant mappers.
pub trait Mmc3Variant: Send {
    /// Use the standard $A001 gate for the default $6000-$7FFF mapping.
    const TXROM_WRAM: bool = false;

    /// Number of pages seen by the fixed MMC3 slots before the outer latch.
    fn inner_prg_banks(&self, physical_banks: i32) -> i32 {
        physical_banks
    }

    /// PRG bank wrapper (`PWrap`).
    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        v & core.prg_and
    }

    /// CHR bank wrapper (`CWrap`); `phys` is the physical 1 KiB slot address.
    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        v & core.chr_and
    }

    /// Some boards connect all pattern slots to their own RAM.
    fn fixed_chr_ram(&self) -> bool {
        false
    }

    /// Whether this slot reads the board's CHR RAM instead of ROM.
    fn uses_chr_ram(&mut self, _core: &Mmc3Core, _bank: i32) -> bool {
        self.fixed_chr_ram()
    }

    /// `MapChr` override: `(bank, uses_chr_ram)` for the given pattern address.
    fn map_chr_override(&mut self, _core: &Mmc3Core, _addr: u16) -> Option<(i32, bool)> {
        None
    }

    /// Called after a `$8000-$BFFF` register write completed.
    fn after_cmd_write(&mut self, _core: &Mmc3Core, _cart: &mut CartData, _addr: u16) {}

    /// Called before a pattern write is committed (`before_ppu_write`).
    fn before_ppu_write(&mut self, _core: &Mmc3Core, _addr: u16) {}

    /// `PpuHook`: called for every pattern-fetch address the PPU presents.
    fn ppu_hook(&mut self, _core: &Mmc3Core, _addr: u16) {}

    /// `PpuHook` variant that may rewrite the cartridge's mirroring
    /// (TKS-style boards); called from `Mapper::ppu_clock` before the IRQ clock.
    fn ppu_clock_hook(&mut self, _core: &Mmc3Core, _cart: &mut CartData, _addr: u16) {}

    /// Returning true replaces the standard filtered A12 rising-edge clock.
    fn clock_irq_override(&mut self, _core: &mut Mmc3Core, _addr: u16, _ctx: &PpuBusCtx) -> bool {
        false
    }

    /// Side-effect-free nametable read for boards that own CIRAM.
    fn nt_peek(&self, _addr: u16) -> Option<u8> {
        None
    }

    /// Board-specific PRG mapping shared by instruction reads, reset vectors
    /// and debugger peeks. Return `None` for the standard MMC3 banks.
    fn peek_prg_override(&self, _core: &Mmc3Core, _cart: &CartData, _addr: u16) -> Option<u8> {
        None
    }

    /// Partially driven expansion reads or disconnected PRG sockets.
    fn open_bus_read(&self, _core: &Mmc3Core, _addr: u16, _open_bus: u8) -> Option<u8> {
        None
    }

    /// `HandlesNametables`: the board owns its 2 KiB nametable RAM.
    fn handles_nametables(&self) -> bool {
        false
    }

    /// `ReadNt` override (per-slot single-screen boards).
    fn read_nt_override(&mut self, _addr: u16) -> Option<u8> {
        None
    }

    /// `WriteNt` override.
    fn write_nt_override(&mut self, _addr: u16, _value: u8) -> bool {
        false
    }

    /// Physical RAM decoded by the board separately from cartridge RAM.
    fn extra_cpu_ram(&mut self) -> Option<(u16, &mut [u8])> {
        None
    }

    /// `WramEnabled`.
    fn wram_enabled(&self) -> bool {
        false
    }

    /// Whether the board decodes `$4020-$5FFF` (`CpuReadExp`).
    fn has_exp_reads(&self) -> bool {
        false
    }

    /// An unbuffered DIP port occupies $5000-$5FFF on some boards.
    fn dip_at_5000(&self) -> bool {
        false
    }

    /// `$8000-$BFFF` register decode; the default is a stock MMC3.
    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        core.default_cmd_write(cart, addr, value);
    }

    /// Complete `$8000-$FFFF` write decode override (bypasses the IRQ split).
    fn cpu_write_override(
        &mut self,
        _core: &mut Mmc3Core,
        _cart: &mut CartData,
        _addr: u16,
        _value: u8,
    ) -> bool {
        false
    }

    /// Complete CHR read override.
    fn ppu_read_override(
        &mut self,
        _core: &Mmc3Core,
        _cart: &CartData,
        _addr: u16,
    ) -> Option<u8> {
        None
    }

    /// Complete CHR write override (returns `true` when handled).
    fn ppu_write_override(
        &mut self,
        _core: &Mmc3Core,
        _cart: &mut CartData,
        _addr: u16,
        _value: u8,
    ) -> bool {
        false
    }

    /// `$6000-$7FFF` read.
    fn read_wram(&self, core: &Mmc3Core, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        if Self::TXROM_WRAM && !core.wram_access(cart, false) {
            return open_bus;
        }
        cart.wram
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    /// `$6000-$7FFF` write.
    fn write_wram(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) {
        if Self::TXROM_WRAM && !core.wram_access(cart, true) {
            return;
        }
        let index = usize::from(addr & 0x1FFF);
        if index < cart.wram.len() {
            cart.wram[index] = value;
        }
    }

    /// `$4020-$5FFF` read (`CpuReadExp`); the default is open bus.
    fn read_exp(&self, _core: &Mmc3Core, _cart: &CartData, _addr: u16) -> u8 {
        0xFF
    }

    /// `$4020-$5FFF` write (`CpuWriteExp`).
    fn write_exp(
        &mut self,
        _core: &mut Mmc3Core,
        _cart: &mut CartData,
        _addr: u16,
        _value: u8,
    ) {
    }

    /// `OnPowerOn` hook (after the core registers reset).
    fn on_power_on(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData) {}

    /// `OnReset` hook.
    fn on_reset(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData) {}

    /// `OnStateLoaded` hook.
    fn on_state_loaded(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData) {}

    /// `HardResetProgramCounter`.
    fn hard_reset_pc(&self) -> Option<u16> {
        None
    }

    /// Selects the alternate MMC6/MMC3-rev-A IRQ revision.
    fn set_mmc6_mode(&mut self, _core: &mut Mmc3Core, _on: bool) {}

    /// `SaveExtra`.
    fn save_extra(&self, _w: &mut StateWriter) {}

    /// `LoadExtra`.
    fn load_extra(&mut self, _r: &mut StateReader<'_>) -> EmuResult<()> {
        Ok(())
    }

    /// Board-private battery regions.
    fn battery_blocks(&self) -> Vec<Vec<u8>> {
        Vec::new()
    }

    /// Restores board-private battery regions.
    fn set_battery_blocks(&mut self, _blocks: &[Vec<u8>]) {}
}

/// An MMC3-compatible board: the shared core plus a board-specific variant.
#[derive(Clone, Debug)]
pub struct Mmc3Board<V: Mmc3Variant> {
    core: Mmc3Core,
    variant: V,
}

impl<V: Mmc3Variant> Mmc3Board<V> {
    /// Creates a board around the given variant.
    pub fn new(cart: &CartData, variant: V) -> Mmc3Board<V> {
        Mmc3Board {
            core: Mmc3Core::new(cart),
            variant,
        }
    }

    /// The shared register/IRQ state.
    pub fn core(&self) -> &Mmc3Core {
        &self.core
    }

    /// Mutable access to the shared register/IRQ state.
    pub fn core_mut(&mut self) -> &mut Mmc3Core {
        &mut self.core
    }

    /// The board-specific variant.
    pub fn variant(&self) -> &V {
        &self.variant
    }

    /// Mutable access to the board-specific variant.
    pub fn variant_mut(&mut self) -> &mut V {
        &mut self.variant
    }

    fn resolve_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let banks = self.core.prg_banks8(cart);
        let inner = self.core.prg_bank(addr, self.variant.inner_prg_banks(banks));
        let bank = self.variant.p_wrap(&self.core, inner);
        let bank = positive_modulo(bank, banks);
        prg_at(cart, (bank * 8192) as usize | usize::from(addr & 0x1FFF))
    }

    fn map_chr(&mut self, addr: u16) -> (i32, bool) {
        if let Some(v) = self.variant.map_chr_override(&self.core, addr) {
            return v;
        }
        let slot = i32::from(addr >> 10);
        let bank = self.core.chr_bank(addr);
        // The wrappers receive the destination PPU slot, matching the address
        // `slot * 0x400` is the logical PPU address; `physical_slot` is
        // only the register-selection side of the A12 swap.
        let bank = self.variant.c_wrap(&self.core, slot * 0x400, bank);
        let ram = self.variant.uses_chr_ram(&self.core, bank);
        (bank, ram)
    }

    fn resolve_chr(&mut self, cart: &CartData, addr: u16) -> u8 {
        let addr = addr & 0x1FFF;
        let (bank, ram) = self.map_chr(addr);
        let index = (positive_modulo(bank, self.core.chr_banks1(cart)) * 1024) as usize
            | usize::from(addr & 0x3FF);
        if ram {
            // CHR-RAM boards wrap by the RAM size (mappers 199/195 use more
            // than the classic 2 KiB window)
            let Some(chr_ram) = self.core.chr_ram.as_ref() else {
                return 0xFF;
            };
            let banks = i32::max(1, chr_ram.len() as i32 / 1024);
            let ram_index = (positive_modulo(bank, banks) * 1024) as usize
                | usize::from(addr & 0x3FF);
            return chr_ram.get(ram_index).copied().unwrap_or(0xFF);
        }
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn write_chr(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let addr = addr & 0x1FFF;
        let (bank, ram) = self.map_chr(addr);
        if ram {
            let Some(chr_ram) = self.core.chr_ram.as_mut() else {
                return;
            };
            let banks = i32::max(1, chr_ram.len() as i32 / 1024);
            let ram_index = (positive_modulo(bank, banks) * 1024) as usize
                | usize::from(addr & 0x3FF);
            if ram_index < chr_ram.len() {
                chr_ram[ram_index] = value;
            }
            return;
        }
        if cart.chr_is_ram {
            let index = (positive_modulo(bank, self.core.chr_banks1(cart)) * 1024) as usize
                | usize::from(addr & 0x3FF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }
}

impl<V: Mmc3Variant> Mapper for Mmc3Board<V> {
    fn private_chr_ram(&self) -> Option<&[u8]> {
        self.core.chr_ram.as_deref()
    }

    fn private_chr_ram_mut(&mut self) -> Option<&mut [u8]> {
        self.core.chr_ram.as_deref_mut()
    }

    fn private_chr_ram_is_auxiliary(&self) -> bool {
        !self.variant.fixed_chr_ram()
    }

    fn irq_line(&self) -> bool {
        self.core.irq_line()
    }

    fn wants_cpu_tick(&self) -> bool {
        self.core.ax5202p.is_some()
    }

    fn cpu_tick(&mut self, _: &mut CartData, _: &CpuBusCtx) {
        if let Some(irq) = &mut self.core.ax5202p {
            irq.tick();
        }
    }

    fn has_exp_reads(&self) -> bool {
        self.variant.has_exp_reads() || self.variant.dip_at_5000()
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        if !self.variant.dip_at_5000() {
            return false;
        }
        self.core.exp[7] = value;
        cart.dip_switch = value;
        true
    }

    fn handles_nametables(&self) -> bool {
        self.variant.handles_nametables()
    }

    // MMC3 WRAM is mapper-owned so variants can replace the $6000-$7FFF
    // handler without the bus writing Cart.Wram first.
    fn extra_cpu_ram(&mut self) -> Option<(u16, &mut [u8])> {
        self.variant.extra_cpu_ram()
    }

    fn wram_enabled(&self) -> bool {
        self.variant.wram_enabled()
    }

    fn hard_reset_pc(&self, _cart: &CartData) -> Option<u16> {
        self.variant.hard_reset_pc()
    }

    fn set_mmc6_mode(&mut self, on: bool) {
        self.variant.set_mmc6_mode(&mut self.core, on);
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.a000b = u8::from(cart.mirroring == Mirroring::Horizontal);
        self.core.a001b = if V::TXROM_WRAM { 0x80 } else { 0 };
        self.core.reset_regs();
        self.core.exp.fill(0);
        if self.variant.dip_at_5000() {
            self.core.exp[7] = cart.dip_switch;
        }
        self.variant.on_power_on(&mut self.core, cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        if self.core.ax5202p.is_some() {
            self.core.irq_asserted = false;
        } else if matches!((cart.mapper_number, cart.submapper), (4 | 118 | 119, 0)) {
            // A console reset does not select new PRG/CHR banks on TxROM.
            self.core.reset_irq();
        } else {
            self.core.reset_regs();
        }
        self.variant.on_reset(&mut self.core, cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return self.variant.read_wram(&self.core, cart, addr, ctx.open_bus);
        }
        if let Some(v) = self.variant.open_bus_read(&self.core, addr, ctx.open_bus) {
            return v;
        }
        if let Some(v) = self.variant.peek_prg_override(&self.core, cart, addr) {
            return v;
        }
        self.resolve_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            self.variant.write_wram(&mut self.core, cart, addr, value);
            return;
        }
        if self
            .variant
            .cpu_write_override(&mut self.core, cart, addr, value)
        {
            return;
        }
        if addr < 0xC000 {
            self.variant.cmd_write(&mut self.core, cart, addr, value);
            self.variant.after_cmd_write(&self.core, cart, addr);
        } else {
            self.core.irq_write(addr, value);
        }
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.variant.read_wram(&self.core, cart, addr, ctx.open_bus)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.variant.write_wram(&mut self.core, cart, addr, val);
    }

    fn peek_cpu_exp(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.variant.dip_at_5000() {
            return if addr >= 0x5000 { cart.dip_switch } else { ctx.open_bus };
        }
        self.variant.open_bus_read(&self.core, addr, ctx.open_bus)
            .unwrap_or_else(|| self.variant.read_exp(&self.core, cart, addr))
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.variant.write_exp(&mut self.core, cart, addr, val);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        if !ctx.display_only {
            self.variant.ppu_hook(&self.core, addr);
        }
        if let Some(v) = self.variant.ppu_read_override(&self.core, cart, addr) {
            return v;
        }
        self.resolve_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.variant.ppu_hook(&self.core, addr);
        self.variant.before_ppu_write(&self.core, addr);
        if self
            .variant
            .ppu_write_override(&self.core, cart, addr, value)
        {
            return;
        }
        self.write_chr(cart, addr, value);
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.variant.nt_peek(addr).unwrap_or(0)
    }

    fn read_nt(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        if let Some(v) = self.variant.read_nt_override(addr) {
            return v;
        }
        <Self as Mapper>::peek_nt(self, cart, addr, ctx)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        self.variant.write_nt_override(addr, value);
    }

    fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        self.variant.ppu_clock_hook(&self.core, cart, addr_bus);
        if self.variant.clock_irq_override(&mut self.core, addr_bus, ctx) {
            return;
        }
        self.core.ppu_clock(addr_bus);
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        self.variant.battery_blocks()
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        self.variant.set_battery_blocks(blocks);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save_state(w);
        self.variant.save_extra(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load_state(r)?;
        if self.variant.dip_at_5000() {
            cart.dip_switch = self.core.exp[7];
        }
        self.core.set_mirroring(cart, self.core.a000b);
        self.variant.load_extra(r)?;
        self.variant.on_state_loaded(&mut self.core, cart);
        Ok(())
    }
}

/// Rounds a bank count up to the next power of two and returns its mask.
pub fn bank_mask(count: i32) -> i32 {
    let mut mask = 1;
    while mask < count {
        mask <<= 1;
    }
    mask - 1
}

/// Modulo that never returns a negative value.
pub fn positive_modulo(value: i32, divisor: i32) -> i32 {
    let result = value % divisor;
    if result < 0 {
        result + divisor
    } else {
        result
    }
}

fn prg_at(cart: &CartData, index: usize) -> u8 {
    cart.prg.get(index).copied().unwrap_or(0)
}
