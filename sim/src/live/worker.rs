use super::HardwareTest;
use super::protocol::{DmaSnapshot, Health, Session, SizeReport, Transport, hardware_test};
use echolab::bench::wire::{Request, Status};
use echolab::live::{
    FLAG_AUDIO_AVAILABLE, FLAG_OLED_HEALTHY, REPORT_LEN, Report, USB_MANUFACTURER, USB_PID,
    USB_PRODUCT, USB_USAGE, USB_USAGE_PAGE, USB_VID,
};
use echolab::ui::{Event, Framebuffer};
use hidapi::{BusType, DeviceInfo, HidApi, HidDevice};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(33);
const RECONNECT_INTERVAL: Duration = Duration::from_millis(750);
const INPUT_CAPACITY: usize = 32;
const INPUT_MAX_AGE: Duration = Duration::from_millis(350);
const LOG_INTERVAL: Duration = Duration::from_millis(250);
const LOG_HEARTBEAT: Duration = Duration::from_secs(5);
const WAITING: &str = "Connect EchoLab Live over USB";

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) status: Option<&'static str>,
    pub(super) input: Option<Arc<mpsc::SyncSender<Command>>>,
    pub(super) frame: Option<Framebuffer>,
}

pub(super) enum Command {
    Input(Input),
    Loader,
}

pub(super) struct Input {
    event: Event,
    queued: Instant,
}

impl Input {
    pub(super) fn new(event: Event) -> Self {
        Self {
            event,
            queued: Instant::now(),
        }
    }
}

type Mailbox = Weak<Mutex<Snapshot>>;

pub(super) fn start(shared: Mailbox) -> std::io::Result<()> {
    thread::Builder::new()
        .name("echolab-live-usb".into())
        .spawn(move || run(shared))?;
    Ok(())
}

pub(super) fn diagnostics(loader: bool) -> Result<(), &'static str> {
    if loader {
        let mut session = Session::new(open()?, 1);
        session.loader()?;
        println!("EchoLab Live acknowledged the loader request");
        return Ok(());
    }

    let mut sequence = 1;
    let mut last_error = None;
    loop {
        let error = match open() {
            Ok(device) => {
                let mut session = Session::new(device, sequence);
                let error = log_session(&mut session, &mut last_error);
                sequence = session.next_sequence();
                error
            }
            Err(error) => error,
        };
        if last_error != Some(error) {
            eprintln!("{error}");
            last_error = Some(error);
        }
        thread::sleep(RECONNECT_INTERVAL);
    }
}

pub(super) fn wake() -> Result<[u8; 6], &'static str> {
    Session::new(open()?, 1).wake()
}

pub(super) fn size() -> Result<SizeReport, &'static str> {
    Session::new(open()?, 1).size()
}

pub(super) fn dma_snapshot() -> Result<DmaSnapshot, &'static str> {
    Session::new(open()?, 1).dma_snapshot()
}

pub(super) fn bench_session() -> impl FnMut(Request) -> Result<Status, String> {
    let mut device = None;
    move |request| {
        let session = match &mut device {
            Some(session) => session,
            None => device.insert(Session::new(open()?, 1)),
        };
        session.bench(request)
    }
}

pub(super) fn health() -> Result<Health, &'static str> {
    // HID feature calls are synchronous. Bound the CLI even if one stalls.
    let (send, receive) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("echolab-live-health".into())
        .spawn(move || {
            let result = open().and_then(|device| Session::new(device, 1).health());
            let _ = send.send(result);
        })
        .map_err(|_| "Could not start the EchoLab Live health check")?;
    receive
        .recv_timeout(Duration::from_secs(5))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => "EchoLab Live health check timed out",
            mpsc::RecvTimeoutError::Disconnected => {
                "EchoLab Live health check stopped unexpectedly"
            }
        })?
}

