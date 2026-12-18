//! Evidence-only circle association; not a ruleset judge.
//! Times are map-time milliseconds and geometry is already mod/stack transformed.
//! No interpolation, clock conversion, notelock simulation, miss or score is inferred.

use crate::{analyze_input, Edge, Frame, InputEvent, Point};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Stable,
    Lazer,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    Circle,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub kind: TargetKind,
    pub time_ms: f64,
    /// Effective position after stacking and coordinate-changing mods.
    pub center: Point,
    pub radius: f64,
    /// Inclusive candidate bounds, not asserted game judgement boundaries.
    pub early_ms: f64,
    pub late_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchingRules {
    pub client: Client,
    /// Caller has resolved version, mods, geometry and time base, and established
    /// that unmodelled notelock, slider/spinner rules and stacking cannot interfere.
    pub context_resolved: bool,
    /// All potentially competing targets are represented, including non-circles.
    pub targets_complete: bool,
    /// All relevant press sources are represented by raw transitions, including alias behavior.
    pub input_complete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnknownReason {
    UnresolvedContext,
    NoCandidate,
    Ambiguous,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Association {
    /// Unique among supplied targets and presses, not proof of a hit or judgement.
    Reconstructed {
        event: InputEvent,
        timing_offset_ms: f64,
        distance: f64,
    },
    Unknown(UnknownReason),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CircleMatch {
    /// Index in the original target list, not the filtered circle list.
    pub target_index: usize,
    pub association: Association,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchingError {
    InvalidFrames,
    InvalidTarget,
    UnsortedTargets,
}

/// First frame establishes input state; only later recorded raw key presses count.
/// If mouse or other inputs can independently press, set `input_complete` false.
/// Include all competing targets, even non-circles. The supplied windows, radius,
/// transformed positions, time base and client/mod context are caller-owned.
pub fn match_circles(
    frames: &[Frame],
    targets: &[Target],
    rules: &MatchingRules,
) -> Result<Vec<CircleMatch>, MatchingError> {
    let input = analyze_input(frames).ok_or(MatchingError::InvalidFrames)?;
    for (i, target) in targets.iter().enumerate() {
        if !target.time_ms.is_finite()
            || !target.center.x.is_finite()
            || !target.center.y.is_finite()
            || !target.radius.is_finite()
            || target.radius <= 0.0
            || !target.early_ms.is_finite()
            || target.early_ms < 0.0
            || !target.late_ms.is_finite()
            || target.late_ms < 0.0
            || !(target.time_ms - target.early_ms).is_finite()
            || !(target.time_ms + target.late_ms).is_finite()
        {
            return Err(MatchingError::InvalidTarget);
        }
        if i > 0 && target.time_ms < targets[i - 1].time_ms {
            return Err(MatchingError::UnsortedTargets);
        }
    }
    let resolved = rules.client != Client::Unknown
        && rules.context_resolved
        && rules.targets_complete
        && rules.input_complete;
    if !resolved {
        return Ok(targets
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == TargetKind::Circle)
            .map(|(target_index, _)| CircleMatch {
                target_index,
                association: Association::Unknown(UnknownReason::UnresolvedContext),
            })
            .collect());
    }
    let presses: Vec<_> = input
        .events
        .into_iter()
        .filter(|e| e.edge == Edge::Press)
        .collect();
    let mut target_counts = vec![0usize; targets.len()];
    let mut press_counts = vec![0usize; presses.len()];
    let mut sole = vec![None; targets.len()];
    for (i, target) in targets.iter().enumerate() {
        let start =
            presses.partition_point(|event| event.time_ms < target.time_ms - target.early_ms);
        for (j, event) in presses.iter().enumerate().skip(start) {
            if event.time_ms > target.time_ms + target.late_ms {
                break;
            }
            let frame = &frames[event.frame_index];
            let distance = (frame.x - target.center.x).hypot(frame.y - target.center.y);
            if distance.is_finite() && distance <= target.radius {
                target_counts[i] += 1;
                press_counts[j] += 1;
                sole[i] = Some((j, distance));
            }
        }
    }
    Ok(targets
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == TargetKind::Circle)
        .map(|(i, target)| {
            let association = match (target_counts[i], sole[i]) {
                (0, _) => Association::Unknown(UnknownReason::NoCandidate),
                (1, Some((j, distance))) if press_counts[j] == 1 => Association::Reconstructed {
                    event: presses[j],
                    timing_offset_ms: presses[j].time_ms - target.time_ms,
                    distance,
                },
                _ => Association::Unknown(UnknownReason::Ambiguous),
            };
            CircleMatch {
                target_index: i,
                association,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(t: f64, x: f64, keys: u32) -> Frame {
        Frame {
            time_ms: t,
            x,
            y: 0.,
            keys,
        }
    }
    fn target(t: f64) -> Target {
        Target {
            kind: TargetKind::Circle,
            time_ms: t,
            center: Point { x: 0., y: 0. },
            radius: 5.,
            early_ms: 10.,
            late_ms: 10.,
        }
    }
    fn rules() -> MatchingRules {
        MatchingRules {
            client: Client::Lazer,
            context_resolved: true,
            targets_complete: true,
            input_complete: true,
        }
    }
    #[test]
    fn unique_boundary_uses_exact_frame_and_map_time() {
        let result = match_circles(
            &[frame(0., 0., 0), frame(90., 5., 4)],
            &[target(100.)],
            &rules(),
        )
        .unwrap();
        match result[0].association {
            Association::Reconstructed {
                event,
                timing_offset_ms,
                distance,
            } => {
                assert_eq!(event.frame_index, 1);
                assert_eq!(timing_offset_ms, -10.);
                assert_eq!(distance, 5.);
            }
            x => panic!("{x:?}"),
        }
    }
    #[test]
    fn ambiguity_is_not_resolved_by_nearest_or_key_order() {
        let frames = [frame(0., 0., 0), frame(100., 0., 12)];
        assert_eq!(
            match_circles(&frames, &[target(100.)], &rules()).unwrap()[0].association,
            Association::Unknown(UnknownReason::Ambiguous)
        );
        let frames = [frame(0., 0., 0), frame(100., 0., 4)];
        let result = match_circles(&frames, &[target(100.), target(105.)], &rules()).unwrap();
        assert!(result
            .iter()
            .all(|r| r.association == Association::Unknown(UnknownReason::Ambiguous)));
        let mut other = target(105.);
        other.kind = TargetKind::Other;
        assert_eq!(
            match_circles(&frames, &[target(100.), other], &rules()).unwrap()[0].association,
            Association::Unknown(UnknownReason::Ambiguous)
        );
    }
    #[test]
    fn absence_is_unknown_not_miss_and_first_frame_is_not_press() {
        let a = match_circles(&[frame(100., 0., 4)], &[target(100.)], &rules()).unwrap();
        assert_eq!(
            a[0].association,
            Association::Unknown(UnknownReason::NoCandidate)
        );
        let a = match_circles(
            &[frame(0., 0., 0), frame(100., 5.1, 4)],
            &[target(100.)],
            &rules(),
        )
        .unwrap();
        assert_eq!(
            a[0].association,
            Association::Unknown(UnknownReason::NoCandidate)
        );
    }
    #[test]
    fn incomplete_context_never_reconstructs() {
        let frames = [frame(0., 0., 0), frame(100., 0., 4)];
        for r in [
            MatchingRules {
                client: Client::Unknown,
                ..rules()
            },
            MatchingRules {
                context_resolved: false,
                ..rules()
            },
            MatchingRules {
                targets_complete: false,
                ..rules()
            },
            MatchingRules {
                input_complete: false,
                ..rules()
            },
        ] {
            assert_eq!(
                match_circles(&frames, &[target(100.)], &r).unwrap()[0].association,
                Association::Unknown(UnknownReason::UnresolvedContext)
            );
        }
    }
    #[test]
    fn malformed_input_is_rejected() {
        assert_eq!(
            match_circles(&[frame(1., 0., 0), frame(0., 0., 4)], &[], &rules()),
            Err(MatchingError::InvalidFrames)
        );
        let mut t = target(1.);
        t.radius = f64::NAN;
        assert_eq!(
            match_circles(&[], &[t], &rules()),
            Err(MatchingError::InvalidTarget)
        );
        assert_eq!(
            match_circles(&[], &[target(2.), target(1.)], &rules()),
            Err(MatchingError::UnsortedTargets)
        );
    }
}
