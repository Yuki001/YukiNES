//! CPU bus: RAM, PPU registers, APU/IO and the cartridge.
//!
//! The CPU is stored as a sibling of `Bus` in `MachineCore` to avoid
//! sibling inside [`crate::machine_core::MachineCore`]; the `$4014` OAM DMA
//! request is a deferred slot (`oam_dma_request`) that the CPU consumes right
//! after the write, and the PPU owns its own `/NMI` line.

use crate::apu::Apu;
use crate::audio::epsm::Epsm;
use crate::error::EmuResult;
use crate::input::InputPorts;
use crate::machine::Machine;
use crate::mappers::{BusTransfer, CpuBusCtx, PpuBusCtx, TransferSource};
use crate::ppu::Ppu;
use crate::rom::cheats::CheatPatcher;
use crate::rom::{Cartridge, ConsoleKind, GameGenieBios, RomQuirk};
use crate::savestate::{StateReader, StateWriter};
use crate::vt::{ppu_ext, VtCapabilities, VtRegFile};

mod um6578;
pub(crate) mod vt369;

#[derive(Clone, Copy)]
enum MapperPpuClock {
    Off,
    EveryDot,
    HBlank,
    Switched,
}

/// Machine bus.
pub struct Bus {
    pub ram: Box<[u8]>,
    um6578: Option<Box<um6578::Um6578>>,
    pub ram_mask: u16,
    pub(crate) playchoice_frames: Option<u32>,
    pub(crate) coin_held: bool,
    pub vt_regs: Option<Box<VtRegFile>>,
    pub(crate) vt_dma_control: Option<u8>,
    pub ppu: Ppu,
    pub apu: Apu,
    pub epsm: Option<Box<Epsm>>,
    pub cart: Cartridge,
    /// Fixed wiring (or constructor default) before any runtime latch writes.
    pub(crate) power_on_mirroring: crate::ppu::Mirroring,
    pub game_genie: Option<GameGenieBios>,
    pub input: InputPorts,
    /// External data bus (updated by CPU and DMA accesses).
    pub open_bus: u8,
    /// Internal data bus (updated by CPU accesses only).
    pub internal_bus: u8,
    /// CPU address bus: the address of the access the CPU is currently
    /// performing. DMA halt/dummy cycles re-read this address.
    pub cpu_address_bus: u16,
    /// True while OAM DMA is running (for `$4016`/`$4017` bus-conflict masking).
    pub oam_dma_active: bool,
    /// Deferred `$4014` request consumed by the CPU right after the write.
    pub oam_dma_request: Option<u8>,
    pub machine: Machine,
    /// True when the mapper decodes reads in `$4020-$5FFF`.
    pub mapper_has_exp_reads: bool,
    /// True when the mapper replaces the `$4016`/`$4017` read path.
    pub mapper_remaps_ports: bool,
    /// True when the mapper rewrites instruction opcodes after the fetch.
    pub mapper_opcode_hook: bool,
    /// True when the mapper decodes the `$2010-$201F` register window.
    pub mapper_handles_ppu_regs: bool,
    /// True when the mapper wraps the `$4000-$401F` APU/IO registers.
    pub mapper_handles_apu: bool,
    /// True when the mapper moves bytes through its own DMA engine.
    pub mapper_bus_engine: bool,
    mapper_ppu_clock: MapperPpuClock,
    /// True when the mapper snoops `$2000-$3FFF` writes (including OAM DMA).
    mapper_observes_ppu_writes: bool,
    /// True when the loaded board is the FDS RAM adapter (mapper 20).
    is_fds: bool,
    /// Protection byte counter for VS System protection boards (RBI/TKO).
    pub(crate) vs_protection_counter: u8,
    /// Toggle latch for VS Super Xevious `$5567` protection reads.
    pub(crate) vs_xev_select: bool,
    pub(crate) vs: crate::vs_dual::VsPort,
    // ---- legacy save-state slots (kept for byte-compatible layouts) ----
    pub(crate) oam_dma_page: u8,
    pub(crate) oam_dma_pending: bool,
    pub(crate) dmc_dma_requested: bool,
    /// True when the last DMA fetch drove a real value onto the bus.
    data_pins_not_floating: bool,
}

