//! Conservative evidence-only mechanical observations; this is not a ruleset judge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    AimTapDesync,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    Observed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ErrorObservation {
    pub kind: ErrorKind,
    pub confidence: Confidence,
    pub tap_time_ms: Option<f64>,
    pub inside_sample_time_ms: Option<f64>,
    pub frame_index: Option<usize>,
    pub inside_frame_index: Option<usize>,
    pub pattern_context: Option<String>,
    pub limitation: &'static str,
}

/// The caller must explicitly supply an independently associated tap and an inside
/// sample from the same target and a bounded observation window. No judgement is inferred.
/// Discrete snapshots do not establish the exact entry/exit time.
pub fn classify_desync(
    tap_time_ms: Option<f64>,
    tap_inside: Option<bool>,
    frame_index: Option<usize>,
    inside_sample: Option<(usize, f64)>,
    pattern_context: Option<String>,
) -> ErrorObservation {
    let evidence = match (tap_time_ms, tap_inside, frame_index, inside_sample) {
        (Some(t), Some(false), Some(i), Some((j, inside)))
            if t.is_finite() && inside.is_finite() && i != j && t != inside =>
        {
            Some((t, i, j, inside))
        }
        _ => None,
    };
    match evidence {
        Some((tap, i, j, inside)) => ErrorObservation { kind: ErrorKind::AimTapDesync, confidence: Confidence::Observed, tap_time_ms: Some(tap), inside_sample_time_ms: Some(inside), frame_index: Some(i), inside_frame_index: Some(j), pattern_context, limitation: "Discrete samples only; no judgement, exact boundary crossing, or cause is inferred." },
        None => ErrorObservation { kind: ErrorKind::Unknown, confidence: Confidence::Unknown, tap_time_ms: tap_time_ms.filter(|v| v.is_finite()), inside_sample_time_ms: None, frame_index, inside_frame_index: None, pattern_context, limitation: "Insufficient associated raw-frame evidence; no judgement or cause inferred." },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desync_requires_explicit_outside_and_inside_samples() {
        let e = classify_desync(Some(100.0), Some(false), Some(1), Some((2, 118.0)), None);
        assert_eq!(e.kind, ErrorKind::AimTapDesync);
        assert_eq!(e.inside_sample_time_ms, Some(118.0));
        assert_eq!(
            classify_desync(Some(100.0), Some(false), Some(1), None, None).kind,
            ErrorKind::Unknown
        );
        assert_eq!(
            classify_desync(Some(100.0), Some(true), Some(1), Some((2, 118.0)), None).kind,
            ErrorKind::Unknown
        );
    }
}

/// Provisional evidence supplied by a caller that has checked the object association,
/// rules, observation coverage and nearby competing objects. Values are map-time ms
/// and osu! units; None means the precondition could not be established.
#[derive(Debug, Clone, Copy, Default)]
pub struct MechanicalEvidence {
    pub timing_offset_ms: Option<f64>,
    /// A positive bound explicitly selected by the caller, not an osu! rule.
    pub timing_tolerance_ms: Option<f64>,
    /// Whether a tap was independently associated with this target.
    pub tap_associated: Option<bool>,
    /// True only if the caller established complete and unambiguous input coverage.
    pub complete_input_coverage: Option<bool>,
    /// True only if this press cannot belong to any object or slider action.
    pub extra_press_proven: Option<bool>,
    /// Signed position in units along a known incoming direction, relative to center.
    pub longitudinal_offset: Option<f64>,
    pub lateral_offset: Option<f64>,
    pub radius: Option<f64>,
    /// An inside raw sample in the same explicitly bounded target window.
    pub inside_sample_time_ms: Option<f64>,
    pub tap_time_ms: Option<f64>,
    pub tap_inside: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MechanicalKind {
    EarlyTap,
    LateTap,
    ExtraTap,
    MissingTap,
    Undershoot,
    Overshoot,
    AimTapDesync,
    Unknown,
}

/// Labels are heuristic observations, not game judgements or causal diagnoses.
/// Empty evidence returns UNKNOWN. Conflicting coverage and association cannot
/// simultaneously yield an extra/missing tap.
pub fn classify_mechanics(e: &MechanicalEvidence) -> Vec<MechanicalKind> {
    let mut out = Vec::new();
    if e.tap_associated == Some(true) {
        if let (Some(offset), Some(tol)) = (e.timing_offset_ms, e.timing_tolerance_ms) {
            if offset.is_finite() && tol.is_finite() && tol >= 0.0 {
                if offset < -tol {
                    out.push(MechanicalKind::EarlyTap);
                }
                if offset > tol {
                    out.push(MechanicalKind::LateTap);
                }
            }
        }
        if let (Some(long), Some(lateral), Some(radius)) =
            (e.longitudinal_offset, e.lateral_offset, e.radius)
        {
            if long.is_finite()
                && lateral.is_finite()
                && radius.is_finite()
                && radius > 0.0
                && lateral.abs() <= radius
            {
                if long < -radius {
                    out.push(MechanicalKind::Undershoot);
                }
                if long > radius {
                    out.push(MechanicalKind::Overshoot);
                }
            }
        }
        if let (Some(t), Some(inside)) = (e.tap_time_ms, e.inside_sample_time_ms) {
            if t.is_finite() && inside.is_finite() && t != inside && e.tap_inside == Some(false) {
                out.push(MechanicalKind::AimTapDesync);
            }
        }
    } else if e.tap_associated == Some(false) && e.complete_input_coverage == Some(true) {
        out.push(MechanicalKind::MissingTap);
    }
    if e.tap_associated == Some(false)
        && e.complete_input_coverage == Some(true)
        && e.extra_press_proven == Some(true)
    {
        // Extra tap concerns a press; missing concerns an object. Do not mix entities.
        out.retain(|kind| *kind != MechanicalKind::MissingTap);
        out.push(MechanicalKind::ExtraTap);
    }
    if out.is_empty() {
        out.push(MechanicalKind::Unknown);
    }
    out
}

#[cfg(test)]
mod mechanical_tests {
    use super::*;
    #[test]
    fn timing_requires_association_and_threshold() {
        let e = MechanicalEvidence {
            tap_associated: Some(true),
            timing_offset_ms: Some(-20.),
            timing_tolerance_ms: Some(5.),
            ..Default::default()
        };
        assert_eq!(classify_mechanics(&e), vec![MechanicalKind::EarlyTap]);
        assert_eq!(
            classify_mechanics(&MechanicalEvidence {
                timing_offset_ms: Some(20.),
                ..e
            }),
            vec![MechanicalKind::LateTap]
        );
        assert_eq!(
            classify_mechanics(&MechanicalEvidence {
                tap_associated: None,
                ..e
            }),
            vec![MechanicalKind::Unknown]
        );
        assert_eq!(
            classify_mechanics(&MechanicalEvidence {
                timing_offset_ms: Some(0.),
                ..e
            }),
            vec![MechanicalKind::Unknown]
        );
    }
    #[test]
    fn position_requires_direction_and_excludes_lateral_miss() {
        let e = MechanicalEvidence {
            tap_associated: Some(true),
            longitudinal_offset: Some(-40.),
            lateral_offset: Some(2.),
            radius: Some(30.),
            ..Default::default()
        };
        assert_eq!(classify_mechanics(&e), vec![MechanicalKind::Undershoot]);
        assert_eq!(
            classify_mechanics(&MechanicalEvidence {
                longitudinal_offset: Some(40.),
                ..e
            }),
            vec![MechanicalKind::Overshoot]
        );
        assert_eq!(
            classify_mechanics(&MechanicalEvidence {
                lateral_offset: Some(31.),
                ..e
            }),
            vec![MechanicalKind::Unknown]
        );
    }
    #[test]
    fn missing_extra_and_desync_are_evidence_gated() {
        let e = MechanicalEvidence {
            tap_associated: Some(false),
            complete_input_coverage: Some(true),
            ..Default::default()
        };
        assert_eq!(classify_mechanics(&e), vec![MechanicalKind::MissingTap]);
        assert_eq!(
            classify_mechanics(&MechanicalEvidence {
                extra_press_proven: Some(true),
                ..e
            }),
            vec![MechanicalKind::ExtraTap]
        );
        assert_eq!(
            classify_mechanics(&MechanicalEvidence {
                complete_input_coverage: None,
                ..e
            }),
            vec![MechanicalKind::Unknown]
        );
        let d = MechanicalEvidence {
            tap_associated: Some(true),
            tap_inside: Some(false),
            tap_time_ms: Some(100.),
            inside_sample_time_ms: Some(110.),
            ..Default::default()
        };
        assert_eq!(classify_mechanics(&d), vec![MechanicalKind::AimTapDesync]);
        assert_eq!(
            classify_mechanics(&MechanicalEvidence {
                tap_inside: Some(true),
                ..d
            }),
            vec![MechanicalKind::Unknown]
        );
    }
}

/// Timing labels for a unique reconstructed candidate only. An unknown match is
/// never converted into a missing tap. No score/judgement is reconstructed.
pub fn classify_matched_timing(
    association: &crate::matching::Association,
    tolerance_ms: f64,
) -> Vec<MechanicalKind> {
    match association {
        crate::matching::Association::Reconstructed {
            timing_offset_ms, ..
        } => classify_mechanics(&MechanicalEvidence {
            tap_associated: Some(true),
            timing_offset_ms: Some(*timing_offset_ms),
            timing_tolerance_ms: Some(tolerance_ms),
            ..Default::default()
        }),
        crate::matching::Association::Unknown(_) => vec![MechanicalKind::Unknown],
    }
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use crate::{
        matching::{match_circles, Association, Client, MatchingRules, Target, TargetKind},
        Frame, Point,
    };
    #[test]
    fn matching_to_timing_classification_preserves_unknown() {
        let frames = [
            Frame {
                time_ms: 0.,
                x: 0.,
                y: 0.,
                keys: 0,
            },
            Frame {
                time_ms: 90.,
                x: 0.,
                y: 0.,
                keys: 4,
            },
        ];
        let target = Target {
            kind: TargetKind::Circle,
            time_ms: 100.,
            center: Point { x: 0., y: 0. },
            radius: 30.,
            early_ms: 50.,
            late_ms: 50.,
        };
        let mut rules = MatchingRules {
            client: Client::Lazer,
            context_resolved: true,
            targets_complete: true,
            input_complete: true,
        };
        let matched = match_circles(&frames, &[target], &rules).unwrap();
        assert!(matches!(
            matched[0].association,
            Association::Reconstructed { .. }
        ));
        assert_eq!(
            classify_matched_timing(&matched[0].association, 5.),
            vec![MechanicalKind::EarlyTap]
        );
        rules.context_resolved = false;
        let unknown = match_circles(&frames, &[target], &rules).unwrap();
        assert_eq!(
            classify_matched_timing(&unknown[0].association, 5.),
            vec![MechanicalKind::Unknown]
        );
    }
}
