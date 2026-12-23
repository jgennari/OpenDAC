//! Private read-only observation of the unallocated SYSRAM0 interval.

use opendac::device_protocol::Report;
use opendac::nano_layout::{CODEC_BASE, CRASH_BASE, PAGE};

const START: u32 = CRASH_BASE + PAGE;
const END: u32 = CODEC_BASE;
const WORD_BYTES: u32 = size_of::<u32>() as u32;
const OPCODE: u8 = 0x1d;

const _: () = assert!(START == 0x0300_b000 && END == 0x0301_0000);

#[derive(Clone, Copy)]
pub(super) struct Sample([u32; 3]);

#[inline(never)]
pub(super) fn sample() -> Sample {
    let mut checksum = 0x811c_9dc5_u32;
    let mut first = 0;
    let mut last = 0;
    let mut address = START;
    while address < END {
        // SAFETY: the handoff leaves this SYSRAM0 block clocked. Each read
        // is an aligned word within the interval, above the emergency stack
        // and below the codec arena.
        #[expect(unsafe_code)]
        let word = unsafe { (address as *const u32).read_volatile() };
        if address == START {
            first = word;
        }
        last = word;
        checksum = (checksum ^ word).wrapping_mul(0x0100_0193);
        address += WORD_BYTES;
    }
    Sample([checksum, first, last])
}

impl Sample {
    #[inline(never)]
    pub(super) fn reply(self, request: &Report, idle: impl FnOnce() -> bool) -> Option<Report> {
        if request[..2] != [1, OPCODE] || request[4..].iter().any(|&byte| byte != 0) {
            return None;
        }

        let mut reply = *request;
        reply[1] = OPCODE | 0x80;
        reply[4..8].copy_from_slice(b"RAM1");

        if !idle() {
            reply[8] = 1;
        } else {
            let current = sample();
            for (out, word) in reply[12..36]
                .chunks_exact_mut(4)
                .zip(self.0.into_iter().chain(current.0))
            {
                out.copy_from_slice(&word.to_le_bytes());
            }
        }
        Some(reply)
    }
}
