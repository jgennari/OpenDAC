use super::Status;
use super::display::{
    FrameRead, INPUT_CAPACITY, INPUT_MAX_AGE, INVALID_REPLY, POLL_INTERVAL, READING,
    REPLY_ATTEMPTS, REPLY_DELAY, input_ack, status_fields,
};
use echolab::device_protocol::{
    Command, PAGE_COUNT, REPORT_LEN, Reply, Report, USB_PID, USB_USAGE, USB_USAGE_PAGE, USB_VID,
    framebuffer, reply, request,
};
use echolab::ui::{Event, Framebuffer};
use echolab_sim::device_identity::is_control_product;
use js_sys::{Array, DataView, Function, Object, Promise, Reflect, Uint8Array};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::{Rc, Weak},
    time::Duration,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_time::Instant;

const UNAVAILABLE: &str = "WebHID is unavailable in this browser context";
const DISCONNECTED: &str = "OpenDAC Nano disconnected · Connect again to resume";
const WRONG_DEVICE: &str = "Selected device is not an OpenDAC Nano";
const CHOOSER_FAILED: &str = "Could not request OpenDAC Nano access · Check browser permissions";

type Mailbox = Weak<RefCell<Snapshot>>;
type Result<T> = std::result::Result<T, &'static str>;

thread_local! {
    // A new chooser must not restart sequencing while an earlier reply may still be pending.
    static NEXT_SEQUENCE: Cell<u16> = const { Cell::new(1) };
}

struct Snapshot {
    status: Status,
    active: bool,
    connected: bool,
    frame: Option<Framebuffer>,
    input: VecDeque<(Event, Instant)>,
}

impl Snapshot {
    fn stop(&mut self, status: &'static str) {
        self.status = Status::Message(status);
        self.active = false;
        self.connected = false;
        self.frame = None;
        self.input.clear();
    }
}

pub(crate) struct Device(Rc<RefCell<Snapshot>>);

impl Device {
    fn with_status(status: &'static str) -> Self {
        Self(Rc::new(RefCell::new(Snapshot {
            status: Status::Message(status),
            active: false,
            connected: false,
            frame: None,
            input: VecDeque::new(),
        })))
    }

    pub(crate) fn send(&mut self, event: Event) {
        let mut state = self.0.borrow_mut();
        if state.connected && state.input.len() < INPUT_CAPACITY {
            state.input.push_back((event, Instant::now()));
        }
    }

    pub(crate) fn request_loader(&mut self) -> bool {
        false
    }

    pub(crate) fn poll(&mut self) -> Option<Framebuffer> {
        self.0.borrow_mut().frame.take()
    }

    pub(crate) fn status(&self) -> Status {
        self.0.borrow().status
    }

    pub(crate) fn connected(&self) -> bool {
        self.0.borrow().connected
    }
}

pub(crate) fn device_available() -> bool {
    browser_hid().is_some()
}

fn browser_hid() -> Option<(web_sys::Window, JsValue)> {
    let window = web_sys::window()?;
    let hid = property(window.navigator().as_ref(), "hid")?;
    method(&hid, "requestDevice")?;
    Some((window, hid))
}

pub(crate) fn connect_web() -> Device {
    let Some((window, hid)) = browser_hid() else {
        return Device::with_status(UNAVAILABLE);
    };

    let filters = Array::new();
    let filter = Object::new();
    for (key, value) in [
        ("vendorId", USB_VID),
        ("productId", USB_PID),
        ("usagePage", USB_USAGE_PAGE),
        ("usage", USB_USAGE),
    ] {
        Reflect::set(&filter, &key.into(), &value.into()).expect("new HID filter");
    }
    filters.push(&filter);
    let options = Object::new();
    Reflect::set(&options, &"filters".into(), &filters).expect("new HID options");

    // Call requestDevice under the original browser activation, before spawning anything.
    let Some(chooser) = call_promise(&hid, "requestDevice", &[options.into()]) else {
        return Device::with_status(CHOOSER_FAILED);
    };
    let device = Device::with_status("Choose OpenDAC Nano in the browser…");
    device.0.borrow_mut().active = true;
    let shared = Rc::downgrade(&device.0);
    spawn_local(async move {
        let result = run(&window, hid, chooser, &shared).await;
        if let Err(status) = result
            && let Some(state) = active(&shared)
        {
            state.borrow_mut().stop(status);
        }
    });
    device
}

