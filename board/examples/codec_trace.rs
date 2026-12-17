//! Offline only. Emit one line per operation for board/research/compare_codec.py.
use echolab_board::{
    codec::{
        ADDRESS, gain,
        receiver::{self, Settings},
        shutdown::{Io, Shutdown},
        startup,
    },
    rails::{Action, Evidence, Policy, Reply},
};
use std::collections::BTreeMap;

#[derive(Clone)]
struct Chip {
    regs: BTreeMap<u32, u8>,
    selected: Option<u32>,
    fault: String,
    #[cfg(test)]
    fail_at: Option<usize>,
    isolated: bool,
    external: bool,
    elapsed: u32,
    done: Option<u32>,
    ready: bool,
    log: Vec<String>,
}

const POWER: u32 = 0x20000;
const STATUS: u32 = 0xf0000;
const EVIDENCE: Evidence = Evidence {
    codec_supplies: true,
    reset: true,
    external_supplies: true,
    rail_measurements: true,
    independent_mute: true,
};

impl Chip {
    fn new(fault: String) -> Self {
        Self {
            regs: BTreeMap::from([
                (0x10000, 0x43),
                (0x10001, 0x13),
                (0x10002, 0x10),
                (POWER, 0xfe),
                (0x90003, 0xa8),
                // HW 1.0.0 readback after a GPIO2.2 cycle, before setup.
                (0xb0000, 0x1e),
                (0x80000, 0x30),
                (0x5000b, 0x0e),
                (STATUS, 0),
                (STATUS + 1, 0),
            ]),
            selected: None,
            fault,
            #[cfg(test)]
            fail_at: None,
            isolated: false,
            external: false,
            elapsed: 0,
            done: None,
            ready: true,
            log: vec![],
        }
    }
    fn transfer(&mut self, kind: &str, row: String) -> Result<(), ()> {
        let fail = self.fault == kind;
        #[cfg(test)]
        let fail = fail || self.fail_at == Some(self.log.len());
        self.log.push(format!("{row} {}", u8::from(fail)));
        if fail {
            self.fault.clear();
            Err(())
        } else {
            Ok(())
        }
    }
    fn put(&mut self, reg: u32, v: u8) -> Result<(), ()> {
        let kind = if reg == POWER && v == 0xf6 && self.regs[&POWER] == 0xb6 {
            "shutdown"
        } else {
            "write"
        };
        self.transfer(kind, format!("write {reg} {v}"))?;
        assert!(self.isolated);
        if reg == 0x90003 {
            assert_eq!(v & 3, 3);
        }
        if reg == POWER {
            if v & 0x10 == 0 {
                assert!(self.external && self.regs[&0x90003] & 3 == 3);
            }
            if self.regs[&POWER] == 0xfe && v == 0xf6 && self.ready {
                self.regs.insert(STATUS, 16);
            }
            if self.regs[&POWER] == 0xa6 && v == 0xb6 && self.regs[&0xf0010] & 1 == 0 {
                self.done = Some(self.elapsed + 10_000);
            }
        }
        self.regs.insert(reg, v);
        Ok(())
    }
    fn select(&mut self, reg: u32) -> Result<(), ()> {
        self.transfer("select", format!("select {reg}"))?;
        assert!(self.selected.replace(reg).is_none());
        Ok(())
    }
    fn receive(&mut self) -> Result<u8, ()> {
        let reg = self.selected.take().unwrap();
        let v = self.regs[&reg];
        self.transfer(
            "receive",
            format!(
                "receive {reg} {}",
                if self.fault == "receive" { 0 } else { v }
            ),
        )?;
        if reg == STATUS {
            self.regs.insert(reg, 0);
        }
        Ok(v)
    }
    fn wait(&mut self, us: u32) {
        self.log.push(format!("wait_us {us}"));
        self.elapsed += us;
        if self.done.is_some_and(|due| due <= self.elapsed) {
            self.regs.insert(STATUS, 1);
            self.done = None;
        }
    }
    fn rail(&mut self, a: Action) -> Result<Reply, ()> {
        use Action::*;
        match a {
            Read(reg) => {
                self.select(reg)?;
                return self.receive().map(Reply::Register);
            }
            Write(reg, v) => self.put(reg, v)?,
            WaitUs(us) => self.wait(us),
            _ => {
                self.log.push(format!("{a:?}"));
                match a {
                    IsolateOutput => self.isolated = true,
                    SetExternalSupplies(on) => self.external = on,
                    MeasureExternalImpedanceOhms if !self.external => {
                        return Ok(Reply::ImpedanceOhms {
                            positive: 2000,
                            negative: 20000,
                        });
                    }
                    MeasureExternalMillivolts if self.external => {
                        return Ok(Reply::Millivolts {
                            positive: 3000,
                            negative: -3000,
                        });
                    }
                    MeasureExternalImpedanceOhms | MeasureExternalMillivolts => return Err(()),
                    _ => (),
                }
            }
        }
        Ok(Reply::Complete)
    }
    fn cycle(&mut self, s: Settings) -> Result<(), ()> {
        Policy::new(EVIDENCE, |a| self.rail(a))
            .startup()
            .map_err(|_| ())?;
        receiver::prepare(&mut &mut *self, s).map_err(|_| ())?;
        gain::stage(&mut &mut *self).map_err(|_| ())?;
        startup::start(&mut &mut *self).map_err(|_| ())?;
        // Run both shutdown implementations from the same snapshot. The
        // rail executor additionally owns Class H, external supplies and reset.
        let mut pcm = self.clone();
        pcm.log.clear();
        let down = Shutdown::new(&mut pcm).run();
        self.log.push("pcm_shutdown".into());
        self.log.extend(pcm.log);
        self.log.push("rail_shutdown".into());
        let rails = Policy::for_live_pcm(EVIDENCE, |a| self.rail(a)).shutdown();
        assert_eq!(down.is_ok(), rails.is_ok());
        rails.map_err(|_| ())
    }
}

