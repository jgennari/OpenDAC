//! Pace the FIFO independently of foreground polling and compare the real drivers.
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    ops::Range,
};

use echolab_board::{
    i2s::dma::{BLOCK_FRAMES, Block, Error, Playback, Rate, chain},
    panel_bus::Registers,
};

const TX: u32 = 0x4003_0000;
const FIFO_LEVEL: u32 = TX + 0x0c;
const REQUEST: u32 = TX + 0x10;
const IRQ_CONTROL: u32 = TX + 0x14;
const IRQ_STATUS: u32 = TX + 0x18;
const XFER: u32 = TX + 0x1c;
const CLEAR_TX: u32 = TX + 0x20;
const TX_DATA: u32 = TX + 0x24;
const REQUEST_ENABLE: u32 = 1 << 8;
const TX_UNDERRUN: u32 = 1 << 1;

const DMA: u32 = 0x6000_0000;
const SAR: u32 = DMA + 5 * 0x58;
const DAR: u32 = SAR + 8;
const LLP: u32 = SAR + 0x10;
const CONTROL: u32 = SAR + 0x18;
const COUNT: u32 = SAR + 0x1c;
const CHANNEL_CONFIG: u32 = SAR + 0x40;
const DEST_CONFIG: u32 = SAR + 0x44;
const RAW_TFR: u32 = DMA + 0x2c0;
const MASK_TFR: u32 = DMA + 0x310;
const CLEAR_TFR: u32 = DMA + 0x338;
const DMA_CONFIG: u32 = DMA + 0x398;
const CHANNEL_ENABLE: u32 = DMA + 0x3a0;
const CHANNEL: u32 = 1 << 5;
const WRITE_ENABLE: u32 = CHANNEL << 8;
const LINK_BITS: u32 = (1 << 28) | (1 << 27);

const TICKS_PER_US: u32 = 24;
const TICKS_PER_WORD: u32 = TICKS_PER_US * 1_000_000 / (2 * Rate::Hz96000.hz());
const FIFO_DEPTH: usize = 32;
const BURST_WORDS: usize = 8;
const RAM: u32 = 0x0301_0000;
const BLOCK_BYTES: u32 = size_of::<Block>() as u32;
const DIRECT: [u32; 2] = [RAM, RAM + BLOCK_BYTES];
const SHORT: usize = 37;
const SOURCE_FRAMES: usize = 3 * BLOCK_FRAMES + SHORT;
const STALLS: [Range<u32>; 2] = [4_700..5_300, 9_700..10_300];
const _: () = {
    assert!(BLOCK_FRAMES == 480);
    assert!(TICKS_PER_WORD * 2 * Rate::Hz96000.hz() == TICKS_PER_US * 1_000_000);
};

type Memory = RefCell<BTreeMap<u32, u32>>;

struct Transfer {
    source: u32,
    control: u32,
    words: usize,
    link: u32,
}

struct Model<'a> {
    now_us: &'a Cell<u32>,
    ram: &'a Memory,
    registers: BTreeMap<u32, u32>,
    tx_fifo: VecDeque<u32>,
    next_word: Option<u32>,
    transfer: Option<Transfer>,
    underrun_ticks: Vec<u32>,
    wire: Vec<Option<u32>>,
    enables: Vec<(u32, u32)>,
    fetches: Vec<(u32, u32, usize)>,
    terminal_ticks: Vec<u32>,
}

impl<'a> Model<'a> {
    fn new(now_us: &'a Cell<u32>, ram: &'a Memory) -> Self {
        Self {
            now_us,
            ram,
            registers: BTreeMap::from([(TX, 0x401f), (TX + 8, 0x3f)]),
            tx_fifo: VecDeque::new(),
            next_word: None,
            transfer: None,
            underrun_ticks: Vec::new(),
            wire: Vec::new(),
            enables: Vec::new(),
            fetches: Vec::new(),
            terminal_ticks: Vec::new(),
        }
    }

    fn reg(&self, address: u32) -> u32 {
        self.registers.get(&address).copied().unwrap_or_default()
    }

    fn word(&self, address: u32) -> u32 {
        *self
            .ram
            .borrow()
            .get(&address)
            .unwrap_or_else(|| panic!("DMA read from unmapped memory at {address:#010x}"))
    }

