//! MOS 6502 (2A03 variant: no decimal mode).
//!
//! Instruction-level interpreter with cycle-accurate bus accesses (every memory
//! access consumes one CPU cycle), hardware-accurate dummy reads and interrupt
//! polling at the second-to-last cycle.
//!
//! Every CPU method receives `&mut Bus` explicitly to keep ownership acyclic.
//! `&mut Bus`, and the DMA/IRQ/APU cycle ordering is preserved exactly.

mod execute;
pub mod ops;
pub mod trace;

use crate::bus::Bus;
use crate::machine::Machine;
use crate::savestate::{StateReader, StateWriter};
use trace::TraceState;

// Static dispatch gives the SPU its own memory map while sharing the 6502
// instruction and addressing implementations with the main CPU.
pub(crate) trait InstructionBus {
    fn observe_reset_jump(&mut self, _next_pc: u16) {}
    fn read_cycle(&mut self, cpu: &mut Cpu6502, addr: u16) -> u8;
    fn write_cycle(&mut self, cpu: &mut Cpu6502, addr: u16, value: u8);
    fn take_nmi(&mut self) -> bool;
    fn peek(&self, addr: u16) -> u8;
}

trait MainInstructionBus: InstructionBus {
    fn host_bus(&mut self) -> &mut Bus;
}

impl InstructionBus for Bus {
    fn observe_reset_jump(&mut self, next_pc: u16) {
        if self.cart.data.trainer {
            self.cart.mapper.trainer_handoff(next_pc);
        }
    }

    #[inline]
    fn read_cycle(&mut self, cpu: &mut Cpu6502, addr: u16) -> u8 {
        cpu.read_main::<false>(self, addr)
    }

    #[inline]
    fn write_cycle(&mut self, cpu: &mut Cpu6502, addr: u16, value: u8) {
        cpu.write_main::<false>(self, addr, value);
    }

    #[inline]
    fn take_nmi(&mut self) -> bool {
        std::mem::take(&mut self.ppu.nmi_asserted)
    }

    fn peek(&self, addr: u16) -> u8 {
        Bus::peek(self, addr)
    }
}

impl MainInstructionBus for Bus {
    #[inline]
    fn host_bus(&mut self) -> &mut Bus {
        self
    }
}

struct Vt369MainBus<'a>(&'a mut Bus);

impl InstructionBus for Vt369MainBus<'_> {
    fn read_cycle(&mut self, cpu: &mut Cpu6502, addr: u16) -> u8 {
        cpu.read_main::<true>(self.0, addr)
    }

    fn write_cycle(&mut self, cpu: &mut Cpu6502, addr: u16, value: u8) {
        cpu.write_main::<true>(self.0, addr, value);
    }

    #[inline]
    fn take_nmi(&mut self) -> bool {
        std::mem::take(&mut self.0.ppu.nmi_asserted)
    }

    fn peek(&self, addr: u16) -> u8 {
        self.0.peek(addr)
    }
}

impl MainInstructionBus for Vt369MainBus<'_> {
    fn host_bus(&mut self) -> &mut Bus {
        self.0
    }
}

/// MOS 6502 CPU registers and DMA state.
pub struct Cpu6502 {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub s: u8,
    pub pc: u16,
    pub c: bool,
    pub z: bool,
    pub i: bool,
    pub d: bool,
    pub v: bool,
    pub n: bool,
    pub cycle: i64,

    // Latched by interrupt polling; serviced at the next instruction boundary.
    pending_nmi: bool,
    pending_irq: bool,
    /// The IRQ input is sampled partway through every CPU cycle.
    irq_line_latched: bool,

    // ---- DMA state ----
    oam_active: bool,
    oam_page: u8,
    oam_halt: bool,
    oam_aligned: bool,
    oam_first_cycle: bool,
    oam_internal_bus: u8,
    oam_index: u8,
    vt_dma_control: u8,
    /// SH* unofficial opcodes: a DMA stealing the dummy-read cycle makes the
    /// address high byte invisible to the value mask (H = $FF).
    ignore_h: bool,
    /// Armed during the SH* dummy-read cycle.
    sh_critical: bool,

    // ---- tracing ----
    pub trace_enabled: bool,
    pub trace_line: Option<String>,
    trace: TraceState,

    // PPU dots per CPU cycle: NTSC 3.0, PAL 3.2 (16 dots per 5 cycles).
    dot_accum: i32,
}

impl Default for Cpu6502 {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu6502 {
    /// Creates a CPU in power-on state.
    pub fn new() -> Self {
        Cpu6502 {
            a: 0,
            x: 0,
            y: 0,
            s: 0,
            pc: 0,
            c: false,
            z: false,
            i: true,
            d: false,
            v: false,
            n: false,
            cycle: 0,
            pending_nmi: false,
            pending_irq: false,
            irq_line_latched: false,
            oam_active: false,
            oam_page: 0,
            oam_halt: false,
            oam_aligned: false,
            oam_first_cycle: false,
            oam_internal_bus: 0,
            oam_index: 0,
            vt_dma_control: 0,
            ignore_h: false,
            sh_critical: false,
            trace_enabled: false,
            trace_line: None,
            trace: TraceState::default(),
            dot_accum: 0,
        }
    }

    /// Processor status byte (bit 5 always set).
    pub fn p(&self) -> u8 {
        (u8::from(self.n) << 7)
            | (u8::from(self.v) << 6)
            | 0x20
            | (u8::from(self.d) << 3)
            | (u8::from(self.i) << 2)
            | (u8::from(self.z) << 1)
            | u8::from(self.c)
    }

