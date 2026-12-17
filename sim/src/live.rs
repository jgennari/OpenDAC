//! The desktop side of EchoLab Live Device.

use echolab::bench::wire::{Request, Status};
use echolab::ui::{Event, Framebuffer};

#[cfg(target_os = "macos")]
use std::sync::{Arc, Mutex, mpsc};

#[cfg(any(target_os = "macos", test))]
mod protocol;
#[cfg(target_os = "macos")]
mod worker;

/// Open lazily after all arguments validate. Keep one device and sequence
/// counter for the entire CLI matrix so a reconnect cannot switch units.
pub(crate) fn bench_session() -> impl FnMut(Request) -> Result<Status, String> {
    #[cfg(target_os = "macos")]
    {
        worker::bench_session()
    }
    #[cfg(not(target_os = "macos"))]
    {
        |_| Err("Live Device bench commands are available on macOS".into())
    }
}

pub(crate) fn diagnostics(loader: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        worker::diagnostics(loader).map_err(String::from)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = loader;
        Err("Live Device diagnostics are available on macOS".into())
    }
}

pub(crate) fn wake() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    {
        let [ack, power, pcm, class_h, hp, slot] = worker::wake()?;
        println!(
            r#"{{"low_ack":{},"power":{power},"pcm":{pcm},"class_h":{class_h},"hp":{hp},"slot_b":{slot}}}"#,
            ack == 1
        );
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    Err("Live Device wake observations are available on macOS".into())
}

pub(crate) fn health() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;

        let json = worker::health()?.json();
        writeln!(std::io::stdout().lock(), "{json}")?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    Err("Live Device health checks are available on macOS".into())
}

pub(crate) fn size() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;

        let json = worker::size()?.json();
        writeln!(std::io::stdout().lock(), "{json}")?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    Err("Live Device size reports are available on macOS".into())
}

pub(crate) fn dma_snapshot() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;

        let json = worker::dma_snapshot()?.json();
        writeln!(std::io::stdout().lock(), "{json}")?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    Err("Live Device DMA snapshots are available on macOS".into())
}

pub(crate) fn muted_check(stop: bool) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;

        let json = protocol::muted::json(worker::muted_check(stop)?);
        writeln!(std::io::stdout().lock(), "{json}")?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = stop;
        Err("Live Device muted commands are available on macOS".into())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum HardwareTest {
    Rail,
    Amp,
    Tone,
}

impl HardwareTest {
    fn name(self) -> &'static str {
        match self {
            Self::Rail => "rail",
            Self::Amp => "amp",
            Self::Tone => "tone",
        }
    }
}

pub(crate) fn hardware_test(
    test: HardwareTest,
    once: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;

    const NO_STATUS: &str = r#"{"state":null,"error":null}"#;
    #[cfg(target_os = "macos")]
    match worker::hardware_test(test, once) {
        Ok(status) => {
            writeln!(std::io::stdout().lock(), "{}", status.json())?;
            Ok(())
        }
        Err(failure) => {
            let json = failure.status.map(protocol::hardware_test::Status::json);
            writeln!(
                std::io::stdout().lock(),
                "{}",
                json.as_deref().unwrap_or(NO_STATUS)
            )?;
            Err(failure.message.into())
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = once;
        writeln!(std::io::stdout().lock(), "{NO_STATUS}")?;
        Err(format!(
            "Live Device {} commands are available on macOS",
            test.name()
        )
        .into())
    }
}

/// Only the interactive desktop polls this. Headless renders stay USB-free.
pub(crate) fn device_available() -> bool {
    #[cfg(target_os = "macos")]
    return worker::device_available();
    #[cfg(not(target_os = "macos"))]
    false
}

pub(crate) struct Live {
    status: &'static str,
    #[cfg(target_os = "macos")]
    shared: Arc<Mutex<worker::Snapshot>>,
    #[cfg(target_os = "macos")]
    input: Option<Arc<mpsc::SyncSender<worker::Command>>>,
}

impl Live {
    pub(crate) fn new() -> Self {
        #[cfg(target_os = "macos")]
        {
            let mut live = Self {
                status: "Looking for EchoLab Live over USB…",
                shared: Arc::new(Mutex::new(worker::Snapshot::default())),
                input: None,
            };
            if worker::start(Arc::downgrade(&live.shared)).is_err() {
                live.status = "Could not start USB connection";
            }
            live
        }
        #[cfg(not(target_os = "macos"))]
        Self {
            status: "Live Device is available on macOS",
        }
    }

    pub(crate) fn send(&mut self, event: Event) {
        #[cfg(target_os = "macos")]
        if let Some(input) = &self.input {
            let _ = input.try_send(worker::Command::Input(worker::Input::new(event)));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = event;
    }

    pub(crate) fn request_loader(&mut self) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(input) = &self.input
            && let Ok(mut snapshot) = self.shared.lock()
            && let Some(current) = &snapshot.input
            && Arc::ptr_eq(input, current)
            && input.try_send(worker::Command::Loader).is_ok()
        {
            self.status = "Requesting USB Loader…";
            self.input = None;
            snapshot.status = Some(self.status);
            snapshot.input = None;
            return true;
        }
        false
    }

    pub(crate) fn poll(&mut self) -> Option<Framebuffer> {
        #[cfg(target_os = "macos")]
        if let Ok(mut snapshot) = self.shared.try_lock() {
            if let Some(status) = snapshot.status {
                self.status = status;
            }
            self.input = snapshot.input.clone();
            return snapshot.frame.take();
        }
        None
    }

    pub(crate) fn status(&self) -> &str {
        self.status
    }

    pub(crate) fn connected(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.input.is_some()
        }
        #[cfg(not(target_os = "macos"))]
        false
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    #[test]
    fn loader_request_only_queues_once_on_the_cached_connection() {
        let shared = Arc::new(Mutex::new(worker::Snapshot::default()));
        let mut live = Live {
            status: "",
            shared: shared.clone(),
            input: None,
        };
        assert!(!live.request_loader());

        let (old, old_receiver) = mpsc::sync_channel(1);
        shared.lock().unwrap().input = Some(Arc::new(old));
        live.poll();

        let (current, receiver) = mpsc::sync_channel(1);
        shared.lock().unwrap().input = Some(Arc::new(current));
        assert!(!live.request_loader());
        assert!(matches!(
            old_receiver.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));

        live.poll();
        live.send(Event::Play);
        assert!(!live.request_loader());
        assert!(matches!(receiver.try_recv(), Ok(worker::Command::Input(_))));
        assert!(live.request_loader());
        live.poll();
        assert!(!live.connected());
        assert_eq!(live.status(), "Requesting USB Loader…");
        assert!(!live.request_loader());
        assert!(matches!(receiver.try_recv(), Ok(worker::Command::Loader)));
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }
}
