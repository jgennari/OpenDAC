//! macOS bench check. Connect one Nano running the Live firmware, leave it on
//! the default Home screen, and close other Live clients before running:
//!
//! cargo test -p echolab-sim --test live_device -- --ignored --nocapture
//!
//! For the dedicated scope bench screen use ECHOLAB_LIVE_BENCH=1.
//! This sends only two wheel inputs and never arms playback.
//!
//! To check a `live-rx` or `live-stream` image, boot the Nano, leave the
//! startup probe screen visible, and run the check without sending input:
//!
//! ECHOLAB_LIVE_RX=1 cargo test -p echolab-sim --test live_device -- --ignored --nocapture
//!
//! Use ECHOLAB_LIVE_BUFFER=1 for the muted `live-buffer64` image or
//! ECHOLAB_LIVE_MATRIX=1 for `live-matrix64`, with the same test command.

#![cfg(target_os = "macos")]

use echolab::bench::{Plan, matrix, render::Renderer};
use echolab::live::{
    Command, FLAG_AUDIO_AVAILABLE, FRAME_LEN, PAGE_LEN, REPORT_LEN, Reply, Report,
    USB_MANUFACTURER, USB_PID, USB_PRODUCT, USB_USAGE, USB_USAGE_PAGE, USB_VID, diagnostic,
    framebuffer, reply, request,
};
use echolab::ui::{Event, Framebuffer, Ui};
use hidapi::{BusType, DeviceInfo, HidApi, HidDevice};
use std::thread;
use std::time::{Duration, Instant};

fn is_live(info: &DeviceInfo) -> bool {
    matches!(info.bus_type(), BusType::Usb)
        && info.vendor_id() == USB_VID
        && info.product_id() == USB_PID
        && info.usage_page() == USB_USAGE_PAGE
        && info.usage() == USB_USAGE
        && info.manufacturer_string() == Some(USB_MANUFACTURER)
        && info.product_string() == Some(USB_PRODUCT)
}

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
            panic!("expected Live status reply");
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
                panic!("expected Live page reply for chunk {index}");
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

fn check_rx_boot(initial: &Snapshot) {
    println!("startup DAC ID={:02X?}", initial.data.dac_id);
    if initial.frame != Framebuffer::rx_status([0; 4]) {
        let statuses: Vec<_> = (0..=u8::MAX)
            .filter(|&status| initial.frame == Framebuffer::ack_status(status))
            .collect();
        if !statuses.is_empty() {
            panic!("startup showed a DAC status screen matching codes {statuses:02X?}");
        }
        for y in 0..32 {
            let row: String = (0..128)
                .map(|x| if initial.frame.pixel(x, y) { '#' } else { ' ' })
                .collect();
            eprintln!("{}", row.trim_end());
        }
        panic!("expected PRE/ON/RUN/END to read 00/00/00/00");
    }
    println!("startup RX status PRE/ON/RUN/END=00/00/00/00");
    assert_eq!(initial.data.dac_id, Some([0x43, 0x13, 0x10]));
    assert_eq!(
        initial.data.flags & FLAG_AUDIO_AVAILABLE,
        0,
        "startup reported audio available"
    );
}