    /// Loads the processor status byte.
    pub fn set_p(&mut self, p: u8) {
        self.n = (p & 0x80) != 0;
        self.v = (p & 0x40) != 0;
        self.d = (p & 0x08) != 0;
        self.i = (p & 0x04) != 0;
        self.z = (p & 0x02) != 0;
        self.c = (p & 0x01) != 0;
    }

    /// True while an OAM DMA is in progress.
    pub fn oam_dma_active(&self) -> bool {
        self.oam_active
    }

    /// Serializes the CPU state in canonical save-state order. The NMI flag now
    /// lives in the PPU but keeps its original CPU field position.
    pub fn save_state(&self, w: &mut StateWriter, nmi_asserted: bool) {
        w.write_u8(self.a);
        w.write_u8(self.x);
        w.write_u8(self.y);
        w.write_u8(self.s);
        w.write_u16(self.pc);
        w.write_u8(self.p());
        w.write_i64(self.cycle);
        w.write_bool(nmi_asserted);
        w.write_bool(self.pending_nmi);
        w.write_bool(self.pending_irq);
        w.write_bool(self.irq_line_latched);
        w.write_bool(self.oam_active);
        w.write_u8(self.oam_page);
        w.write_bool(self.oam_halt);
        w.write_bool(self.oam_aligned);
        w.write_bool(self.oam_first_cycle);
        w.write_u8(self.oam_internal_bus);
        w.write_u8(self.oam_index);
        w.write_bool(self.ignore_h);
    }

    /// Restores the CPU state written by [`Cpu6502::save_state`]; returns the
    /// saved NMI flag for the PPU to adopt.
    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> crate::error::EmuResult<bool> {
        self.a = r.read_u8()?;
        self.x = r.read_u8()?;
        self.y = r.read_u8()?;
        self.s = r.read_u8()?;
        self.pc = r.read_u16()?;
        let p = r.read_u8()?;
        self.set_p(p);
        self.cycle = r.read_i64()?;
        let nmi_asserted = r.read_bool()?;
        self.pending_nmi = r.read_bool()?;
        self.pending_irq = r.read_bool()?;
        self.irq_line_latched = r.read_bool()?;
        self.oam_active = r.read_bool()?;
        self.oam_page = r.read_u8()?;
        self.oam_halt = r.read_bool()?;
        self.oam_aligned = r.read_bool()?;
        self.oam_first_cycle = r.read_bool()?;
        self.oam_internal_bus = r.read_u8()?;
        self.oam_index = r.read_u8()?;
        self.ignore_h = r.read_bool()?;
        Ok(nmi_asserted)
    }

    pub(crate) fn save_vt_state(&self, w: &mut StateWriter) {
        w.write_i32(self.dot_accum);
        w.write_u8(self.vt_dma_control);
    }

    pub(crate) fn load_vt_state(&mut self, r: &mut StateReader<'_>) -> crate::error::EmuResult<()> {
        self.dot_accum = r.read_i32()?.rem_euclid(5);
        self.vt_dma_control = r.read_u8()?;
        Ok(())
    }

    pub(crate) fn reset_vt_runtime(&mut self) {
        self.dot_accum = 0;
        self.vt_dma_control = 0;
    }

    pub(crate) fn dot_accum(&self) -> i32 {
        self.dot_accum
    }

    pub(crate) fn set_dot_accum(&mut self, value: i32) {
        self.dot_accum = value;
    }

    /// Reset sequence (7 cycles).
    pub fn reset(&mut self, bus: &mut Bus) {
        bus.reset_vt32_encryption();
        bus.ppu.nmi_asserted = false; // /RESET also resets the PPU (NMI source off)
        self.pending_nmi = false;
        self.pending_irq = false;
        self.irq_line_latched = false;
        self.oam_active = false;
        self.oam_halt = false;
        self.oam_aligned = false;
        self.oam_first_cycle = false;
        self.oam_internal_bus = 0;
        self.oam_index = 0;
        self.ignore_h = false;
        self.sh_critical = false;
        bus.oam_dma_active = false;
        if bus.is_vt369() {
            self.reset_cycles::<true>(bus);
        } else {
            self.reset_cycles::<false>(bus);
        }
    }

    fn reset_cycles<const VT369: bool>(&mut self, bus: &mut Bus) {
        let _ = self.read_reset::<VT369>(bus, self.pc);
        let _ = self.read_reset::<VT369>(bus, self.pc);
        self.tick_cycle_reset::<VT369>(bus);
        self.tick_cycle_reset::<VT369>(bus);
        self.tick_cycle_reset::<VT369>(bus);
        self.s = self.s.wrapping_sub(3);
        self.i = true;
        let lo = self.read_reset_vector::<VT369>(bus, 0xFFFC);
        let hi = self.read_reset_vector::<VT369>(bus, 0xFFFD);
        self.pc = u16::from_le_bytes([lo, hi]);
    }

    // ------------------------------------------------------------------
    // Core cycle machinery
    // ------------------------------------------------------------------

    fn tick_ppu3<const VT369: bool>(&mut self, bus: &mut Bus) {
        if VT369 {
            bus.tick_vt369_ppu();
            return;
        }
        // PAL's 16/5 ratio is three dots plus one fifth. Keep the residual
        // phase in the same 0..5 range as the replay and save-state formats.
        bus.tick_ppu_dots::<3>();
        if bus.machine == Machine::Pal {
            self.dot_accum += 1;
            if self.dot_accum == 5 {
                self.dot_accum = 0;
                bus.tick_ppu();
            }
        }
    }

    #[inline]
    fn clock_apu<const VT369: bool>(bus: &mut Bus) {
        if VT369 {
            bus.tick_vt369_apu();
        } else {
            bus.tick_base_apu();
        }
    }

