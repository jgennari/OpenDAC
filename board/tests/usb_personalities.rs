// Exercise the same parser, descriptors and PCM queue the firmware uses.
#![cfg(feature = "live-player")]

#[allow(dead_code)]
#[path = "../src/bin/menu/usb/audio.rs"]
mod audio;
#[allow(dead_code)]
#[path = "../src/bin/menu/usb/bot.rs"]
mod bot;
#[path = "../src/bin/menu/usb/control.rs"]
mod control;
#[path = "../src/bin/menu/usb/descriptors.rs"]
mod descriptors;
