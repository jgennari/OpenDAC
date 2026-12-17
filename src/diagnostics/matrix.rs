//! Fixed stimuli for the muted, buffered transmitter qualification.
use super::{Case, Plan, Route::*, Wave::*};

pub fn plan(id: u8) -> Option<Plan> {
    let case = |wave, route, hz, attenuation, ms| Case {
        wave,
        route,
        hz,
        attenuation,
        ms,
    };
    match id {
        1 => Plan::new(
            &[
                case(Sine, Stereo, 1000, 18, 251),
                case(Square, Anti, 19999, 24, 251),
                case(Triangle, Left, 440, 30, 251),
                case(Saw, Right, 997, 18, 251),
                case(Silence, Stereo, 1000, 18, 251),
                case(Sine, Anti, 20, 60, 251),
            ],
            1,
        ),
        2 => Plan::new(
            &[
                case(Log, Stereo, 20, 18, 300),
                case(Pink, Anti, 1000, 24, 300),
                case(Linear, Left, 20, 30, 300),
                case(White, Right, 1000, 18, 300),
                case(Brown, Stereo, 1000, 24, 300),
            ],
            0,
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::render::Renderer;

    #[test]
    fn bounded_plans_cover_all_waves_and_match_reference_slots() {
        assert!(plan(0).is_none() && plan(3).is_none());
        let mut waves = 0u16;
        for (id, frames, expected) in [(1, 72_528, 0xf51c_d400), (2, 72_000, 0x4ecc_2afe)] {
            let plan = plan(id).unwrap();
            assert_eq!(plan.frames(), frames);
            for case in plan.cases() {
                waves |= 1 << case.wave as u8;
            }
            let mut renderer = Renderer::new(plan);
            let mut hash = 0x811c_9dc5u32;
            for _ in 0..frames {
                for word in renderer.next_frame().unwrap() {
                    hash = (hash ^ word as u32).wrapping_mul(0x0100_0193);
                }
            }
            assert_eq!(renderer.next_frame(), None);
            assert_eq!(hash, expected);
        }
        assert_eq!(waves, 0x03ff);
    }
}
