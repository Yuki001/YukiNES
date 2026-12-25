//! Unit and save-state round-trip tests for NES 2.0 Mapper 682 (Broke Studio Rainbow).

use yukines_core::emulator::Emulator;
use yukines_core::machine::Machine;
use yukines_core::mappers::registry::create_mapper;
use yukines_core::mappers::{CpuBusCtx, PpuBusCtx};
use yukines_core::rom::CartData;
use yukines_core::savestate::{StateReader, StateWriter};

fn make_rainbow_ines(prg_16k_banks: usize, chr_8k_banks: usize) -> Vec<u8> {
    let prg_len = prg_16k_banks * 0x4000;
    let chr_len = chr_8k_banks * 0x2000;
    let mut rom = vec![0u8; 16 + prg_len + chr_len];
    rom[0..4].copy_from_slice(b"NES\x1A");
    rom[4] = (prg_16k_banks & 0xFF) as u8;
    rom[5] = (chr_8k_banks & 0xFF) as u8;
    // Mapper 682 = 0x2AA: f6 high nibble = 0xA, f7 high nibble = 0xA, f8 low nibble = 0x2
    rom[6] = 0xA2; // battery + mapper low nibble 0xA
    rom[7] = 0xA8; // NES 2.0 + mapper mid nibble 0xA
    rom[8] = 0x02; // mapper high nibble 0x2
    rom[9] = (((prg_16k_banks >> 8) & 0x0F) | (((chr_8k_banks >> 8) & 0x0F) << 4)) as u8;
    rom[10] = 0x90; // 32 KiB PRG-NVRAM

    // Small rendering program at $8000:
    //   LDA #$3F; STA $2006; LDA #$00; STA $2006; LDA #$21; STA $2007; LDA #$30; STA $2007
    //   LDA #$20; STA $2006; LDA #$00; STA $2006; LDA #$01; STA $2007
    //   LDA #$00; STA $2005; STA $2005
    //   LDA #$1E; STA $2001 (enable BG + sprites)
    // loop: JMP loop
    let prog: &[u8] = &[
        0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20, 0xA9, 0x21, 0x8D, 0x07, 0x20,
        0xA9, 0x30, 0x8D, 0x07, 0x20, 0xA9, 0x20, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20,
        0xA9, 0x01, 0x8D, 0x07, 0x20, 0xA9, 0x00, 0x8D, 0x05, 0x20, 0x8D, 0x05, 0x20, 0xA9, 0x1E,
        0x8D, 0x01, 0x20, 0x4C, 0x30, 0x80,
    ];
    rom[16..16 + prog.len()].copy_from_slice(prog);
    rom[16 + 0x7FFC] = 0x00;
    rom[16 + 0x7FFD] = 0x80;

    // Fill CHR tile 1 with non-zero pixels (solid plane 0) so rendering produces visible pixels.
    let chr_start = 16 + prg_len;
    rom[chr_start + 16..chr_start + 24].fill(0xFF);
    rom
}

fn make_cart() -> CartData {
    let mut cart = CartData {
        prg: vec![0xFFu8; 0x10_0000], // 1 MiB
        chr: vec![0xFFu8; 0x10_0000], // 1 MiB
        wram: vec![0u8; 0x8000],      // 32 KiB
        chr_is_ram: false,
        chr_rom_size: 0x10_0000,
        prg_ram_save_size: 0x8000,
        battery: true,
        mapper_number: 682,
        nes2: true,
        ..CartData::default()
    };
    for page in 0..(cart.prg.len() / 0x1000) {
        cart.prg[page * 0x1000] = page as u8;
    }
    for page in 0..(cart.chr.len() / 0x400) {
        cart.chr[page * 0x400] = page as u8;
    }
    cart
}