impl Bus {
    /// Creates a bus around a cartridge, powering the board on.
    pub fn new(cart: Cartridge, game_genie: Option<GameGenieBios>, machine: Machine) -> Bus {
        let kind = cart.data.console_kind;
        let caps = VtCapabilities::for_console(kind);
        let um = kind == ConsoleKind::Um6578;
        let mut bus = Bus {
            ram: vec![0; if um { 0x2000 } else { 0x1000 }].into_boxed_slice(),
            um6578: um.then(Box::default),
            playchoice_frames: (kind == ConsoleKind::PlayChoice10).then_some(0),
            coin_held: false,
            ram_mask: if um {
                0x1fff
            } else if caps.ram_4k {
                0x0FFF
            } else {
                0x07FF
            },
            vt_regs: caps
                .onebus_ppu
                .then(|| Box::new(VtRegFile::for_console(kind))),
            vt_dma_control: (caps.dual_apu || caps.vt32_adpcm_alu || caps.vt369_spu_and_modes)
                .then_some(0),
            ppu: Ppu::new(machine),
            apu: Apu::new(),
            epsm: (kind == ConsoleKind::Epsm).then(Box::default),
            power_on_mirroring: cart.data.mirroring,
            cart,
            game_genie,
            input: InputPorts::new(),
            open_bus: 0,
            internal_bus: 0,
            cpu_address_bus: 0,
            oam_dma_active: false,
            oam_dma_request: None,
            machine,
            mapper_has_exp_reads: false,
            mapper_remaps_ports: false,
            mapper_opcode_hook: false,
            mapper_handles_ppu_regs: false,
            mapper_handles_apu: false,
            mapper_bus_engine: false,
            mapper_ppu_clock: MapperPpuClock::Off,
            mapper_observes_ppu_writes: false,
            is_fds: false,
            vs_protection_counter: 0,
            vs_xev_select: false,
            vs: crate::vs_dual::VsPort::default(),
            oam_dma_page: 0,
            oam_dma_pending: false,
            dmc_dma_requested: false,
            data_pins_not_floating: false,
        };
        bus.apu.machine = machine;
        bus.mapper_ppu_clock = if bus.cart.data.plug_through.is_some() {
            MapperPpuClock::EveryDot
        } else if !bus.cart.mapper.observes_ppu_bus() {
            MapperPpuClock::Off
        } else if bus.cart.mapper.switches_ppu_clock() {
            MapperPpuClock::Switched
        } else if bus.cart.mapper.clocks_only_on_hblank() {
            MapperPpuClock::HBlank
        } else {
            MapperPpuClock::EveryDot
        };
        bus.mapper_observes_ppu_writes = bus.cart.mapper.observes_ppu_writes();
        if kind == ConsoleKind::Vt01Stn {
            bus.ppu.use_stn_palette();
        }
        if caps.bpp4_ext_palette {
            bus.ppu.enable_extended_palette();
        }
        if bus.cart.data.input_device == 0x1d {
            bus.ppu.shutter = Some(Box::default());
        }
        if um {
            bus.ppu.um6578 = Some(Box::default());
            bus.reset_um6578();
        }
        if caps.vt369_palette {
            bus.ppu.enable_vt369();
            bus.vt_regs.as_mut().unwrap().vt369 = Some(Box::default());
        }
        if caps.dual_apu {
            bus.apu.enable_onebus();
        }
        if caps.vt32_adpcm_alu {
            bus.apu.enable_vt32();
        }
        bus.apu.exp_audio_clock = bus.cart.mapper.wants_audio_clock();
        bus.apu.exp_audio_frame_clock = bus.cart.mapper.wants_audio_frame_clock();
        bus.mapper_has_exp_reads = bus.cart.mapper.has_exp_reads();
        bus.mapper_remaps_ports = bus.cart.mapper.remaps_controller_ports();
        bus.mapper_opcode_hook = bus.cart.mapper.has_opcode_fetch_hook();
        bus.mapper_handles_ppu_regs = bus.cart.mapper.handles_ppu_regs();
        bus.mapper_handles_apu = bus.cart.mapper.handles_apu_regs();
        bus.mapper_bus_engine = bus.cart.mapper.has_bus_engine();
        bus.is_fds = bus.cart.data.mapper_number == 20;
        bus.cart.power_on();
        // A few conversions enable CPU interrupts before touching $4017
        // and acknowledge only the cartridge IRQ. Limit the bootstrap
        // setting to those exact images so ordinary consoles keep frame IRQs.
        if bus.cart.data.quirk == RomQuirk::InhibitBootFrameIrq
            || bus.cart.mapper.inhibit_frame_irq_on_boot()
        {
            bus.apu.write_register(0x4017, 0x40);
        }
        bus.reset_vt(true);
        for (addr, value) in bus.cart.mapper.power_on_ram_pokes().to_vec() {
            bus.ram[(addr & bus.ram_mask) as usize] = value;
        }
        bus
    }

    /// Changes the region/timing mode and propagates it to PPU and APU.
    pub fn set_machine(&mut self, machine: Machine) {
        if let Some(epsm) = &mut self.epsm {
            epsm.change_region(self.machine, machine);
        }
        self.machine = machine;
        self.ppu.machine = machine;
        self.apu.machine = machine;
        self.apu.set_onebus_region(machine);
    }

    fn cpu_ctx(&self, cpu_cycle: i64) -> CpuBusCtx {
        CpuBusCtx {
            open_bus: self.open_bus,
            machine: self.machine,
            cpu_cycle,
            vs_coin: self.input.vs_coin,
            mic_active: self.input.mic_active,
            tape_in: self.input.tape_in(),
            pad1: self.input.controller1.live_state(),
            vt_mouse: self.input.vt_mouse.unwrap_or_default(),
        }
    }

    /// CPU-visible internal RAM size, with mirrors excluded.
    pub fn ram_len(&self) -> usize {
        if self.um6578.is_some() {
            self.ram.len()
        } else {
            usize::from(self.ram_mask) + 1
        }
    }

    #[inline]
    fn mapper_owns_ram_mirror(&self, addr: u16) -> bool {
        // Mapper overlays only replace mirrors of the first 2 KiB.
        addr >= 0x0800
            && self.ram_mask == 0x07FF
            && ((addr < 0x1000 && self.cart.mapper.handles_cpu_ram_window())
                || self.cart.mapper.handles_cpu_ram_window_2k())
    }

    pub(crate) fn reset_vt(&mut self, hard: bool) {
        if let Some(regs) = self.vt_regs.as_deref_mut() {
            let Cartridge { data, mapper } = &mut self.cart;
            mapper.reset_vt(data, regs, hard);
            self.reset_vt_runtime();
        }
    }

    pub(crate) fn reset_vt_runtime(&mut self) {
        self.vt_dma_control = self.vt_dma_control.map(|_| 0);
        self.oam_dma_request = None;
        if self.vt_regs.is_some() {
            self.mapper_opcode_hook = self.cart.data.submapper >= 12;
        }
        self.reset_vt32_encryption();
        self.reset_vt369();
        self.cpu_address_bus = 0;
        self.data_pins_not_floating = false;
    }

    pub(crate) fn reset_vt32_encryption(&mut self) {
        if let Some(encryption) = self
            .vt_regs
            .as_deref_mut()
            .and_then(|regs| regs.vt32_encryption.as_mut())
        {
            *encryption = Default::default();
            self.mapper_opcode_hook = true;
        }
    }

    fn read_ppu_register(&mut self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(regs) = self.vt_regs.as_deref() {
            let kind = self.cart.data.console_kind;
            let addr = ppu_ext::register_address(kind, addr);
            if kind == ConsoleKind::Vt369 && addr <= 0x2008 {
                return self.ppu.vt369_read_register(
                    addr,
                    &mut self.cart,
                    self.game_genie.as_ref(),
                    regs,
                );
            }
            if addr <= 0x2007
                || kind == ConsoleKind::Vt02
                || (self.vt_dma_control.is_some() && addr == 0x201F)
            {
                return self.ppu.read_register_vt(
                    (addr - 0x2000).min(0xFF) as u8,
                    &mut self.cart,
                    self.game_genie.as_ref(),
                    regs,
                );
            }
            let Cartridge { data, mapper } = &mut self.cart;
            return mapper.cpu_read_vt(data, addr, ctx, regs);
        }
        let value = self.ppu
            .read_register((addr & 7) as u8, &mut self.cart, self.game_genie.as_ref());
        if addr == 0x2002 && value & 0x80 != 0 {
            self.cart.mapper.on_ppustatus_vblank_read();
        }
        value
    }

