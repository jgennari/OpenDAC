//! Private diagnostics for the unallocated SYSRAM0 interval.

use opendac::device_protocol::Report;
use opendac::nano_layout::{CODEC_BASE, CRASH_BASE, PAGE};

const START: u32 = CRASH_BASE + PAGE;
const END: u32 = CODEC_BASE;
const WORD_BYTES: u32 = size_of::<u32>() as u32;
const OPCODE: u8 = 0x1d;

const _: () = assert!(START == 0x0300_b000 && END == 0x0301_0000);

#[derive(Clone, Copy)]
pub(super) struct Sample {
    tuple: [u32; 3],
    #[cfg(feature = "ram-pattern")]
    pattern_failed: bool,
}

fn read(address: u32) -> u32 {
    // SAFETY: callers read aligned SYSRAM0 words in the candidate interval
    // or the guard words immediately outside it, while SYSRAM0 is clocked.
    #[expect(unsafe_code)]
    unsafe {
        (address as *const u32).read_volatile()
    }
}

fn hash_word(hash: u32, word: u32) -> u32 {
    (hash ^ word).wrapping_mul(0x0100_0193)
}

const HASH_SEED: u32 = 0x811c_9dc5;

#[inline(never)]
pub(super) fn sample() -> Sample {
    let mut checksum = HASH_SEED;
    let mut first = 0;
    let mut last = 0;
    let mut address = START;
    while address < END {
        let word = read(address);
        if address == START {
            first = word;
        }
        last = word;
        checksum = hash_word(checksum, word);
        address += WORD_BYTES;
    }
    Sample {
        tuple: [checksum, first, last],
        #[cfg(feature = "ram-pattern")]
        pattern_failed: false,
    }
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
                .zip(self.tuple.into_iter().chain(current.tuple))
            {
                out.copy_from_slice(&word.to_le_bytes());
            }
        }
        Some(reply)
    }
}

#[cfg(feature = "ram-pattern")]
mod pattern {
    use super::*;

    const OPCODE: u8 = 0x1e;
    const KEY: &[u8; 8] = b"WRAMPAT1";
    const WINDOW_WORDS: usize = 32;
    const WINDOW_BYTES: u32 = WINDOW_WORDS as u32 * WORD_BYTES;

    impl Sample {
        #[inline(never)]
        pub(in super::super) fn pattern_reply(
            &mut self,
            request: &Report,
            idle_control: impl FnOnce() -> bool,
        ) -> Option<Report> {
            if request[..2] != [1, OPCODE] {
                return None;
            }

            let page = request[4];
            let mut reply = [0; 64];
            reply[..4].copy_from_slice(&request[..4]);
            reply[1] |= 0x80;
            reply[4..8].copy_from_slice(b"RPT1");
            reply[9] = page;
            reply[8] = if u32::from(page) >= (END - START) / PAGE
                || &request[5..13] != KEY
                || request[13..].iter().any(|&byte| byte != 0)
            {
                2
            } else if self.pattern_failed {
                6
            } else if !idle_control() {
                1
            } else if sample().tuple != self.tuple {
                3
            } else {
                let status = exercise(START + u32::from(page) * PAGE, self.tuple);
                self.pattern_failed = status != 0;
                status
            };
            Some(reply)
        }
    }

    fn barrier() {
        // SAFETY: DSB completes prior SRAM accesses before the next phase.
        #[expect(unsafe_code)]
        unsafe {
            core::arch::asm!("dsb sy", options(nostack, preserves_flags));
        }
    }

    fn write(address: u32, word: u32) {
        // SAFETY: exercise supplies aligned addresses in the selected page.
        #[expect(unsafe_code)]
        unsafe {
            (address as *mut u32).write_volatile(word);
        }
    }

    fn outside_hash(start: u32, end: u32) -> u32 {
        (START..start)
            .chain(end..END)
            .step_by(WORD_BYTES as usize)
            .fold(HASH_SEED, |hash, address| hash_word(hash, read(address)))
    }

    fn guards(start: u32, end: u32) -> [u32; 4] {
        [START - WORD_BYTES, END, start - WORD_BYTES, end].map(read)
    }

    #[inline(never)]
    fn exercise(page: u32, boot: [u32; 3]) -> u8 {
        let mut original = [0; WINDOW_WORDS];
        for start in (page..page + PAGE).step_by(WINDOW_BYTES as usize) {
            let end = start + WINDOW_BYTES;
            let addresses = || (start..end).step_by(WORD_BYTES as usize);
            let guard = guards(start, end);
            let outside = outside_hash(start, end);
            let outside_matches =
                || guards(start, end) == guard && outside_hash(start, end) == outside;
            for (saved, address) in original.iter_mut().zip(addresses()) {
                *saved = read(address);
            }
            barrier();

            let mut matched = true;
            for mask in [0, u32::MAX] {
                let word = |address: u32| address.wrapping_mul(0x9e37_79b1) ^ mask;
                for address in addresses() {
                    write(address, word(address));
                }
                barrier();
                matched =
                    addresses().all(|address| read(address) == word(address)) && outside_matches();
                if !matched {
                    break;
                }
                barrier();
            }

            // Always restore the entire current window before taking an
            // error path. No later window is touched if any check fails.
            for (address, &saved) in addresses().zip(&original) {
                write(address, saved);
            }
            barrier();
            if !addresses()
                .zip(&original)
                .all(|(a, &saved)| read(a) == saved)
                || !outside_matches()
            {
                return 5;
            }
            if !matched {
                return 4;
            }
        }
        if sample().tuple == boot { 0 } else { 5 }
    }
}