#[test]
fn mapper682_prg_fpga_ram_and_vectors() {
    let mut cart = make_cart();
    let mut mapper = create_mapper(&mut cart).expect("mapper 682 should be registered");
    let ctx = CpuBusCtx::default();

    // Version register & out-of-frame scanline counter
    assert_eq!(mapper.cpu_read_exp(&cart, 0x4160, &ctx), 0x21);
    assert_eq!(mapper.cpu_read_exp(&cart, 0x4150, &ctx), 0xFF);

    // High PRG mode 4 (8 x 4 KiB banks): map PRG page 5 to $8000 and WRAM bank 2 to $A000.
    mapper.cpu_write_exp(&mut cart, 0x4100, 0x04, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x4108, 0x00, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x4118, 0x05, &ctx);
    assert_eq!(mapper.cpu_read(&cart, 0x8000, &ctx), 5);

    mapper.cpu_write_exp(&mut cart, 0x410A, 0x80, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x411A, 0x02, &ctx);
    mapper.cpu_write(&mut cart, 0xA010, 0x5A, &ctx);
    assert_eq!(mapper.cpu_read(&cart, 0xA010, &ctx), 0x5A);
    assert_eq!(cart.wram[2 * 0x1000 + 0x10], 0x5A);

    // Low PRG mode 1 (2 x 4 KiB): $6000 -> FPGA RAM bank 1, $7000 -> WRAM bank 3.
    mapper.cpu_write_exp(&mut cart, 0x4100, 0x84, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x4106, 0xC0, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x4116, 0x01, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x4107, 0x80, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x4117, 0x03, &ctx);

    mapper.cpu_write_wram(&mut cart, 0x6005, 0xAB, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x4115, 0x01, &ctx); // $5000-$5FFF = FPGA RAM bank 1
    assert_eq!(mapper.cpu_read_exp(&cart, 0x5005, &ctx), 0xAB);

    mapper.cpu_write_wram(&mut cart, 0x7020, 0xCD, &ctx);
    assert_eq!(cart.wram[3 * 0x1000 + 0x20], 0xCD);

    // FPGA RAM auto-increment port ($415C-$415F)
    mapper.cpu_write_exp(&mut cart, 0x415C, 0x18, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x415D, 0x00, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x415E, 0x01, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x415F, 0x11, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x415F, 0x22, &ctx);
    assert_eq!(mapper.cpu_read_exp(&cart, 0x4800, &ctx), 0x11);
    assert_eq!(mapper.cpu_read_exp(&cart, 0x4801, &ctx), 0x22);

    // NMI & IRQ vector redirection ($416B-$416F)
    mapper.cpu_write_exp(&mut cart, 0x416C, 0x12, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x416D, 0x34, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x416E, 0x56, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x416F, 0x78, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x416B, 0x03, &ctx);
    assert_eq!(mapper.cpu_read(&cart, 0xFFFA, &ctx), 0x34);
    assert_eq!(mapper.cpu_read(&cart, 0xFFFB, &ctx), 0x12);
    assert_eq!(mapper.cpu_read(&cart, 0xFFFE, &ctx), 0x78);
    assert_eq!(mapper.cpu_read(&cart, 0xFFFF, &ctx), 0x56);
}

