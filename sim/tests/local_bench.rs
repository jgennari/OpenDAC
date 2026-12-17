//! Compare the physical-control path with desktop plans, without USB or audio.
use echolab::{
    bench::{
        device::Bench,
        local::{Controller, Field},
        render::Renderer,
        wire::{self, Request, State},
    },
    ui::Event::*,
};
use echolab_sim::bench::parse;

#[test]
fn local_and_live_share_one_playback_slot_and_pcm() {
    let mut local = Controller::new();
    let mut device = Bench::new(true);
    local.set_scope_authority(true);
    local.update_status(device.status);
    let initial = local.framebuffer();
    local.input(Rotate(1));
    assert_ne!(local.framebuffer(), initial);
    for event in [Next, Rotate(-6), Next, Rotate(1), Next, Rotate(1), Select] {
        assert_eq!(local.input(event), None);
    }
    let request = local.input(Play).unwrap();
    let spec = parse("wave=square hz=1100 attenuation=24 route=left ms=500").unwrap()[0];
    assert_eq!(request, Request::Run(spec));
    local.update_status(device.request(request, true));
    let reply = device.reply(&wire::encode(2, request), true).unwrap();
    assert_eq!(wire::parse(&reply, 2).unwrap().state, State::Rejected);
    assert_eq!(local.input(Rotate(-1)), None);
    let mut pcm = Renderer::new(device.pending.take().unwrap());
    let mut reference = Renderer::new(spec);
    for _ in 0..24000 {
        assert_eq!(pcm.next_frame().unwrap(), reference.next_frame().unwrap());
    }
    assert_eq!(pcm.next_frame(), None);
    device.finish(Ok(()), 0);
    local.update_status(device.status);
    assert_eq!(local.input(Play), None);
    local.input(Select);
    let remote = parse("hz=440 attenuation=30 route=anti ms=2000").unwrap()[0];
    device
        .reply(&wire::encode(3, Request::Run(remote)), true)
        .unwrap();
    local.observe_plan(device.pending.as_ref().unwrap());
    local.update_status(device.status);
    assert!(!local.armed());
    assert_eq!(local.case(), remote.cases()[0]);
    assert_eq!(local.input(Back), Some(Request::Stop));
    local.update_status(device.request(Request::Stop, true));
    local.input(Select);
    let Some(Request::Run(plan)) = local.input(Play) else {
        panic!("fresh arm required")
    };
    assert_eq!(plan.frames(), 24000);
}

#[test]
fn silent_bench_test_pause_resume_and_stop_never_queue_pcm() {
    let mut local = Controller::new();
    local.set_scope_authority(true);
    local.update_status(Bench::new(true).status);
    local.input(Select);
    local.input(Previous);
    assert_eq!(local.field(), Field::Test);
    assert!(!local.armed());
    let start = local.framebuffer();
    assert!(local.advance_ms(1000));
    assert_ne!(start, local.framebuffer());
    assert_eq!(local.input(Play), None);
    let paused = local.framebuffer();
    assert!(!local.advance_ms(30000));
    assert_eq!(paused, local.framebuffer());
    assert_eq!(local.input(Play), None);
    assert!(local.advance_ms(29000));
    assert!(!local.advance_ms(u32::MAX));
    assert_eq!(local.input(Play), None);
    assert_eq!(start, local.framebuffer());
    assert_eq!(local.input(Back), None);
    assert_eq!(local.field(), Field::Frequency);
    assert_eq!(local.input(Play), None);
}
