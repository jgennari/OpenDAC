//! Workload clock policy and an opt-in Nano playback clock controller.

pub mod playback;

/// Each profile can service the workloads of the profiles below it.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Profile {
    Idle,
    Interactive,
    Playback,
    Baseline,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AudioDemand {
    #[default]
    None,
    /// The entire stream workload fits the caller's qualified Playback profile.
    Qualified,
    /// Unknown cost, a changed format/effect, or insufficient refill margin.
    NeedsBaseline,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Demand {
    pub interactive: bool,
    pub storage: bool,
    pub audio: AudioDemand,
}

impl Demand {
    pub fn minimum(self) -> Profile {
        match self.audio {
            AudioDemand::NeedsBaseline => Profile::Baseline,
            _ if self.storage => Profile::Baseline,
            AudioDemand::Qualified => Profile::Playback,
            AudioDemand::None if self.interactive => Profile::Interactive,
            AudioDemand::None => Profile::Idle,
        }
    }
}

/// A directed change whose intermediate states, destination and recovery have
/// been qualified by the caller for this board. Include each direction separately.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QualifiedPath {
    pub from: Profile,
    pub to: Profile,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Constraints<'a> {
    pub paths: &'a [QualifiedPath],
    /// True through drain, until DMA and the serial audio path have stopped
    /// with output in a verified safe state. A paused decoder can still be active.
    pub audio_active: bool,
    /// True until outstanding storage transfers and their completion have settled.
    pub storage_active: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Decision {
    Keep,
    Change(Transition),
    /// Defer new work requiring this profile. Continue servicing committed work.
    Blocked {
        required: Profile,
    },
}

/// Choose an exact qualified path or fall back to the baseline. The caller
/// supplies a confirmed current profile, or None if clock/timing state is unknown.
pub fn plan(current: Option<Profile>, demand: Demand, limits: Constraints<'_>) -> Decision {
    let mut required = demand.minimum();
    if limits.storage_active {
        required = Profile::Baseline;
    }

    let Some(current) = current else {
        return Decision::Blocked { required };
    };
    if current == required {
        return Decision::Keep;
    }

    if !limits.audio_active && !limits.storage_active {
        let qualified = |to| {
            limits.paths.contains(&QualifiedPath { from: current, to })
                && (to == Profile::Baseline
                    || limits.paths.contains(&QualifiedPath {
                        from: to,
                        to: Profile::Baseline,
                    }))
        };
        let target = if qualified(required) {
            Some(required)
        } else if current < required && qualified(Profile::Baseline) {
            Some(Profile::Baseline)
        } else {
            None
        };
        if let Some(to) = target {
            return Decision::Change(Transition {
                path: QualifiedPath { from: current, to },
                step: Some(Step::ConfirmBoundary),
            });
        }
    }

    if current >= required {
        Decision::Keep
    } else {
        Decision::Blocked { required }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// Reserve a quiet window and recheck demand, drain, and deadline constraints.
    ConfirmBoundary,
    /// Apply the externally qualified path and confirm clock stability.
    ApplyPath,
    /// Confirm dependent timing is valid before publishing the new profile.
    VerifyTiming,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Transition {
    path: QualifiedPath,
    step: Option<Step>,
}

impl Transition {
    pub fn path(&self) -> QualifiedPath {
        self.path
    }

    pub fn next_step(&self) -> Option<Step> {
        self.step
    }

    /// Acknowledge verified success only. If applying the path or verifying
    /// timing fails, discard this plan and treat the current profile as unknown.
    pub fn complete(&mut self, step: Step) -> bool {
        if self.step != Some(step) {
            return false;
        }
        self.step = match step {
            Step::ConfirmBoundary => Some(Step::ApplyPath),
            Step::ApplyPath => Some(Step::VerifyTiming),
            Step::VerifyTiming => None,
        };
        true
    }

    pub fn confirmed_profile(&self) -> Option<Profile> {
        self.step.is_none().then_some(self.path.to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYBACK: Demand = Demand {
        interactive: true,
        storage: false,
        audio: AudioDemand::Qualified,
    };

    const PATHS: &[QualifiedPath] = &[
        QualifiedPath {
            from: Profile::Baseline,
            to: Profile::Idle,
        },
        QualifiedPath {
            from: Profile::Baseline,
            to: Profile::Playback,
        },
        QualifiedPath {
            from: Profile::Idle,
            to: Profile::Baseline,
        },
        QualifiedPath {
            from: Profile::Playback,
            to: Profile::Idle,
        },
        QualifiedPath {
            from: Profile::Playback,
            to: Profile::Baseline,
        },
    ];

    #[test]
    fn work_combines_conservatively() {
        assert_eq!(Demand::default().minimum(), Profile::Idle);
        assert_eq!(
            Demand {
                interactive: true,
                ..Demand::default()
            }
            .minimum(),
            Profile::Interactive
        );
        assert_eq!(PLAYBACK.minimum(), Profile::Playback);
        assert_eq!(
            Demand {
                storage: true,
                ..PLAYBACK
            }
            .minimum(),
            Profile::Baseline
        );
        assert_eq!(
            Demand {
                audio: AudioDemand::NeedsBaseline,
                ..PLAYBACK
            }
            .minimum(),
            Profile::Baseline
        );
    }

    #[test]
    fn missing_or_unknown_qualification_keeps_baseline_or_blocks_new_work() {
        let limits = Constraints::default();
        assert_eq!(
            plan(Some(Profile::Baseline), PLAYBACK, limits),
            Decision::Keep
        );
        let blocked = Decision::Blocked {
            required: Profile::Playback,
        };
        assert_eq!(plan(Some(Profile::Idle), PLAYBACK, limits), blocked);
        let limits = Constraints {
            paths: PATHS,
            ..limits
        };
        assert_eq!(plan(None, PLAYBACK, limits), blocked);
        let Decision::Change(change) = plan(Some(Profile::Idle), PLAYBACK, limits) else {
            panic!("expected a qualified fallback");
        };
        assert_eq!(change.path().to, Profile::Baseline);
    }

    #[test]
    fn reduced_profile_requires_a_qualified_return_to_baseline() {
        let limits = Constraints {
            paths: &PATHS[..2],
            ..Constraints::default()
        };
        assert_eq!(
            plan(Some(Profile::Baseline), PLAYBACK, limits),
            Decision::Keep
        );
    }

    #[test]
    fn audio_and_storage_block_transitions_until_settled() {
        let limits = Constraints {
            paths: PATHS,
            audio_active: true,
            storage_active: false,
        };
        let urgent = Demand {
            audio: AudioDemand::NeedsBaseline,
            ..PLAYBACK
        };
        assert_eq!(
            plan(Some(Profile::Baseline), PLAYBACK, limits),
            Decision::Keep
        );
        assert_eq!(
            plan(Some(Profile::Playback), Demand::default(), limits),
            Decision::Keep
        );
        let blocked = Decision::Blocked {
            required: Profile::Baseline,
        };
        assert_eq!(plan(Some(Profile::Playback), urgent, limits), blocked);

        let limits = Constraints {
            audio_active: false,
            storage_active: true,
            ..limits
        };
        assert_eq!(
            plan(Some(Profile::Baseline), Demand::default(), limits),
            Decision::Keep
        );
        assert_eq!(
            plan(Some(Profile::Playback), Demand::default(), limits),
            blocked
        );

        let limits = Constraints {
            storage_active: false,
            ..limits
        };
        assert!(matches!(
            plan(Some(Profile::Playback), urgent, limits),
            Decision::Change(_)
        ));
    }

    #[test]
    fn transition_publishes_only_after_ordered_confirmations() {
        let limits = Constraints {
            paths: PATHS,
            ..Constraints::default()
        };
        let Decision::Change(mut change) = plan(Some(Profile::Baseline), PLAYBACK, limits) else {
            panic!("expected a qualified playback path");
        };
        assert_eq!(change.path().to, Profile::Playback);
        for (next, out_of_order) in [
            (Step::ConfirmBoundary, Step::ApplyPath),
            (Step::ApplyPath, Step::VerifyTiming),
            (Step::VerifyTiming, Step::ApplyPath),
        ] {
            assert_eq!(change.confirmed_profile(), None);
            assert_eq!(change.next_step(), Some(next));
            assert!(!change.complete(out_of_order));
            assert!(change.complete(next));
        }
        assert_eq!(change.next_step(), None);
        assert!(!change.complete(Step::VerifyTiming));
        assert_eq!(change.confirmed_profile(), Some(Profile::Playback));
    }
}