#[test]
fn mapper682_cpu_irq_audio_and_chr() {
    let mut cart = make_cart();
    let mut mapper = create_mapper(&mut cart).expect("mapper 682 should be registered");
    let ctx = CpuBusCtx::default();
    let ppu_ctx = PpuBusCtx::default();

    // CPU cycle IRQ with reload = 4 and ack on $4011
    mapper.cpu_write_exp(&mut cart, 0x4158, 0x00, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x4159, 0x04, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x415A, 0x05, &ctx); // enable + ack on $4011
    for _ in 0..3 {
        mapper.cpu_tick(&mut cart, &ctx);
        assert!(!mapper.irq_line());
    }
    mapper.cpu_tick(&mut cart, &ctx);
    assert!(mapper.irq_line());
    assert_eq!(mapper.cpu_read_exp(&cart, 0x4161, &ctx) & 0x40, 0x40);

    // VRC6 expansion audio: enable constant-volume pulse 1 at volume 10, pin6 + $4011 IPCM.
    mapper.cpu_write_exp(&mut cart, 0x41A0, 0x8A, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x41A1, 0x10, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x41A2, 0x80, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x41A9, 0x01, &ctx); // EXP6 only (IPCM off)
    mapper.cpu_write_exp(&mut cart, 0x41AA, 0x0F, &ctx);
    mapper.audio_clock(Machine::Ntsc);
    assert!(mapper.expansion_audio_level(&cart) > 0.0);

    // With IPCM disabled, $4011 preserves open bus while still acknowledging CPU IRQ.
    assert_eq!(mapper.cpu_read_apu_reg(&cart, 0x4011, 0x42), 0x42);
    assert!(!mapper.irq_line());

    // Enabling IPCM (bit 2) returns (latched_output << 1).
    mapper.cpu_write_exp(&mut cart, 0x41A9, 0x05, &ctx);
    assert_eq!(mapper.cpu_read_apu_reg(&cart, 0x4011, 0x42), 20);

    // CHR mode 3 (8 x 1 KiB banks): select CHR page 9 at $0400.
    mapper.cpu_write_exp(&mut cart, 0x4120, 0x03, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x4131, 0x00, &ctx);
    mapper.cpu_write_exp(&mut cart, 0x4141, 0x09, &ctx);
    assert_eq!(mapper.ppu_read(&cart, 0x0400, &ppu_ctx), 9);
}

#[test]
fn mapper682_flash_persistence_and_rollback() {
    let mut cart = make_cart();
    let mut mapper = create_mapper(&mut cart).expect("mapper 682 should be registered");
    let ctx = CpuBusCtx::default();

    // Save clean state before programming PRG flash.
    let mut w_before = StateWriter::new();
    mapper.save_state(&mut w_before);
    let state_before = w_before.into_bytes();

    // Enter PRG Flash software ID mode and verify manufacturer/device IDs, then exit with $F0.
    mapper.cpu_write(&mut cart, 0x8AAA, 0xAA, &ctx);
    mapper.cpu_write(&mut cart, 0x8555, 0x55, &ctx);
    mapper.cpu_write(&mut cart, 0x8AAA, 0x90, &ctx);
    assert_eq!(mapper.cpu_read(&cart, 0x8000, &ctx), 0x01);
    assert_eq!(mapper.cpu_read(&cart, 0x8002, &ctx), 0x5B);
    mapper.cpu_write(&mut cart, 0x8000, 0xF0, &ctx);
    assert_eq!(mapper.cpu_read(&cart, 0x8001, &ctx), 0xFF);

    // Program byte at $8001 (0xFF &= 0x3C -> 0x3C).
    mapper.cpu_write(&mut cart, 0x8AAA, 0xAA, &ctx);
    mapper.cpu_write(&mut cart, 0x8555, 0x55, &ctx);
    mapper.cpu_write(&mut cart, 0x8AAA, 0xA0, &ctx);
    mapper.cpu_write(&mut cart, 0x8001, 0x3C, &ctx);
    assert_eq!(mapper.cpu_read(&cart, 0x8001, &ctx), 0x3C);

    // Battery blocks capture the flash diff and restore it into a fresh mapper instance.
    let blocks = mapper.get_battery_blocks();
    assert_eq!(blocks.len(), 1);
    let mut fresh = create_mapper(&mut cart).expect("fresh mapper 682");
    fresh.set_battery_blocks(&blocks);
    assert_eq!(fresh.cpu_read(&cart, 0x8001, &ctx), 0x3C);

    // Rolling back save state restores the pre-program byte (0xFF).
    let mut r_before = StateReader::new(&state_before);
    mapper
        .load_state(&mut cart, &mut r_before, 13)
        .expect("rollback should succeed");
    assert_eq!(mapper.cpu_read(&cart, 0x8001, &ctx), 0xFF);
}

