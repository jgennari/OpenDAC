//! Offline lower bound for USB PCM ingestion, independent of the device stack.
#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

const PACKET: usize = 48 * 4;
const DEPTH: usize = 8;

#[derive(Default)]
#[repr(C)]
struct Queue {
    packets: [Packet; DEPTH],
    head: usize,
    len: usize,
}

struct Packet([u8; PACKET]);

impl Default for Packet {
    fn default() -> Self {
        Self([0; PACKET])
    }
}

impl Queue {
    fn push(&mut self, payload: &[u8]) -> bool {
        if self.len == DEPTH || payload.len() != PACKET {
            return false;
        }
        self.packets[(self.head / 48 + self.len) % DEPTH]
            .0
            .copy_from_slice(payload);
        self.len += 1;
        true
    }

    fn sample(&mut self) -> [i32; 2] {
        if self.len == 0 {
            return [0; 2];
        }
        let packet = &self.packets[self.head / 48].0;
        let i = (self.head % 48) * 4;
        let pair =
            [i, i + 2].map(|j| i32::from(i16::from_le_bytes([packet[j], packet[j + 1]])) << 14);
        self.head = (self.head + 1) % (DEPTH * 48);
        if self.head % 48 == 0 {
            self.len -= 1;
        }
        pair
    }
}

#[cfg(not(test))]
const _: () = assert!(core::mem::size_of::<Queue>() == 1544);

#[cfg(not(test))]
#[unsafe(no_mangle)]
extern "C" fn Reset() -> ! {
    use core::hint::black_box;
    #[cfg(queue)]
    let mut q = Queue::default();

    loop {
        #[cfg(queue)]
        if black_box(true) {
            black_box(q.push(black_box(&[0; PACKET][..])));
        } else {
            black_box(q.sample());
        }
        black_box(());
    }
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

#[test]
fn jitter_capacity_wrap_and_silence() {
    let mut q = Queue::default();
    assert!(!q.push(&[0; PACKET - 1]));
    for _ in 0..3 {
        for n in 0..DEPTH {
            let mut bytes = [0; PACKET];
            for (i, pair) in bytes.chunks_exact_mut(4).enumerate() {
                pair.copy_from_slice(&[i as u8, n as u8, 0, 128]);
            }
            assert!(q.push(&bytes));
        }
        assert!(!q.push(&[0; PACKET]));
        for n in 0..DEPTH {
            for i in 0..48 {
                assert_eq!(q.sample(), [((256 * n + i) as i32) << 14, -(1 << 29)]);
            }
        }
        assert_eq!(q.sample(), [0; 2]);
    }
}