pub(super) fn muted_check(stop: bool) -> Result<echolab::live::muted::Status, String> {
    // Bound the CLI even if a synchronous HID call stalls.
    let deadline = Instant::now() + Duration::from_secs(5);
    let (send, receive) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("echolab-live-muted".into())
        .spawn(move || {
            let result = open()
                .map_err(String::from)
                .and_then(|device| Session::new(device, 1).muted_check(stop, deadline));
            let _ = send.send(result);
        })
        .map_err(|_| "Could not start the EchoLab Live muted command")?;
    receive
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => super::protocol::muted::TIMEOUT,
            mpsc::RecvTimeoutError::Disconnected => {
                "EchoLab Live muted command stopped unexpectedly"
            }
        })?
}

pub(super) fn hardware_test(
    test: HardwareTest,
    once: bool,
) -> Result<hardware_test::Status, hardware_test::Failure> {
    // Bound the CLI even if a synchronous HID call stalls.
    let deadline = Instant::now() + Duration::from_secs(5);
    let (send, receive) = mpsc::sync_channel(1);
    let name = test.name();
    thread::Builder::new()
        .name(format!("echolab-live-{name}"))
        .spawn(move || {
            let result = open()
                .map_err(hardware_test::Failure::from)
                .and_then(|device| Session::new(device, 1).hardware_test(test, once, deadline));
            let _ = send.send(result);
        })
        .map_err(|_| format!("Could not start the EchoLab Live {name} command"))?;
    receive
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => test.timeout(),
            mpsc::RecvTimeoutError::Disconnected => {
                format!("EchoLab Live {name} command stopped unexpectedly")
            }
        })?
}

fn log_session(
    session: &mut Session<HidDevice>,
    last_error: &mut Option<&'static str>,
) -> &'static str {
    let mut previous = None;
    let mut heartbeat = Instant::now();
    loop {
        let data = match session.diagnostics() {
            Ok(data) => data,
            Err(error) => return error,
        };
        *last_error = None;
        let key = (data.inputs, data.revision, data.flags, data.dac_id);
        if previous != Some(key) || Instant::now() >= heartbeat {
            let dac = match data.dac_id {
                Some([a, b, c]) => format!("{a:02X} {b:02X} {c:02X}"),
                None => String::from("unavailable"),
            };
            println!(
                "uptime={}ms inputs={} revision={} flags=0x{:02X} dac_id={dac}",
                data.uptime_ms, data.inputs, data.revision, data.flags
            );
            previous = Some(key);
            heartbeat = Instant::now() + LOG_HEARTBEAT;
        }
        thread::sleep(LOG_INTERVAL);
    }
}

fn run(shared: Mailbox) {
    let mut sequence = 1;
    let mut loader_status = None;
    while shared.strong_count() != 0 {
        let status = match open() {
            Ok(device) => {
                let mut session = Session::new(device, sequence);
                let result = connected(&shared, &mut session);
                sequence = session.next_sequence();
                match result {
                    Ok(ConnectionEnd::Closed) => return,
                    Ok(ConnectionEnd::Loader(status)) => {
                        loader_status = Some(status);
                        status
                    }
                    Err(status) => {
                        loader_status = None;
                        status
                    }
                }
            }
            Err(status) if status == WAITING => loader_status.unwrap_or(status),
            Err(status) => status,
        };
        if let Some(shared) = shared.upgrade() {
            *shared.lock().unwrap() = Snapshot {
                status: Some(status),
                ..Snapshot::default()
            };
        }
        thread::sleep(RECONNECT_INTERVAL);
    }
}

// macOS hidapi shares a process-wide HID manager. Serialize enumeration
// with opening so a last discovery poll cannot race a target switch.
static HID_MANAGER: Mutex<()> = Mutex::new(());

fn identify(api: &HidApi) -> Result<&DeviceInfo, &'static str> {
    let mut matches = api.device_list().filter(|info| is_echolab(info));
    let info = matches.next().ok_or(WAITING)?;
    if matches.any(|other| other.path() != info.path()) {
        return Err("Connect just one EchoLab Live device");
    }
    Ok(info)
}

