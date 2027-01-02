use opendac::signal::Signal;

pub const BASE: u32 = 0x0301_8000;
pub const CAPACITY: u32 = 16 * 1024;
pub const MAGIC: u32 = u32::from_le_bytes(*b"SIG1");
pub const VERSION: u32 = 1;
pub const HEADER_BYTES: u32 = 32;

pub const SUSTAINED: u32 = 1;
pub const FINITE: u32 = 2;
pub const FRAMES: usize = 480;
pub type Block = [[u32; 2]; FRAMES];

pub const PAUSE: u32 = 1;
pub const STOP: u32 = 2;
pub const DRAIN: u32 = 1 << 16;
pub const BAD_REQUEST: u32 = u32::MAX;
pub const BAD_STORAGE: u32 = u32::MAX - 1;
pub const BAD_STATE: u32 = u32::MAX - 2;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub id: u32,
    pub hz: u32,
    pub flags: u32,
    pub service_context: u32,
}

pub fn signal(kind: u32, id: u32, hz: u32) -> Option<Signal> {
    Some(match (kind, id, hz) {
        (SUSTAINED, 1, 20..=20_000) => Signal::Sine(hz),
        (SUSTAINED, 2, 20..=20_000) => Signal::Square(hz),
        (SUSTAINED, 3, 20..=20_000) => Signal::Triangle(hz),
        (SUSTAINED, 4, 20..=20_000) => Signal::Saw(hz),
        (SUSTAINED, 5, 0) => Signal::Left,
        (SUSTAINED, 6, 0) => Signal::Right,
        (SUSTAINED, 7, 0) => Signal::InPhase,
        (SUSTAINED, 8, 0) => Signal::AntiPhase,
        (FINITE, 9, 0) => Signal::White,
        (FINITE, 10, 0) => Signal::Pink,
        (FINITE, 11, 0) => Signal::Brown,
        (FINITE, 12, 0) => Signal::Linear,
        (FINITE, 13, 0) => Signal::Log,
        (FINITE, 14, 0) => Signal::BenchTest,
        _ => return None,
    })
}

pub fn result(frames: usize, drain: bool) -> u32 {
    frames as u32 | if drain { DRAIN } else { 0 }
}

/// Bounds and identity checks for a trusted executable image. The caller
/// still owns image provenance, copy verification and instruction barriers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Image {
    pub init: u32,
    pub render: u32,
    pub state_bytes: u32,
    pub state_align: u32,
}

impl Image {
    pub fn parse(kind: u32, bytes: &[u8]) -> Option<Self> {
        let mut words = bytes
            .get(..HEADER_BYTES as usize)?
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes(word.try_into().unwrap()));
        let [
            magic,
            version,
            id,
            len,
            init,
            render,
            state_bytes,
            state_align,
        ] = core::array::from_fn(|_| words.next().unwrap());
        let entry = |offset: u32| offset & 1 == 1 && (HEADER_BYTES + 1..len).contains(&offset);
        if magic != MAGIC
            || version != VERSION
            || id != kind
            || !matches!(kind, SUSTAINED | FINITE)
            || len as usize != bytes.len()
            || len > CAPACITY
            || len % 2 != 0
            || init == render
            || !entry(init)
            || !entry(render)
            || !state_align.is_power_of_two()
            || !(4..=CAPACITY).contains(&state_align)
            || !(4..=CAPACITY).contains(&state_bytes)
            || state_bytes % state_align != 0
        {
            return None;
        }
        Some(Self {
            init,
            render,
            state_bytes,
            state_align,
        })
    }
}
