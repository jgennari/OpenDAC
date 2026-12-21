// Exercise the same parser, descriptors and PCM queue the firmware uses.
#![cfg(feature = "player")]

#[allow(dead_code)]
#[path = "../src/bin/player/usb/audio.rs"]
mod audio;
#[allow(dead_code)]
#[path = "../src/bin/player/usb/bot.rs"]
mod bot;
#[path = "../src/bin/player/usb/control.rs"]
mod control;
#[path = "../src/bin/player/usb/descriptors.rs"]
mod descriptors;