/// Return the last scan immediately. Coalesce requests if macOS is slow,
/// and sleep between requests (in particular, while Live owns the device).
pub(super) fn device_available() -> bool {
    use std::sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    };
    static PRESENT: AtomicBool = AtomicBool::new(false);
    static SCAN: OnceLock<mpsc::SyncSender<()>> = OnceLock::new();
    let scan = SCAN.get_or_init(|| {
        let (send, receive) = mpsc::sync_channel(1);
        if let Err(error) = thread::Builder::new()
            .name("echolab-discovery".into())
            .spawn(move || {
                while receive.recv().is_ok() {
                    let Ok(_guard) = HID_MANAGER.lock() else {
                        break;
                    };
                    let present = HidApi::new().is_ok_and(|api| identify(&api).is_ok());
                    PRESENT.store(present, Ordering::Relaxed);
                }
            })
        {
            eprintln!("Cannot monitor USB devices: {error}");
        }
        send
    });
    let _ = scan.try_send(());
    PRESENT.load(Ordering::Relaxed)
}

fn open() -> Result<HidDevice, &'static str> {
    let _guard = HID_MANAGER.lock().map_err(|_| "USB discovery stopped")?;
    let api = HidApi::new().map_err(|_| "Could not enumerate USB devices")?;
    let info = identify(&api)?;
    let device = info
        .open_device(&api)
        .map_err(|_| "Could not open EchoLab Live over USB")?;
    let opened = device
        .get_device_info()
        .map_err(|_| "Could not identify the USB device")?;
    if !is_echolab(&opened) {
        return Err("USB device identity changed while connecting");
    }
    Ok(device)
}

fn is_echolab(info: &DeviceInfo) -> bool {
    matches!(info.bus_type(), BusType::Usb)
        && info.vendor_id() == USB_VID
        && info.product_id() == USB_PID
        && info.usage_page() == USB_USAGE_PAGE
        && info.usage() == USB_USAGE
        && info.manufacturer_string() == Some(USB_MANUFACTURER)
        && info.product_string() == Some(USB_PRODUCT)
}

enum ConnectionEnd {
    Closed,
    Loader(&'static str),
}

fn connected(
    shared: &Mailbox,
    session: &mut Session<impl Transport>,
) -> Result<ConnectionEnd, &'static str> {
    // The receiver belongs to this device session. Dropping it discards queued commands
    // and invalidates any sender the UI still holds before a reconnect.
    let (send, receive) = mpsc::sync_channel(INPUT_CAPACITY);
    let send = Arc::new(send);
    let mut has_frame = false;
    while shared.strong_count() != 0 {
        let (flags, frame) = session.refresh()?;
        if let Some(shared) = shared.upgrade() {
            let mut snapshot = shared.lock().unwrap();
            if let Some(frame) = frame {
                snapshot.frame = Some(frame);
                if !has_frame {
                    snapshot.input = Some(send.clone());
                    has_frame = true;
                }
            }
            if snapshot.input.is_some() {
                snapshot.status = Some(device_status(flags));
            } else if !has_frame {
                snapshot.status = Some("Reading EchoLab Live display…");
            }
        }
        let next_poll = Instant::now() + POLL_INTERVAL;
        while Instant::now() < next_poll && shared.strong_count() != 0 {
            let Ok(command) =
                receive.recv_timeout(next_poll.saturating_duration_since(Instant::now()))
            else {
                break;
            };
            if shared.strong_count() == 0 {
                break;
            }
            match command {
                Command::Input(input) if input.queued.elapsed() <= INPUT_MAX_AGE => {
                    session.input(input.event)?;
                }
                Command::Input(_) => {}
                Command::Loader => {
                    let status = match session.loader() {
                        Ok(()) => "Loader request acknowledged · Waiting for EchoLab Live",
                        Err(error) => error,
                    };
                    return Ok(ConnectionEnd::Loader(status));
                }
            }
        }
    }
    Ok(ConnectionEnd::Closed)
}