    fn read_expansion<const CPU_ACCESS: bool>(&mut self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.cart.data.console_type == 1 && matches!(self.cart.data.vs_hardware_type, 1..=3) {
            if let Some(value) = self.read_vs_protection(addr) {
                return value;
            }
        }
        if let Some(regs) = self.vt_regs.as_deref() {
            if let Some(value) = self.read_vt369(addr) {
                return value;
            }
            let casino_poll = CPU_ACCESS
                && addr == 0x410F
                && regs.reg4100[13] & 0xc0 == 0x80
                && self.input.casino_iop3().is_some();
            if let Some(value) = self.vt_port(addr, regs) {
                if casino_poll {
                    self.input.mark_polled();
                }
                return value;
            }
            if CPU_ACCESS && self.cart.mapper.read_is_input_poll(&self.cart.data, addr) {
                self.input.mark_polled();
            }
            let Cartridge { data, mapper } = &mut self.cart;
            mapper.cpu_read_vt(data, addr, ctx, regs)
        } else if self.mapper_has_exp_reads {
            if CPU_ACCESS && self.cart.mapper.read_is_input_poll(&self.cart.data, addr) {
                self.input.mark_polled();
            }
            self.cart.cpu_read_exp(addr, ctx)
        } else {
            self.open_bus
        }
    }

    fn vt_port(&self, addr: u16, regs: &VtRegFile) -> Option<u8> {
        if let Some(value) = self.apu.read_vt32_register(addr) {
            return Some(value);
        }
        match addr {
            0x4035 => self.apu.read_onebus_status(),
            0x410F if regs.reg4100[13] & 0xc0 == 0x80 => {
                let value = regs.read_gpio(1);
                Some(self.input.casino_iop3().map_or(value, |lines| (value & 15) | lines))
            }
            0x410E | 0x410F => Some(regs.read_gpio(usize::from(addr & 1))),
            0x4119 => Some(if self.machine == Machine::Ntsc { 0 } else { 0x18 }),
            _ => None,
        }
    }

    fn read_prg(&mut self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(regs) = self.vt_regs.as_deref() {
            let Cartridge { data, mapper } = &mut self.cart;
            mapper.cpu_read_vt(data, addr, ctx, regs)
        } else {
            self.cart.cpu_read(addr, ctx)
        }
    }

    /// Dispatches a full-width address to the VT mapper hook when present.
    fn write_vt(&mut self, addr: u16, value: u8, ctx: &CpuBusCtx) -> bool {
        let Some(regs) = self.vt_regs.as_deref_mut() else {
            return false;
        };
        let Cartridge { data, mapper } = &mut self.cart;
        if addr == 0x411E {
            if let Some(encryption) = &mut regs.vt32_encryption {
                encryption.write(value);
            }
        }
        match (data.console_kind, data.submapper, addr) {
            (ConsoleKind::Vt02 | ConsoleKind::Vt03 | ConsoleKind::Vt09, 12 | 14, 0x411C) => {
                self.mapper_opcode_hook = value & 0x40 != 0
            }
            (
                ConsoleKind::Vt02 | ConsoleKind::Vt03 | ConsoleKind::Vt09 | ConsoleKind::Vt369,
                13 | 15,
                0x4169,
            ) => self.mapper_opcode_hook = value & 1 == 0,
            _ => {}
        }
        mapper.cpu_write_vt(data, addr, value, ctx, regs);
        regs.update_relative8k();
        true
    }

    /// Board post-processing of a `$4000-$401F` read.
    #[inline]
    fn mapper_apu_read(&mut self, addr: u16, value: u8) -> u8 {
        let Cartridge { data, mapper } = &mut self.cart;
        mapper.cpu_read_apu_reg(data, addr, value)
    }

    /// Transforms a fetched instruction opcode (OneBus scrambling).
    #[inline]
    pub fn decrypt_opcode(&mut self, opcode: u8) -> u8 {
        if !self.mapper_opcode_hook {
            return opcode;
        }
        if self.vt_regs.is_some() {
            return self.decrypt_vt_opcode(opcode);
        }
        self.cart.mapper.decrypt_opcode(opcode)
    }

    #[inline(never)]
    fn decrypt_vt_opcode(&mut self, opcode: u8) -> u8 {
        if let Some(encryption) = self
            .vt_regs
            .as_deref_mut()
            .and_then(|regs| regs.vt32_encryption.as_mut())
        {
            return encryption.fetch_opcode(opcode);
        }
        let swap = |a: u8, b: u8| ((opcode >> a) ^ (opcode >> b)) & 1;
        match self.cart.data.submapper {
            12 => opcode ^ (swap(1, 2) * 0x06) ^ (swap(6, 7) * 0xC0),
            13 => opcode ^ (swap(1, 4) * 0x12),
            14 => opcode ^ (swap(6, 7) * 0xC0),
            _ => opcode ^ (swap(5, 6) * 0x60),
        }
    }

    /// Runs the byte moves a board DMA engine queued during a bus access.
    fn transfer_ppu_read(&mut self, addr: u16) -> u8 {
        match addr & 0x3FFF {
            a @ 0..=0x1FFF => self.cart.ppu_read(a, &PpuBusCtx::default()),
            a => self.peek_nametable(a),
        }
    }

    fn transfer_ppu_write(&mut self, addr: u16, value: u8) {
        match addr & 0x3FFF {
            a @ 0..=0x1FFF => self.cart.ppu_write(a, value, &PpuBusCtx::default()),
            a => self.ppu.poke_nametable(&mut self.cart, self.game_genie.as_ref(), a, value),
        }
    }

    fn run_bus_transfer(&mut self, transfer: BusTransfer, cpu_cycle: i64) {
        // The engine owns the bus until completion. Transfers may overwrite
        // their own registers, but cannot start a nested transfer.
        self.mapper_bus_engine = false;
        for offset in 0..transfer.length {
            if transfer.memory_only {
                let valid = |start: u16, ppu: bool| {
                    start.checked_add(offset).is_some_and(|a| {
                        if ppu { a < 0x4000 } else { !(0x2000..=0x407F).contains(&a) }
                    })
                };
                let source_ok = match transfer.source {
                    TransferSource::Cpu(a) => valid(a, false),
                    TransferSource::Ppu(a) => valid(a, true),
                    TransferSource::Fill(_) => true,
                };
                if !source_ok || !valid(transfer.target, transfer.to_ppu) {
                    continue;
                }
            }
            let value = match transfer.source {
                TransferSource::Cpu(a) => self.dma_cpu_read(a.wrapping_add(offset), cpu_cycle),
                TransferSource::Ppu(a) => self.transfer_ppu_read(a.wrapping_add(offset)),
                TransferSource::Fill(v) => v,
            };
            let target = transfer.target.wrapping_add(offset);
            if transfer.to_ppu {
                self.transfer_ppu_write(target, value);
            } else {
                self.cpu_write(target, value, cpu_cycle);
            }
        }
        self.mapper_bus_engine = true;
    }

