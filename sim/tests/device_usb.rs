//! macOS check for the hardware player. Connect one Nano running the player,
//! leave it on Home with Player highlighted, and close other device clients.
//!
//! cargo test -p opendac-sim --test device_usb -- --ignored --nocapture

#![cfg(target_os = "macos")]

use hidapi::{HidApi, HidDevice};
use opendac::device_protocol::{
    Command, FLAG_AUDIO_AVAILABLE, FRAME_LEN, PAGE_LEN, REPORT_LEN, Reply, Report, USB_PID,
    USB_VID, diagnostic, framebuffer, reply, request,
};
use opendac::ui::{Event, Framebuffer, Ui};
use opendac_sim::device_identity::is_control_device;
use std::thread;
use std::time::{Duration, Instant};

struct Bench {
    device: HidDevice,
    seq: u16,
}

struct Snapshot {
    frame: Framebuffer,
    data: diagnostic::Diagnostics,
    checksum: u32,
}

impl Bench {
    fn exchange<T>(
        &mut self,
        encode: impl FnOnce(u16) -> Report,
        decode: impl Fn(&Report, u16) -> Option<T>,
    ) -> T {
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        let mut buffer = [0; REPORT_LEN + 1];
        buffer[1..].copy_from_slice(&encode(seq));
        self.device
            .send_feature_report(&buffer)
            .expect("USB SET_REPORT failed");

        // Poll for a fresh reply without resending the command.
        for _ in 0..10 {
            buffer.fill(0);
            let len = self
                .device
                .get_feature_report(&mut buffer)
                .expect("USB GET_REPORT failed");
            assert_eq!(len, buffer.len(), "unexpected feature report length");
            assert_eq!(buffer[0], 0, "unexpected HID report ID");
            if let Some(response) = decode(buffer[1..].try_into().unwrap(), seq) {
                return response;
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!("no valid USB reply for sequence {seq}");
    }

    fn command(&mut self, command: Command) -> Reply {
        self.exchange(|seq| request(seq, command), reply)
    }

    fn capture(&mut self, stage: &str, previous_revision: Option<u32>) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            assert!(Instant::now() < deadline, "{stage}: no coherent frame");
            if let Some(snapshot) = self.try_capture(previous_revision) {
                println!(
                    "{stage}: checksum={:08x} {:?}",
                    snapshot.checksum, snapshot.data
                );
                return snapshot;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn try_capture(&mut self, previous_revision: Option<u32>) -> Option<Snapshot> {
        let Reply::Status { revision, flags } = self.command(Command::Status) else {
            panic!("expected USB control status reply");
        };
        if Some(revision) == previous_revision {
            return None;
        }
        let mut bytes = [0; FRAME_LEN];
        for (index, chunk) in bytes.chunks_exact_mut(PAGE_LEN).enumerate() {
            let Reply::Page {
                revision: page_revision,
                index: page_index,
                bytes: page,
            } = self.command(Command::Page(index as u8))
            else {
                panic!("expected USB control page reply for chunk {index}");
            };
            assert_eq!(usize::from(page_index), index, "wrong display chunk");
            if page_revision != revision {
                return None;
            }
            chunk.copy_from_slice(&page);
        }

        let data = self.exchange(diagnostic::request, |report, seq| {
            (report[1] == 0x84)
                .then(|| diagnostic::decode(report, seq))
                .flatten()
        });
        if (data.revision, data.flags) != (revision, flags) {
            return None;
        }
        let checksum = bytes.iter().fold(0x811c9dc5u32, |hash, &byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x01000193)
        });
        Some(Snapshot {
            frame: framebuffer(&bytes),
            data,
            checksum,
        })
    }
}

fn render(ui: &Ui, rocker_fault: bool) -> Framebuffer {
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    if rocker_fault {
        frame.rocker_fault();
    }
    frame
}

#[test]
#[ignore = "requires a physical Nano running the hardware player"]
fn nano_device_round_trip() {
    let mut bench = open_bench();
    let mut ui = Ui::nano();
    ui.set_battery(opendac::battery::Battery {
        // Stable USB bench fixture with GPIO2.3 high for at least one second.
        supply: opendac::battery::Supply::Full,
        level: Some(4),
        percent: Some(100),
        low: false,
    });
    ui.enable_music();
    ui.enable_usb();
    ui.equalizer().restore(None, false, Default::default());
    let mut snapshot = bench.capture("Home", None);
    let starting_frame = snapshot.frame.clone();
    let rocker_fault = [false, true]
        .into_iter()
        .find(|&fault| starting_frame == render(&ui, fault))
        .expect("leave the Nano on Home with Player highlighted");
    let flags = snapshot.data.flags;
    assert_ne!(flags & FLAG_AUDIO_AVAILABLE, 0);

    let actions = [
        ("Open Library", Event::Select),
        ("Back to Player", Event::Back),
        ("Home Tools", Event::Rotate(2)),
        ("Open Tools", Event::Select),
        ("Open Sine Tone", Event::Select),
        ("Increase tone frequency", Event::Rotate(1)),
        ("Back to Tools", Event::Back),
        ("Back to Home Tools", Event::Back),
        ("Home Settings", Event::Rotate(2)),
        ("Open Settings", Event::Select),
        ("Open Screen Timeout", Event::Select),
        ("Back to Settings", Event::Back),
        ("Back to Home Settings", Event::Back),
        ("Return to Player", Event::Rotate(-4)),
    ];
    for (stage, event) in actions {
        assert_eq!(ui.nano_input(event), None, "{stage}: requested playback");
        let expected = render(&ui, rocker_fault);
        assert_eq!(bench.command(Command::Input(event)), Reply::Ack, "{stage}");
        let next = bench.capture(stage, Some(snapshot.data.revision));
        assert_ne!(
            next.frame, snapshot.frame,
            "{stage}: display did not change"
        );
        assert_eq!(next.frame, expected, "{stage}: unexpected display");
        assert_eq!(next.data.flags, flags, "{stage}: diagnostic flags changed");
        assert_eq!(
            next.data.inputs,
            snapshot.data.inputs.wrapping_add(1),
            "{stage}: expected one input"
        );
        snapshot = next;
    }
    assert_eq!(snapshot.frame, starting_frame, "did not return to Home");
}

fn open_bench() -> Bench {
    let api = HidApi::new().expect("enumerate USB HID devices");
    let devices: Vec<_> = api
        .device_list()
        .filter(|info| is_control_device(info))
        .collect();
    assert_eq!(devices.len(), 1, "connect exactly one OpenDAC Nano");
    let device = devices[0].open_device(&api).expect("open the OpenDAC Nano");
    let info = device.get_device_info().expect("read opened USB identity");
    assert!(
        is_control_device(&info),
        "opened device identity did not match"
    );
    println!("{USB_VID:04x}:{USB_PID:04x} {info:?}");

    Bench { device, seq: 1 }
}

#[test]
#[ignore = "requires one physical Nano with BAT1 telemetry"]
fn battery_observations() {
    use opendac::device_protocol::battery;
    let mut bench = open_bench();
    let mut counts = Vec::new();
    for _ in 0..12 {
        let r = bench.exchange(battery::request, |r, seq| {
            let mut expected = battery::request(seq);
            expected[1] |= 0x80;
            (r[..4] == expected[..4] && &r[4..8] == b"BAT1").then_some(*r)
        });
        let word = |n: usize| u32::from_le_bytes(r[n..n + 4].try_into().unwrap());
        counts.push(word(12));
        assert_eq!(r[8] & 4, 4);
        println!(
            "samples={} edges={} B-valid={} GPIO2.3={}",
            word(12),
            word(16),
            r[8] & 1,
            (r[8] >> 1) & 1
        );
        for (label, n) in [("latest", 20), ("last detached", 32)] {
            if r[n] == 0 {
                continue;
            }
            let raw = word(n + 2) & 0xffff;
            let scaled = word(n + 4) & 0xffff;
            assert!(raw < 1024);
            assert_eq!(scaled, raw * 5000 / 1024);
            println!(
                "{label} raw={raw} scaled={scaled} age_ms={} GPIO2.3={}",
                word(n + 8),
                r[n + 1]
            );
        }
        thread::sleep(Duration::from_millis(250));
    }
    assert_ne!(counts.first(), counts.last(), "no fresh battery sample");
}
