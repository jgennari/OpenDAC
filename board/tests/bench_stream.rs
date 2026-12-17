//! Offline ownership and PCM checks. No wall-clock or FIFO model is implied.
use echolab::{
    bench::{Case, Plan, Route, Wave, local::Controller, render::Renderer},
    live::{self, Command, Reply},
    ui::{Event, Framebuffer},
};
use echolab_board::stream::dma::{BLOCK_FRAMES, Playback, State};

#[test]
fn reuse_two_blocks_across_the_scope_matrix_with_live_traffic() {
    let mut playback = Playback::new(
        Plan::new(&[Case::REFERENCE], 0).unwrap(),
        Box::leak(Box::new([[[i32::MIN; 2]; BLOCK_FRAMES]; 2])),
    );
    let mut screen = Controller::new();
    let mut frame = Framebuffer::default();
    let mut total = 0;
    for wave in [
        Wave::Sine,
        Wave::Square,
        Wave::Triangle,
        Wave::Saw,
        Wave::White,
        Wave::Pink,
        Wave::Brown,
        Wave::Linear,
        Wave::Log,
        Wave::Silence,
    ] {
        for (hz, attenuation, route) in [
            (100, 30, Route::Left),
            (1000, 24, Route::Right),
            (10000, 18, Route::Anti),
            (440, 18, Route::Stereo),
        ] {
            let plan = Plan::new(
                &[Case {
                    wave,
                    hz,
                    route,
                    attenuation,
                    ms: 751,
                }],
                0,
            )
            .unwrap();
            let mut reference = Renderer::new(plan);
            assert!(playback.reset(plan));
            assert_eq!(playback.prepare(), 2);
            let mut next = playback.start();
            let mut page = 0;
            while let Some(block) = next {
                if page == 0 {
                    assert_eq!(screen.input(Event::Rotate(1)), None);
                    screen.render(&mut frame);
                }
                let request = live::request(1, Command::Page(page));
                let (reply, event) = live::serve(&request, &frame, 1, 0);
                assert!(event.is_none());
                assert!(
                    matches!(live::reply(&reply, 1), Some(Reply::Page { index, .. }) if index == page)
                );
                page = (page + 1) % live::PAGE_COUNT;
                playback.prepare();
                for sample in block.samples() {
                    assert_eq!(*sample, reference.next_frame().unwrap_or([0; 2]));
                }
                next = playback.complete(block).unwrap();
            }
            assert_eq!(playback.state(), State::Complete);
            let counters = playback.counters();
            assert_eq!((counters.underruns, counters.faults), (0, 0));
            assert_eq!(counters.frames, plan.frames());
            total += counters.frames;
        }
    }
    assert_eq!(total, 1_441_920);
}
