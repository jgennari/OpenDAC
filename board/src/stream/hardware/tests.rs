extern crate std;

use core::cell::{Cell, RefCell};
use opendac::{SAMPLE_RATE, signal::Signal};
use std::collections::VecDeque;
use std::vec::Vec;

use super::*;
use crate::stream::{Fault, MAX_SERVICE_FRAMES, ServiceError, State, Stream};

#[derive(Default)]
struct Chip {
    fifo: VecDeque<u32>,
    emitted: Vec<u32>,
    running: bool,
    underrun: bool,
    stuck_clear: bool,
    refuse_start: bool,
    clearing: bool,
    fractional: u32,
    reads: usize,
    writes: Vec<(u32, u32)>,
    config_error: bool,
}

impl Chip {
    fn elapse(&mut self, us: u32) {
        if !self.running {
            return;
        }
        self.fractional += us * 2 * SAMPLE_RATE;
        let words = self.fractional / 1_000_000;
        self.fractional %= 1_000_000;
        for _ in 0..words {
            if let Some(word) = self.fifo.pop_front() {
                self.emitted.push(word);
            } else {
                self.underrun = true;
            }
        }
    }
}

struct Port<'a>(&'a RefCell<Chip>);

impl Registers for Port<'_> {
    fn read(&mut self, address: u32) -> u32 {
        let mut chip = self.0.borrow_mut();
        chip.reads += 1;
        match address {
            TXCR => TX_CONFIG ^ u32::from(chip.config_error),
            CKR => CLOCK_CONFIG,
            FIFOLR => chip.fifo.len() as u32,
            INTSR => u32::from(chip.underrun) * TX_UNDERRUN,
            XFER => u32::from(chip.running),
            CLR => {
                if chip.clearing && !chip.stuck_clear {
                    chip.clearing = false;
                    chip.fifo.clear();
                }
                u32::from(chip.clearing)
            }
            DMACR | INTCR => 0,
            _ => panic!("unexpected register read {address:#x}"),
        }
    }

    fn write(&mut self, address: u32, value: u32) {
        let mut chip = self.0.borrow_mut();
        chip.writes.push((address, value));
        match (address, value) {
            (TXDR, word) => {
                assert!(chip.fifo.len() < FIFO_WORDS);
                chip.fifo.push_back(word);
            }
            (XFER, TX_START) => {
                assert_eq!(chip.fifo.len(), FIFO_WORDS);
                chip.running = !chip.refuse_start;
                chip.fractional = 0;
            }
            (XFER, 0) => chip.running = false,
            (CLR, TX_CLEAR) => {
                assert!(!chip.running && !chip.clearing);
                chip.clearing = true;
            }
            (INTCR, CLEAR_TX_UNDERRUN) => chip.underrun = false,
            _ => panic!("unexpected register write {address:#x} = {value:#x}"),
        }
    }
}

fn prime<F: Fifo<Error = Error>>(stream: &mut Stream<F>, signal: Signal) {
    assert!(stream.start(signal));
    for _ in 0..FIFO_WORDS / (2 * MAX_SERVICE_FRAMES) {
        assert_eq!(stream.service(usize::MAX), Ok(MAX_SERVICE_FRAMES));
    }
    assert_eq!(stream.state(), State::Running);
}

fn tick(chip: &RefCell<Chip>, clock: &Cell<u32>) {
    chip.borrow_mut().elapse(SERVICE_INTERVAL_US);
    clock.set(clock.get().wrapping_add(SERVICE_INTERVAL_US));
}