#[test]
#[ignore = "requires a Nano on Home, the RX proof or the idle bench screen"]
fn nano_live_round_trip() {
    let api = HidApi::new().expect("enumerate USB HID devices");
    let devices: Vec<_> = api.device_list().filter(|info| is_live(info)).collect();
    assert_eq!(devices.len(), 1, "connect exactly one EchoLab Live device");
    let device = devices[0].open_device(&api).expect("open EchoLab Live");
    let info = device.get_device_info().expect("read opened USB identity");
    assert!(is_live(&info), "opened device identity did not match");
    println!("{USB_MANUFACTURER} {USB_PRODUCT} {USB_VID:04x}:{USB_PID:04x} {info:?}");

    let mut bench = Bench { device, seq: 1 };
    let matrix = std::env::var("ECHOLAB_LIVE_MATRIX").as_deref() == Ok("1");
    if matrix || std::env::var("ECHOLAB_LIVE_BUFFER").as_deref() == Ok("1") {
        return nano_buffer_load(&mut bench, matrix);
    }
    let initial = bench.capture("initial", None);
    if std::env::var("ECHOLAB_LIVE_RX").as_deref() == Ok("1") {
        check_rx_boot(&initial);
        if std::env::var("ECHOLAB_LIVE_STOP").as_deref() == Ok("1") {
            check_muted_stop(&mut bench, &initial);
        }
        return;
    }

    let advance = Event::Rotate(1);
    let expected_advanced = if std::env::var("ECHOLAB_LIVE_BENCH").as_deref() == Ok("1") {
        use echolab::bench::{device, local};
        let mut controller = local::Controller::new();
        controller.set_scope_authority(true);
        controller.update_status(device::Bench::new(true).status);
        assert_eq!(initial.data.dac_id, Some([0x43, 0x13, 0x10]));
        assert_eq!(
            initial.frame,
            controller.framebuffer(),
            "expected idle 1 kHz bench"
        );
        controller.input(advance);
        assert_eq!(controller.case().hz, 1100);
        controller.framebuffer()
    } else {
        let mut ui = Ui::default();
        let rocker_fault = initial.frame != render(&ui, false);
        assert_eq!(
            initial.frame,
            render(&ui, rocker_fault),
            "leave the Nano on its default Home screen"
        );
        println!("rocker fault overlay={rocker_fault}");
        ui.input(advance);
        render(&ui, rocker_fault)
    };
    assert_eq!(bench.command(Command::Input(advance)), Reply::Ack);
    let advanced = bench.capture("rotate +1", Some(initial.data.revision));

    let retreat = Event::Rotate(-1);
    assert_eq!(bench.command(Command::Input(retreat)), Reply::Ack);
    let restored = bench.capture("rotate -1", Some(advanced.data.revision));

    assert_ne!(
        advanced.frame, initial.frame,
        "rotation did not change the display"
    );
    assert_eq!(
        advanced.frame, expected_advanced,
        "unexpected display after +1"
    );
    assert_eq!(
        restored.frame, initial.frame,
        "display did not return to its initial state"
    );
    assert_eq!(advanced.data.flags, initial.data.flags);
    assert_eq!(restored.data.flags, initial.data.flags);
    assert_eq!(initial.data.flags & FLAG_AUDIO_AVAILABLE, 0);
    assert_eq!(advanced.data.inputs, initial.data.inputs.wrapping_add(1));
    assert_eq!(restored.data.inputs, initial.data.inputs.wrapping_add(2));
}

/// Exercise an early fade and read a full framebuffer while PCM is active.
/// Opt in separately so the normal RX check remains read-only.
fn check_muted_stop(bench: &mut Bench, initial: &Snapshot) {
    use echolab::live::muted::{Command, Status, decode, request};
    let send = |bench: &mut Bench, cmd| bench.exchange(|seq| request(seq, cmd), decode);
    assert_eq!(
        send(bench, Command::Start),
        Status {
            state: 1,
            ..Status::default()
        }
    );
    let deadline = Instant::now() + Duration::from_secs(4);
    let wait_for = |bench: &mut Bench, state| loop {
        assert!(Instant::now() < deadline, "muted command timed out");
        thread::sleep(Duration::from_millis(40));
        let status = send(bench, Command::Status);
        assert_eq!(status.error, 0, "{status:?}");
        assert_ne!(status.state, 5, "{status:?}");
        if status.state == state {
            break status;
        }
    };
    let running = wait_for(bench, 2);
    let during = bench.capture("during PCM", None);
    assert_eq!(initial.frame, during.frame);
    assert!(during.data.uptime_ms > initial.data.uptime_ms);
    assert_eq!(during.data.flags & FLAG_AUDIO_AVAILABLE, 0);
    let stop = send(bench, Command::Stop);
    assert_eq!(stop.state, 3);
    assert!(stop.frames > running.frames);
    let done = wait_for(bench, 4);
    assert_eq!(done.frames, stop.frames + 480);
    assert!(done.frames < 144_000);
    assert_eq!(done.flags, [0; 4]);
    println!(
        "Early stop at {} frames, faded to {}",
        stop.frames, done.frames
    );
    check_rx_boot(&bench.capture("after PCM", None));
}