    /// Advances the whole machine by one CPU cycle (no bus access).
    fn tick_cycle<const VT369: bool>(&mut self, bus: &mut Bus) {
        self.cycle += 1;
        self.tick_ppu3::<VT369>(bus);
        // IRQ is latched before the APU/mapper clock can change the live line.
        self.irq_line_latched = bus.irq_line();
        bus.tick_cart();
        Self::clock_apu::<VT369>(bus);
    }

    /// A bus read during `/RESET`: same timing as [`Cpu::read`] but without the
    /// mapper tick (`X6502_Reset` in the reference does not run `MapIRQHook`).
    fn read_reset<const VT369: bool>(&mut self, bus: &mut Bus, addr: u16) -> u8 {
        bus.cpu_address_bus = addr;
        self.cycle += 1;
        self.tick_ppu3::<VT369>(bus);
        let value = bus.cpu_read_inner::<VT369>(addr, self.cycle);
        self.irq_line_latched = bus.irq_line();
        Self::clock_apu::<VT369>(bus);
        value
    }

    /// Vector fetch of the `/RESET` sequence.
    ///
    /// The cycles are accounted exactly like [`Cpu6502::read_reset`], but the
    /// value is probed without board side effects: the reference reads its
    /// reset vector lazily from the first instruction fetch, so a board that
    /// banks on reads (mapper 554) or arms a one-shot reset trampoline
    /// (561/562) is still in its pre-fetch state when the first probe runs.
    fn read_reset_vector<const VT369: bool>(&mut self, bus: &mut Bus, addr: u16) -> u8 {
        bus.cpu_address_bus = addr;
        self.cycle += 1;
        self.tick_ppu3::<VT369>(bus);
        let value = bus.peek_cpu(addr, self.cycle);
        self.irq_line_latched = bus.irq_line();
        Self::clock_apu::<VT369>(bus);
        value
    }

    /// One `/RESET` cycle: PPU and APU advance, but the cartridge does not get
    /// a mapper tick (`X6502_Reset` in the reference does not run `MapIRQHook`).
    fn tick_cycle_reset<const VT369: bool>(&mut self, bus: &mut Bus) {
        self.cycle += 1;
        self.tick_ppu3::<VT369>(bus);
        self.irq_line_latched = bus.irq_line();
        Self::clock_apu::<VT369>(bus);
    }

    /// PPU + mapper part of an access cycle; the APU step runs after the bus
    /// Access.
    fn tick_ppu_cart<const VT369: bool>(&mut self, bus: &mut Bus) {
        self.cycle += 1;
        self.tick_ppu3::<VT369>(bus);
        bus.tick_cart();
    }

    // ------------------------------------------------------------------
    // DMA bus arbitration gate
    // ------------------------------------------------------------------

    /// Called by the bus on a `$4014` write.
    pub fn start_oam_dma(&mut self, page: u8, bus: &mut Bus) {
        self.oam_active = true;
        self.oam_page = page;
        self.oam_first_cycle = true;
        self.oam_aligned = false;
        self.oam_index = 0;
        bus.oam_dma_active = true;
        self.vt_dma_control = bus.vt_dma_control.unwrap_or(0);
    }

    fn dma_gate_open(&self, bus: &Bus) -> bool {
        (bus.apu.dmc_dma_running
            && (bus.apu.dmc_status_enabled || bus.apu.implicit_abort_active))
            || self.oam_active
    }

    fn dma_one_cycle<const VT369: bool>(&mut self, bus: &mut Bus) {
        // SH* opcodes: DMA during the dummy-read cycle cancels the H mask
        if self.sh_critical {
            self.ignore_h = true;
        }

        // FirstCycleOfOAMDMA: an extra halt cycle is needed when the DMA starts
        // on a GET cycle
        if self.oam_first_cycle && self.oam_active {
            self.oam_first_cycle = false;
            if !bus.dma_put_cycle(self.cycle) {
                self.oam_halt = true;
            }
        }

        if bus.dma_put_cycle(self.cycle) {
            // PUT cycle: OAM DMA has priority
            if self.oam_active && !self.oam_halt {
                self.oam_dma_put(bus);
            } else {
                let addr = bus.cpu_address_bus;
                bus.dma_fetch(addr, self.cycle);
            }
        } else {
            // GET cycle: DMC DMA has priority
            if bus.apu.dmc_dma_running && !bus.apu.dmc_dma_halt {
                self.dmc_dma_get(bus);
            } else if self.oam_active && !self.oam_halt {
                self.oam_dma_get(bus);
            } else {
                let addr = bus.cpu_address_bus;
                bus.dma_fetch(addr, self.cycle);
            }
            bus.apu.dmc_dma_halt = false;
            self.oam_halt = false;
        }

        // implicit abort: after each DMA cycle a phantom DMA is consumed; with
        // no samples remaining the DMC DMA is cancelled outright
        if bus.apu.implicit_abort_active {
            bus.apu.implicit_abort_active = false;
            if bus.apu.dmc_dma_running && bus.apu.dmc_bytes_remaining == 0 {
                bus.apu.dmc_dma_running = false;
                bus.apu.dmc_dma_halt = false;
            }
        }

        self.tick_cycle::<VT369>(bus);
    }

    fn oam_dma_get(&mut self, bus: &mut Bus) {
        let addr = (u16::from(self.oam_page) << 8)
            | u16::from(bus.oam_dma_low(self.vt_dma_control))
            | u16::from(self.oam_index);
        self.oam_internal_bus = bus.dma_fetch(addr, self.cycle);
        self.oam_aligned = true;
    }

