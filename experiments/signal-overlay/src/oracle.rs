use crate::abi::*;
use opendac::signal::{Live, Signal};

/// Native reference for one admitted session. All samples and callback
/// scheduling come directly from the host build of the library.
pub struct Oracle {
    kind: u32,
    initial: Signal,
    live: Live,
    drained: bool,
}

impl Oracle {
    pub fn new(kind: u32, id: u32, hz: u32) -> Option<Self> {
        let initial = signal(kind, id, hz)?;
        Some(Self {
            kind,
            initial,
            live: Live::new(initial)?,
            drained: false,
        })
    }

    pub fn render(
        &mut self,
        request: Request,
        out: &mut Block,
        service: &mut dyn FnMut(u32),
    ) -> u32 {
        let Some(desired) = signal(self.kind, request.id, request.hz) else {
            return BAD_REQUEST;
        };
        if request.flags & !(PAUSE | STOP) != 0
            || desired.live_frames() != self.initial.live_frames()
        {
            return BAD_REQUEST;
        }
        if self.drained {
            return DRAIN;
        }
        let (frames, drain) = self.live.render_serviced(
            desired,
            request.flags & PAUSE != 0,
            request.flags & STOP != 0,
            out,
            &mut || service(request.service_context),
        );
        self.drained = drain;
        result(frames, drain)
    }
}