fn device_status(flags: u8) -> &'static str {
    match (
        flags & FLAG_OLED_HEALTHY != 0,
        flags & FLAG_AUDIO_AVAILABLE != 0,
    ) {
        (true, true) => "EchoLab Live connected",
        (false, true) => "EchoLab Live connected · OLED unavailable",
        (true, false) => "EchoLab Live connected · Audio unavailable",
        (false, false) => "EchoLab Live connected · OLED and audio unavailable",
    }
}

impl Transport for HidDevice {
    fn set_report(&self, report: &Report) -> Result<(), &'static str> {
        // HIDAPI uses a leading zero at its API boundary for unnumbered reports.
        let mut buffer = [0; REPORT_LEN + 1];
        buffer[1..].copy_from_slice(report);
        self.send_feature_report(&buffer)
            .map_err(|_| "EchoLab Live USB write failed")
    }

    fn get_report(&self) -> Result<Report, &'static str> {
        let mut buffer = [0; REPORT_LEN + 1];
        let count = self
            .get_feature_report(&mut buffer)
            .map_err(|_| "EchoLab Live USB read failed")?;
        if count != buffer.len() || buffer[0] != 0 {
            return Err("EchoLab Live sent an invalid USB report");
        }
        Ok(buffer[1..].try_into().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::Live;
    use echolab::live::{Command as ProtocolCommand, PAGE_COUNT, diagnostic, request, serve};
    use std::cell::{Cell, RefCell};

    const SECOND_STATUS_SEQUENCE: u16 = 2 + PAGE_COUNT as u16;

    struct LoaderTransport {
        live: RefCell<Live>,
        acknowledge: bool,
        requests: RefCell<Vec<Report>>,
        response: Cell<Report>,
    }

    impl Transport for &LoaderTransport {
        fn set_report(&self, report: &Report) -> Result<(), &'static str> {
            self.requests.borrow_mut().push(*report);
            let seq = u16::from_le_bytes([report[2], report[3]]);
            if seq == SECOND_STATUS_SEQUENCE {
                assert_eq!(*report, request(seq, ProtocolCommand::Status));
                let mut live = self.live.borrow_mut();
                assert!(live.poll().is_some());
                assert!(live.request_loader());
            }

            let response = if *report == diagnostic::loader_request(seq) && !self.acknowledge {
                diagnostic::response(
                    &diagnostic::request(seq),
                    diagnostic::Diagnostics::default(),
                )
            } else {
                diagnostic::response(report, diagnostic::Diagnostics::default())
            };
            self.response.set(response.map_or_else(
                || serve(report, &Framebuffer::default(), 0, 0).0,
                |(reply, _)| reply,
            ));
            Ok(())
        }

        fn get_report(&self) -> Result<Report, &'static str> {
            Ok(self.response.get())
        }
    }

    #[test]
    fn loader_ends_the_current_session_after_one_attempt_regardless_of_ack() {
        for (acknowledge, expected_status) in [
            (
                true,
                "Loader request acknowledged · Waiting for EchoLab Live",
            ),
            (false, "EchoLab Live did not acknowledge the loader request"),
        ] {
            let shared = Arc::new(Mutex::new(Snapshot::default()));
            let device = LoaderTransport {
                live: RefCell::new(Live {
                    status: "",
                    shared: shared.clone(),
                    input: None,
                }),
                acknowledge,
                requests: RefCell::default(),
                response: Cell::new([0; REPORT_LEN]),
            };
            let mut session = Session::new(&device, 1);
            assert!(matches!(
                connected(&Arc::downgrade(&shared), &mut session),
                Ok(ConnectionEnd::Loader(status)) if status == expected_status
            ));
            let requests = device.requests.borrow();
            let loader_request = diagnostic::loader_request(SECOND_STATUS_SEQUENCE + 2);
            assert!(requests.ends_with(&[
                diagnostic::request(SECOND_STATUS_SEQUENCE + 1),
                loader_request,
            ]));
            assert_eq!(
                requests
                    .iter()
                    .filter(|report| report[1] == loader_request[1])
                    .count(),
                1
            );
        }
    }
}