    fn run_mapper_bus_engine(&mut self, addr: u16, cpu_cycle: i64) {
        if let Some(transfer) = self.cart.mapper.bus_transfer(addr) {
            self.run_bus_transfer(transfer, cpu_cycle);
        }
        loop {
            let request = self.cart.mapper.take_dma_request();
            let Some((base, count, register)) = request else {
                break;
            };
            for index in 0..count {
                let addr = base.wrapping_add(index);
                let value = self.dma_cpu_read(addr, cpu_cycle);
                self.ppu.write_register(
                    register & 7,
                    value,
                    &mut self.cart,
                    self.game_genie.as_ref(),
                );
            }
        }
        if let Some(level) = self.cart.mapper.take_pcm_sample() {
            self.apu.write_register(0x4011, level);
        }
    }

    /// Side-effect-free CPU read used by the `/RESET` vector fetch.
    ///
    /// This core performs the reset-vector fetch eagerly while powering on,
    /// whereas the reference reads it lazily from the first instruction fetch.
    /// Probing instead keeps read-sensitive boards (mapper 554's bank-on-read,
    /// the Game Doctor's one-shot trainer trampoline) in the same observable
    /// state the reference has before any CPU cycle runs.
    pub fn peek_cpu(&self, addr: u16, cpu_cycle: i64) -> u8 {
        if let Some(value) = self.peek_device(addr) {
            return value;
        }
        if let Some(value) = self.read_vt369(addr) {
            return value;
        }
        if addr < 0x2000 {
            self.ram[(addr & self.ram_mask) as usize]
        } else if addr >= 0x8000 {
            let ctx = self.cpu_ctx(cpu_cycle);
            self.cart.peek_cpu(addr, &ctx)
        } else if (0x4020..0x6000).contains(&addr) {
            self.peek(addr)
        } else {
            self.open_bus
        }
    }

    /// IRQ line shared by the APU, EPSM and cartridge mapper.
    pub fn irq_line(&self) -> bool {
        self.apu.irq_line()
            || self.vs.irq
            || self.um6578_input_irq() != 0
            || self.epsm.as_deref().is_some_and(Epsm::irq_pending)
            || self
                .cart
                .data
                .plug_through
                .as_ref()
                .is_some_and(|dev| dev.irq_line())
            || (self.game_genie.as_ref().map(|g| g.booting()) != Some(true) && self.cart.irq_line())
    }

    /// CPU read.
    #[inline]
    pub fn cpu_read(&mut self, addr: u16, cpu_cycle: i64) -> u8 {
        if self.is_vt369() {
            self.cpu_read_with_access::<true, true>(addr, cpu_cycle)
        } else {
            self.cpu_read_with_access::<false, true>(addr, cpu_cycle)
        }
    }

    /// Bus DMA read using the CPU address map without counting as a CPU input poll.
    #[inline]
    pub(crate) fn dma_cpu_read(&mut self, addr: u16, cpu_cycle: i64) -> u8 {
        if self.is_vt369() {
            self.cpu_read_with_access::<true, false>(addr, cpu_cycle)
        } else {
            self.cpu_read_with_access::<false, false>(addr, cpu_cycle)
        }
    }

    #[inline]
    pub(crate) fn cpu_read_inner<const VT369: bool>(&mut self, addr: u16, cpu_cycle: i64) -> u8 {
        self.cpu_read_with_access::<VT369, true>(addr, cpu_cycle)
    }

    #[inline]
    pub(crate) fn dma_cpu_read_inner<const VT369: bool>(
        &mut self,
        addr: u16,
        cpu_cycle: i64,
    ) -> u8 {
        self.cpu_read_with_access::<VT369, false>(addr, cpu_cycle)
    }

    #[inline]
    fn cpu_read_with_access<const VT369: bool, const CPU_ACCESS: bool>(
        &mut self,
        addr: u16,
        cpu_cycle: i64,
    ) -> u8 {
        self.cpu_address_bus = addr;
        // Zero page and stack always address internal RAM. Only the mirror
        // windows involve mapper routing, and RAM cheats need the full path.
        let value = if addr < 0x0800 && self.cart.data.cheats.is_empty() {
            self.ram[(addr & self.ram_mask) as usize]
        } else if addr >= 0x8000
            && !self.is_fds
            && self.vt_regs.is_none()
            && self.game_genie.is_none()
            && self.cart.data.plug_through.is_none()
            && self.cart.data.cheats.is_empty()
        {
            let ctx = self.cpu_ctx(cpu_cycle);
            self.cart.cpu_read(addr, &ctx)
        } else {
            return self.cpu_read_mapped::<VT369, CPU_ACCESS>(addr, cpu_cycle);
        };
        self.open_bus = value;
        self.internal_bus = value;
        value
    }

