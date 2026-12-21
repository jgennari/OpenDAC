//! One simulated CS43131 across gain staging, isolated HP startup and shutdown.
use opendac_board::codec::{
    ADDRESS, gain,
    shutdown::{Io, Shutdown, State},
    startup,
};
use std::collections::BTreeMap;

struct Codec {
    regs: BTreeMap<u32, u8>,
    selected: Option<u32>,
    supplies_verified: bool,
    time_us: u32,
    transitions: Vec<(u32, u8)>,
}

impl Codec {
    fn muted() -> Self {
        Self {
            regs: BTreeMap::from([
                (0x010000, 0x43),
                (0x010001, 0x13),
                (0x010002, 0x10),
                (0x020000, 0xb6),
                (0x080000, 0x10),
                (0x090001, 0x84),
                (0x090002, 0x80),
                (0x090003, 0xab),
                (0x0b0000, 0x1f),
                (0x0f0000, 0x10),
                (0x0f0010, 0x87),
            ]),
            selected: None,
            supplies_verified: false,
            time_us: 0,
            transitions: Vec::new(),
        }
    }
}

impl Io for &mut Codec {
    type Error = &'static str;
    fn verify_output_isolated(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), Self::Error> {
        assert_eq!(address, ADDRESS);
        assert_eq!(bytes[3], 1);
        assert!(self.selected.is_none());
        let reg = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        match bytes.len() {
            4 => self.selected = Some(reg),
            5 => {
                let value = bytes[4];
                if reg == 0x090003 {
                    assert_eq!(value & 3, 3);
                }
                if reg == 0x020000 {
                    self.transitions.push((self.time_us, value));
                    if value == 0xa6 {
                        assert!(self.supplies_verified);
                        assert_eq!(self.regs[&0x090001], 0x78);
                        assert_eq!(self.regs[&0x090002], 0x78);
                        assert_eq!(self.regs[&0x080032], 0x20);
                    }
                }
                self.regs.insert(reg, value);
            }
            _ => panic!("unexpected transfer"),
        }
        Ok(())
    }
    fn read_one(&mut self, address: u8) -> Result<u8, Self::Error> {
        assert_eq!(address, ADDRESS);
        let reg = self.selected.take().unwrap();
        let byte = self.regs[&reg];
        if reg == 0x0f0000 {
            self.regs.insert(reg, 0);
        }
        Ok(byte)
    }
    fn wait_us(&mut self, us: u32) -> Result<(), Self::Error> {
        self.time_us += us;
        if let Some(&(start, 0xb6)) = self.transitions.last()
            && self.time_us - start >= 10_000
            && self.regs[&0x0f0010] & 1 == 0
        {
            self.regs.insert(0x0f0000, 1);
        }
        Ok(())
    }
}

impl startup::Verify for &mut Codec {
    fn verify_pcm_clocks(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn verify_external_supplies(&mut self) -> Result<(), Self::Error> {
        self.supplies_verified.then_some(()).ok_or("unknown rails")
    }
}

#[test]
fn successful_gain_readback_cannot_authorize_unknown_supplies() {
    let mut chip = Codec::muted();
    gain::stage(&mut &mut chip).unwrap();
    assert!(startup::start(&mut &mut chip).is_err());
    assert!(chip.transitions.is_empty());
}

#[test]
fn muted_cycle_waits_for_fresh_completion_before_asp_shutdown() {
    let mut chip = Codec::muted();
    chip.supplies_verified = true;
    gain::stage(&mut &mut chip).unwrap();
    startup::start(&mut &mut chip).unwrap();
    let mut down = Shutdown::new(&mut chip);
    down.run().unwrap();
    assert_eq!(down.state(), State::PcmDown);
    assert_eq!(
        chip.transitions,
        [(0, 0xa6), (162_000, 0xb6), (172_000, 0xf6)]
    );
    assert_eq!(chip.regs[&0x0f0010], 0x87);
    assert_eq!(chip.regs[&0x090003], 0xab);
}