    fn transfer(&self, source: u32, dest: u32, link: u32, control: u32, count: u32) -> Transfer {
        assert_eq!(dest, TX_DATA);
        assert_eq!(control & !(LINK_BITS | 1), 0x0090_9124);
        assert_eq!(control & LINK_BITS, if link == 0 { 0 } else { LINK_BITS });
        assert!(count > 0 && count <= 2 * BLOCK_FRAMES as u32 && count.is_multiple_of(2));
        Transfer {
            source,
            control,
            words: count as usize,
            link,
        }
    }

    fn fetch(&mut self, address: u32, tick: u32) -> Transfer {
        let transfer = self.transfer(
            self.word(address),
            self.word(address + 4),
            self.word(address + 8),
            self.word(address + 12),
            self.word(address + 16),
        );
        assert!(transfer.link == 0 || transfer.link > address);
        self.registers.insert(LLP, transfer.link);
        self.fetches.push((tick, transfer.source, transfer.words));
        transfer
    }

    fn pump(&mut self, tick: u32) {
        if self.reg(REQUEST) & REQUEST_ENABLE == 0 {
            return;
        }
        let watermark = (self.reg(REQUEST) & 0x1f) as usize;
        assert_eq!(watermark, 16);
        while self.tx_fifo.len() <= watermark {
            let Some(mut transfer) = self.transfer.take() else {
                break;
            };
            let count = transfer.words.min(BURST_WORDS);
            assert!(self.tx_fifo.len() + count <= FIFO_DEPTH);
            for _ in 0..count {
                self.tx_fifo.push_back(self.word(transfer.source));
                transfer.source += 4;
            }
            transfer.words -= count;
            if transfer.words != 0 {
                self.transfer = Some(transfer);
            } else if transfer.link != 0 {
                self.transfer = Some(self.fetch(transfer.link, tick));
            } else {
                self.registers.insert(CHANNEL_ENABLE, 0);
                if transfer.control & 1 != 0 {
                    self.registers.insert(RAW_TFR, CHANNEL);
                }
                self.terminal_ticks.push(tick);
            }
        }
    }

    fn advance(&mut self) {
        let tick = self.now_us.get() * TICKS_PER_US;
        while let Some(slot_tick) = self.next_word.filter(|&next| next <= tick) {
            let word = self.tx_fifo.pop_front();
            self.wire.push(word);
            if word.is_none() {
                self.registers.insert(IRQ_STATUS, TX_UNDERRUN);
                self.underrun_ticks.push(slot_tick);
            }
            self.next_word = Some(slot_tick + TICKS_PER_WORD);
            self.pump(slot_tick);
        }
    }
}

impl Registers for Model<'_> {
    fn read(&mut self, address: u32) -> u32 {
        self.advance();
        match address {
            FIFO_LEVEL => self.tx_fifo.len() as u32,
            // Each accepted burst goes straight into the TX FIFO.
            CHANNEL_CONFIG => self.reg(address) | (1 << 9),
            _ => self.reg(address),
        }
    }

    fn write(&mut self, address: u32, value: u32) {
        self.advance();
        let tick = self.now_us.get() * TICKS_PER_US;
        match address {
            CHANNEL_ENABLE if value == WRITE_ENABLE | CHANNEL => {
                assert_eq!(self.reg(CHANNEL_ENABLE), 0);
                assert_eq!(self.reg(DMA_CONFIG), 1);
                assert_eq!(self.reg(DAR), TX_DATA);
                assert_eq!(self.reg(CHANNEL_CONFIG), 0x0000_0840);
                assert_eq!(self.reg(DEST_CONFIG), 0x0000_1007);
                let link = self.reg(LLP);
                self.enables.push((tick, link));
                self.transfer = Some(if link == 0 {
                    self.transfer(
                        self.reg(SAR),
                        self.reg(DAR),
                        link,
                        self.reg(CONTROL),
                        self.reg(COUNT),
                    )
                } else {
                    assert_eq!(self.reg(CONTROL) & LINK_BITS, LINK_BITS);
                    self.fetch(link, tick)
                });
                self.registers.insert(address, CHANNEL);
                self.pump(tick);
            }
            CHANNEL_ENABLE => {
                assert_eq!(value, WRITE_ENABLE);
                assert_ne!(self.reg(CHANNEL_CONFIG) & (1 << 8), 0);
                self.transfer = None;
                self.registers.insert(address, 0);
            }
            REQUEST => {
                self.registers.insert(address, value);
                self.pump(tick);
            }
            XFER => {
                assert!(matches!(value, 0 | 1));
                self.registers.insert(address, value);
                self.next_word = (value == 1).then_some(tick + TICKS_PER_WORD);
            }
            CLEAR_TX => {
                assert_eq!(value, 1);
                assert_eq!(self.reg(XFER), 0);
                assert_eq!(self.reg(CHANNEL_ENABLE), 0);
                self.tx_fifo.clear();
            }
            IRQ_CONTROL if value & 4 != 0 => {
                self.registers.insert(IRQ_STATUS, 0);
                self.registers.insert(address, value & !4);
            }
            a if (CLEAR_TFR..=CLEAR_TFR + 32).contains(&a) => {
                assert_eq!(value, CHANNEL);
                self.registers.insert(RAW_TFR + (a - CLEAR_TFR), 0);
            }
            a if (MASK_TFR..=MASK_TFR + 32).contains(&a) => {
                assert_eq!(value, WRITE_ENABLE);
                self.registers.insert(address, 0);
            }
            _ => {
                self.registers.insert(address, value);
            }
        }
    }
}