fn buffer_metrics(bench: &mut Bench) -> [u32; 14] {
    bench.exchange(
        |seq| {
            let mut r = [0; REPORT_LEN];
            r[..2].copy_from_slice(&[1, 13]);
            r[2..4].copy_from_slice(&seq.to_le_bytes());
            r
        },
        |r, seq| {
            (r[..2] == [1, 0x8d] && r[2..4] == seq.to_le_bytes() && &r[4..8] == b"BUF1").then(
                || {
                    std::array::from_fn(|i| {
                        u32::from_le_bytes(r[8 + 4 * i..12 + 4 * i].try_into().unwrap())
                    })
                },
            )
        },
    )
}

fn matrix_status(bench: &mut Bench, id: u8) -> [u32; 3] {
    bench.exchange(
        |seq| {
            let mut r = [0; REPORT_LEN];
            r[..2].copy_from_slice(&[1, 14]);
            r[2..4].copy_from_slice(&seq.to_le_bytes());
            r[4] = id;
            r
        },
        |r, seq| {
            (r[..2] == [1, 0x8e] && r[2..4] == seq.to_le_bytes() && &r[4..8] == b"MAT1").then(
                || {
                    std::array::from_fn(|i| {
                        u32::from_le_bytes(r[8 + 4 * i..12 + 4 * i].try_into().unwrap())
                    })
                },
            )
        },
    )
}

const FADE_FRAMES: u32 = 480;

fn matrix_hash(plan: Plan, stop_frame: Option<u32>) -> u32 {
    let mut renderer = Renderer::new(plan);
    let count = stop_frame.map_or(plan.frames(), |at| at + FADE_FRAMES);
    let mut hash = 0x811c9dc5u32;
    for index in 0..count {
        let mut pair = renderer.next_frame().expect("matrix renderer ended early");
        if let Some(at) = stop_frame.filter(|&at| index >= at) {
            let gain = i64::from(FADE_FRAMES - 1 - (index - at));
            pair = pair.map(|word| (i64::from(word) * gain / i64::from(FADE_FRAMES)) as i32);
        }
        for word in pair {
            hash = (hash ^ word as u32).wrapping_mul(0x01000193);
        }
    }
    if stop_frame.is_none() {
        assert_eq!(renderer.next_frame(), None);
    }
    hash
}

/// Both muted buffered images answer BUF1. Never retry a Start.
fn nano_buffer_load(bench: &mut Bench, run_matrix: bool) {
    assert_eq!(buffer_metrics(bench)[13], 48_000_000);
    if run_matrix {
        for (id, frames) in [(1, 72_528), (2, 72_000)] {
            let plan = matrix::plan(id).expect("missing host matrix plan");
            assert_eq!(plan.frames(), frames, "matrix plan {id}");
            let [selected, total, _] = matrix_status(bench, id);
            assert_eq!((selected, total), (u32::from(id), frames));
            println!("MAT1 selected plan={selected} total={total}");
            check_buffer_runs(bench, Some((id, plan)));
        }
    } else {
        check_buffer_runs(bench, None);
    }
}

