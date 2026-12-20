//! Host transports for OpenDAC Live.

#[cfg(not(target_arch = "wasm32"))]
use echolab::ui::{Event, Framebuffer};

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use std::sync::{Arc, Mutex, mpsc};

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_arch = "wasm32"
))]
mod display;
#[cfg(target_arch = "wasm32")]
pub(crate) use display::device_status;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod protocol;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod worker;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::{Live, connect_web};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn diagnostics(loader: bool) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        worker::diagnostics(loader).map_err(String::from)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = loader;
        Err("OpenDAC Live diagnostics are available on macOS, Windows, and Linux".into())
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn wake() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        let [ack, power, pcm, class_h, hp, slot] = worker::wake()?;
        println!(
            r#"{{"low_ack":{},"power":{power},"pcm":{pcm},"class_h":{class_h},"hp":{hp},"slot_b":{slot}}}"#,
            ack == 1
        );
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    Err("OpenDAC Live wake observations are available on macOS, Windows, and Linux".into())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn health() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        use std::io::Write;

        let json = worker::health()?.json();
        writeln!(std::io::stdout().lock(), "{json}")?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    Err("OpenDAC Live health checks are available on macOS, Windows, and Linux".into())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn size() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        use std::io::Write;

        let json = worker::size()?.json();
        writeln!(std::io::stdout().lock(), "{json}")?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    Err("OpenDAC Live size reports are available on macOS, Windows, and Linux".into())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn dma_snapshot() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        use std::io::Write;

        let json = worker::dma_snapshot()?.json();
        writeln!(std::io::stdout().lock(), "{json}")?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    Err("OpenDAC Live DMA snapshots are available on macOS, Windows, and Linux".into())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn muted_check(stop: bool) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        use std::io::Write;

        let json = protocol::muted::json(worker::muted_check(stop)?);
        writeln!(std::io::stdout().lock(), "{json}")?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = stop;
        Err("OpenDAC Live muted commands are available on macOS, Windows, and Linux".into())
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
pub(crate) enum HardwareTest {
    Rail,
    Amp,
    Tone,
}

#[cfg(not(target_arch = "wasm32"))]
impl HardwareTest {
    fn name(self) -> &'static str {
        match self {
            Self::Rail => "rail",
            Self::Amp => "amp",
            Self::Tone => "tone",
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn hardware_test(
    test: HardwareTest,
    once: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;

    const NO_STATUS: &str = r#"{"state":null,"error":null}"#;
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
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
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = once;
        writeln!(std::io::stdout().lock(), "{NO_STATUS}")?;
        Err(format!(
            "OpenDAC Live {} commands are available on macOS, Windows, and Linux",
            test.name()
        )
        .into())
    }
}

/// Native discovery is only polled by the interactive shell. On web this checks for a chooser.
pub(crate) fn device_available() -> bool {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    return worker::device_available();
    #[cfg(target_arch = "wasm32")]
    return web::device_available();
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_arch = "wasm32"
    )))]
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Message(&'static str),
    Connected(u8),
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Live {
    status: Status,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    shared: Arc<Mutex<worker::Snapshot>>,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    input: Option<Arc<mpsc::SyncSender<worker::Command>>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Live {
    pub(crate) fn new() -> Self {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            let mut live = Self {
                status: Status::Message("Looking for OpenDAC Live over USB…"),
                shared: Arc::new(Mutex::new(worker::Snapshot::default())),
                input: None,
            };
            if worker::start(Arc::downgrade(&live.shared)).is_err() {
                live.status = Status::Message("Could not start USB connection");
            }
            live
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        Self {
            status: Status::Message("OpenDAC Live is available on macOS, Windows, and Linux"),
        }
    }

    pub(crate) fn send(&mut self, event: Event) {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        if let Some(input) = &self.input {
            let _ = input.try_send(worker::Command::Input(worker::Input::new(event)));
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        let _ = event;
    }

    pub(crate) fn request_loader(&mut self) -> bool {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        if let Some(input) = &self.input
            && let Ok(mut snapshot) = self.shared.lock()
            && let Some(current) = &snapshot.input
            && Arc::ptr_eq(input, current)
            && input.try_send(worker::Command::Loader).is_ok()
        {
            self.status = Status::Message("Requesting USB Loader…");
            self.input = None;
            snapshot.status = Some(self.status);
            snapshot.input = None;
            return true;
        }
        false
    }

    pub(crate) fn poll(&mut self) -> Option<Framebuffer> {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        if let Ok(mut snapshot) = self.shared.try_lock() {
            if let Some(status) = snapshot.status {
                self.status = status;
            }
            self.input = snapshot.input.clone();
            return snapshot.frame.take();
        }
        None
    }

    pub(crate) fn status(&self) -> Status {
        self.status
    }

    pub(crate) fn connected(&self) -> bool {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            self.input.is_some()
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        false
    }
}

#[cfg(all(
    test,
    any(target_os = "macos", target_os = "windows", target_os = "linux")
))]
mod tests {
    use super::*;
    #[test]
    fn loader_request_only_queues_once_on_the_cached_connection() {
        let shared = Arc::new(Mutex::new(worker::Snapshot::default()));
        let mut live = Live {
            status: Status::Message(""),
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
        assert_eq!(live.status(), Status::Message("Requesting USB Loader…"));
        assert!(!live.request_loader());
        assert!(matches!(receiver.try_recv(), Ok(worker::Command::Loader)));
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }
}