async fn run(
    window: &web_sys::Window,
    hid: JsValue,
    chooser: Promise,
    shared: &Mailbox,
) -> Result<()> {
    let devices = JsFuture::from(chooser)
        .await
        .map_err(|_| CHOOSER_FAILED)?
        .dyn_into::<Array>()
        .map_err(|_| CHOOSER_FAILED)?;
    let Some(state) = active(shared) else {
        return Ok(());
    };
    let device = match devices.length() {
        0 => return Err("No OpenDAC Nano selected"),
        1 => devices.get(0),
        _ => return Err("Select just one OpenDAC Nano"),
    };
    if !is_control_device(&device) {
        return Err(WRONG_DEVICE);
    }
    if property(&device, "opened").and_then(|value| value.as_bool()) != Some(false) {
        return Err("OpenDAC Nano is already open");
    }
    state.borrow_mut().status = Status::Message("Opening OpenDAC Nano…");
    drop(state);

    let connection = Connection::new(hid, device, shared.clone())?;
    connection
        .invoke(
            "open",
            &[],
            "Could not open OpenDAC Nano · Check browser and USB permissions",
        )
        .await?;
    if let Some(state) = active(shared) {
        state.borrow_mut().status = Status::Message(READING);
    }
    let mut session = Session {
        window,
        connection: &connection,
        displayed_revision: None,
    };
    session.run().await
}

fn active(shared: &Mailbox) -> Option<Rc<RefCell<Snapshot>>> {
    shared.upgrade().filter(|state| state.borrow().active)
}

struct Connection {
    hid: JsValue,
    device: JsValue,
    shared: Mailbox,
    disconnect: Closure<dyn FnMut(JsValue)>,
}

impl Connection {
    fn new(hid: JsValue, device: JsValue, shared: Mailbox) -> Result<Self> {
        let target = device.clone();
        let mailbox = shared.clone();
        let disconnect = Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
            if property(&event, "device").is_some_and(|device| Object::is(&device, &target))
                && let Some(state) = active(&mailbox)
            {
                state.borrow_mut().stop(DISCONNECTED);
            }
        });
        call(
            &hid,
            "addEventListener",
            &["disconnect".into(), disconnect.as_ref().clone()],
        )
        .ok_or("Could not monitor OpenDAC Nano disconnects")?;
        Ok(Self {
            hid,
            device,
            shared,
            disconnect,
        })
    }

    async fn invoke(&self, name: &str, args: &[JsValue], error: &'static str) -> Result<JsValue> {
        if active(&self.shared).is_none() {
            return Err(DISCONNECTED);
        }
        let promise = call_promise(&self.device, name, args).ok_or(error)?;
        JsFuture::from(promise).await.map_err(|_| error)
    }

    async fn set_report(&self, bytes: &Report) -> Result<()> {
        // WebHID takes report ID separately from the 64-byte payload.
        let payload = Uint8Array::from(bytes.as_slice());
        self.invoke(
            "sendFeatureReport",
            &[0.into(), payload.into()],
            "OpenDAC Nano WebHID write failed",
        )
        .await?;
        Ok(())
    }

    async fn get_report(&self) -> Result<Report> {
        let invalid = "OpenDAC Nano sent an invalid WebHID report";
        let view = self
            .invoke(
                "receiveFeatureReport",
                &[0.into()],
                "OpenDAC Nano WebHID read failed",
            )
            .await?
            .dyn_into::<DataView>()
            .map_err(|_| invalid)?;
        if view.byte_length() != REPORT_LEN {
            return Err(invalid);
        }
        Ok(std::array::from_fn(|index| view.get_uint8(index)))
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = call(
            &self.hid,
            "removeEventListener",
            &["disconnect".into(), self.disconnect.as_ref().clone()],
        );
        if property(&self.device, "opened").and_then(|value| value.as_bool()) == Some(true)
            && let Some(close) = call_promise(&self.device, "close", &[])
        {
            spawn_local(async move {
                let _ = JsFuture::from(close).await;
            });
        }
    }
}

struct Session<'a> {
    window: &'a web_sys::Window,
    connection: &'a Connection,
    displayed_revision: Option<u32>,
}