    fn cpu_read_mapped<const VT369: bool, const CPU_ACCESS: bool>(
        &mut self,
        addr: u16,
        cpu_cycle: i64,
    ) -> u8 {
        let ctx = self.cpu_ctx(cpu_cycle);
        let mut v;
        if addr == 0xfffa {
            if let Some(device) = &mut self.cart.data.plug_through {
                device.nmi_vector();
            }
        }
        if let Some(value) = self.read_device::<CPU_ACCESS>(addr) {
            v = value;
        } else if VT369 && matches!(addr, 0x1000..=0x1FFF | 0x3000..=0x3FFF) {
            v = self.read_vt369(addr).unwrap();
        } else if addr < 0x2000 {
            v = if self.mapper_owns_ram_mirror(addr) {
                self.cart.cpu_read_ram_window(addr)
            } else {
                self.ram[(addr & self.ram_mask) as usize]
            };
        } else if addr < 0x4000 {
            v = self.read_ppu_register(addr, &ctx);
        } else if addr == 0x4015 {
            // reading $4015 does not update either data bus
            let v = self.apu.read_status(self.internal_bus);
            return if self.mapper_handles_apu {
                self.mapper_apu_read(addr, v)
            } else {
                v
            };
        } else if addr == 0x4016 || addr == 0x4017 {
            if CPU_ACCESS && self.vs.secondary {
                if self.cart.data.vs_hardware_type == 5 {
                    self.vs.record_poll(cpu_cycle);
                }
            } else if CPU_ACCESS {
                self.input.mark_polled();
            }
            let remapped = if self.mapper_remaps_ports {
                self.cart
                    .mapper
                    .cpu_read_controller(addr, self.input.controller1.live_state())
            } else {
                None
            };
            v = match remapped {
                Some(value) => value,
                None => {
                    let scanline = self.ppu.scanline;
                    if addr == 0x4016 {
                        self.vs.status(self.input.read_4016(
                            self.open_bus,
                            &self.cart.data,
                            scanline,
                            &self.ppu.framebuffer[..],
                        ))
                    } else {
                        self.input.read_4017(
                            self.open_bus,
                            &self.cart.data,
                            scanline,
                            &self.ppu.framebuffer[..],
                        )
                    }
                }
            };
        } else if addr < 0x4020 {
            v = if addr == 0x4014 {
                self.apu.read_vt32_register(addr).unwrap_or(self.open_bus)
            } else {
                self.open_bus
            };
        } else if addr < 0x6000 {
            // expansion area: mappers without registers there leave the bus floating
            v = self.read_expansion::<CPU_ACCESS>(addr, &ctx);
        } else if VT369 && addr < 0x8000 && self.vt369_rom_window() {
            v = self.read_prg(addr, &ctx);
        } else if addr < 0x8000 {
            if self.cart.mapper.wants_cpu_ram() && addr < 0x7000 {
                let len = self.ram_len();
                self.cart.mapper.set_cpu_ram(&self.ram[..len]);
            }
            v = if self.vs.ram_blocked() {
                self.open_bus
            } else if self.cart.mapper.wram_enabled() {
                self.cart.data.wram[(addr & 0x1FFF) as usize]
            } else {
                if CPU_ACCESS && self.cart.mapper.read_is_input_poll(&self.cart.data, addr) {
                    self.input.mark_polled();
                }
                self.cart.cpu_read_wram(addr, &ctx)
            };
        } else {
            v = match self.game_genie.as_ref().filter(|g| g.booting()) {
                Some(gg) => gg.read_prg(addr),
                None => self.read_prg(addr, &ctx),
            };
        }

        // Boards that wrap the APU/IO registers post-process the result the
        // stock handler produced (OneBus `$4015`/`$4017`).
        if self.mapper_handles_apu && (0x4000..0x4020).contains(&addr) {
            v = self.mapper_apu_read(addr, v);
        }

        // Mirror internal RAM only. WRAM and ROM use full CPU addresses.
        if self.game_genie.as_ref().map(|g| g.booting()) != Some(true) {
            if addr >= 0x8000 {
                if let Some(gg) = self.game_genie.as_ref() {
                    v = CheatPatcher::apply(gg.codes(), addr, v);
                }
            }
            if !self.cart.data.cheats.is_empty() {
                v = CheatPatcher::apply(&self.cart.data.cheats, addr, v);
            }
        }
        self.open_bus = v;
        self.internal_bus = v;
        v
    }

    /// CPU write.
    pub fn cpu_write(&mut self, addr: u16, value: u8, cpu_cycle: i64) {
        if self.is_vt369() {
            self.cpu_write_inner::<true>(addr, value, cpu_cycle);
        } else {
            self.cpu_write_inner::<false>(addr, value, cpu_cycle);
        }
    }

    pub(crate) fn cpu_write_inner<const VT369: bool>(
        &mut self,
        addr: u16,
        value: u8,
        cpu_cycle: i64,
    ) {
        self.cpu_address_bus = addr;
        self.open_bus = value;
        self.internal_bus = value;
        let ctx = self.cpu_ctx(cpu_cycle);
        if self.game_genie.as_ref().map(|g| g.booting()) != Some(true) {
            self.cart.mapper.cpu_write_clock();
        }
        if let Some(device) = &mut self.cart.data.plug_through {
            if device.write(addr, value, &mut self.cart.data.wram) {
                return;
            }
        }
        if self.um6578.is_some() && self.write_um6578(addr, value) {
            return;
        }
        if VT369 && addr >= 0x1000 && self.write_vt369(addr, value, &ctx) {
            return;
        }
        if addr < 0x2000 {
            if self.mapper_owns_ram_mirror(addr) {
                self.cart.cpu_write_ram_window(addr, value);
            } else {
                self.ram[(addr & self.ram_mask) as usize] = value;
            }
        } else if addr < 0x4000 {
            if self.vt_regs.is_some() {
                let addr = ppu_ext::register_address(self.cart.data.console_kind, addr);
                if addr <= 0x2007 {
                    self.ppu.write_register_vt(
                        (addr & 7) as u8,
                        value,
                        &mut self.cart,
                        self.game_genie.as_ref(),
                    );
                } else {
                    self.write_vt(addr, value, &ctx);
                }
            } else if self.mapper_handles_ppu_regs && (0x2010..=0x201F).contains(&addr) {
                let Cartridge { data, mapper } = &mut self.cart;
                mapper.cpu_write_ppu_reg(data, addr, value, &ctx);
            } else {
                if self.mapper_observes_ppu_writes {
                    self.cart.mapper.on_ppu_reg_write(addr, value);
                }
                self.ppu.write_register(
                    (addr & 7) as u8,
                    value,
                    &mut self.cart,
                    self.game_genie.as_ref(),
                );
            }
        } else if addr < 0x4020 {
            if let Some(epsm) = &mut self.epsm {
                match addr {
                    0x4016 => epsm.queue_out_pins(value),
                    0x401c..=0x401f => epsm.chip.write((addr & 3) as u8, value),
                    _ => {}
                }
            }
            // APU/IO block; the board may wrap (or consume) the write first.
            let mut value = value;
            let mut forwarded = true;
            if self.mapper_handles_apu {
                let Cartridge { data, mapper } = &mut self.cart;
                match mapper.cpu_write_apu_reg(data, addr, value) {
                    Some(filtered) => value = filtered,
                    None => forwarded = false,
                }
            }
            if forwarded {
                if addr == 0x4014 {
                    // The CPU consumes this right after the write and starts
                    // the DMA, where the bus advances the PPU/APU
                    // `Cpu.StartOamDma`.
                    self.oam_dma_request = Some(value);
                } else if addr == 0x4016 {
                    self.input
                        .latch_light_gun(value, self.ppu.scanline, &self.ppu.framebuffer[..]);
                    if let Some(shutter) = &mut self.ppu.shutter {
                        shutter.next_right = value & 2 != 0;
                    }
                    self.input.write_strobe(value);
                    self.vs.write(value);
                    // VS System DIP latch (mapper 99) observes the strobe write
                    self.cart.mapper.cpu_write_4016(&mut self.cart.data, value);
                } else if self.ppu.um6578.is_some() {
                    self.apu.write_um6578(addr, value);
                } else {
                    // Super Snake polls both controllers with STA $4016,X.
                    // Its second strobe re-enables the frame IRQ just before
                    // a handler that acknowledges only the cartridge IRQ.
                    if addr == 0x4017
                        && value <= 1
                        && self.cart.data.quirk == RomQuirk::InhibitFrameIrqOnStrobe
                    {
                        value |= 0x40;
                    }
                    self.apu.write_register(addr, value);
                }
            }
        } else if addr < 0x6000 {
            if addr == 0x4904 && matches!(self.cart.data.mapper_number, 365 | 531) {
                self.input.select_pc95_row(value);
            } else if self.cart.data.is_yuxing()
                && matches!(addr, 0x4202..=0x4203 | 0x4302..=0x4303 | 0x5004..=0x5005)
            {
                self.input.select_yuxing_rows(addr & 1 != 0, value);
            } else if addr == 0x4034 && self.vt_dma_control.is_some() {
                self.vt_dma_control = Some(value);
            } else if !self.apu.write_extended_register(addr, value)
                && !self.write_vt(addr, value, &ctx)
            {
                self.cart.cpu_write_exp(addr, value, &ctx);
            }
        } else if addr < 0x8000 {
            if !self.vs.ram_blocked() {
                if self.cart.mapper.wram_enabled() {
                    self.cart.data.wram[(addr & 0x1FFF) as usize] = value;
                }
                self.cart.cpu_write_wram(addr, value, &ctx);
            }
        } else if self.game_genie.as_ref().map(|g| g.booting()) == Some(true) {
            if let Some(gg) = self.game_genie.as_mut() {
                gg.write(addr, value);
            }
        } else if !self.write_vt(addr, value, &ctx) {
            self.cart.cpu_write(addr, value, &ctx);
        }
        if self.mapper_bus_engine {
            self.run_mapper_bus_engine(addr, cpu_cycle);
        }
    }

