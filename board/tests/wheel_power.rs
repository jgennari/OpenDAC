//! Compare candidate input schedules using the calibrated encoder.
//! Synthetic GPIO state changes are independent of the sampling clock.
use echolab::ui::Event;
use echolab_board::controls::{Controls, Inputs};

const DETENTS: u64 = 12;

// Roll forward, then reverse without pausing. Comparing the full event trace
// matters because dropped steps in both directions cancel in the final index.
fn replay(period: u64, first_edge: u64, spacing: u64, stall: u64) -> Vec<i32> {
    let mut controls = Controls::two_edges_per_detent();
    let mut turns = Vec::new();
    let mut t = 0;
    let end = first_edge + (4 * DETENTS - 1) * spacing;
    loop {
        let edges = if t < first_edge {
            0
        } else {
            (1 + (t - first_edge) / spacing).min(4 * DETENTS)
        };
        let phase = edges.min(4 * DETENTS - edges) % 4;
        let pins = [0, 2, 3, 1][phase as usize];
        controls.sample(t, Inputs::default().with_gpio2(pins << 14), |event| {
            let Event::Rotate(step) = event else {
                panic!("unexpected button event")
            };
            turns.push(step);
        });
        if t >= end {
            return turns;
        }
        // Optional synthetic service interruption beginning at 20 ms.
        t += period;
        if (20_000..20_000 + stall).contains(&t) {
            t = 20_000 + stall;
        }
    }
}

#[test]
fn changing_the_poll_interval_requires_a_capture_budget() {
    let expected: Vec<_> = (0..2 * DETENTS)
        .map(|i| if i < DETENTS { 1 } else { -1 })
        .collect();
    for period in [400, 1000] {
        for (spacing, stall) in [(3333, 0), (800, 0), (3333, 6000)] {
            let lost = (1..=period)
                .filter(|&offset| replay(period, offset, spacing, stall) != expected)
                .count();
            println!(
                "poll={period} us, edge spacing={spacing} us, stall={stall} us: {lost}/{period} offsets differ"
            );
            if stall == 0 && period <= spacing {
                assert_eq!(lost, 0);
            } else {
                assert!(lost > 0, "stress case should reveal skipped edges");
            }
        }
    }
}
