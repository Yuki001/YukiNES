//! A standalone Dendy ROM. All bank changes run from internal CPU RAM so
//! the same test can exercise ROM, DRAM and a rendered AX5202P interrupt.
pub(super) fn image() -> Vec<u8> {
    #[derive(Default)]
    struct Program(Vec<u8>);
    impl Program {
        fn write(&mut self, addr: u16, value: u8) {
            let [lo, hi] = addr.to_le_bytes();
            self.0.extend([0xa9, value, 0x8d, lo, hi]); // LDA #value / STA abs
        }
        fn read(&mut self, addr: u16, dest: u8) {
            let [lo, hi] = addr.to_le_bytes();
            self.0.extend([0xad, lo, hi, 0x85, dest]); // LDA abs / STA zp
        }
        fn ppu_addr(&mut self, addr: u16) {
            self.write(0x2006, (addr >> 8) as u8);
            self.write(0x2006, addr as u8);
        }
        fn ppu_read(&mut self, addr: u16, dest: u8) {
            self.ppu_addr(addr);
            self.0.extend([0xad, 7, 0x20]); // discard the buffered byte
            self.read(0x2007, dest);
        }
    }

    let mut p = Program::default();
    p.write(0x4017, 0x40);
    p.write(0x2001, 0);
    p.write(0x4800, 31);
    p.read(0x8000, 0x20);
    p.read(0x5002, 0x21);
    for page in 0..4 {
        p.write(0x5500, page);
        p.write(0x6000, page + 0x40);
    }
    for page in 0..4 {
        p.write(0x5500, page);
        p.read(0x6000, 0x22 + page);
    }
    p.write(0x5500, 4);
    p.write(0x8000, 0x53);
    p.write(0xc000, 0x54);
    p.write(0x4800, 0x20);
    p.write(0xffff, 1);
    p.write(0x4800, 0);
    p.write(0x8000, 0x55);
    p.read(0xc000, 0x26);
    p.write(0x5500, 0x44);
    p.read(0x8000, 0x27);
    p.read(0xc000, 0x28);
    p.write(0x5500, 4);
    p.write(0x4800, 0x20);
    p.write(0x8000, 31);
    p.write(0x4800, 0);
    p.write(0xbffe, 0); // IRQ vector in the last game bank
    p.write(0xbfff, 7);
    p.write(0x5500, 0);

    // Use both aliases to issue READ ID against an empty drive.
    p.write(0x4201, 0x14);
    p.read(0x4304, 0x29);
    p.write(0x4205, 0x4a);
    p.read(0x4304, 0x2a);
    p.write(0x4305, 0);
    p.read(0x4204, 0x2b);
    for i in 0..7 {
        p.read(0x4305, 0x2c + i);
    }
    p.read(0x4204, 0x33);

    // Wait two vblanks before programming the picture unit.
    for _ in 0..2 {
        p.0.extend([0x2c, 2, 0x20, 0x10, 0xfb]); // BIT $2002 / BPL
    }
    p.write(0x5501, 1);
    p.ppu_addr(0x42);
    p.write(0x2007, 0x67);
    p.ppu_read(0x42, 0x34);
    p.write(0x5501, 0x80);
    p.write(0x8000, 6);
    p.write(0x8001, 0xfc);
    p.read(0x8000, 0x35);
    p.write(0x8000, 0x46);
    p.read(0xc000, 0x36);
    p.write(0x8000, 2);
    p.write(0x8001, 32);
    p.ppu_read(0x1042, 0x37);
    p.write(0xa000, 1);
    p.ppu_addr(0x2000);
    p.write(0x2007, 0x76);
    p.ppu_read(0x2400, 0x38);

    p.write(0x60, 0);
    p.write(0xc000, 3);
    p.write(0xc001, 0);
    p.write(0xe001, 0);
    p.write(0x2000, 8); // sprite table high, background low
    p.write(0x2001, 0x18);
    p.0.push(0x58); // CLI
    let [lo, hi] = (0x200u16 + p.0.len() as u16).to_le_bytes();
    p.0.extend([0x4c, lo, hi]);
    assert!(p.0.len() <= 0x500);

    let mut rom = vec![0; 16 + 1024 * 1024];
    rom[..16].copy_from_slice(b"NES\x1a\x40\0\x90\xa8\0\0\x0e\x0c\x03\0\0\x43");
    let prg = &mut rom[16..];
    prg[31 * 32768] = 0x97;
    prg[0x7ffc..0x7ffe].copy_from_slice(&[0, 0x80]);
    prg[0x100..0x100 + p.0.len()].copy_from_slice(&p.0);
    // The IRQ handler acknowledges the mapper, increments $60 and returns.
    prg[0x600..0x606].copy_from_slice(&[0x8d, 0, 0xe0, 0xe6, 0x60, 0x40]);

    // Copy $8100-$86FF to $0200-$07FF and jump to the RAM program.
    let mut boot = vec![0x78, 0xa2, 0];
    for page in 0..6 {
        boot.extend([0xbd, 0, 0x81 + page, 0x9d, 0, 2 + page]);
    }
    boot.extend([0xe8, 0xd0, (-39i8) as u8, 0x4c, 0, 2]);
    prg[..boot.len()].copy_from_slice(&boot);
    rom
}