#[test]
fn sustains_stereo_with_bounded_polls_then_fades_drains_and_restarts() {
    let chip = RefCell::new(Chip::default());
    let clock = Cell::new(u32::MAX - 100);
    let mut port = Port(&chip);
    let mut stream = Stream::new(I2s1::attach(&mut port, || clock.get()).unwrap());
    prime(&mut stream, Signal::Right);

    for _ in 0..2_000_000 / SERVICE_INTERVAL_US {
        tick(&chip, &clock);
        let (reads, writes) = {
            let chip = chip.borrow();
            (chip.reads, chip.writes.len())
        };
        let queued = stream.service(usize::MAX).unwrap();
        let chip = chip.borrow();
        assert!(queued <= MAX_SERVICE_FRAMES);
        assert_eq!(chip.reads - reads, 2);
        assert_eq!(chip.writes.len() - writes, 2 * queued);
    }
    {
        let chip = chip.borrow();
        assert_eq!(chip.emitted.len(), 4 * SAMPLE_RATE as usize);
        assert_eq!(chip.emitted[..FIFO_WORDS], [0; FIFO_WORDS]);
        assert!(chip.emitted.iter().step_by(2).all(|&left| left == 0));
        assert!(
            chip.emitted
                .iter()
                .skip(1)
                .step_by(2)
                .any(|&right| right != 0)
        );
        assert!(chip.emitted.iter().all(|&word| word & 0xffff == 0));
    }

    let stopped_at = clock.get();
    stream.stop().unwrap();
    while stream.state() != State::Stopped {
        assert!(clock.get().wrapping_sub(stopped_at) < STOP_TIMEOUT_US);
        tick(&chip, &clock);
        stream.stop().unwrap();
        stream.service(usize::MAX).unwrap();
    }
    {
        let chip = chip.borrow();
        assert!(!chip.running && !chip.underrun && chip.fifo.is_empty());
        assert!(
            chip.emitted[chip.emitted.len() - 16..]
                .iter()
                .all(|&word| word == 0)
        );
        assert!(
            chip.writes
                .ends_with(&[(XFER, 0), (CLR, TX_CLEAR), (INTCR, CLEAR_TX_UNDERRUN)])
        );
    }
    prime(&mut stream, Signal::Left);
    stream.abort().unwrap();
    assert!(!chip.borrow().running);
}

#[test]
fn stalled_fifo_deadline_wraps_and_cleanup_can_be_retried() {
    let chip = RefCell::new(Chip::default());
    let clock = Cell::new(u32::MAX - 150);
    let mut port = Port(&chip);
    let mut stream = Stream::new(I2s1::attach(&mut port, || clock.get()).unwrap());
    prime(&mut stream, Signal::Left);
    chip.borrow_mut().stuck_clear = true;
    clock.set(clock.get().wrapping_add(STALL_TIMEOUT_US - 1));
    assert_eq!(stream.service(4), Ok(0));
    clock.set(clock.get().wrapping_add(1));
    let reads = chip.borrow().reads;
    assert_eq!(
        stream.service(4),
        Err(ServiceError {
            fault: Fault::Fifo(Error::Stalled),
            cleanup_error: Some(Error::Clear),
        })
    );
    assert_eq!(chip.borrow().reads - reads, 4 + CLEANUP_POLLS);
    assert!(!chip.borrow().running);
    assert_eq!(stream.state(), State::Fault);
    assert!(!stream.start(Signal::Right));
    chip.borrow_mut().stuck_clear = false;
    stream.abort().unwrap();
    assert!(chip.borrow().fifo.is_empty());
    prime(&mut stream, Signal::Right);
}

#[test]
fn stop_deadline_is_preserved_while_fifo_makes_slow_progress() {
    let chip = RefCell::new(Chip::default());
    let clock = Cell::new(0);
    let mut port = Port(&chip);
    let mut stream = Stream::new(I2s1::attach(&mut port, || clock.get()).unwrap());
    prime(&mut stream, Signal::Right);
    tick(&chip, &clock);
    stream.service(4).unwrap();
    stream.stop().unwrap();
    for _ in 1..STOP_TIMEOUT_US / SERVICE_INTERVAL_US {
        clock.set(clock.get() + SERVICE_INTERVAL_US);
        chip.borrow_mut().elapse(21);
        stream.stop().unwrap();
        stream.service(4).unwrap();
    }
    clock.set(clock.get() + SERVICE_INTERVAL_US);
    chip.borrow_mut().elapse(21);
    assert_eq!(
        stream.service(4),
        Err(ServiceError {
            fault: Fault::Fifo(Error::StopDeadline),
            cleanup_error: None,
        })
    );
    assert!(!chip.borrow().running && chip.borrow().fifo.is_empty());
}