    /// DMA bus read.
    pub fn dma_fetch(&mut self, addr: u16, cpu_cycle: i64) -> u8 {
        self.data_pins_not_floating = false;
        let ctx = self.cpu_ctx(cpu_cycle);
        let mut v;
        if let Some(value) = self.read_device::<false>(addr) {
            v = value;
            self.data_pins_not_floating = true;
        } else if addr >= 0x8000 || (addr >= 0x6000 && self.vt369_rom_window()) {
            v = self.read_prg(addr, &ctx);
            self.data_pins_not_floating = true;
        } else if addr < 0x2000 {
            v = self
                .read_vt369(addr)
                .unwrap_or(self.ram[(addr & self.ram_mask) as usize]);
            self.data_pins_not_floating = true;
        } else if addr < 0x4000 {
            v = if let Some(value) = self.read_vt369(addr) {
                value
            } else {
                self.read_ppu_register(addr, &ctx)
            };
            self.data_pins_not_floating = true;
        } else if addr >= 0x4020 {
            v = if addr < 0x6000 {
                self.read_expansion::<false>(addr, &ctx)
            } else if self.vs.ram_blocked() {
                self.open_bus
            } else if self.cart.mapper.wram_enabled() {
                self.cart.data.wram[(addr & 0x1FFF) as usize]
            } else {
                self.cart.cpu_read_wram(addr, &ctx)
            };
        } else {
            v = self.open_bus; // $4000-$401F main path: open bus
            if self.mapper_handles_apu && addr == 0x4011 {
                v = self.mapper_apu_read(addr, v);
            }
        }

        if (0x4000..=0x401F).contains(&self.cpu_address_bus) {
            let reg = addr & 0x1F;
            if reg == 0x15 {
                // DMA read of $4015: bit 5 comes from the EXTERNAL bus; the
                // frame-IRQ clear side effect still fires.
                let status = self.apu.read_status_dma(v);
                self.open_bus = v;
                return status;
            }
            if reg == 0x16 || reg == 0x17 {
                let ctrl = self.input.dma_read_pad((reg - 0x16) as usize, v);
                if self.oam_dma_active && self.data_pins_not_floating {
                    self.open_bus = v;
                    return v; // controller bits are not visible over a driven bus
                }
                v = ctrl;
            }
        }

        self.open_bus = v;
        v
    }

    fn read_device<const CPU_ACCESS: bool>(&mut self, addr: u16) -> Option<u8> {
        if self.ppu.um6578.is_some()
            && (0x4200..=0x4207).contains(&addr)
            && self.cart.data.mapper_number == 602
        {
            let ctx = self.cpu_ctx(0);
            return Some(self.cart.cpu_read_exp(addr, &ctx));
        }
        if self.ppu.um6578.is_some() {
            if addr == 0x4020 {
                if let Some(keyboard) = &mut self.input.at_keyboard {
                    let value = std::mem::replace(&mut keyboard.input, 0xff);
                    if CPU_ACCESS {
                        self.input.mark_polled();
                    }
                    return Some(value);
                }
            }
            if CPU_ACCESS {
                let um_input_read = (addr == 0x4017
                    && self.cart.data.mapper_number == 405
                    && self.cart.data.submapper == 2)
                    || (matches!(addr, 0x4020 | 0x4022)
                        && (self.input.um_mouse.as_ref().is_some_and(|m| m.ps2)
                            || self.input.at_keyboard.is_some()))
                    || (matches!(addr, 0x4023 | 0x4024)
                        && self.input.um_mouse.as_ref().is_some_and(|m| !m.ps2))
                    || (addr == 0x4026
                        && self.cart.mapper.read_is_input_poll(&self.cart.data, addr));
                if um_input_read {
                    self.input.mark_polled();
                }
            }
        }
        if CPU_ACCESS
            && ((addr == 0x4906 && matches!(self.cart.data.mapper_number, 365 | 531)
                && self.input.has_pc95_keyboard())
                || (addr == 0x4207 && self.cart.data.is_yuxing()
                    && self.input.has_yuxing_keyboard()))
        {
            self.input.mark_polled();
        }
        self.peek_device(addr)
    }

    fn peek_device(&self, addr: u16) -> Option<u8> {
        let data = &self.cart.data;
        if let Some(dev) = &data.plug_through {
            return dev.read(addr, &data.wram);
        }
        if addr == 0x4902 && data.mapper_number == 365 {
            return Some(self.cart.peek_cpu(addr, &self.cpu_ctx(0)));
        }
        if addr == 0x4906 && matches!(data.mapper_number, 365 | 531) {
            return Some(self.input.pc95_data());
        }
        if addr == 0x4207 && data.is_yuxing() {
            return Some(self.input.yuxing_data(!matches!(data.input_device, 1 | 0x4e)));
        }
        // LittleCom speech interface: report idle until a speech unit is attached.
        if addr == 0x4c03 && data.mapper_number == 531 {
            return Some(0);
        }
        self.read_um6578(addr)
    }

