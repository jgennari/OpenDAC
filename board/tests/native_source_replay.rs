//! Offline throughput sensitivity model using the real CAL decoder and mailbox.
use opendac_board::{
    decode_core::{Mailbox, Status, flac::NativeFlac},
    flac::{StreamInfo, Workspace},
};
use std::{fs, path::Path};

#[allow(dead_code)]
#[path = "../src/bin/player/native/source.rs"]
mod source;

const POLL_US: u64 = 16;
const BASELINE_RESERVE: usize = 7390;
const AHEAD_RESERVE: usize = (69 * 1024 - 31_116 - source::BYTES) / 6;

struct Disk<'a> {
    data: &'a [u8],
    pending: Option<(u32, u64)>,
    loaded: Option<u32>,
    latency: u64,
    commands: u64,
}

impl Disk<'_> {
    fn read(&mut self, at: u32, dst: &mut [u8], now: u64) -> Result<usize, ()> {
        let sector = at / 512;
        if self.loaded != Some(sector) {
            match self.pending {
                None => {
                    self.commands += 1;
                    self.pending = Some((sector, now + self.latency));
                    return Ok(0);
                }
                Some((expected, ready)) => {
                    assert_eq!(sector, expected, "abandoned a pending sector");
                    if now < ready {
                        return Ok(0);
                    }
                }
            }
            self.pending = None;
            self.loaded = Some(sector);
        }
        let start = at as usize;
        let n = dst
            .len()
            .min(512 - start % 512)
            .min(self.data.len() - start);
        dst[..n].copy_from_slice(&self.data[start..start + n]);
        Ok(n)
    }
}

#[derive(Debug)]
struct Run {
    frames: u64,
    hash: u64,
    start: u64,
    deficit: u64,
    commands: u64,
}

fn run(data: &[u8], rate: u64, latency: u64, ahead: bool) -> Run {
    let size = data.len() as u32;
    let info = StreamInfo::parse(data).expect("STREAMINFO");
    let total = info.source_frames().unwrap();
    let mut disk = Disk {
        data,
        pending: None,
        loaded: None,
        latency,
        commands: 0,
    };
    let mut mailbox = Mailbox::new();
    let (mut client, mut worker) = mailbox.split(size);
    let mut work = Box::new(Workspace::ZERO);
    let mut decoder = NativeFlac::new(info, size, &mut work);
    let mut reader =
        ahead.then(|| source::Source::new(Box::leak(Box::new([0; source::BYTES])), size));
    let capacity = if ahead {
        AHEAD_RESERVE
    } else {
        BASELINE_RESERVE
    };
    let mut now = 0;
    let mut frames: u64 = 0;
    let mut hash: u64 = 0;
    let mut start = None;
    let mut used = 0;
    let mut due = 0;
    let mut deficit = 0;
    loop {
        now += POLL_US;
        assert!(now < 420_000_000, "decoder did not complete");
        let status = worker.poll(&mut decoder);
        assert!(
            matches!(status, Status::Running | Status::End),
            "{status:?}"
        );
        match &mut reader {
            Some(reader) => {
                client.poll_input(|at, out| reader.deliver(at, out));
                reader.poll(now as u32, |at, out| disk.read(at, out, now));
                client.poll_input(|at, out| reader.deliver(at, out));
            }
            None => {
                client.poll_input(|at, out| disk.read(at, out, now));
            }
        }
        client.poll_pcm(|pcm| {
            if used + pcm.len() > capacity {
                return false;
            }
            used += pcm.len();
            frames += pcm.len() as u64;
            for &[l, r] in pcm {
                hash = hash.rotate_left(5) ^ l.cast_unsigned() as u64;
                hash = hash.rotate_left(5) ^ r.cast_unsigned() as u64;
            }
            true
        });
        if status == Status::End
            || (used > capacity - 128 && reader.as_ref().is_none_or(|r| r.prefilled() == Ok(true)))
        {
            start.get_or_insert(now);
        }
        if let Some(start) = start {
            let expected = (now - start) * rate / 1_000_000;
            let step = expected - due;
            let consume = (step as usize).min(used);
            used -= consume;
            deficit += expected.min(total) - (due + consume as u64).min(total);
            due = expected;
        }
        if status == Status::End && frames == total {
            break;
        }
    }
    Run {
        frames,
        hash,
        start: start.unwrap(),
        deficit,
        commands: disk.commands,
    }
}

#[test]
#[ignore = "requires both complete local original recordings"]
fn replay_originals() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/hires");
    for rate in [88_200, 96_000] {
        let data = fs::read(root.join(format!("{rate}.flac"))).unwrap();
        for latency in [400, 800, 1200, 1600] {
            let baseline = run(&data, rate, latency, false);
            let ahead = run(&data, rate, latency, true);
            assert_eq!(ahead.frames, baseline.frames);
            assert_eq!(ahead.hash, baseline.hash);
            if latency <= 1200 {
                assert_eq!(ahead.deficit, 0, "{rate} Hz at {latency} us/sector");
            }
            assert_eq!(
                ahead.frames,
                StreamInfo::parse(&data).unwrap().source_frames().unwrap()
            );
            assert!(
                ahead.commands < baseline.commands + 2,
                "{baseline:?}, {ahead:?}"
            );
            println!(
                "{rate} Hz at {latency} us/sector: {} exact frames, {:016x}, SD commands {}/{}, prefill {}→{} us, playback deficit {}→{} frames",
                ahead.frames,
                ahead.hash,
                baseline.commands,
                ahead.commands,
                baseline.start,
                ahead.start,
                baseline.deficit,
                ahead.deficit
            );
        }
    }
}
