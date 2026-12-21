use echolab_sim::nano::{CodecEvent, Nano};

pub const PINNED_FRAMES: u32 = 8_193;
pub const PINNED_FLAC: &[u8] = include_bytes!("../../src/nano/testdata/replay-96000-24.flac");

pub fn assert_retired(nano: &mut Nano, idle_route: [u32; 6]) {
    let probe = nano.playback_probe();
    assert!(
        !probe.tx
            && probe.dma_channels == 0
            && probe.irq_closed
            && !probe.codec_awake
            && !probe.headphone_rail
            && probe.fifo_empty
            && probe.sd_idle
            && probe.cal_idle
            && probe.route == idle_route
            && probe.stack_floors_intact,
        "playback did not retire: {probe:?}, idle route {idle_route:x?}"
    );
}

pub fn assert_shutdown(events: &[CodecEvent], wire: &[u32], wire_base: u64, failed: bool) {
    let event = |start: usize, register, value| {
        events
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, event)| (event.register, event.value) == (register, value))
            .unwrap_or_else(|| panic!("missing codec write {register:#08x}={value:#04x}"))
    };
    let (unmute_index, unmute) = event(0, 0x090003, 0xec);
    if failed {
        let (_, fault_mute) = event(unmute_index + 1, 0x090003, 0xcf);
        assert!((1..20_000 * 48).contains(&(fault_mute.cycles - unmute.cycles)));
        assert!(wire.iter().all(|&word| word == 0), "failed unmute sent PCM");
    }
    let (stop_index, _) = event(unmute_index + 1, 0x080046, 0x21);
    let (mute_index, mute) = event(stop_index + 1, 0x090003, 0xef);
    let (hp_index, hp) = event(mute_index + 1, 0x020000, 0xb6);
    let (asp_index, asp) = event(hp_index + 1, 0x020000, 0xf6);
    let (quiet_index, _) = event(asp_index + 1, 0x090003, 0xab);
    event(quiet_index + 1, 0x020000, 0xfe);
    assert!(hp.cycles - mute.cycles >= 150_000 * 48);
    assert!(asp.cycles - hp.cycles >= 100_000 * 48);
    assert!(mute.wire_words < hp.wire_words && hp.wire_words < asp.wire_words);
    let begin = usize::try_from(mute.wire_words - wire_base).unwrap();
    let end = usize::try_from(asp.wire_words - wire_base).unwrap();
    assert!(wire[begin..end].iter().all(|&word| word == 0));
}