    fn oam_dma_put(&mut self, bus: &mut Bus) {
        if self.oam_aligned {
            if bus.vt_dma_control.is_some() {
                let reg = if self.vt_dma_control & 1 != 0 { 7 } else { 4 };
                bus.oam_dma_write_vt(reg, self.oam_internal_bus);
                self.oam_aligned = false;
            } else {
                bus.oam_dma_write(self.oam_internal_bus);
            }
            // the $2004 write drives the external bus with the byte written
            bus.dma_drive_bus(self.oam_internal_bus);
            self.oam_index = self.oam_index.wrapping_add(1);
            let length_mask = ((1u16 << ((self.vt_dma_control >> 1) & 7)) - 1) as u8;
            if self.oam_index == 0 || (length_mask != 0 && self.oam_index > length_mask) {
                self.oam_active = false;
                self.oam_aligned = false;
                bus.oam_dma_active = false;
            }
        } else {
            let addr = bus.cpu_address_bus;
            bus.dma_fetch(addr, self.cycle); // alignment cycle
        }
    }

    fn dmc_dma_get(&mut self, bus: &mut Bus) {
        let addr = bus.apu.dmc_dma_address();
        let v = bus.dma_fetch(addr, self.cycle);
        bus.apu.dmc_dma_running = false;
        self.oam_aligned = false;
        bus.apu.dmc_dma_cooldown = 2;
        bus.apu.dmc_dma_set_buffer(v);
    }

    fn read_main<const VT369: bool>(&mut self, bus: &mut Bus, addr: u16) -> u8 {
        while self.dma_gate_open(bus) {
            bus.cpu_address_bus = addr;
            self.dma_one_cycle::<VT369>(bus);
        }
        if VT369 {
            while bus.step_vt369_dma(self.cycle) {}
        }
        // Cycle order: the bus access happens first, the APU step follows
        // within the same cycle; the PPU (3 dots) and mapper tick stay before
        // the access to preserve the established PPU/NMI dot alignment.
        self.tick_ppu_cart::<VT369>(bus);
        let v = bus.cpu_read_inner::<VT369>(addr, self.cycle);
        self.irq_line_latched = bus.irq_line();
        if bus.apu.dmc_dma_running && bus.apu.implicit_abort_active {
            bus.apu.implicit_abort_active = false;
        }
        Self::clock_apu::<VT369>(bus);
        v
    }

    fn write_main<const VT369: bool>(&mut self, bus: &mut Bus, addr: u16, value: u8) {
        // a phantom DMC DMA landing on a write cycle is cancelled (RDY has no
        // effect on writes; the DMA never leaves its halt phase)
        if bus.apu.implicit_abort_active && bus.apu.dmc_dma_halt {
            bus.apu.implicit_abort_active = false;
            bus.apu.dmc_dma_running = false;
            bus.apu.dmc_dma_halt = false;
        }
        self.tick_ppu_cart::<VT369>(bus);
        bus.cpu_write_inner::<VT369>(addr, value, self.cycle);
        if let Some(page) = bus.oam_dma_request.take() {
            self.start_oam_dma(page, bus);
        }
        self.irq_line_latched = bus.irq_line();
        if bus.apu.dmc_dma_running && bus.apu.implicit_abort_active {
            bus.apu.implicit_abort_active = false;
        }
        Self::clock_apu::<VT369>(bus);
    }

    #[inline]
    fn read(&mut self, bus: &mut impl InstructionBus, addr: u16) -> u8 {
        bus.read_cycle(self, addr)
    }

    #[inline]
    fn write(&mut self, bus: &mut impl InstructionBus, addr: u16, value: u8) {
        bus.write_cycle(self, addr, value);
    }