    /// Side-effect-free read used by the tracer and debugger.
    pub fn peek(&self, addr: u16) -> u8 {
        if let Some(value) = self.peek_device(addr) {
            return value;
        }
        if let Some(value) = self.read_vt369(addr) {
            return value;
        }
        if addr < 0x2000 {
            return self.ram[(addr & self.ram_mask) as usize];
        }
        if addr < 0x4020 {
            return if addr == 0x4014 {
                self.apu.read_vt32_register(addr).unwrap_or(0xFF)
            } else {
                0xFF
            };
        }
        if (0x6000..0x8000).contains(&addr) && self.vs.ram_blocked() {
            return self.open_bus;
        }
        if addr < 0x6000 && self.cart.data.console_type == 1 {
            if let Some(value) = self.peek_vs_protection(addr) {
                return value;
            }
        }
        if let Some(regs) = self.vt_regs.as_deref() {
            if addr < 0x6000 {
                if let Some(value) = self.vt_port(addr, regs) {
                    return value;
                }
            }
            if !(0x6000..0x8000).contains(&addr) || self.vt369_rom_window() {
                return self.cart.mapper.peek_cpu_vt(&self.cart.data, addr, &self.cpu_ctx(0), regs);
            }
        }
        if addr < 0x6000 {
            return if self.mapper_has_exp_reads {
                self.cart.mapper.peek_cpu_exp(&self.cart.data, addr, &self.cpu_ctx(0))
            } else {
                self.open_bus
            };
        }
        if addr < 0x8000 {
            return if self.cart.mapper.wram_enabled() {
                self.cart.data.wram[(addr & 0x1FFF) as usize]
            } else {
                self.cart.mapper.peek_cpu_wram(&self.cart.data, addr, &self.cpu_ctx(0))
            };
        }
        let ctx = self.cpu_ctx(0);
        self.cart.peek_cpu(addr, &ctx)
    }

    /// Drives the external data bus (DMA `$2004` write cycle).
    pub fn dma_drive_bus(&mut self, value: u8) {
        self.open_bus = value;
    }

    /// Advances the PPU by one dot (magic: the mapper sees the new bus state).
    pub fn tick_ppu(&mut self) {
        self.tick_ppu_dots::<1>();
    }

    #[inline]
    fn observe_ppu_dots<const DOTS: usize>(&self) -> bool {
        // CPU writes, reset or a state load may have switched circuits since
        // the last group. No CPU access can occur inside this group.
        match self.mapper_ppu_clock {
            MapperPpuClock::Off => return false,
            MapperPpuClock::EveryDot => return true,
            MapperPpuClock::Switched if !self.cart.mapper.clocks_only_on_hblank() => return true,
            MapperPpuClock::HBlank | MapperPpuClock::Switched => {}
        }
        self.ppu.dot < PpuBusCtx::HBLANK_DOT
            && self.ppu.dot + DOTS as i32 >= PpuBusCtx::HBLANK_DOT
    }

    #[inline]
    pub(crate) fn tick_ppu_dots<const DOTS: usize>(&mut self) {
        let before = self.ppu.frame_count;
        if let Some(regs) = self.vt_regs.as_deref() {
            for _ in 0..DOTS {
                self.ppu
                    .tick_vt(&mut self.cart, self.game_genie.as_ref(), regs);
            }
        } else if self.observe_ppu_dots::<DOTS>() {
            // The PPU increments the dot before dispatch. Use the ordinary
            // per-dot path for the entire group containing the IRQ edge.
            for _ in 0..DOTS {
                self.ppu.tick(&mut self.cart, self.game_genie.as_ref());
            }
        } else {
            for _ in 0..DOTS {
                self.ppu
                    .tick_without_mapper_observer(&mut self.cart, self.game_genie.as_ref());
            }
        }
        if self.ppu.frame_count != before && !self.vs.secondary {
            self.input.finish_frame();
        }
    }

    fn vt369_rom_window(&self) -> bool {
        self.is_vt369() && self.vt_regs.as_ref().unwrap().reg4100[0x1C] & 0x40 != 0
    }

    pub(crate) fn oam_dma_write(&mut self, value: u8) {
        if self.mapper_observes_ppu_writes {
            self.cart.mapper.on_ppu_reg_write(0x2004, value);
        }
        self.ppu.oam_dma_write(value);
    }

    pub(crate) fn oam_dma_write_vt(&mut self, reg: u8, value: u8) {
        if self.is_vt369() {
            self.ppu.vt369_write_register(
                0x2000 | u16::from(reg),
                value,
                &mut self.cart,
                self.game_genie.as_ref(),
                self.vt_regs.as_deref().unwrap(),
            );
        } else {
            self.ppu
                .dma_write_vt(reg, value, &mut self.cart, self.game_genie.as_ref());
        }
    }

    /// Advances the APU by one CPU cycle.
    #[inline]
    pub fn tick_apu(&mut self) {
        if self.is_vt369() {
            self.tick_vt369_apu();
            return;
        }
        self.tick_base_apu();
    }

    #[inline]
    pub(crate) fn tick_base_apu(&mut self) {
        self.apu.suppress_audio_output = self.ppu.is_overclock_scanline();
        let machine = self.machine;
        if let Some(epsm) = &mut self.epsm {
            self.apu.accumulate_epsm(epsm.tick(machine));
        }
        self.input.tick_peripherals(machine);
        self.apu.tick(&mut self.input, &mut self.cart, machine);
        // The APU just advanced the phase. The end of GET is the start of
        // PUT, while open_bus still holds the last access's external data.
        if let Some(epsm) = &mut self.epsm {
            if self.apu.put_cycle {
                epsm.commit_out_pins(self.open_bus);
            }
        }
    }

    /// Per-CPU-cycle mapper tick (IRQ timers).
    pub fn tick_cart(&mut self) {
        if self.um6578.is_some() {
            self.tick_um6578();
        }
        if let Some(dev) = &mut self.cart.data.plug_through {
            dev.cpu_tick();
        }
        if self.game_genie.as_ref().map(|g| g.booting()) == Some(true) {
            return;
        }
        if self.cart.mapper.wants_cpu_tick() {
            let ctx = self.cpu_ctx(0);
            self.cart.mapper.cpu_tick(&mut self.cart.data, &ctx);
        }
        if self.mapper_bus_engine {
            if let Some(level) = self.cart.mapper.take_pcm_sample() {
                self.apu.write_register(0x4011, level);
            }
        }
    }