fn check_buffer_runs(bench: &mut Bench, matrix_plan: Option<(u8, Plan)>) {
    use echolab::live::muted::{self, Command as M};
    let send = |b: &mut Bench, c| b.exchange(|seq| muted::request(seq, c), muted::decode);
    let total_frames = matrix_plan.map_or(144_000, |(_, plan)| plan.frames());
    // Leave time for all the input reports and the full mirror before playback ends.
    let mirror_limit = matrix_plan.map_or(138_000, |_| total_frames - 16_000);
    for early in [true, false] {
        let initial = bench.capture("before", None);
        assert_eq!(initial.data.dac_id, Some([0x43, 0x13, 0x10]));
        assert_eq!(initial.data.flags & FLAG_AUDIO_AVAILABLE, 0);
        assert!(matches!(send(bench, M::Status).state, 0 | 4));
        assert_eq!(send(bench, M::Start).state, 1);
        let start = Instant::now();
        let mut stop = None;
        let mut inputs = 0;
        let mut reads = 0;
        let done = loop {
            assert!(start.elapsed() < Duration::from_secs(6));
            let status = send(bench, M::Status);
            if status.state >= 4 {
                break status;
            }
            if status.state != 2 {
                thread::sleep(Duration::from_millis(3));
                continue;
            }
            if early && status.frames >= 12_000 && stop.is_none() {
                let now = Instant::now();
                let ack = send(bench, M::Stop);
                assert_eq!(ack.state, 3);
                stop = Some((now, ack.frames));
            } else if status.frames < mirror_limit {
                for event in [
                    Event::Rotate(1),
                    Event::Select,
                    Event::Back,
                    Event::Rotate(-1),
                ] {
                    assert_eq!(bench.command(Command::Input(event)), Reply::Ack);
                    inputs += 1;
                }
                let snap = bench.try_capture(None).expect("coherent active mirror");
                assert_eq!(snap.frame, initial.frame);
                reads += 1;
            }
        };
        let elapsed = start.elapsed();
        let latency = stop.map(|(t, _)| t.elapsed());
        let m = buffer_metrics(bench);
        println!(
            "early={early} terminal={done:?} host={elapsed:?} stop_to_terminal={latency:?} mirrors={reads} inputs={inputs} BUF1={m:?}"
        );
        assert_eq!((done.state, done.error, done.flags), (4, 0, [0; 4]));
        let stop_frame = stop.map(|(_, frames)| frames);
        assert_eq!(stop_frame.is_some(), early);
        assert_eq!(
            done.frames,
            stop_frame.map_or(total_frames, |at| at + FADE_FRAMES)
        );
        if let Some((id, plan)) = matrix_plan {
            if let Some(at) = stop_frame {
                assert!((12_000..total_frames - FADE_FRAMES).contains(&at));
            }
            let [selected, total, hash] = matrix_status(bench, 0);
            let expected = matrix_hash(plan, stop_frame);
            println!(
                "MAT1 plan={selected} total={total} early={early} stop_frame={stop_frame:?} hash={hash:08x} expected={expected:08x}"
            );
            assert_eq!((selected, total), (u32::from(id), total_frames));
            assert_eq!(hash, expected, "matrix plan {id}, early={early}");
            assert_eq!(m[1], done.frames.div_ceil(128), "published blocks");
            assert!(m[3] > 0 && m[12] > 0, "missing timing samples");
            assert_eq!(
                m[11],
                if initial.data.flags & echolab::live::FLAG_OLED_HEALTHY != 0 {
                    556
                } else {
                    0
                }
            );
        }
        assert_eq!(m[0], done.frames);
        assert!(m[1] >= 2 && m[2] > 0 && m[3] < 128_000 && (1..=32).contains(&m[4]));
        assert_eq!(&m[5..7], &[0, 0]);
        assert_eq!(m[7] > 0, early);
        assert!((1..4096).contains(&m[8]) && m[9] > 0 && reads > 0);
        assert_eq!(m[10], inputs);
        assert_eq!(m[13], 48_000_000);
    }
}
