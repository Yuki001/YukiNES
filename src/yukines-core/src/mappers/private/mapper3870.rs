//! Rainbow-512 uses the UNROM-512 latch with separate write decoding.

use crate::mappers::m000_099::mapper030::{LowerWrite, Mapper030};
use crate::rom::CartData;

pub fn rainbow_512(cart: &mut CartData) -> Mapper030 {
    // Only the fixed PRG window clocks the latch on the prototype.
    // The lower window is reserved for optional flash commands.
    let bus_conflict = cart.submapper == 2;
    let lower_write = if cart.battery {
        LowerWrite::Flash
    } else if bus_conflict {
        LowerWrite::Latch
    } else {
        LowerWrite::Ignore
    };
    Mapper030::with_wiring(cart, lower_write, bus_conflict, cart.submapper == 3)
}