impl Session<'_> {
    async fn run(&mut self) -> Result<()> {
        while active(&self.connection.shared).is_some() {
            let (flags, frame) = self.refresh().await?;
            let Some(state) = active(&self.connection.shared) else {
                break;
            };
            {
                let mut state = state.borrow_mut();
                if let Some(frame) = frame {
                    state.frame = Some(frame);
                    state.connected = true;
                }
                if state.connected {
                    state.status = Status::Connected(flags);
                }
            }
            drop(state);

            // Give each cycle a bounded input budget so status still gets polled.
            let next_refresh = Instant::now() + POLL_INTERVAL;
            for _ in 0..INPUT_CAPACITY {
                let Some(state) = active(&self.connection.shared) else {
                    return Ok(());
                };
                let input = state.borrow_mut().input.pop_front();
                drop(state);
                let Some((event, queued)) = input else {
                    break;
                };
                if queued.elapsed() <= INPUT_MAX_AGE {
                    input_ack(self.exchange(Command::Input(event)).await?)?;
                }
                if Instant::now() >= next_refresh {
                    break;
                }
            }
            let remaining = next_refresh.saturating_duration_since(Instant::now());
            delay(self.window, remaining).await?;
        }
        Ok(())
    }

    async fn refresh(&mut self) -> Result<(u8, Option<Framebuffer>)> {
        let (revision, flags) = status_fields(self.exchange(Command::Status).await?)?;
        if self.displayed_revision == Some(revision) {
            return Ok((flags, None));
        }
        let mut frame = FrameRead::new(revision);
        for index in 0..PAGE_COUNT {
            if !frame.push(index, self.exchange(Command::Page(index)).await?)? {
                return Ok((flags, None));
            }
        }
        self.displayed_revision = Some(revision);
        Ok((flags, Some(framebuffer(&frame.bytes))))
    }

    async fn exchange(&mut self, command: Command) -> Result<Reply> {
        let sequence = NEXT_SEQUENCE.with(|next| {
            let sequence = next.get();
            next.set(sequence.wrapping_add(1));
            sequence
        });
        self.connection
            .set_report(&request(sequence, command))
            .await?;
        // An uncertain input is never resent. Only poll for its matching reply.
        for attempt in 0..REPLY_ATTEMPTS {
            if attempt != 0 {
                delay(self.window, REPLY_DELAY).await?;
            }
            if let Some(response) = reply(&self.connection.get_report().await?, sequence) {
                return Ok(response);
            }
        }
        Err(INVALID_REPLY)
    }
}

async fn delay(window: &web_sys::Window, duration: Duration) -> Result<()> {
    let promise = Promise::new(&mut |resolve, reject| {
        if let Err(error) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            &resolve,
            duration.as_millis() as i32,
        ) {
            let _ = reject.call1(&JsValue::UNDEFINED, &error);
        }
    });
    JsFuture::from(promise)
        .await
        .map_err(|_| "Could not schedule OpenDAC Nano polling")?;
    Ok(())
}

fn is_control_device(device: &JsValue) -> bool {
    // WebHID exposes the product name and descriptor, but no manufacturer or bus.
    number_is(device, "vendorId", USB_VID)
        && number_is(device, "productId", USB_PID)
        && is_control_product(
            property(device, "productName")
                .and_then(|value| value.as_string())
                .as_deref(),
        )
        && single(device, "collections").is_some_and(|collection| {
            number_is(&collection, "usagePage", USB_USAGE_PAGE)
                && number_is(&collection, "usage", USB_USAGE)
                && single(&collection, "featureReports").is_some_and(|feature| {
                    number_is(&feature, "reportId", 0)
                        && single(&feature, "items").is_some_and(|item| {
                            number_is(&item, "reportSize", 8)
                                && number_is(&item, "reportCount", REPORT_LEN as u16)
                        })
                })
        })
}

fn number_is(value: &JsValue, name: &str, expected: u16) -> bool {
    property(value, name).and_then(|value| value.as_f64()) == Some(f64::from(expected))
}

fn single(value: &JsValue, name: &str) -> Option<JsValue> {
    let array = property(value, name)?.dyn_into::<Array>().ok()?;
    (array.length() == 1).then(|| array.get(0))
}

fn property(value: &JsValue, name: &str) -> Option<JsValue> {
    Reflect::get(value, &name.into()).ok()
}

fn method(value: &JsValue, name: &str) -> Option<Function> {
    property(value, name)?.dyn_into().ok()
}

fn call(value: &JsValue, name: &str, args: &[JsValue]) -> Option<JsValue> {
    method(value, name)?
        .apply(value, &args.iter().collect::<Array>())
        .ok()
}

fn call_promise(value: &JsValue, name: &str, args: &[JsValue]) -> Option<Promise> {
    call(value, name, args)?.dyn_into().ok()
}