    /// Debug nametable read.
    pub fn peek_nametable(&self, addr: u16) -> u8 {
        self.ppu
            .peek_nametable(&self.cart, self.game_genie.as_ref(), addr)
    }

    pub(crate) fn save_vt_state(&self, w: &mut StateWriter) {
        w.write_u16(self.cpu_address_bus);
        w.write_bool(self.data_pins_not_floating);
        w.write_bool(self.oam_dma_request.is_some());
        w.write_u8(self.oam_dma_request.unwrap_or(0));
        if let Some(regs) = self.vt_regs.as_deref() {
            w.write_u8(self.vt_dma_control.unwrap_or(0));
            w.write_bool(self.mapper_opcode_hook);
            w.write_bytes(&regs.gpio_inputs);
        }
    }

    pub(crate) fn load_vt_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.cpu_address_bus = r.read_u16()?;
        self.data_pins_not_floating = r.read_bool()?;
        let pending = r.read_bool()?;
        self.oam_dma_request = pending.then_some(r.read_u8()?);
        if let Some(regs) = self.vt_regs.as_deref_mut() {
            let control = r.read_u8()?;
            self.vt_dma_control = self.vt_dma_control.map(|_| control);
            self.mapper_opcode_hook = r.read_bool()?;
            r.read_into(&mut regs.gpio_inputs)?;
        }
        Ok(())
    }

    /// Serializes the bus fields in canonical save-state order (without CPU).
    pub(crate) fn save_state_prefix(&self, w: &mut StateWriter) {
        w.write_bytes(&self.ram[..0x800]);
        w.write_u8(self.open_bus);
        w.write_u8(self.oam_dma_page);
        w.write_bool(self.oam_dma_pending);
        w.write_bool(self.dmc_dma_requested);
        w.write_u8(self.internal_bus);
        w.write_bool(self.input.controller_strobing);
        w.write_bool(self.input.controller_strobed);
    }

    /// Restores the fields written by [`Bus::save_state_prefix`].
    pub(crate) fn load_state_prefix(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.ram[..0x800])?;
        self.open_bus = r.read_u8()?;
        self.oam_dma_page = r.read_u8()?;
        self.oam_dma_pending = r.read_bool()?;
        self.dmc_dma_requested = r.read_bool()?;
        self.internal_bus = r.read_u8()?;
        self.input.controller_strobing = r.read_bool()?;
        self.input.controller_strobed = r.read_bool()?;
        Ok(())
    }

    /// Reads VS System board protection registers (`$5E00`/`$5E01` and `$5600`/`$5601`
    /// mirror for RBI Baseball, `$5E00`/`$5E01` for TKO Boxing, and `$54FF`/`$5567`/
    /// `$5678`/`$578F` latch protocol for Super Xevious).
    fn read_vs_protection(&mut self, addr: u16) -> Option<u8> {
        let value = self.peek_vs_protection(addr)?;
        match addr {
            0x5600 | 0x5E00 => self.vs_protection_counter = 0,
            0x5601 | 0x5E01 => {
                self.vs_protection_counter = self.vs_protection_counter.wrapping_add(1);
            }
            0x5567 => self.vs_xev_select = !self.vs_xev_select,
            _ => {}
        }
        Some(value)
    }

    fn peek_vs_protection(&self, addr: u16) -> Option<u8> {
        const VS_PROT_TKO: [u8; 32] = [
            0xFF, 0xBF, 0xB7, 0x97, 0x97, 0x17, 0x57, 0x4F,
            0x6F, 0x6B, 0xEB, 0xA9, 0xB1, 0x90, 0x94, 0x14,
            0x56, 0x4E, 0x6F, 0x6B, 0xEB, 0xA9, 0xB1, 0x90,
            0xD4, 0x5C, 0x3E, 0x26, 0x87, 0x83, 0x13, 0x00,
        ];
        const VS_PROT_RBI: [u8; 32] = [
            0x00, 0x00, 0x00, 0x00, 0xB4, 0x00, 0x00, 0x00,
            0x00, 0x6F, 0x00, 0x00, 0x00, 0x00, 0x94, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];

        match self.cart.data.vs_hardware_type {
            1 => match addr {
                0x5600 | 0x5E00 => Some(0),
                0x5601 | 0x5E01 => {
                    let idx = (self.vs_protection_counter & 0x1F) as usize;
                    Some(VS_PROT_RBI[idx])
                }
                _ => None,
            },
            2 => match addr {
                0x5E00 => Some(0),
                0x5E01 => {
                    let idx = (self.vs_protection_counter & 0x1F) as usize;
                    Some(VS_PROT_TKO[idx])
                }
                _ => None,
            },
            3 => match addr {
                0x54FF => Some(0x05),
                0x5678 => Some(if self.vs_xev_select { 0x00 } else { 0x01 }),
                0x578F => Some(if self.vs_xev_select { 0xD1 } else { 0x89 }),
                0x5567 => Some(if self.vs_xev_select { 0x3E } else { 0x37 }),
                _ => None,
            },
            _ => None,
        }
    }

    fn peek_fds_byte(&self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x1FFF => self.ram[(addr & self.ram_mask) as usize],
            0x6000..=0xDFFF => self
                .cart
                .data
                .wram
                .get((addr - 0x6000) as usize)
                .copied()
                .unwrap_or(0),
            0xE000..=0xFFFF => self
                .cart
                .data
                .prg
                .get((addr & 0x1FFF) as usize)
                .copied()
                .unwrap_or(0),
            _ => 0,
        }
    }

    /// Invoked on CPU opcode fetch at `$E445` (`CheckDiskHeader` in the FDS BIOS).
    #[inline]
    pub(crate) fn observe_fds_header_check_if_enabled(&mut self) {
        if self.is_fds
            && self.cart.mapper.fds_auto_insert()
            && !self.cart.mapper.fds_is_writing()
        {
            self.observe_fds_header_check();
        }
    }

    fn observe_fds_header_check(&mut self) {
        let lo = self.ram[0];
        let hi = self.ram[1];
        let base = u16::from_le_bytes([lo, hi]);
        let mut expected = [0u8; 10];
        for (i, slot) in expected.iter_mut().enumerate() {
            let target = base.wrapping_add(i as u16);
            *slot = if target == 0xE445 {
                0
            } else {
                self.peek_fds_byte(target)
            };
        }
        self.cart.mapper.fds_observe_bios_header_check(&expected);
    }
}
