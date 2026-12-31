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

        pub fn dispatch(&mut self) -> Option<PeqStatus> {
            let mut submitted = None;
            self.peq.dispatch_with(|request| {
                submitted = Some(request.requested_status());
                true
            });
            submitted
        }

        pub fn retire_block(&mut self, total_frames: u32) {
            if let Some(settled) = self.dispatch() {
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

#[test]
fn restored_preset_opens_wet_at_96khz_and_after_a_rate_change() {
    use native::PeqMode;
    use opendac::peq::{Band, Kind, Profile};
    use opendac::ui::peq::{Equalizer, Id, Policy, Preset, Row};

    let mut eq = Equalizer::default();
    let bands = [40, 90, 180, 310, 550, 900, 1800, 3600, 7200, 14_000].map(|hz| Band {
        enabled: true,
        kind: Kind::Peak,
        hz,
        gain: -45,
        q: 100,
    });
    eq.restore(
        Some(Preset {
            row: Row {
                id: Id::User(0),
                name: [0; 32],
                volume: [0; 4],
                valid: true,
            },
            profile: Profile { preamp: -60, bands },
            original: None,
            missing_preamp: false,
            filters: 10,
            path: [0; 64],
        }),
        true,
        Policy::Manual,
    );
    let mut control = peq::PeqControl::default();

    let mut previous_revision = 0;
    for rate in [96_000, 44_100, 48_000, 48_000] {
        let mut slot = media::Slot::at_rate(rate);
        // Preparation must make progress even before the regular work deadline.
        for _ in 0..100 {
            let update = control.service(&mut slot, &mut eq, 0, false);
            assert!(!update.suspend);
            assert!(update.preference.is_none());
            if !control.priming() {
                break;
            }
            assert!(slot.dispatch().is_none());
        }
        assert!(!control.priming());

        // The track may end in its first block, before another service call.
        slot.retire_block(480);
        let status = slot.native_peq_status();
        assert_ne!(status.revision, 0);
        assert_ne!(status.revision, previous_revision);
        previous_revision = status.revision;
        assert_eq!(
            (status.rate, status.mode, status.sections),
            (rate, PeqMode::Wet, 10)
        );
        assert!(
            control
                .service(&mut slot, &mut eq, 250, false)
                .preference
                .is_none()
        );
        let mut idle = media::Slot::at_rate(0);
        control.service(&mut idle, &mut eq, 500, false);
    }
}
