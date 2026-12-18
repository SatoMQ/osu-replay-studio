//! Measured beatmap context and configurable, provisional pattern heuristics.
//!
//! Times are map-time milliseconds and positions are osu! playfield units. Timing
//! points supplied here are *uninherited* tempo points (not inherited SV points).
//! Thresholds are caller-supplied heuristics, not validated osu! definitions
//! (SPEC O-07); results must not be presented as authoritative classifications.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatternObject {
    pub time_ms: f64,
    /// Object start position, if known; no stacking or slider-end inference.
    pub position: Option<Position>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TempoPoint {
    pub time_ms: f64,
    /// Map-time milliseconds per beat; must be positive.
    pub beat_length_ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternType {
    Unknown,
    Double,
    Triple,
    Burst,
    Stream,
    Jump,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ObjectContext {
    pub object_index: usize,
    pub time_ms: f64,
    pub pattern_type: PatternType,
    /// Time from the previous object in map-time and real-time milliseconds.
    pub interval_map_ms: Option<f64>,
    pub interval_real_ms: Option<f64>,
    /// Interval divided by the current object's active beat length. This is a
    /// measurement, not a rhythm classification, including across tempo changes.
    pub interval_beats: Option<f64>,
    pub map_bpm: Option<f64>,
    pub effective_bpm: Option<f64>,
    /// Distance between consecutive object start positions, in playfield units.
    pub spacing: Option<f64>,
    /// Interior angle at the previous object, in degrees: straight = 180,
    /// reversal = 0. Undefined for coincident points or absent coordinates.
    pub angle_degrees: Option<f64>,
    /// Whether active tempo differs from that at the previous object; unknown
    /// when either object has no active tempo point.
    pub bpm_changed: Option<bool>,
    /// Whether any effective tempo change occurred since the previous object.
    pub tempo_changed_within_interval: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextError {
    InvalidClockRate,
    InvalidObject,
    InvalidTempoPoint,
    UnsortedObjects,
    UnsortedTempoPoints,
}

/// Returns one observation per input object, including successful and failed
/// objects alike. No judgement data is used. Equal-time objects are accepted;
/// for equal-time tempo points the last supplied point wins.
pub fn measure_context(
    objects: &[PatternObject],
    tempo_points: &[TempoPoint],
    clock_rate: f64,
) -> Result<Vec<ObjectContext>, ContextError> {
    if !clock_rate.is_finite() || clock_rate <= 0.0 {
        return Err(ContextError::InvalidClockRate);
    }
    for (i, object) in objects.iter().enumerate() {
        if !object.time_ms.is_finite()
            || object
                .position
                .is_some_and(|p| !p.x.is_finite() || !p.y.is_finite())
        {
            return Err(ContextError::InvalidObject);
        }
        if i > 0 && object.time_ms < objects[i - 1].time_ms {
            return Err(ContextError::UnsortedObjects);
        }
    }
    for (i, point) in tempo_points.iter().enumerate() {
        if !point.time_ms.is_finite()
            || !point.beat_length_ms.is_finite()
            || point.beat_length_ms <= 0.0
        {
            return Err(ContextError::InvalidTempoPoint);
        }
        if i > 0 && point.time_ms < tempo_points[i - 1].time_ms {
            return Err(ContextError::UnsortedTempoPoints);
        }
    }

    let mut result = Vec::with_capacity(objects.len());
    let mut next_point = 0;
    let mut beat_length = None;
    let mut previous_beat_length = None;
    for (i, object) in objects.iter().enumerate() {
        let mut tempo_changed = false;
        while next_point < tempo_points.len() && tempo_points[next_point].time_ms <= object.time_ms
        {
            let next_beat = tempo_points[next_point].beat_length_ms;
            tempo_changed |= beat_length.is_some_and(|previous| previous != next_beat);
            beat_length = Some(next_beat);
            next_point += 1;
        }
        let interval = i
            .checked_sub(1)
            .map(|p| object.time_ms - objects[p].time_ms)
            .filter(|v| v.is_finite());
        let spacing = i
            .checked_sub(1)
            .and_then(|p| distance(objects[p].position?, object.position?));
        let angle_degrees = i.checked_sub(2).and_then(|p| {
            angle(
                objects[p].position?,
                objects[p + 1].position?,
                object.position?,
            )
        });
        let map_bpm = beat_length.and_then(|length| finite(60_000.0 / length));
        result.push(ObjectContext {
            object_index: i,
            time_ms: object.time_ms,
            pattern_type: PatternType::Unknown,
            interval_map_ms: interval,
            interval_real_ms: interval.and_then(|v| finite(v / clock_rate)),
            interval_beats: interval
                .zip(beat_length)
                .and_then(|(v, length)| finite(v / length)),
            map_bpm,
            effective_bpm: map_bpm.and_then(|v| finite(v * clock_rate)),
            spacing,
            angle_degrees,
            bpm_changed: previous_beat_length.zip(beat_length).map(|(a, b)| a != b),
            tempo_changed_within_interval: previous_beat_length
                .zip(beat_length)
                .map(|_| tempo_changed),
        });
        previous_beat_length = beat_length;
    }
    Ok(result)
}

/// Explicit heuristic parameters; no defaults are implied by the application.
/// Intervals are in map beats, spacing in osu! playfield units. All bounds
/// are inclusive, except that jumps must be strictly slower than series edges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatternThresholds {
    pub max_series_interval_beats: f64,
    /// Maximum absolute difference in beats from the first edge of a series.
    pub series_interval_tolerance_beats: f64,
    pub stream_min_objects: usize,
    pub max_jump_interval_beats: f64,
    pub min_jump_spacing: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassificationError {
    Context(ContextError),
    InvalidThresholds,
}

/// Inclusive object indices and start/end map-time of a heuristic segment.
/// Adjacent segments share their boundary object. Unknown edges are preserved.
#[derive(Debug, Clone, PartialEq)]
pub struct PatternSegment {
    pub pattern_type: PatternType,
    pub start_index: usize,
    pub end_index: usize,
    pub start_time_ms: f64,
    pub end_time_ms: f64,
    pub object_count: usize,
}

/// A change between two known, adjacent heuristic segments. The boundary
/// object belongs to both segments; unknown segments interrupt transitions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternTransition {
    pub from_segment: usize,
    pub to_segment: usize,
    pub boundary_object_index: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PatternClassification {
    pub observations: Vec<ObjectContext>,
    pub segments: Vec<PatternSegment>,
    pub transitions: Vec<PatternTransition>,
}

/// Partitions consecutive object-to-object edges into heuristic segments.
/// A series requires positive, near-equal beat intervals and unchanged known
/// tempo on each edge. Runs of 2/3/4..stream_min-1 objects are respectively
/// doubles/triples/bursts; longer runs are streams. An isolated slower edge is
/// a jump only when its known spacing and interval meet the supplied bounds.
/// No type is inferred across unknown tempo, simultaneous objects, or a tempo
/// change. One object alone produces an unknown segment. Object kinds are not
/// supplied: callers must not use this as a slider-specific classification.
pub fn classify_patterns(
    objects: &[PatternObject],
    tempo_points: &[TempoPoint],
    clock_rate: f64,
    thresholds: PatternThresholds,
) -> Result<PatternClassification, ClassificationError> {
    if !thresholds.max_series_interval_beats.is_finite()
        || thresholds.max_series_interval_beats <= 0.0
        || !thresholds.series_interval_tolerance_beats.is_finite()
        || thresholds.series_interval_tolerance_beats < 0.0
        || thresholds.stream_min_objects < 5
        || !thresholds.max_jump_interval_beats.is_finite()
        || thresholds.max_jump_interval_beats <= thresholds.max_series_interval_beats
        || !thresholds.min_jump_spacing.is_finite()
        || thresholds.min_jump_spacing <= 0.0
    {
        return Err(ClassificationError::InvalidThresholds);
    }
    let observations =
        measure_context(objects, tempo_points, clock_rate).map_err(ClassificationError::Context)?;
    let mut segments = Vec::new();
    if objects.len() == 1 {
        segments.push(segment(objects, 0, 0, PatternType::Unknown));
    }
    let mut edge = 1;
    while edge < objects.len() {
        let current = &observations[edge];
        let interval = current.interval_beats.filter(|v| *v > 0.0);
        let known_tempo = current.tempo_changed_within_interval == Some(false);
        let is_series =
            known_tempo && interval.is_some_and(|v| v <= thresholds.max_series_interval_beats);
        if is_series {
            let first_interval = interval.unwrap();
            let start = edge - 1;
            edge += 1;
            while edge < objects.len() {
                let next = &observations[edge];
                let matches = next.tempo_changed_within_interval == Some(false)
                    && next.interval_beats.is_some_and(|v| {
                        v > 0.0
                            && v <= thresholds.max_series_interval_beats
                            && (v - first_interval).abs()
                                <= thresholds.series_interval_tolerance_beats
                    });
                if !matches {
                    break;
                }
                edge += 1;
            }
            let end = edge - 1;
            let count = end - start + 1;
            let kind = match count {
                2 => PatternType::Double,
                3 => PatternType::Triple,
                n if n >= thresholds.stream_min_objects => PatternType::Stream,
                _ => PatternType::Burst,
            };
            segments.push(segment(objects, start, end, kind));
        } else {
            let jump = known_tempo
                && interval.is_some_and(|v| {
                    v > thresholds.max_series_interval_beats
                        && v <= thresholds.max_jump_interval_beats
                })
                && current
                    .spacing
                    .is_some_and(|v| v >= thresholds.min_jump_spacing);
            segments.push(segment(
                objects,
                edge - 1,
                edge,
                if jump {
                    PatternType::Jump
                } else {
                    PatternType::Unknown
                },
            ));
            edge += 1;
        }
    }
    let transitions = segments
        .windows(2)
        .enumerate()
        .filter_map(|(i, pair)| {
            (pair[0].pattern_type != PatternType::Unknown
                && pair[1].pattern_type != PatternType::Unknown
                && pair[0].pattern_type != pair[1].pattern_type
                && pair[0].end_index == pair[1].start_index)
                .then_some(PatternTransition {
                    from_segment: i,
                    to_segment: i + 1,
                    boundary_object_index: pair[0].end_index,
                })
        })
        .collect();
    Ok(PatternClassification {
        observations,
        segments,
        transitions,
    })
}

fn segment(
    objects: &[PatternObject],
    start: usize,
    end: usize,
    pattern_type: PatternType,
) -> PatternSegment {
    PatternSegment {
        pattern_type,
        start_index: start,
        end_index: end,
        start_time_ms: objects[start].time_ms,
        end_time_ms: objects[end].time_ms,
        object_count: end - start + 1,
    }
}

fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

fn distance(a: Position, b: Position) -> Option<f64> {
    finite((b.x - a.x).hypot(b.y - a.y))
}

fn angle(a: Position, b: Position, c: Position) -> Option<f64> {
    let (ax, ay) = (a.x - b.x, a.y - b.y);
    let (cx, cy) = (c.x - b.x, c.y - b.y);
    let (al, cl) = (ax.hypot(ay), cx.hypot(cy));
    if !al.is_finite() || !cl.is_finite() || al == 0.0 || cl == 0.0 {
        return None;
    }
    let cosine = (ax / al) * (cx / cl) + (ay / al) * (cy / cl);
    finite(cosine.clamp(-1.0, 1.0).acos().to_degrees())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(time_ms: f64, x: f64, y: f64) -> PatternObject {
        PatternObject {
            time_ms,
            position: Some(Position { x, y }),
        }
    }

    #[test]
    fn tempo_rate_intervals_geometry_and_change() {
        let objects = [
            object(0.0, 0.0, 0.0),
            object(250.0, 3.0, 0.0),
            object(500.0, 3.0, 4.0),
        ];
        let tempos = [
            TempoPoint {
                time_ms: 0.0,
                beat_length_ms: 500.0,
            },
            TempoPoint {
                time_ms: 500.0,
                beat_length_ms: 400.0,
            },
        ];
        let out = measure_context(&objects, &tempos, 1.5).unwrap();
        assert_eq!(out[0].bpm_changed, None);
        assert_eq!(out[1].interval_map_ms, Some(250.0));
        assert_eq!(out[1].interval_real_ms, Some(250.0 / 1.5));
        assert_eq!(out[1].interval_beats, Some(0.5));
        assert_eq!(out[1].map_bpm, Some(120.0));
        assert_eq!(out[1].effective_bpm, Some(180.0));
        assert_eq!(out[1].spacing, Some(3.0));
        assert_eq!(out[2].angle_degrees, Some(90.0));
        assert_eq!(out[2].spacing, Some(4.0));
        assert_eq!(out[2].map_bpm, Some(150.0));
        assert_eq!(out[2].bpm_changed, Some(true));
        assert!(out.iter().all(|o| o.pattern_type == PatternType::Unknown));
    }

    #[test]
    fn rhythm_measurement_is_tempo_relative_and_rate_independent() {
        for (beat, rate) in [(500.0, 1.0), (300.0, 1.5), (600.0, 0.75)] {
            let out = measure_context(
                &[object(0.0, 0.0, 0.0), object(beat / 4.0, 1.0, 0.0)],
                &[TempoPoint {
                    time_ms: 0.0,
                    beat_length_ms: beat,
                }],
                rate,
            )
            .unwrap();
            assert_eq!(out[1].interval_beats, Some(0.25));
            assert_eq!(out[1].effective_bpm, Some(60_000.0 / beat * rate));
        }
    }

    #[test]
    fn unknown_and_degenerate_values_are_not_zero_filled() {
        let objects = [
            object(0.0, 0.0, 0.0),
            object(1.0, 0.0, 0.0),
            object(2.0, 1.0, 0.0),
            PatternObject {
                time_ms: 3.0,
                position: None,
            },
        ];
        let out = measure_context(
            &objects,
            &[TempoPoint {
                time_ms: 2.0,
                beat_length_ms: 500.0,
            }],
            1.0,
        )
        .unwrap();
        assert_eq!(out[0].map_bpm, None);
        assert_eq!(out[1].spacing, Some(0.0));
        assert_eq!(out[2].angle_degrees, None);
        assert_eq!(out[2].bpm_changed, None);
        assert_eq!(out[3].spacing, None);
        assert_eq!(out[3].angle_degrees, None);
        assert_eq!(out[3].bpm_changed, Some(false));
    }

    #[test]
    fn invalid_inputs_and_order_are_rejected() {
        let objects = [object(1.0, 0.0, 0.0), object(0.0, 0.0, 0.0)];
        assert_eq!(
            measure_context(&objects, &[], 1.0),
            Err(ContextError::UnsortedObjects)
        );
        assert_eq!(
            measure_context(&[], &[], 0.0),
            Err(ContextError::InvalidClockRate)
        );
        assert_eq!(
            measure_context(
                &[],
                &[TempoPoint {
                    time_ms: 0.0,
                    beat_length_ms: -1.0
                }],
                1.0
            ),
            Err(ContextError::InvalidTempoPoint)
        );
        assert_eq!(
            measure_context(&[object(0.0, f64::NAN, 0.0)], &[], 1.0),
            Err(ContextError::InvalidObject)
        );
        assert_eq!(
            measure_context(
                &[],
                &[
                    TempoPoint {
                        time_ms: 1.0,
                        beat_length_ms: 1.0
                    },
                    TempoPoint {
                        time_ms: 0.0,
                        beat_length_ms: 1.0
                    }
                ],
                1.0
            ),
            Err(ContextError::UnsortedTempoPoints)
        );
    }

    #[test]
    fn equal_time_tempo_last_wins_and_angles_have_documented_direction() {
        let out = measure_context(
            &[
                object(0.0, 0.0, 0.0),
                object(1.0, 1.0, 0.0),
                object(2.0, 2.0, 0.0),
                object(3.0, 1.0, 0.0),
            ],
            &[
                TempoPoint {
                    time_ms: 0.0,
                    beat_length_ms: 500.0,
                },
                TempoPoint {
                    time_ms: 0.0,
                    beat_length_ms: 400.0,
                },
            ],
            1.0,
        )
        .unwrap();
        assert_eq!(out[0].map_bpm, Some(150.0));
        assert_eq!(out[2].angle_degrees, Some(180.0));
        assert_eq!(out[3].angle_degrees, Some(0.0));
    }
    fn thresholds() -> PatternThresholds {
        PatternThresholds {
            max_series_interval_beats: 0.3,
            series_interval_tolerance_beats: 0.01,
            stream_min_objects: 6,
            max_jump_interval_beats: 1.0,
            min_jump_spacing: 100.0,
        }
    }

    #[test]
    fn classifies_series_lengths_and_rejects_timing_disagreement() {
        let tempo = [TempoPoint {
            time_ms: 0.0,
            beat_length_ms: 500.0,
        }];
        for (count, expected) in [
            (2, PatternType::Double),
            (3, PatternType::Triple),
            (4, PatternType::Burst),
            (5, PatternType::Burst),
            (6, PatternType::Stream),
        ] {
            let objects: Vec<_> = (0..count)
                .map(|i| object(i as f64 * 125.0, i as f64 * 10.0, 0.0))
                .collect();
            let result = classify_patterns(&objects, &tempo, 1.0, thresholds()).unwrap();
            assert_eq!(result.segments.len(), 1);
            assert_eq!(result.segments[0].pattern_type, expected);
            assert_eq!(result.segments[0].object_count, count);
            assert_eq!(result.segments[0].end_time_ms, (count - 1) as f64 * 125.0);
        }
        let objects = [
            object(0.0, 0.0, 0.0),
            object(125.0, 0.0, 0.0),
            object(225.0, 0.0, 0.0),
        ];
        let result = classify_patterns(&objects, &tempo, 1.0, thresholds()).unwrap();
        assert_eq!(
            result
                .segments
                .iter()
                .map(|s| s.pattern_type)
                .collect::<Vec<_>>(),
            vec![PatternType::Double, PatternType::Double]
        );
        assert!(result.transitions.is_empty());
    }

    #[test]
    fn jump_to_triple_transition_has_shared_boundary_and_evidence() {
        let objects = [
            object(0.0, 0.0, 0.0),
            object(250.0, 100.0, 0.0),
            object(375.0, 110.0, 0.0),
            object(500.0, 120.0, 0.0),
        ];
        let tempo = [TempoPoint {
            time_ms: 0.0,
            beat_length_ms: 500.0,
        }];
        let result = classify_patterns(&objects, &tempo, 1.5, thresholds()).unwrap();
        assert_eq!(
            result
                .segments
                .iter()
                .map(|s| s.pattern_type)
                .collect::<Vec<_>>(),
            vec![PatternType::Jump, PatternType::Triple]
        );
        assert_eq!(
            result.transitions,
            vec![PatternTransition {
                from_segment: 0,
                to_segment: 1,
                boundary_object_index: 1
            }]
        );
        assert_eq!(
            result.segments[0].end_time_ms,
            result.segments[1].start_time_ms
        );
        assert_eq!(result.observations[1].spacing, Some(100.0));
        assert_eq!(result.observations[1].interval_beats, Some(0.5));
    }

    #[test]
    fn missing_tempo_position_simultaneous_and_spikes_remain_unknown() {
        let tempo = [
            TempoPoint {
                time_ms: 0.0,
                beat_length_ms: 500.0,
            },
            TempoPoint {
                time_ms: 1000.0,
                beat_length_ms: 400.0,
            },
        ];
        let cases = [
            vec![object(-100.0, 0.0, 0.0), object(0.0, 200.0, 0.0)],
            vec![
                object(0.0, 0.0, 0.0),
                PatternObject {
                    time_ms: 250.0,
                    position: None,
                },
            ],
            vec![object(0.0, 0.0, 0.0), object(0.0, 200.0, 0.0)],
            vec![object(0.0, 0.0, 0.0), object(750.0, 200.0, 0.0)],
            vec![object(900.0, 0.0, 0.0), object(1000.0, 200.0, 0.0)],
            vec![object(0.0, 0.0, 0.0), object(250.0, 99.0, 0.0)],
        ];
        for objects in cases {
            let result = classify_patterns(&objects, &tempo, 1.0, thresholds()).unwrap();
            assert_eq!(result.segments[0].pattern_type, PatternType::Unknown);
            assert!(result.transitions.is_empty());
        }
        assert_eq!(
            classify_patterns(&[], &tempo, 1.0, thresholds())
                .unwrap()
                .segments
                .len(),
            0
        );
        assert_eq!(
            classify_patterns(&[object(0.0, 0.0, 0.0)], &tempo, 1.0, thresholds())
                .unwrap()
                .segments[0]
                .pattern_type,
            PatternType::Unknown
        );
    }

    #[test]
    fn tempo_rate_scaling_and_threshold_validation() {
        for (beat, rate) in [(500.0, 1.0), (300.0, 1.5), (600.0, 0.75)] {
            let objects: Vec<_> = (0..3)
                .map(|i| object(i as f64 * beat / 4.0, 0.0, 0.0))
                .collect();
            let result = classify_patterns(
                &objects,
                &[TempoPoint {
                    time_ms: 0.0,
                    beat_length_ms: beat,
                }],
                rate,
                thresholds(),
            )
            .unwrap();
            assert_eq!(result.segments[0].pattern_type, PatternType::Triple);
        }
        let mut bad = thresholds();
        bad.stream_min_objects = 3;
        assert_eq!(
            classify_patterns(&[], &[], 1.0, bad),
            Err(ClassificationError::InvalidThresholds)
        );
        bad = thresholds();
        bad.min_jump_spacing = f64::NAN;
        assert_eq!(
            classify_patterns(&[], &[], 1.0, bad),
            Err(ClassificationError::InvalidThresholds)
        );
    }

    #[test]
    fn intermediate_tempo_changes_are_not_hidden_by_matching_endpoints() {
        let objects = [object(0.0, 0.0, 0.0), object(125.0, 1.0, 0.0)];
        let tempo = [
            TempoPoint {
                time_ms: 0.0,
                beat_length_ms: 500.0,
            },
            TempoPoint {
                time_ms: 40.0,
                beat_length_ms: 400.0,
            },
            TempoPoint {
                time_ms: 80.0,
                beat_length_ms: 500.0,
            },
        ];
        let result = classify_patterns(&objects, &tempo, 1.0, thresholds()).unwrap();
        assert_eq!(result.observations[1].bpm_changed, Some(false));
        assert_eq!(
            result.observations[1].tempo_changed_within_interval,
            Some(true)
        );
        assert_eq!(result.segments[0].pattern_type, PatternType::Unknown);
    }

    #[test]
    fn unknown_gap_blocks_transition() {
        let objects = [
            object(0.0, 0.0, 0.0),
            object(125.0, 0.0, 0.0),
            object(875.0, 200.0, 0.0),
            object(1000.0, 200.0, 0.0),
            object(1125.0, 200.0, 0.0),
        ];
        let result = classify_patterns(
            &objects,
            &[TempoPoint {
                time_ms: 0.0,
                beat_length_ms: 500.0,
            }],
            1.0,
            thresholds(),
        )
        .unwrap();
        assert_eq!(
            result
                .segments
                .iter()
                .map(|s| s.pattern_type)
                .collect::<Vec<_>>(),
            vec![
                PatternType::Double,
                PatternType::Unknown,
                PatternType::Triple
            ]
        );
        assert!(result.transitions.is_empty());
    }
}
