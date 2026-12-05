use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum OpcodeEncryption {
    #[default]
    Plain,
    XorA1,
}

impl OpcodeEncryption {
    fn from_register(value: u8) -> Self {
        // Mode $05 selects XOR $7E decryption.
        // with $07 and uses $C0 for CHR bitswapping, a separate PPU effect.
        match value {
            5 => Self::XorA1,
            _ => Self::Plain,
        }
    }

    fn xor_mask(self) -> u8 {
        match self {
            Self::Plain => 0,
            Self::XorA1 => 0xA1,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Vt32Encryption {
    active: OpcodeEncryption,
    pending: Option<OpcodeEncryption>,
}

impl Vt32Encryption {
    pub fn write(&mut self, value: u8) {
        self.pending = Some(OpcodeEncryption::from_register(value));
    }

    pub fn fetch_opcode(&mut self, raw: u8) -> u8 {
        let opcode = raw ^ self.active.xor_mask();
        // Both jumps themselves execute in the old mode. The next fetch
        // (at the target, after the operand and pointer reads) uses the new one.
        if matches!(opcode, 0x4C | 0x6C) {
            if let Some(next) = self.pending.take() {
                self.active = next;
            }
        }
        opcode
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.active.xor_mask());
        w.write_u8(self.pending.map_or(0xFF, OpcodeEncryption::xor_mask));
    }

    pub fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        let decode = |value| match value {
            0 => Ok(OpcodeEncryption::Plain),
            0xA1 => Ok(OpcodeEncryption::XorA1),
            _ => Err(EmuError::corrupt_state(
                "Unknown VT32 opcode encryption mode.",
            )),
        };
        self.active = decode(r.read_u8()?)?;
        self.pending = match r.read_u8()? {
            0xFF => None,
            value => Some(decode(value)?),
        };
        Ok(())
    }
}
