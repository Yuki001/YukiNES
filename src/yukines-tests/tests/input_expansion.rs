//! Expansion-port peripherals (P2/T04+T08 gate): Oeka Kids tablet, Family
//! Trainer mat, Bandai Hyper Shot and the VS System input routing.

use yukines_core::bus::Bus;
use yukines_core::input::{BandaiHyperShot, FamilyTrainerMat, OekaKidsTablet};
use yukines_core::mappers::m000_099::mapper099::Mapper099;
use yukines_core::mappers::m000_099::mapper000::MapperNrom;
use yukines_core::rom::{CartData, Cartridge};
use yukines_core::{Emulator, Machine, MachineCore};

fn cart_with(mapper_number: u16, input_device: u8, console_type: u8) -> Cartridge {
    let data = CartData {
        prg: vec![0u8; 32768],
        chr: vec![0u8; 8192],
        chr_is_ram: true,
        mapper_number,
        input_device,
        console_type,
        ..CartData::default()
    };
    let mapper: Box<dyn yukines_core::mappers::Mapper> = if mapper_number == 99 {
        Box::new(Mapper099::new())
    } else {
        Box::new(MapperNrom::new())
    };
    Cartridge::new(data, mapper)
}

fn emulator_for(cart: Cartridge) -> Emulator {
    let mut emu = Emulator::new();
    emu.machine = Some(MachineCore::new(Bus::new(cart, None, Machine::Ntsc)));
    emu.reconnect_devices();
    emu
}

#[test]
fn oeka_tablet_implements_clocked_serial_protocol() {
    let mut tablet = OekaKidsTablet::new();
    tablet.aim_x = 255;
    tablet.aim_y = 100;
    tablet.click = true;
    tablet.write(0);
    tablet.write(1);
    assert_eq!(0x04, tablet.read_4017());
    tablet.write(3);
    assert_eq!(0x00, tablet.read_4017());
}

#[test]
fn family_trainer_returns_two_serial_matrix_bits() {
    let mut mat = FamilyTrainerMat::new(false);
    mat.set_buttons(1 << 1);
    mat.write(1);
    mat.write(0);
    assert_eq!(0x08, mat.read_4017());
    assert_eq!(0x00, mat.read_4017());
}

#[test]
fn bandai_hyper_shot_can_use_pad_a_as_default_trigger_binding() {
    let mut gun = BandaiHyperShot::default();
    gun.set_buttons(0x01);
    // A black framebuffer: no light sense, so bit 3 is set; pad A drives bit 4.
    let black = [0xFF00_0000u32; 256 * 240];
    assert_eq!(0x10, gun.read_4017(240, &black) & 0x10);
}

#[test]
fn nes2_header_automatically_connects_expansion_device() {
    let emu = emulator_for(cart_with(0, 0x17, 0));
    assert!(emu.bus().input.oeka_tablet.is_some());
}

#[test]
fn vs_swapped_input_keeps_each_players_start_and_select_lines() {
    let mut emu = emulator_for(cart_with(99, 5, 1));

    emu.set_buttons1(0x09); // P1 A + Start
    emu.set_buttons2(0x06); // P2 B + Select

    assert_eq!(0x06, emu.bus().input.controller1.live_state());
    assert_eq!(0x09, emu.bus().input.controller2.live_state());
}

#[test]
fn vs_select_starts_a_separate_coin_pulse() {
    let mut emu = emulator_for(cart_with(99, 4, 1));

    emu.set_buttons1(0x04);
    emu.set_buttons1(0x00);

    assert!(emu.bus().input.vs_coin);
}

#[test]
fn raid_protection_forces_controller_start_line() {
    let mut cart = cart_with(99, 5, 1);
    cart.data.vs_hardware_type = 6;
    let mut emu = emulator_for(cart);

    emu.set_buttons1(0);
    emu.set_buttons2(0);

    assert_eq!(0x08, emu.bus().input.controller1.live_state());
    assert_eq!(0x08, emu.bus().input.controller2.live_state());
}
