//! Host test adapter for the firmware coordinator and native PEQ boundary.

#[allow(dead_code)]
#[path = "../src/bin/player/native/peq.rs"]
mod native;

mod media {
    use crate::native::{Peq, PeqRequest, PeqStatus};

    pub struct Slot {
        peq: Peq,
        pub reject: bool,
    }

    impl Slot {
        pub fn at_rate(rate: u32) -> Self {
            let mut peq = Peq::new();
            peq.rate = rate;
            Self { peq, reject: false }
        }

        pub fn native_peq_status(&self) -> PeqStatus {
            self.peq.status()
        }

        pub fn native_set_peq(&mut self, request: PeqRequest) -> bool {
            !self.reject && self.peq.queue(request)
        }

        pub fn retire_block(&mut self, total_frames: u32) {
            let mut pcm = [[0; 2]; 480];
            for (index, slice) in pcm.chunks_mut(8).enumerate() {
                self.peq.process(slice, index == 0);
            }
            self.peq.complete();
            self.peq.accept(pcm.len());
            self.peq.publish();
            self.peq.retire(total_frames);
        }
    }
}

#[path = "../src/bin/player/device/peq.rs"]
mod peq;
