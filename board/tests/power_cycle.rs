//! One synthetic service loop. These timestamps exercise policy, not device timing.
use echolab::ui::{Framebuffer, Ui};
use echolab_board::{
    audio::SlotBuffer,
    audio_power::{AudioPower, BLOCK_US, MockOutput, State as AudioState, Timing},
    clocks::{self, Constraints, Decision, Demand, Profile, QualifiedPath},
    codec::{MOCK_REPLIES_48K, MockBus},
    controls::Controls,
    display_power::{Action, DisplayPower},
    i2s::{Buffers, MockDma},
    idle::{self, Deadlines, Plan, WakeSupport},
    oled::Brightness,
    power::{Display, Power, Reason, State, Step, Supply},
};

struct Sink;
impl MockDma for Sink {
    type Error = ();
    fn submit(&mut self, slots: &SlotBuffer, _: usize) -> Result<(), ()> {
        assert!(slots.iter().all(|&pair| pair == [0, 0]));
        Ok(())
    }
    fn complete(&mut self) -> Result<bool, ()> {
        Ok(true)
    }
    fn halt(&mut self) {}
}

impl MockOutput for Sink {
    type Error = ();
    fn enable(&mut self) -> Result<(), ()> {
        Ok(())
    }
    fn mute(&mut self) -> Result<(), ()> {
        Ok(())
    }
    fn standby(&mut self) -> Result<(), ()> {
        Ok(())
    }
}

#[test]
fn silence_before_clock_release_and_display_off_only_at_shutdown() {
    let mut buffers = Buffers::EMPTY;
    let timing = Timing::new(BLOCK_US, 2 * BLOCK_US).unwrap();
    let mut audio = AudioPower::new(Sink, &mut buffers, Sink, timing);
    let mut bus = MockBus::new(&MOCK_REPLIES_48K, None);
    let controls = Controls::two_edges_per_detent();
    let mut power = Power::new(0, 0, 5000);
    let supply = Supply::Battery { fresh_adc: None };
    let mut ui = Ui::default();
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    let mut panel = DisplayPower::new(Brightness::Level2, None);
    panel
        .update(power.display(0, &ui), &frame, |op| {
            assert_eq!(op, Action::Flush(&frame));
            Ok::<_, ()>(())
        })
        .unwrap();

    // Assume a qualified synthetic platform. No real paths are approved.
    let wake = WakeSupport {
        input_edges: true,
        timer: true,
        clock: true,
    };
    let paths = [
        QualifiedPath {
            from: Profile::Baseline,
            to: Profile::Idle,
        },
        QualifiedPath {
            from: Profile::Idle,
            to: Profile::Baseline,
        },
    ];
    let clocks_after_stop = |state| {
        clocks::plan(
            Some(Profile::Baseline),
            Demand::default(),
            Constraints {
                paths: &paths,
                audio_active: state != AudioState::Standby,
                storage_active: false,
            },
        )
    };

    assert!(audio.start(0, &mut bus).unwrap());
    assert!(audio.standby().unwrap());
    power.update(0, supply, true);
    assert_eq!(clocks_after_stop(audio.state()), Decision::Keep);
    let deadlines = Deadlines {
        audio_us: audio.next_service_us(),
        ..Default::default()
    };
    let plan = idle::plan(0, &controls, &power, &ui, deadlines, wake, false);
    assert_eq!(
        plan,
        Plan::Wait {
            alarm_us: Some(BLOCK_US)
        }
    );
    assert!(!plan.can_wait(0, true));
    assert!(!plan.can_wait(BLOCK_US, false));

    audio.service(BLOCK_US).unwrap();
    assert_eq!(audio.state(), AudioState::Standby);
    assert_eq!(audio.next_service_us(), None);
    assert!(matches!(
        clocks_after_stop(audio.state()),
        Decision::Change(_)
    ));
    ui.tick((BLOCK_US / 1000) as u32);
    power.update(BLOCK_US, supply, false);
    let end = BLOCK_US + 5_000_000;
    assert_eq!(
        idle::plan(
            BLOCK_US,
            &controls,
            &power,
            &ui,
            Deadlines::default(),
            wake,
            false
        ),
        Plan::Wait {
            alarm_us: Some(end)
        }
    );
    ui.tick(5000);
    assert_eq!(power.display(end, &ui), Display::Bright);
    assert_eq!(panel.next_action(Display::Bright, &frame), None);

    power.update(end, supply, false);
    assert!(power.complete(Step::SilenceAudio));
    assert!(power.complete(Step::FinishStorage));
    assert_eq!(
        panel.next_action(power.display(end, &ui), &frame),
        Some(Action::DisableDisplay)
    );
    panel
        .update(power.display(end, &ui), &frame, |op| {
            assert_eq!(op, Action::DisableDisplay);
            Ok::<_, ()>(())
        })
        .unwrap();
    assert!(power.complete(Step::BlankDisplay));
    assert_eq!(power.state(), State::Quiesced(Reason::Inactive));
}
