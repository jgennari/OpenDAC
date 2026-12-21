use opendac::device_protocol::{FRAME_LEN, PAGE_LEN, Reply};
use std::time::Duration;

pub(super) const POLL_INTERVAL: Duration = Duration::from_millis(33);
pub(super) const INPUT_CAPACITY: usize = 32;
pub(super) const INPUT_MAX_AGE: Duration = Duration::from_millis(350);
pub(super) const READING: &str = "Reading OpenDAC Nano display…";
pub(super) const INVALID_REPLY: &str = "OpenDAC Nano sent an invalid USB reply";
pub(super) const REPLY_ATTEMPTS: usize = 3;
pub(super) const REPLY_DELAY: Duration = Duration::from_millis(2);

#[cfg(target_arch = "wasm32")]
pub(crate) fn device_status(flags: u8) -> &'static str {
    use opendac::device_protocol::{FLAG_AUDIO_AVAILABLE, FLAG_OLED_HEALTHY};
    match (
        flags & FLAG_OLED_HEALTHY != 0,
        flags & FLAG_AUDIO_AVAILABLE != 0,
    ) {
        (true, true) => "OpenDAC Nano connected",
        (false, true) => "OpenDAC Nano connected · OLED unavailable",
        (true, false) => "OpenDAC Nano connected · Audio unavailable",
        (false, false) => "OpenDAC Nano connected · OLED and audio unavailable",
    }
}

pub(super) fn status_fields(response: Reply) -> Result<(u32, u8), &'static str> {
    let Reply::Status { revision, flags } = response else {
        return Err("OpenDAC Nano sent an invalid status reply");
    };
    Ok((revision, flags))
}

pub(super) fn input_ack(response: Reply) -> Result<(), &'static str> {
    match response {
        Reply::Ack => Ok(()),
        _ => Err("OpenDAC Nano rejected an input"),
    }
}

pub(super) struct FrameRead {
    revision: u32,
    pub(super) bytes: [u8; FRAME_LEN],
}

impl FrameRead {
    pub(super) fn new(revision: u32) -> Self {
        Self {
            revision,
            bytes: [0; FRAME_LEN],
        }
    }

    pub(super) fn push(&mut self, index: u8, response: Reply) -> Result<bool, &'static str> {
        let Reply::Page {
            revision,
            index: page_index,
            bytes,
        } = response
        else {
            return Err("OpenDAC Nano sent an invalid display page");
        };
        if page_index != index {
            return Err("OpenDAC Nano sent an invalid display page");
        }
        if revision != self.revision {
            return Ok(false);
        }
        let start = usize::from(index) * PAGE_LEN;
        self.bytes[start..start + PAGE_LEN].copy_from_slice(&bytes);
        Ok(true)
    }
}