    pub(crate) fn fetch(&mut self, bus: &mut impl InstructionBus) -> u8 {
        let v = self.read(bus, self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    // ------------------------------------------------------------------
    // Interrupts
    // ------------------------------------------------------------------

    /// Schedule an external NMI at this instruction boundary. A concurrent
    /// level IRQ will be sampled again once the NMI handler returns.
    pub(crate) fn request_nmi(&mut self) {
        self.pending_nmi = true;
        self.pending_irq = false;
    }

    fn poll_interrupts(&mut self, bus: &mut impl InstructionBus) {
        if bus.take_nmi() {
            self.pending_nmi = true;
        } else if self.irq_line_latched && !self.i {
            self.pending_irq = true;
        }
    }

    pub(crate) fn interrupt(&mut self, bus: &mut impl InstructionBus, vector: u16, brk: bool) {
        if !brk {
            let _ = self.read(bus, self.pc);
            let _ = self.read(bus, self.pc);
        }
        self.push(bus, (self.pc >> 8) as u8);
        self.push(bus, self.pc as u8);
        // NMI can hijack BRK/IRQ at this point
        let mut vector = vector;
        if bus.take_nmi() {
            vector = 0xFFFA;
        }
        self.push(bus, self.p() | if brk { 0x10 } else { 0x00 });
        self.i = true;
        let lo = self.read(bus, vector);
        let hi = self.read(bus, vector.wrapping_add(1));
        self.pc = u16::from_le_bytes([lo, hi]);
    }

    // ------------------------------------------------------------------
    // Stack helpers
    // ------------------------------------------------------------------

    pub(crate) fn push(&mut self, bus: &mut impl InstructionBus, v: u8) {
        self.write(bus, 0x0100 | self.s as u16, v);
        self.s = self.s.wrapping_sub(1);
    }

    pub(crate) fn pull(&mut self, bus: &mut impl InstructionBus) -> u8 {
        self.s = self.s.wrapping_add(1);
        self.read(bus, 0x0100 | self.s as u16)
    }

    // ------------------------------------------------------------------
    // Flag helpers
    // ------------------------------------------------------------------

    pub(crate) fn set_nz(&mut self, v: u8) {
        self.n = (v & 0x80) != 0;
        self.z = v == 0;
    }

    fn asl(&mut self, v: u8) -> u8 {
        self.c = (v & 0x80) != 0;
        let v = v << 1;
        self.set_nz(v);
        v
    }

    fn lsr(&mut self, v: u8) -> u8 {
        self.c = (v & 0x01) != 0;
        let v = v >> 1;
        self.set_nz(v);
        v
    }

    fn rol(&mut self, v: u8) -> u8 {
        let c = self.c;
        self.c = (v & 0x80) != 0;
        let v = (v << 1) | u8::from(c);
        self.set_nz(v);
        v
    }

    fn ror(&mut self, v: u8) -> u8 {
        let c = self.c;
        self.c = (v & 0x01) != 0;
        let v = (v >> 1) | if c { 0x80 } else { 0 };
        self.set_nz(v);
        v
    }

    fn adc(&mut self, v: u8) {
        let sum = self.a as i32 + v as i32 + i32::from(self.c);
        self.v = (!(self.a ^ v) & (self.a ^ sum as u8) & 0x80) != 0;
        self.c = sum > 0xFF;
        self.a = sum as u8;
        self.set_nz(self.a);
    }

    fn sbc(&mut self, v: u8) {
        self.adc(!v);
    }

    fn cmp(&mut self, reg: u8, v: u8) {
        let d = reg.wrapping_sub(v);
        self.c = reg >= v;
        self.set_nz(d);
    }

    // ------------------------------------------------------------------
    // Addressing: address computation with hardware dummy reads
    // ------------------------------------------------------------------

    fn addr_zp(&mut self, bus: &mut impl InstructionBus) -> u16 {
        let zp = self.fetch(bus);
        self.trace.addr = zp as u16;
        zp as u16
    }

    fn addr_zpx(&mut self, bus: &mut impl InstructionBus) -> u16 {
        let b = self.fetch(bus);
        let _ = self.read(bus, b as u16); // dummy read at base
        let a = b.wrapping_add(self.x) as u16;
        self.trace.addr = a;
        a
    }

    fn addr_zpy(&mut self, bus: &mut impl InstructionBus) -> u16 {
        let b = self.fetch(bus);
        let _ = self.read(bus, b as u16); // dummy read at base
        let a = b.wrapping_add(self.y) as u16;
        self.trace.addr = a;
        a
    }

    pub(crate) fn addr_abs(&mut self, bus: &mut impl InstructionBus) -> u16 {
        let lo = self.fetch(bus);
        let hi = self.fetch(bus);
        let a = u16::from_le_bytes([lo, hi]);
        self.trace.addr = a;
        a
    }

    fn addr_indx(&mut self, bus: &mut impl InstructionBus) -> u16 {
        let z = self.fetch(bus);
        let _ = self.read(bus, z as u16); // dummy read at base pointer
        let zx = z.wrapping_add(self.x);
        let lo = self.read(bus, zx as u16);
        let hi = self.read(bus, zx.wrapping_add(1) as u16);
        let a = u16::from_le_bytes([lo, hi]);
        self.trace.ptr_zp = zx as u16;
        self.trace.ptr_target = a;
        a
    }

    pub(crate) fn addr_indy(&mut self, bus: &mut impl InstructionBus) -> u16 {
        let z = self.fetch(bus);
        let lo = self.read(bus, z as u16);
        let hi = self.read(bus, z.wrapping_add(1) as u16);
        let a = u16::from_le_bytes([lo, hi]);
        self.trace.ptr_target = a;
        let e = a.wrapping_add(self.y as u16);
        self.trace.addr = e;
        e
    }

    // ------------------------------------------------------------------
    // Read helpers: resolve operand with page-cross dummy read + poll
    // ------------------------------------------------------------------

    fn op_imm(&mut self, bus: &mut impl InstructionBus) -> u8 {
        self.poll_interrupts(bus);
        let v = self.fetch(bus);
        self.trace.val = v;
        v
    }

    pub(crate) fn op_imp(&mut self, bus: &mut impl InstructionBus) {
        self.poll_interrupts(bus);
        let pc = self.pc;
        let _ = self.read(bus, pc); // dummy read of next opcode byte
    }

    fn read_zp(&mut self, bus: &mut impl InstructionBus) -> u8 {
        let a = self.addr_zp(bus);
        self.poll_interrupts(bus);
        let v = self.read(bus, a);
        self.trace.val = v;
        v
    }

    fn read_zpx(&mut self, bus: &mut impl InstructionBus) -> u8 {
        let a = self.addr_zpx(bus);
        self.poll_interrupts(bus);
        let v = self.read(bus, a);
        self.trace.val = v;
        v
    }

    fn read_zpy(&mut self, bus: &mut impl InstructionBus) -> u8 {
        let a = self.addr_zpy(bus);
        self.poll_interrupts(bus);
        let v = self.read(bus, a);
        self.trace.val = v;
        v
    }

    fn read_abs(&mut self, bus: &mut impl InstructionBus) -> u8 {
        let a = self.addr_abs(bus);
        self.poll_interrupts(bus);
        let v = self.read(bus, a);
        self.trace.val = v;
        v
    }

    fn read_indx(&mut self, bus: &mut impl InstructionBus) -> u8 {
        let a = self.addr_indx(bus);
        self.poll_interrupts(bus);
        let v = self.read(bus, a);
        self.trace.val = v;
        v
    }

    fn read_indy(&mut self, bus: &mut impl InstructionBus) -> u8 {
        let e = self.addr_indy(bus);
        let b = self.trace.ptr_target;
        let v = if (e & 0xFF00) != (b & 0xFF00) {
            let dummy = (b & 0xFF00) | (e & 0x00FF);
            let _ = self.read(bus, dummy); // dummy read at un-carried address
            self.poll_interrupts(bus);
            self.read(bus, e)
        } else {
            self.poll_interrupts(bus);
            self.read(bus, e)
        };
        self.trace.addr = e;
        self.trace.val = v;
        v
    }

    fn op_abs_x(&mut self, bus: &mut impl InstructionBus) -> (u8, u16) {
        let b = self.addr_abs(bus);
        let e = b.wrapping_add(self.x as u16);
        let v = if (e & 0xFF00) != (b & 0xFF00) {
            let dummy = (b & 0xFF00) | (e & 0x00FF);
            let _ = self.read(bus, dummy);
            self.poll_interrupts(bus);
            self.read(bus, e)
        } else {
            self.poll_interrupts(bus);
            self.read(bus, e)
        };
        self.trace.addr = e;
        self.trace.val = v;
        (v, e)
    }

    fn op_abs_y(&mut self, bus: &mut impl InstructionBus) -> (u8, u16) {
        let b = self.addr_abs(bus);
        let e = b.wrapping_add(self.y as u16);
        let v = if (e & 0xFF00) != (b & 0xFF00) {
            let dummy = (b & 0xFF00) | (e & 0x00FF);
            let _ = self.read(bus, dummy);
            self.poll_interrupts(bus);
            self.read(bus, e)
        } else {
            self.poll_interrupts(bus);
            self.read(bus, e)
        };
        self.trace.addr = e;
        self.trace.val = v;
        (v, e)
    }

    // ------------------------------------------------------------------
    // Write helpers: dummy read always, poll, then write
    // ------------------------------------------------------------------

    fn store(&mut self, bus: &mut impl InstructionBus, a: u16, v: u8) {
        if self.trace_enabled {
            self.trace.val = bus.peek(a);
        }
        self.poll_interrupts(bus);
        self.write(bus, a, v);
    }

    fn st_zp(&mut self, bus: &mut impl InstructionBus, v: u8) {
        let a = self.addr_zp(bus);
        self.store(bus, a, v);
    }

    fn st_zpx(&mut self, bus: &mut impl InstructionBus, v: u8) {
        let a = self.addr_zpx(bus);
        self.store(bus, a, v);
    }

    fn st_zpy(&mut self, bus: &mut impl InstructionBus, v: u8) {
        let a = self.addr_zpy(bus);
        self.store(bus, a, v);
    }

    fn st_abs(&mut self, bus: &mut impl InstructionBus, v: u8) {
        let a = self.addr_abs(bus);
        self.store(bus, a, v);
    }

    fn st_indx(&mut self, bus: &mut impl InstructionBus, v: u8) {
        let a = self.addr_indx(bus);
        self.store(bus, a, v);
    }

    fn st_abs_x(&mut self, bus: &mut impl InstructionBus, v: u8) {
        let b = self.addr_abs(bus);
        let dummy = (b & 0xFF00) | (b.wrapping_add(self.x as u16) & 0x00FF);
        let _ = self.read(bus, dummy);
        let e = b.wrapping_add(self.x as u16);
        self.trace.addr = e;
        self.store(bus, e, v);
    }

    fn st_abs_y(&mut self, bus: &mut impl InstructionBus, v: u8) {
        let b = self.addr_abs(bus);
        let dummy = (b & 0xFF00) | (b.wrapping_add(self.y as u16) & 0x00FF);
        let _ = self.read(bus, dummy);
        let e = b.wrapping_add(self.y as u16);
        self.trace.addr = e;
        self.store(bus, e, v);
    }

    fn st_indy(&mut self, bus: &mut impl InstructionBus, v: u8) {
        let e = self.addr_indy(bus);
        let b = self.trace.ptr_target;
        let dummy = (b & 0xFF00) | (e & 0x00FF);
        let _ = self.read(bus, dummy);
        self.trace.addr = e;
        self.store(bus, e, v);
    }

    /// Unofficial unstable stores (SHA/SHX/SHY/TAS) — bus-conflict high-byte masking behavior
    /// with magic `$F5`. H is the operand's high byte + 1, latched at the
    /// dummy-read cycle; a DMA stealing that cycle makes H invisible (`$FF`).
    fn unoff_store_abs_x(&mut self, bus: &mut impl InstructionBus, val: u8) {
        let b = self.addr_abs(bus);
        let e = b.wrapping_add(self.x as u16);
        self.sh_critical = true;
        let dummy = (b & 0xFF00) | (e & 0x00FF);
        let _ = self.read(bus, dummy);
        self.sh_critical = false;
        let mut e = e;
        let h = if self.ignore_h {
            0xFF
        } else {
            ((b >> 8) as u8).wrapping_add(1)
        };
        if (b & 0xFF00) != (e & 0xFF00) {
            e = (e & 0x00FF) | ((((e >> 8) as u8) & self.y) as u16) << 8; // SHY: hi &= Y
        }
        self.trace.addr = e;
        self.poll_interrupts(bus);
        self.write(bus, e, val & h);
    }

    fn unoff_store_abs_y(&mut self, bus: &mut impl InstructionBus, val: u8, sha_family: bool) {
        let b = self.addr_abs(bus);
        let e = b.wrapping_add(self.y as u16);
        self.sh_critical = true;
        let dummy = (b & 0xFF00) | (e & 0x00FF);
        let _ = self.read(bus, dummy);
        self.sh_critical = false;
        let mut e = e;
        let h = if self.ignore_h {
            0xFF
        } else {
            ((b >> 8) as u8).wrapping_add(1)
        };
        if (b & 0xFF00) != (e & 0xFF00) {
            e = (e & 0x00FF) | ((((e >> 8) as u8) & self.x) as u16) << 8; // SHX/SHA/SHS: hi &= X
        }
        self.trace.addr = e;
        self.poll_interrupts(bus);
        let value = if sha_family {
            self.a & (self.x | 0xF5) & h
        } else {
            val & h
        };
        self.write(bus, e, value);
    }

    fn unoff_store_ind_y(&mut self, bus: &mut impl InstructionBus) {
        let e = self.addr_indy(bus);
        let b = self.trace.ptr_target;
        self.sh_critical = true;
        let dummy = (b & 0xFF00) | (e & 0x00FF);
        let _ = self.read(bus, dummy);
        self.sh_critical = false;
        let mut e = e;
        let h = if self.ignore_h {
            0xFF
        } else {
            ((b >> 8) as u8).wrapping_add(1)
        };
        if (b & 0xFF00) != (e & 0xFF00) {
            e = (e & 0x00FF) | ((((e >> 8) as u8) & self.x) as u16) << 8; // SHA: hi &= X
        }
        self.trace.addr = e;
        self.poll_interrupts(bus);
        self.write(bus, e, self.a & (self.x | 0xF5) & h);
    }

    // ------------------------------------------------------------------
    // RMW helpers
    // ------------------------------------------------------------------

    fn rmw(&mut self, bus: &mut impl InstructionBus, a: u16, op: RmwOp) {
        let v = self.read(bus, a);
        self.trace.val = v;
        self.write(bus, a, v); // dummy write-back
        self.poll_interrupts(bus);
        let result = self.apply_rmw(op, v);
        self.write(bus, a, result);
    }

    fn apply_rmw(&mut self, op: RmwOp, v: u8) -> u8 {
        match op {
            RmwOp::Asl => self.asl(v),
            RmwOp::Lsr => self.lsr(v),
            RmwOp::Rol => self.rol(v),
            RmwOp::Ror => self.ror(v),
            RmwOp::Slo => {
                let v = self.asl(v);
                self.a |= v;
                self.set_nz(self.a);
                v
            }
            RmwOp::Rla => {
                let v = self.rol(v);
                self.a &= v;
                self.set_nz(self.a);
                v
            }
            RmwOp::Sre => {
                let v = self.lsr(v);
                self.a ^= v;
                self.set_nz(self.a);
                v
            }
            RmwOp::Rra => {
                let v = self.ror(v);
                self.adc(v);
                v
            }
            RmwOp::Dcp => {
                let v = v.wrapping_sub(1);
                self.cmp(self.a, v);
                v
            }
            RmwOp::Isb => {
                let v = v.wrapping_add(1);
                self.sbc(v);
                v
            }
            RmwOp::Inc => {
                let v = v.wrapping_add(1);
                self.set_nz(v);
                v
            }
            RmwOp::Dec => {
                let v = v.wrapping_sub(1);
                self.set_nz(v);
                v
            }
        }
    }

    fn rmw_zp(&mut self, bus: &mut impl InstructionBus, op: RmwOp) {
        let a = self.addr_zp(bus);
        self.rmw(bus, a, op);
    }

    fn rmw_zpx(&mut self, bus: &mut impl InstructionBus, op: RmwOp) {
        let a = self.addr_zpx(bus);
        self.rmw(bus, a, op);
    }

    fn rmw_abs(&mut self, bus: &mut impl InstructionBus, op: RmwOp) {
        let a = self.addr_abs(bus);
        self.rmw(bus, a, op);
    }

    fn rmw_indx(&mut self, bus: &mut impl InstructionBus, op: RmwOp) {
        let a = self.addr_indx(bus);
        self.rmw(bus, a, op);
    }

    fn rmw_indy(&mut self, bus: &mut impl InstructionBus, op: RmwOp) {
        let a = self.st_indy_addr(bus);
        self.rmw(bus, a, op);
    }

    fn st_indy_addr(&mut self, bus: &mut impl InstructionBus) -> u16 {
        let e = self.addr_indy(bus);
        let b = self.trace.ptr_target;
        let dummy = (b & 0xFF00) | (e & 0x00FF);
        let _ = self.read(bus, dummy);
        self.trace.addr = e;
        e
    }

    fn rmw_abs_x(&mut self, bus: &mut impl InstructionBus, op: RmwOp) {
        let b = self.addr_abs(bus);
        let dummy = (b & 0xFF00) | (b.wrapping_add(self.x as u16) & 0x00FF);
        let _ = self.read(bus, dummy);
        let e = b.wrapping_add(self.x as u16);
        self.trace.addr = e;
        self.rmw(bus, e, op);
    }

    fn rmw_abs_y(&mut self, bus: &mut impl InstructionBus, op: RmwOp) {
        let b = self.addr_abs(bus);
        let dummy = (b & 0xFF00) | (b.wrapping_add(self.y as u16) & 0x00FF);
        let _ = self.read(bus, dummy);
        let e = b.wrapping_add(self.y as u16);
        self.trace.addr = e;
        self.rmw(bus, e, op);
    }

    // ------------------------------------------------------------------
    // ALU
    // ------------------------------------------------------------------

    fn ora(&mut self, v: u8) {
        self.a |= v;
        self.set_nz(self.a);
    }

    fn and(&mut self, v: u8) {
        self.a &= v;
        self.set_nz(self.a);
    }

    fn eor(&mut self, v: u8) {
        self.a ^= v;
        self.set_nz(self.a);
    }

    fn bit(&mut self, v: u8) {
        self.z = (self.a & v) == 0;
        self.n = (v & 0x80) != 0;
        self.v = (v & 0x40) != 0;
    }

    fn anc(&mut self, v: u8) {
        self.a &= v;
        self.set_nz(self.a);
        self.c = self.n;
    }

    fn alr(&mut self, v: u8) {
        self.a &= v;
        self.c = (self.a & 0x01) != 0;
        self.a >>= 1;
        self.set_nz(self.a);
    }

    fn arr(&mut self, v: u8) {
        self.a &= v;
        let t = self.a;
        self.a = (self.a >> 1) | if self.c { 0x80 } else { 0 };
        self.c = (t & 0x80) != 0;
        self.v = (((t >> 7) ^ (t >> 6)) & 1) != 0;
        self.set_nz(self.a);
    }

    fn jam(&mut self, bus: &mut impl InstructionBus) {
        self.op_imp(bus);
        self.pc = self.pc.wrapping_sub(1); // halt on itself
    }

    // ------------------------------------------------------------------
    // Branch / JSR / JMP
    // ------------------------------------------------------------------

    fn branch(&mut self, bus: &mut impl InstructionBus, cond: bool) {
        self.poll_interrupts(bus); // poll after opcode fetch (branch quirk)
        let irq_line_before_last_cycle = self.irq_line_latched;
        let off = self.fetch(bus) as i8;
        if cond {
            let pc = self.pc;
            let _ = self.read(bus, pc); // dummy fetch
            let target = self.pc.wrapping_add_signed(off as i16);
            if (target & 0xFF00) != (self.pc & 0xFF00) {
                self.poll_interrupts(bus); // fixup-cycle poll
                let partial = (self.pc & 0xFF00) | (target & 0x00FF);
                let _ = self.read(bus, partial); // dummy read at partially-fixed PC
            } else {
                // A taken branch without a page crossing does not observe an IRQ
                // that appears during its final dummy-read cycle.
                self.irq_line_latched = irq_line_before_last_cycle;
            }
            self.pc = target;
            self.trace.addr = target;
        } else {
            self.trace.addr = self.pc.wrapping_add_signed(off as i16);
        }
    }

    fn jsr(&mut self, bus: &mut impl InstructionBus) {
        let lo = self.fetch(bus);
        let _ = self.read(bus, 0x0100 | self.s as u16); // internal cycle
        let ret = self.pc;
        self.push(bus, (ret >> 8) as u8);
        self.push(bus, ret as u8);
        self.poll_interrupts(bus);
        let hi = self.fetch(bus);
        self.pc = u16::from_le_bytes([lo, hi]);
        self.trace.addr = self.pc;
    }

    // ------------------------------------------------------------------
    // Main step
    // ------------------------------------------------------------------

    /// Executes one instruction, interrupt entry, or in-progress DMA cycle.
    pub fn step(&mut self, bus: &mut Bus) {
        if bus.um6578_dma_stalled() {
            self.tick_cycle::<false>(bus);
            return;
        }
        if bus.vt_dma_control.is_some() {
            if bus.is_vt369() {
                if !self.step_oam_dma::<true>(bus) && !bus.step_vt369_dma(self.cycle) {
                    self.step_main(&mut Vt369MainBus(bus));
                }
                return;
            }
            if self.step_oam_dma::<false>(bus) {
                return;
            }
        }
        self.step_main(bus);
    }

    fn step_oam_dma<const VT369: bool>(&mut self, bus: &mut Bus) -> bool {
        if let Some(page) = bus.oam_dma_request.take() {
            self.start_oam_dma(page, bus);
        }
        if self.oam_active {
            // RDY holds the next CPU read. Yield between transfer cycles so
            // frames, save states and rewind can stop inside a VT DMA.
            bus.cpu_address_bus = self.pc;
            self.dma_one_cycle::<VT369>(bus);
            true
        } else {
            false
        }
    }

    #[inline]
    fn step_main(&mut self, bus: &mut impl MainInstructionBus) {
        self.ignore_h = false; // SH* H-visibility is per-instruction

        if self.pending_nmi {
            self.pending_nmi = false;
            self.interrupt(bus, 0xFFFA, false);
            return;
        }
        if self.pending_irq {
            self.pending_irq = false;
            self.interrupt(bus, 0xFFFE, false);
            return;
        }

        self.begin_trace(bus.host_bus());

        if self.pc == 0xE445 {
            bus.host_bus().observe_fds_header_check_if_enabled();
        }

        let op = self.fetch(bus);
        // OneBus boards scramble instruction bytes only: operand and data reads
        // keep seeing the raw ROM contents.
        let op = bus.host_bus().decrypt_opcode(op);

        self.execute(bus, op);

        self.end_trace(bus.host_bus(), op);
    }

    fn begin_trace(&mut self, bus: &Bus) {
        if !self.trace_enabled {
            return;
        }
        self.trace = TraceState::begin(self, bus);
    }

    fn end_trace(&mut self, bus: &Bus, op: u8) {
        if !self.trace_enabled {
            self.trace_line = None;
            return;
        }
        self.trace.op = op;
        self.trace.len = ops::OP_LENGTHS[op as usize];
        self.trace_line = Some(self.trace.format(bus));
    }
}

/// RMW operation selector (keeps the ALU closures monomorphic).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RmwOp {
    Asl,
    Lsr,
    Rol,
    Ror,
    Slo,
    Rla,
    Sre,
    Rra,
    Dcp,
    Isb,
    Inc,
    Dec,
}
