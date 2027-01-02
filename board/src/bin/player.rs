#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]
#![deny(unsafe_code)]

#[cfg(all(
    target_os = "none",
    not(any(feature = "cal-worker", feature = "split-player"))
))]
compile_error!("Build both cores with scripts/player.sh build.");

#[cfg(all(target_os = "none", feature = "cal-worker", feature = "split-player"))]
compile_error!("cal-worker and split-player are mutually exclusive.");

#[cfg(all(target_os = "none", feature = "cal-worker"))]
#[path = "player/cal.rs"]
mod cal;

#[cfg(all(target_os = "none", not(feature = "audio-engine-output-irq")))]
compile_error!("Use scripts/player.sh build for firmware.");

#[cfg(any(
    not(target_os = "none"),
    all(feature = "audio-engine-output-irq", not(feature = "cal-worker"))
))]
use opendac::ui::Framebuffer;

#[cfg(all(
    target_os = "none",
    feature = "audio-engine-output-irq",
    not(feature = "cal-worker")
))]
#[path = "player/size.rs"]
mod size;

#[cfg(all(
    target_os = "none",
    feature = "audio-engine-output-irq",
    not(feature = "cal-worker")
))]
#[path = "player/dac_control.rs"]
mod dac_control;

#[cfg(all(
    target_os = "none",
    feature = "audio-engine-output-irq",
    not(feature = "cal-worker")
))]
#[path = "player/crash.rs"]
mod crash;

#[cfg(all(
    target_os = "none",
    feature = "audio-engine-output-irq",
    not(feature = "cal-worker")
))]
#[path = "player/session.rs"]
mod session;

#[cfg(all(
    target_os = "none",
    feature = "audio-engine-output-irq",
    not(feature = "cal-worker")
))]
#[path = "player/native.rs"]
mod native;
#[cfg(all(
    target_os = "none",
    feature = "audio-engine-output-irq",
    not(feature = "cal-worker")
))]
#[path = "player/native_output.rs"]
mod native_output;

#[cfg(all(
    target_os = "none",
    feature = "audio-engine-output-irq",
    not(feature = "cal-worker")
))]
#[path = "player/usb.rs"]
mod usb;

#[cfg(any(
    not(target_os = "none"),
    all(feature = "audio-engine-output-irq", not(feature = "cal-worker"))
))]
#[path = "player/tools.rs"]
mod tools;

#[cfg(all(
    target_os = "none",
    feature = "audio-engine-output-irq",
    not(feature = "cal-worker")
))]
#[path = "player/media.rs"]
mod media;
#[cfg(all(
    target_os = "none",
    feature = "audio-engine-output-irq",
    not(feature = "cal-worker")
))]
#[path = "player/queue.rs"]
mod queue;

#[cfg(not(target_os = "none"))]
fn main() {
    use opendac::ui::Event;

    let mut tools = tools::Tools::default();
    for arg in std::env::args().skip(1) {
        let event = match arg.as_str() {
            "right" => Event::Rotate(1),
            "left" => Event::Rotate(-1),
            "select" => Event::Select,
            "back" => Event::Back,
            "play" => Event::Play,
            "next" => Event::Next,
            "previous" => Event::Previous,
            _ => panic!("unknown event: {arg}"),
        };
        tools.input(event, 0);
    }
    let mut frame = Framebuffer::default();
    tools.render(&mut frame);
    print_frame(frame);
}

#[cfg(not(target_os = "none"))]
fn print_frame(frame: Framebuffer) {
    for page in 0..4 {
        for x in 0..128 {
            let byte = (0..8).fold(0u8, |value, bit| {
                value | (u8::from(frame.pixel(x, page * 8 + bit)) << bit)
            });
            print!("{byte:02x}");
        }
    }
    println!();
}

#[cfg(all(
    target_os = "none",
    feature = "audio-engine-output-irq",
    not(feature = "cal-worker")
))]
#[path = "player/device.rs"]
mod device;

#[cfg(any(target_os = "none", test))]
#[path = "player/move_bytes.rs"]
mod move_bytes;

#[cfg(all(target_os = "none", feature = "split-player"))]
#[path = "player/dynamic.rs"]
mod dynamic;