#[test]
fn underrun_clears_latch_and_drop_cleans_partial_priming() {
    let chip = RefCell::new(Chip::default());
    let mut port = Port(&chip);
    let mut stream = Stream::new(I2s1::attach(&mut port, || 0).unwrap());
    prime(&mut stream, Signal::Left);
    chip.borrow_mut().elapse(400);
    assert_eq!(
        stream.service(4),
        Err(ServiceError {
            fault: Fault::Underrun,
            cleanup_error: None,
        })
    );
    assert!(!chip.borrow().underrun);
    stream.abort().unwrap();
    assert!(stream.start(Signal::Right));
    assert_eq!(stream.service(1), Ok(1));
    drop(stream);
    assert!(!chip.borrow().running && chip.borrow().fifo.is_empty());
}

#[test]
fn attachment_does_not_touch_busy_hardware_and_failed_start_flushes() {
    let chip = RefCell::new(Chip::default());
    let mut port = Port(&chip);
    chip.borrow_mut().config_error = true;
    assert!(matches!(
        I2s1::attach(&mut port, || 0),
        Err(Error::Configuration)
    ));
    chip.borrow_mut().config_error = false;
    chip.borrow_mut().running = true;
    assert!(matches!(I2s1::attach(&mut port, || 0), Err(Error::Busy)));
    assert!(chip.borrow().writes.is_empty());

    chip.borrow_mut().running = false;
    chip.borrow_mut().refuse_start = true;
    let mut stream = Stream::new(I2s1::attach(&mut port, || 0).unwrap());
    assert!(stream.start(Signal::Right));
    for _ in 0..3 {
        assert_eq!(stream.service(4), Ok(4));
    }
    assert_eq!(
        stream.service(4),
        Err(ServiceError {
            fault: Fault::Fifo(Error::Start),
            cleanup_error: None,
        })
    );
    assert_eq!(stream.state(), State::Fault);
    assert!(chip.borrow().fifo.is_empty());
}

#[test]
fn device_commands_drive_the_register_adapter_and_drain_on_stop() {
    use crate::stream::control::Playback;
    use opendac::{
        device_protocol,
        ui::{Event, Framebuffer},
    };

    let chip = RefCell::new(Chip::default());
    let clock = Cell::new(0);
    let mut port = Port(&chip);
    let mut player = Playback::new(I2s1::attach(&mut port, || clock.get()).unwrap());
    let mut ui = crate::test_ui::sine_tone_card();
    let input = |seq, event| {
        let request = device_protocol::request(seq, device_protocol::Command::Input(event));
        let (response, event) = device_protocol::serve(&request, &Framebuffer::default(), 0, 0);
        assert_eq!(
            device_protocol::reply(&response, seq),
            Some(device_protocol::Reply::Ack)
        );
        event.unwrap()
    };
    for (seq, event) in [(1, Event::Select), (2, Event::Next), (3, Event::Play)] {
        player.input(&mut ui, input(seq, event)).unwrap();
    }
    assert_eq!(ui.hz(), 1000);
    for _ in 0..1_000_000 / SERVICE_INTERVAL_US {
        player.service(MAX_SERVICE_FRAMES).unwrap();
        tick(&chip, &clock);
    }
    assert_eq!(player.state(), State::Running);
    assert!(chip.borrow().emitted.iter().any(|&word| word != 0));
    player.input(&mut ui, input(4, Event::Play)).unwrap();
    for _ in 0..STOP_TIMEOUT_US / SERVICE_INTERVAL_US {
        player.service(MAX_SERVICE_FRAMES).unwrap();
        if player.state() == State::Stopped {
            break;
        }
        tick(&chip, &clock);
    }
    assert_eq!(player.state(), State::Stopped);
    let chip = chip.borrow();
    assert!(!chip.running && !chip.underrun && chip.fifo.is_empty());
}
