//! Host test adapter for the firmware coordinator and native PEQ boundary.

#[allow(dead_code)]
#[path = "../src/bin/player/native/peq.rs"]
mod native;

mod media {
    use crate::native::{Peq, PeqRequest, PeqStatus};
    use opendac_board::decode_core::peq::PcmInfo;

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
            let mut submitted = None;
            self.peq.dispatch_with(|request| {
                submitted = Some(request.requested_status());
                true
            });
            if let Some(settled) = submitted {
                self.peq.receive(
                    PcmInfo {
                        settled,
                        ..PcmInfo::default()
                    },
                    total_frames,
                    480,
                );
            }
            self.peq.stage(480, true);
            self.peq.complete();
            self.peq.accept(480);
            self.peq.publish();
            self.peq.retire(total_frames);
        }
    }
}

#[path = "../src/bin/player/device/peq.rs"]
mod peq;

#[test]
fn a_same_rate_restart_primes_the_new_renderer_after_idle_service() {
    use opendac::ui::peq::Equalizer;

    let mut eq = Equalizer::default();
    eq.restore(None, false, Default::default());
    let mut control = peq::PeqControl::default();
    let mut idle = media::Slot::at_rate(0);
    let mut first = media::Slot::at_rate(48_000);
    let mut second = media::Slot::at_rate(48_000);

    control.service(&mut idle, &mut eq, 0, true);
    assert!(!control.service(&mut first, &mut eq, 1, true).suspend);
    first.retire_block(480);
    let first_revision = first.native_peq_status().revision;
    assert_ne!(first_revision, 0);

    control.service(&mut idle, &mut eq, 2, true);
    assert!(!control.service(&mut second, &mut eq, 3, true).suspend);
    second.retire_block(480);
    let second_revision = second.native_peq_status().revision;
    assert_ne!(second_revision, 0);
    assert_ne!(second_revision, first_revision);
}