#[test]
fn mapper682_observes_dma_even_when_rendering_blocks_ppu_writes() {
    let mut rom = make_rainbow_ines(4, 4);
    // LDA #$07, STA $4014, NOP.
    rom[16..22].copy_from_slice(&[0xa9, 7, 0x8d, 0x14, 0x40, 0xea]);
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "rainbow_dma.nes").unwrap();
    emu.step_cpu();
    let bus = emu.bus_mut();
    let y: [u8; 64] = std::array::from_fn(|i| 0x80 + i as u8);
    for (sprite, row) in bus.ram[0x700..0x800].chunks_exact_mut(4).zip(y) {
        sprite.copy_from_slice(&[row, 0, 0, 0]);
    }
    bus.ppu.oam.fill(0xff);
    bus.cpu_write(0x2003, 0, 0);
    bus.cpu_write(0x2001, 0x18, 0);
    bus.ppu.scanline = 40;
    bus.ppu.dot = 0;
    emu.step_cpu();
    assert!(emu.cpu().oam_dma_active());
    emu.step_cpu();
    assert!(!emu.cpu().oam_dma_active());
    assert_eq!(emu.bus().ppu.oam, [0xff; 256]);

    // Rainbow tracks the Y coordinates on the bus independently of PPU OAM.
    // Only serialize the mapper so the DMA source page cannot match here.
    let mut state = StateWriter::new();
    emu.cart().mapper.save_state(&mut state);
    assert!(state.into_bytes().windows(y.len()).any(|rows| rows == y));
}

#[test]
fn mapper682_savestate_roundtrip_rendering() {
    let rom = make_rainbow_ines(4, 4);
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "rainbow_test.nes")
        .expect("should load NES 2.0 mapper 682 ROM");

    for _ in 0..4 {
        emu.step_frame();
    }
    assert!(
        emu.framebuffer()
            .iter()
            .any(|&px| px != emu.framebuffer()[0]),
        "rendered frame should contain visible pattern pixels"
    );

    let state = emu.save_state().expect("save_state should succeed");
    emu.step_frame();
    let expected_fb = emu.framebuffer().to_vec();

    emu.load_state(&state).expect("load_state should succeed");
    emu.step_frame();
    assert_eq!(emu.framebuffer(), expected_fb.as_slice());
}

#[test]
fn rainbow_power_cycle_clears_internal_memory_and_id_mode_but_keeps_flash() {
    let mut cart = make_cart();
    let mut board = create_mapper(&mut cart).unwrap();
    let ctx = CpuBusCtx::default();
    let clean = board.get_battery_blocks();
    assert_eq!(clean.len(), 1);
    board.cpu_write_exp(&mut cart, 0x5001, 0xb4, &ctx);
    assert_eq!(board.cpu_read_exp(&cart, 0x5001, &ctx), 0xb4);
    for (addr, value) in [
        (0x8aaa, 0xaa),
        (0x8555, 0x55),
        (0x8aaa, 0xa0),
        (0x8001, 0x5c),
        (0x8aaa, 0xaa),
        (0x8555, 0x55),
        (0x8aaa, 0x90),
    ] {
        board.cpu_write(&mut cart, addr, value, &ctx);
    }
    assert_eq!(board.cpu_read(&cart, 0x8000, &ctx), 1);
    board.power_on(&mut cart);
    assert_eq!(board.cpu_read_exp(&cart, 0x5001, &ctx), 0);
    assert_eq!(board.cpu_read(&cart, 0x8001, &ctx), 0x5c);
    board.set_battery_blocks(&[]);
    assert_eq!(board.cpu_read(&cart, 0x8001, &ctx), 0xff);
    assert_eq!(board.get_battery_blocks(), clean);
}