impl Io for &mut Chip {
    type Error = ();
    fn verify_output_isolated(&mut self) -> Result<(), ()> {
        self.log.push("verify_isolated".into());
        self.isolated.then_some(()).ok_or(())
    }
    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), ()> {
        assert_eq!(address, ADDRESS);
        assert_eq!(bytes[3], 1);
        let reg = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        match bytes.len() {
            4 => self.select(reg),
            5 => self.put(reg, bytes[4]),
            _ => unreachable!(),
        }
    }
    fn read_one(&mut self, address: u8) -> Result<u8, ()> {
        assert_eq!(address, ADDRESS);
        self.receive()
    }
    fn wait_us(&mut self, us: u32) -> Result<(), ()> {
        self.wait(us);
        #[cfg(test)]
        if self.fail_at == Some(self.log.len() - 1) {
            return Err(());
        }
        Ok(())
    }
}

impl startup::Verify for &mut Chip {
    fn verify_pcm_clocks(&mut self) -> Result<(), ()> {
        self.log.push("verify_clocks".into());
        (self.regs[&POWER] == 0xb6 && self.ready)
            .then_some(())
            .ok_or(())
    }
    fn verify_external_supplies(&mut self) -> Result<(), ()> {
        self.log.push("verify_external".into());
        self.external.then_some(()).ok_or(())
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut byte = || args.next().unwrap().parse().unwrap();
    let settings = Settings {
        filter: byte(),
        gain: byte(),
        balance: byte(),
    };
    let (hp, b, a) = settings.requested_levels();
    println!("requested {hp} {b} {a}");
    let mut chip = Chip::new(args.next().unwrap());
    let success = chip.cycle(settings).is_ok();
    for row in chip.log {
        println!("{row}");
    }
    println!("{}", if success { "off" } else { "fault" });
}

#[test]
fn clock_timeout_never_starts_asp() {
    let mut chip = Chip::new("none".into());
    chip.ready = false;
    Policy::new(EVIDENCE, |a| chip.rail(a)).startup().unwrap();
    assert_eq!(
        receiver::prepare(
            &mut &mut chip,
            Settings {
                filter: 0,
                gain: 0,
                balance: 12
            }
        ),
        Err(receiver::Error::Timeout)
    );
    assert_eq!(chip.regs[&POWER], 0xf6);
    assert_eq!(
        chip.log
            .iter()
            .filter(|s| s.starts_with("receive 983040 "))
            .count(),
        129
    );
}

#[test]
fn receiver_aborts_on_each_failed_transfer_or_wait() {
    let settings = Settings {
        filter: 4,
        gain: 1,
        balance: 24,
    };
    let mut initial = Chip::new("none".into());
    Policy::new(EVIDENCE, |a| initial.rail(a))
        .startup()
        .unwrap();
    initial.log.clear();
    let mut success = initial.clone();
    receiver::prepare(&mut &mut success, settings).unwrap();
    assert_eq!(success.regs[&POWER], 0xb6);
    assert_eq!(success.regs[&0x90000], 0x22);
    assert_eq!(success.regs[&0x80000], 0x10);
    // Entry zero is the isolation guard. Inject failures into transfers and clock settling.
    for index in 1..success.log.len() {
        let mut chip = initial.clone();
        chip.fail_at = Some(index);
        assert_eq!(
            receiver::prepare(&mut &mut chip, settings),
            Err(receiver::Error::Io(()))
        );
        assert_eq!(&chip.log[..index], &success.log[..index]);
        assert_eq!(chip.log.len(), index + 1);
        assert_eq!(chip.regs[&0x90003] & 3, 3);
        assert_ne!(chip.regs[&POWER] & 0x10, 0);
    }
}
