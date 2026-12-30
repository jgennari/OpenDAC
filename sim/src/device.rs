//! Host transports for the OpenDAC Nano.

#[cfg(not(target_arch = "wasm32"))]
use opendac::ui::{Event, Framebuffer};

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
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod qualify;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod worker;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::{Device, connect_web};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn diagnostics(loader: bool) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        worker::diagnostics(loader).map_err(String::from)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = loader;
        Err("OpenDAC Nano diagnostics are available on macOS, Windows, and Linux".into())
    }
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
    Err("OpenDAC Nano health checks are available on macOS, Windows, and Linux".into())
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
    Err("OpenDAC Nano size reports are available on macOS, Windows, and Linux".into())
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
    Err("OpenDAC Nano DMA snapshots are available on macOS, Windows, and Linux".into())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn dac_snapshot(presence_only: bool) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        use std::io::Write;

        let json = if presence_only {
            format!(r#"{{"present":{}}}"#, worker::control_present()?)
        } else {
            worker::dac_snapshot()?.json()
        };
        writeln!(std::io::stdout().lock(), "{json}")?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = presence_only;
        Err("OpenDAC Nano DAC snapshots are available on macOS, Windows, and Linux".into())
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn qualify(duration: std::time::Duration) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    return qualify::run(duration);
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = duration;
        Err("OpenDAC Nano qualification capture is available on macOS, Windows, and Linux".into())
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
pub(crate) struct Device {
    status: Status,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    shared: Arc<Mutex<worker::Snapshot>>,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    input: Option<Arc<mpsc::SyncSender<worker::Command>>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Device {
    pub(crate) fn new() -> Self {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            let mut device = Self {
                status: Status::Message("Looking for an OpenDAC Nano over USB…"),
                shared: Arc::new(Mutex::new(worker::Snapshot::default())),
                input: None,
            };
            if worker::start(Arc::downgrade(&device.shared)).is_err() {
                device.status = Status::Message("Could not start USB connection");
            }
            device
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        Self {
            status: Status::Message("Connected Device is available on macOS, Windows, and Linux"),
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
        let mut device = Device {
            status: Status::Message(""),
            shared: shared.clone(),
            input: None,
        };
        assert!(!device.request_loader());

        let (old, old_receiver) = mpsc::sync_channel(1);
        shared.lock().unwrap().input = Some(Arc::new(old));
        device.poll();

        let (current, receiver) = mpsc::sync_channel(1);
        shared.lock().unwrap().input = Some(Arc::new(current));
        assert!(!device.request_loader());
        assert!(matches!(
            old_receiver.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));

        device.poll();
        device.send(Event::Play);
        assert!(!device.request_loader());
        assert!(matches!(receiver.try_recv(), Ok(worker::Command::Input(_))));
        assert!(device.request_loader());
        device.poll();
        assert!(!device.connected());
        assert_eq!(device.status(), Status::Message("Requesting USB Loader…"));
        assert!(!device.request_loader());
        assert!(matches!(receiver.try_recv(), Ok(worker::Command::Loader)));
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }
}
