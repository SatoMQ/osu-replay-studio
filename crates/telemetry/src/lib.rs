//! Deterministic observations from original replay frames, not osu! judgements.
//! Times are map-time milliseconds and positions are osu! playfield units.
//! No interpolation, object association, input completeness or rules are assumed.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub time_ms: f64,
    pub x: f64,
    pub y: f64,
    pub keys: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    M1,
    M2,
    K1,
    K2,
}
impl Key {
    fn mask(self) -> u32 {
        match self {
            Self::M1 => 1,
            Self::M2 => 2,
            Self::K1 => 4,
            Self::K2 => 8,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Press,
    Release,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputEvent {
    pub frame_index: usize,
    pub time_ms: f64,
    pub key: Key,
    pub edge: Edge,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyHold {
    pub key: Key,
    pub press_frame: usize,
    pub release_frame: usize,
    pub duration_ms: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overlap {
    pub start_ms: f64,
    pub end_ms: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct InputAnalysis {
    pub events: Vec<InputEvent>,
    pub holds: Vec<KeyHold>,
    pub overlaps: Vec<Overlap>,
}

/// Validates ordering and finite coordinates. Equal timestamps remain valid, but cannot
/// produce a velocity. The first frame establishes state; it is not a press event.
fn valid_frames(frames: &[Frame]) -> bool {
    frames
        .iter()
        .all(|f| f.time_ms.is_finite() && f.x.is_finite() && f.y.is_finite())
        && frames.windows(2).all(|p| p[0].time_ms <= p[1].time_ms)
}

/// Key transitions and completed holds measured between recorded frames. A key held
/// in the first frame has unknown press time, and an unfinished hold has no duration.
/// Overlaps are reported only when both constituent holds have known endpoints.
pub fn analyze_input(frames: &[Frame]) -> Option<InputAnalysis> {
    if !valid_frames(frames) {
        return None;
    }
    let mut result = InputAnalysis {
        events: Vec::new(),
        holds: Vec::new(),
        overlaps: Vec::new(),
    };
    let mut starts: [Option<usize>; 4] = [None, None, None, None];
    for i in 1..frames.len() {
        for (k, key) in [Key::M1, Key::M2, Key::K1, Key::K2].into_iter().enumerate() {
            let before = frames[i - 1].keys & key.mask() != 0;
            let after = frames[i].keys & key.mask() != 0;
            if before == after {
                continue;
            }
            let edge = if after { Edge::Press } else { Edge::Release };
            result.events.push(InputEvent {
                frame_index: i,
                time_ms: frames[i].time_ms,
                key,
                edge,
            });
            if after {
                starts[k] = Some(i);
            } else if let Some(start) = starts[k].take() {
                result.holds.push(KeyHold {
                    key,
                    press_frame: start,
                    release_frame: i,
                    duration_ms: frames[i].time_ms - frames[start].time_ms,
                });
            }
        }
    }
    // One sweep of completed holds per key; intersections are disjoint per key.
    let k1: Vec<_> = result.holds.iter().filter(|h| h.key == Key::K1).collect();
    let k2: Vec<_> = result.holds.iter().filter(|h| h.key == Key::K2).collect();
    let (mut i, mut j) = (0, 0);
    while i < k1.len() && j < k2.len() {
        let a = k1[i];
        let b = k2[j];
        let start = frames[a.press_frame]
            .time_ms
            .max(frames[b.press_frame].time_ms);
        let end = frames[a.release_frame]
            .time_ms
            .min(frames[b.release_frame].time_ms);
        if end > start {
            result.overlaps.push(Overlap {
                start_ms: start,
                end_ms: end,
            });
        }
        if frames[a.release_frame].time_ms <= frames[b.release_frame].time_ms {
            i += 1;
        } else {
            j += 1;
        }
    }
    Some(result)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimMeasurement {
    pub frame_index: usize,
    pub error_x: f64,
    pub error_y: f64,
    pub distance: f64,
    pub normalized_distance: f64,
    pub signed_distance_to_boundary: f64,
    pub inside: bool,
}
/// Uses the exact recorded frame, never a renderer-interpolated position. The caller
/// must establish that this frame is the intended keypress and choose the radius.
pub fn aim_at_press(
    frames: &[Frame],
    frame_index: usize,
    center: Point,
    radius: f64,
) -> Option<AimMeasurement> {
    if !valid_frames(frames)
        || !center.x.is_finite()
        || !center.y.is_finite()
        || !radius.is_finite()
        || radius <= 0.0
    {
        return None;
    }
    let frame = frames.get(frame_index)?;
    let dx = frame.x - center.x;
    let dy = frame.y - center.y;
    let distance = dx.hypot(dy);
    let normalized = distance / radius;
    if !dx.is_finite() || !dy.is_finite() || !distance.is_finite() || !normalized.is_finite() {
        return None;
    }
    Some(AimMeasurement {
        frame_index,
        error_x: dx,
        error_y: dy,
        distance,
        normalized_distance: normalized,
        signed_distance_to_boundary: distance - radius,
        inside: distance <= radius,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimingStats {
    pub count: usize,
    pub mean_ms: f64,
    pub ur_ms: Option<f64>,
}
/// Population standard deviation × 10; callers supply verified timing errors in
/// the desired time domain. UR is unknown for fewer than two observations.
pub fn timing_stats(errors_ms: &[f64]) -> Option<TimingStats> {
    if errors_ms.is_empty() || errors_ms.iter().any(|e| !e.is_finite()) {
        return None;
    }
    let mut mean = 0.0;
    let mut m2 = 0.0;
    for (i, &error) in errors_ms.iter().enumerate() {
        let delta = error - mean;
        mean += delta / (i + 1) as f64;
        m2 += delta * (error - mean);
    }
    let ur = if errors_ms.len() >= 2 {
        Some(10.0 * (m2 / errors_ms.len() as f64).sqrt())
    } else {
        None
    };
    if !mean.is_finite() || ur.is_some_and(|u| !u.is_finite()) {
        return None;
    }
    Some(TimingStats {
        count: errors_ms.len(),
        mean_ms: mean,
        ur_ms: ur,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionSample {
    pub from_frame: usize,
    pub to_frame: usize,
    /// Average vector velocity over the recorded interval, osu units / real second.
    pub velocity: Option<Point>,
    pub speed: Option<f64>,
    /// Change in interval-average velocity over midpoint separation, osu units / real second².
    pub acceleration: Option<Point>,
}
/// Clock rate converts map-time to real time once. Samples span consecutive raw
/// frames; no assumption is made about movement inside the interval.
pub fn cursor_motion(frames: &[Frame], clock_rate: f64) -> Option<Vec<MotionSample>> {
    if !valid_frames(frames) || !clock_rate.is_finite() || clock_rate <= 0.0 {
        return None;
    }
    let mut samples: Vec<MotionSample> = Vec::new();
    for (i, pair) in frames.windows(2).enumerate() {
        let seconds = (pair[1].time_ms - pair[0].time_ms) / (1000.0 * clock_rate);
        let velocity = if seconds > 0.0 && seconds.is_finite() {
            let p = Point {
                x: (pair[1].x - pair[0].x) / seconds,
                y: (pair[1].y - pair[0].y) / seconds,
            };
            (p.x.is_finite() && p.y.is_finite() && p.x.hypot(p.y).is_finite()).then_some(p)
        } else {
            None
        };
        let acceleration = if i > 0 {
            let delta = (frames[i + 1].time_ms - frames[i - 1].time_ms) / (2000.0 * clock_rate);
            match (samples[i - 1].velocity, velocity) {
                (Some(a), Some(b)) if delta > 0.0 && delta.is_finite() => {
                    let p = Point {
                        x: (b.x - a.x) / delta,
                        y: (b.y - a.y) / delta,
                    };
                    (p.x.is_finite() && p.y.is_finite()).then_some(p)
                }
                _ => None,
            }
        } else {
            None
        };
        samples.push(MotionSample {
            from_frame: i,
            to_frame: i + 1,
            velocity,
            speed: velocity.map(|v| v.x.hypot(v.y)),
            acceleration,
        });
    }
    Some(samples)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossingDirection {
    Enter,
    Exit,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    /// Crossing happened somewhere between these observations, if the path was continuous;
    /// the exact time and the possibility of additional crossings are unknown.
    pub from_frame: usize,
    pub to_frame: usize,
    pub direction: CrossingDirection,
}
/// Returns changes in observed inside/outside state, not interpolated crossing times.
pub fn observed_crossings(frames: &[Frame], center: Point, radius: f64) -> Option<Vec<Crossing>> {
    if !valid_frames(frames)
        || !center.x.is_finite()
        || !center.y.is_finite()
        || !radius.is_finite()
        || radius <= 0.0
    {
        return None;
    }
    let mut result = Vec::new();
    let mut previous = None;
    for (i, f) in frames.iter().enumerate() {
        let distance = (f.x - center.x).hypot(f.y - center.y);
        if !distance.is_finite() {
            return None;
        }
        let inside = distance <= radius;
        if let Some(before) = previous {
            if before != inside {
                result.push(Crossing {
                    from_frame: i - 1,
                    to_frame: i,
                    direction: if inside {
                        CrossingDirection::Enter
                    } else {
                        CrossingDirection::Exit
                    },
                });
            }
        }
        previous = Some(inside);
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn f(t: f64, x: f64, y: f64, keys: u32) -> Frame {
        Frame {
            time_ms: t,
            x,
            y,
            keys,
        }
    }
    #[test]
    fn mouse_edges_are_not_lost_between_ui_frames() {
        let frames = [
            f(0., 0., 0., 0),
            f(1., 0., 0., 1),
            f(2., 0., 0., 0),
            f(3., 0., 0., 2),
            f(4., 0., 0., 0),
        ];
        let input = analyze_input(&frames).unwrap();
        assert_eq!(input.events.len(), 4);
        assert_eq!(input.events[0].key, Key::M1);
        assert_eq!(input.events[2].key, Key::M2);
    }
    #[test]
    fn keys_holds_overlap_and_initial_state() {
        let frames = [
            f(0., 0., 0., 4),
            f(10., 0., 0., 0),
            f(20., 0., 0., 4),
            f(30., 0., 0., 12),
            f(40., 0., 0., 8),
            f(50., 0., 0., 0),
        ];
        let a = analyze_input(&frames).unwrap();
        assert_eq!(a.events.len(), 5);
        assert_eq!(a.holds.len(), 2);
        assert_eq!(a.holds[0].duration_ms, 20.);
        assert_eq!(
            a.overlaps,
            vec![Overlap {
                start_ms: 30.,
                end_ms: 40.
            }]
        );
        assert_eq!(a.events[0].edge, Edge::Release);
    }
    #[test]
    fn aim_and_observed_crossing_brackets() {
        let frames = [f(0., -2., 0., 0), f(10., 0., 0., 4), f(20., 2., 0., 4)];
        let center = Point { x: 0., y: 0. };
        let a = aim_at_press(&frames, 1, center, 1.).unwrap();
        assert!(a.inside);
        assert_eq!(a.signed_distance_to_boundary, -1.);
        assert_eq!(
            observed_crossings(&frames, center, 1.).unwrap(),
            vec![
                Crossing {
                    from_frame: 0,
                    to_frame: 1,
                    direction: CrossingDirection::Enter
                },
                Crossing {
                    from_frame: 1,
                    to_frame: 2,
                    direction: CrossingDirection::Exit
                }
            ]
        );
        assert_eq!(
            aim_at_press(&frames, 0, center, 1.)
                .unwrap()
                .normalized_distance,
            2.
        );
        assert!(aim_at_press(&frames, 0, center, 0.).is_none());
    }
    #[test]
    fn timing_mean_does_not_replace_spread() {
        let s = timing_stats(&[-20., 20.]).unwrap();
        assert_eq!(s.mean_ms, 0.);
        assert_eq!(s.ur_ms, Some(200.));
        assert_eq!(timing_stats(&[10.]).unwrap().ur_ms, None);
        assert!(timing_stats(&[]).is_none());
        assert!(timing_stats(&[f64::NAN]).is_none());
    }
    #[test]
    fn motion_clock_rate_and_acceleration() {
        let frames = [f(0., 0., 0., 0), f(100., 10., 0., 0), f(200., 30., 0., 0)];
        let s = cursor_motion(&frames, 1.5).unwrap();
        assert_eq!(s[0].speed, Some(150.));
        assert_eq!(s[1].speed, Some(300.));
        assert_eq!(s[0].acceleration, None);
        assert!((s[1].acceleration.unwrap().x - 2250.).abs() < 1e-9);
    }
    #[test]
    fn invalid_or_duplicate_time_never_invents_values() {
        let duplicate = [f(0., 0., 0., 0), f(0., 1., 0., 4)];
        assert_eq!(cursor_motion(&duplicate, 1.).unwrap()[0].speed, None);
        assert!(cursor_motion(&duplicate, 0.).is_none());
        let reversed = [f(1., 0., 0., 0), f(0., 0., 0., 0)];
        assert!(analyze_input(&reversed).is_none());
        assert!(aim_at_press(&[f(0., f64::NAN, 0., 0)], 0, Point { x: 0., y: 0. }, 1.).is_none());
        assert!(analyze_input(&[f(0., 0., 0., 4), f(1., 0., 0., 0)])
            .unwrap()
            .holds
            .is_empty());
    }
}

pub mod errors;
pub mod patterns;

pub mod lazer;
pub mod matching;