fn markers(frame: usize) -> [u32; 2] {
    let index = (frame as u32) << 8;
    [0x1200_0000 | index, 0xd300_0000 | index]
}

fn fill(block: &mut Block, start: usize, count: usize) -> usize {
    for (index, frame) in block[..count].iter_mut().enumerate() {
        *frame = markers(start + index);
    }
    count
}

fn publish(ram: &Memory, address: u32, frames: &[[u32; 2]]) {
    ram.borrow_mut().extend(
        frames
            .iter()
            .flatten()
            .enumerate()
            .map(|(index, &word)| (address + index as u32 * 4, word)),
    );
}

fn expected_frames(range: Range<usize>) -> impl Iterator<Item = Option<u32>> {
    range.flat_map(markers).map(Some)
}

fn paused(us: u32, stalls: &[Range<u32>]) -> bool {
    stalls.iter().any(|stall| stall.contains(&us))
}

fn direct<'a>(now_us: &'a Cell<u32>, ram: &'a Memory, stalls: &[Range<u32>]) -> Model<'a> {
    now_us.set(0);
    let mut model = Model::new(now_us, ram);
    let mut playback = Playback::attach_model(
        &mut model,
        || now_us.get(),
        Rate::Hz96000,
        Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2])),
        DIRECT,
    )
    .unwrap();
    assert!(playback.start());
    let mut queued = 0;
    let mut refill = |playback: &mut Playback<'_, _, _>| {
        if queued < 3 {
            let start = queued * BLOCK_FRAMES;
            let count = playback.refill_slots(|block| {
                fill(block, start, BLOCK_FRAMES);
                publish(ram, DIRECT[queued % 2], block);
                BLOCK_FRAMES
            });
            queued += usize::from(count != 0);
        }
    };
    refill(&mut playback);
    refill(&mut playback);

    // Only the first two handoffs are needed for this control. Using the
    // latched path leaves the model's underrun trace intact on a fault.
    let mut result = Ok(());
    for us in 0..=11_000 {
        now_us.set(us);
        if !paused(us, stalls) {
            if let Err(error) = playback.service_latched() {
                result = Err(error);
                break;
            }
            refill(&mut playback);
        }
    }
    assert_eq!(playback.counters().underflows, 0, "source was ready");
    assert_eq!(
        result,
        if stalls.is_empty() {
            Ok(())
        } else {
            Err(Error::Underrun)
        }
    );
    // With no fault, Drop passively halts the active transfer.
    drop(playback);
    if !stalls.is_empty() {
        assert!(queued > model.enables.len(), "a successor must be queued");
    }
    model
}

#[test]
fn foreground_rearm_starves_a_ready_direct_successor() {
    let clock = Cell::new(0);
    let ram = Memory::default();
    let uninterrupted = direct(&clock, &ram, &[]);
    assert_eq!(uninterrupted.enables.len(), 3);
    assert!(uninterrupted.underrun_ticks.is_empty());
    assert!(uninterrupted.wire.len() > 4 * BLOCK_FRAMES);
    assert_eq!(
        uninterrupted.wire,
        expected_frames(0..3 * BLOCK_FRAMES)
            .take(uninterrupted.wire.len())
            .collect::<Vec<_>>(),
    );

    for (index, stall) in STALLS.iter().enumerate() {
        let ram = Memory::default();
        let stalled = direct(&clock, &ram, std::slice::from_ref(stall));
        let completed_blocks = index + 1;
        assert_eq!(stalled.enables.len(), completed_blocks);
        let retired = stalled.terminal_ticks[index];
        let first_miss = stalled.underrun_ticks[0];
        assert!(stall.contains(&(retired / TICKS_PER_US)));
        assert!(stall.contains(&(first_miss / TICKS_PER_US)));
        assert!(first_miss > retired);
        // From retirement up to 32 remaining words can be consumed, then the
        // following slot request is the first observable underrun.
        assert!(first_miss - retired <= (FIFO_DEPTH as u32 + 1) * TICKS_PER_WORD);
        let frames = completed_blocks * BLOCK_FRAMES;
        let (pcm, misses) = stalled.wire.split_at(2 * frames);
        assert_eq!(pcm, expected_frames(0..frames).collect::<Vec<_>>());
        assert!(!misses.is_empty());
        assert!(misses.iter().all(Option::is_none));
    }
}

#[test]
fn one_chained_enable_crosses_both_pauses_and_drains_exact_eof() {
    let clock = Cell::new(0);
    let ram = Memory::default();
    let mut model = Model::new(&clock, &ram);
    let storage = Box::leak(Box::new(chain::Storage::<5>::new()));
    let mut playback =
        chain::Chain::attach_model(&mut model, || clock.get(), Rate::Hz96000, storage, RAM)
            .unwrap();
    for start in (0..SOURCE_FRAMES).step_by(BLOCK_FRAMES) {
        let count = (SOURCE_FRAMES - start).min(BLOCK_FRAMES);
        assert_eq!(
            playback.refill_slots(|block| fill(block, start, count)),
            Ok(count)
        );
    }
    playback
        .submit_model(|descriptor, words, frames| {
            ram.borrow_mut().extend(
                words
                    .into_iter()
                    .enumerate()
                    .map(|(index, word)| (descriptor + index as u32 * 4, word)),
            );
            publish(&ram, words[0], frames);
        })
        .unwrap();

    let completed = (1..=30_000).find_map(|us| {
        clock.set(us);
        if paused(us, &STALLS) {
            return None;
        }
        match playback.poll().unwrap() {
            chain::Event::Pending => None,
            chain::Event::Complete { frames } => Some(frames),
        }
    });
    assert_eq!(completed, Some(SOURCE_FRAMES as u32));

    assert_eq!(model.enables.len(), 1);
    assert_ne!(model.enables[0].1, 0);
    assert_eq!(model.terminal_ticks.len(), 1);
    assert_eq!(model.reg(XFER), 0);
    assert_eq!(model.reg(CHANNEL_ENABLE), 0);
    assert!(model.tx_fifo.is_empty());
    assert_eq!(
        model
            .fetches
            .iter()
            .map(|&(_, _, count)| count)
            .collect::<Vec<_>>(),
        [
            BLOCK_FRAMES,
            BLOCK_FRAMES,
            BLOCK_FRAMES,
            SHORT,
            BLOCK_FRAMES
        ]
        .map(|count| count * 2),
    );
    for (stall, &(tick, _, _)) in STALLS.iter().zip(&model.fetches[1..]) {
        assert!(stall.contains(&(tick / TICKS_PER_US)));
    }
    let (stream, drain_guard) = model.wire.split_at(2 * (SOURCE_FRAMES + BLOCK_FRAMES));
    assert_eq!(
        stream,
        expected_frames(0..SOURCE_FRAMES)
            .chain(std::iter::repeat_n(Some(0), 2 * BLOCK_FRAMES))
            .collect::<Vec<_>>(),
    );
    // The terminal drain guard leaves TX running briefly after FIFO empty.
    // Every empty request must follow the complete silent tail.
    assert!(drain_guard.iter().all(Option::is_none));
    assert_eq!(drain_guard.len(), model.underrun_ticks.len());
}
