//! Reference-inspired regression tests for the conservative reconstruction, not judgements.
use replay_telemetry::{
    lazer::{
        action_edges, find_candidates, reconstruct, stack_geometry, Action, Association, Kind,
        NoMod, Object, Rejection,
    },
    Frame, Point,
};

fn rules() -> NoMod {
    NoMod {
        map_format: 14,
        cs: 4.0,
        ar: 5.0,
        od: 0.0,
        stack_leniency: 0.7,
    }
}
fn point(x: f64, y: f64) -> Point {
    Point { x, y }
}
fn circle(time_ms: f64, x: f64, y: f64) -> Object {
    Object {
        kind: Kind::Circle,
        time_ms,
        end_ms: time_ms,
        head: point(x, y),
        tail: point(x, y),
    }
}
fn frame(time_ms: f64, x: f64, y: f64, keys: u32) -> Frame {
    Frame {
        time_ms,
        x,
        y,
        keys,
    }
}

// Upstream uses custom +/-500 ms successful and -1000 ms miss windows; these
// fixtures instead exercise our no-mod windows and only assert associations.
// https://github.com/ppy/osu/blob/bb7db0e03949bd6b4b4842c4e5b17614477802b7/osu.Game.Rulesets.Osu.Tests/TestSceneStartTimeOrderedHitPolicy.cs
#[test]
fn future_circle_before_and_at_previous_start() {
    let objects = [circle(1500.0, 0.0, 0.0), circle(1600.0, 80.0, 80.0)];
    for (time, blocked) in [(1490.0, true), (1500.0, false)] {
        let frames = [frame(0.0, 80.0, 80.0, 0), frame(time, 80.0, 80.0, 1)];
        let (_, associations) = reconstruct(&frames, &objects, rules()).unwrap();
        if blocked {
            assert_eq!(
                associations[1],
                Association::Unresolved(Rejection::PreviousHeadNotStarted)
            );
        } else {
            assert!(matches!(associations[1], Association::Reconstructed(c) if c.frame_index == 1));
        }
    }
}

#[test]
fn early_attempt_is_not_a_successful_window_candidate() {
    let objects = [circle(1500.0, 256.0, 192.0)];
    let frames = [
        frame(0.0, 256.0, 192.0, 0),
        frame(1200.0, 256.0, 192.0, 1),
        frame(1250.0, 256.0, 192.0, 0),
        frame(1500.0, 256.0, 192.0, 1),
    ];
    let (search, associations) = reconstruct(&frames, &objects, rules()).unwrap();
    assert_eq!(search.candidates[0].len(), 1);
    assert_eq!(search.candidates[0][0].frame_index, 3);
    assert_eq!(
        associations[0],
        Association::Unresolved(Rejection::PriorEarlyAttempt)
    );
    let early_only = find_candidates(&frames[..2], &objects, rules()).unwrap();
    assert!(early_only.candidates[0].is_empty());
}

#[test]
fn reconstructed_head_no_longer_competes_for_a_later_press() {
    let objects = [circle(1500., 0., 0.), circle(1600., 40., 0.)];
    let frames = [
        frame(0., 0., 0., 0),
        frame(1500., 0., 0., 1),
        frame(1550., 0., 0., 0),
        frame(1600., 20., 0., 1),
    ];

    let (search, result) = reconstruct(&frames, &objects, rules()).unwrap();

    // Both heads include the second action in the raw geometric search.
    assert_eq!(search.candidates[0].len(), 2);
    assert_eq!(search.candidates[1].len(), 1);
    assert!(matches!(result[0], Association::Reconstructed(c) if c.frame_index == 1));
    assert!(matches!(result[1], Association::Reconstructed(c) if c.frame_index == 3));
}

#[test]
fn shared_press_is_not_awarded_to_the_closer_or_on_time_head() {
    let objects = [circle(1500., 0., 0.), circle(1600., 40., 0.)];
    let frames = [frame(0., 35., 0., 0), frame(1600., 35., 0., 1)];

    let (_, result) = reconstruct(&frames, &objects, rules()).unwrap();

    assert_eq!(
        result,
        vec![Association::Unresolved(Rejection::CompetingReceptor); 2]
    );
}

#[test]
fn a_later_unique_receiver_does_not_resolve_uncertain_earlier_dispatch() {
    let objects = [circle(1500., 0., 0.), circle(1600., 40., 0.)];
    let frames = [
        frame(0., 20., 0., 0),
        frame(1600., 20., 0., 1),
        frame(1610., 40., 0., 0),
        frame(1630., 40., 0., 1),
    ];

    let (_, result) = reconstruct(&frames, &objects, rules()).unwrap();

    // The second head may already have consumed the first, shared action.
    // Even an uncontested later action cannot establish which press reached it.
    assert!(matches!(result[1], Association::Unresolved(_)));
}

#[test]
fn earlier_reconstruction_allows_the_next_head_before_the_previous_start() {
    let objects = [circle(1500., 0., 0.), circle(1600., 80., 80.)];
    let frames = [
        frame(0., 0., 0., 0),
        frame(1450., 0., 0., 1),
        frame(1460., 80., 80., 0),
        frame(1470., 80., 80., 1),
    ];

    let (_, result) = reconstruct(&frames, &objects, rules()).unwrap();

    assert!(matches!(result[0], Association::Reconstructed(c) if c.frame_index == 1));
    assert!(matches!(result[1], Association::Reconstructed(c) if c.frame_index == 3));
}

#[test]
fn a_later_head_can_close_the_previous_head_before_its_candidate() {
    let objects = [circle(1500., 0., 0.), circle(1600., 80., 80.)];
    let frames = [
        frame(0., 80., 80., 0),
        frame(1520., 80., 80., 1),
        frame(1550., 0., 0., 0),
        frame(1570., 0., 0., 1),
    ];

    let (_, result) = reconstruct(&frames, &objects, rules()).unwrap();

    assert_eq!(
        result[0],
        Association::Unresolved(Rejection::PossibleEarlierForceMiss)
    );
    assert!(matches!(result[1], Association::Reconstructed(c) if c.frame_index == 1));
}

#[test]
fn a_reconstructed_head_does_not_close_a_peer_with_the_same_start() {
    let objects = [circle(1500., 0., 0.), circle(1500., 80., 80.)];
    let frames = [
        frame(0., 0., 0., 0),
        frame(1450., 0., 0., 1),
        frame(1460., 80., 80., 0),
        frame(1470., 80., 80., 1),
    ];

    let (_, result) = reconstruct(&frames, &objects, rules()).unwrap();

    assert!(matches!(result[0], Association::Reconstructed(c) if c.frame_index == 1));
    assert!(matches!(result[1], Association::Reconstructed(c) if c.frame_index == 3));
}

#[test]
fn no_action_in_window_stays_distinct_from_an_action_outside_the_radius() {
    let objects = [circle(1500., 0., 0.), circle(2000., 200., 0.)];
    let frames = [frame(0., 0., 0., 0), frame(2000., 0., 0., 1)];

    let (_, result) = reconstruct(&frames, &objects, rules()).unwrap();

    assert_eq!(
        result,
        vec![
            Association::Unresolved(Rejection::NoActionInWindow),
            Association::Unresolved(Rejection::OutsideRadius),
        ]
    );
}

// https://github.com/ppy/osu/blob/bb7db0e03949bd6b4b4842c4e5b17614477802b7/osu.Game.Rulesets.Osu.Tests/StackingTest.cs#L66
#[test]
fn stacking_edge_case_two() {
    let objects = [
        circle(84226.0, 427.0, 124.0),
        circle(84337.0, 427.0, 124.0),
        circle(84449.0, 427.0, 124.0),
    ];
    let geometry = stack_geometry(
        &objects,
        NoMod {
            ar: 9.3,
            stack_leniency: 0.2,
            ..rules()
        },
    )
    .unwrap();
    assert_eq!(
        geometry.iter().map(|g| g.stack_height).collect::<Vec<_>>(),
        vec![0, 0, 0]
    );
}

// https://github.com/ppy/osu/blob/bb7db0e03949bd6b4b4842c4e5b17614477802b7/osu.Game.Rulesets.Osu/Replays/OsuReplayFrame.cs
#[test]
fn legacy_aliases_are_or_combined_before_edges() {
    let frames = [
        frame(0.0, 0.0, 0.0, 0),
        frame(1.0, 0.0, 0.0, 1),
        frame(2.0, 0.0, 0.0, 4),
        frame(3.0, 0.0, 0.0, 12),
        frame(4.0, 0.0, 0.0, 8),
        frame(5.0, 0.0, 0.0, 0),
        frame(6.0, 0.0, 0.0, 2),
        frame(7.0, 0.0, 0.0, 16),
    ];
    assert_eq!(
        action_edges(&frames).unwrap(),
        vec![
            Action {
                frame_index: 1,
                rising: 1
            },
            Action {
                frame_index: 3,
                rising: 2
            },
            Action {
                frame_index: 6,
                rising: 2
            }
        ]
    );
}

#[test]
fn ambiguity_and_candidate_rejection_are_separate() {
    let objects = [circle(1500., 0., 0.), circle(1700., 0., 0.)];
    let frames = [frame(0., 0., 0., 0), frame(1500., 0., 0., 1)];
    let (search, result) = reconstruct(&frames, &objects, rules()).unwrap();
    assert_eq!(search.counts[0].inside_radius_pairs, 1);
    // At OD0 the second circle is just outside its positive-score window,
    // but it is inside its early-Miss window and is a competing receiver.
    assert_eq!(search.counts[1].in_window_pairs, 0);
    assert_eq!(
        result[0],
        Association::Unresolved(Rejection::CompetingReceptor)
    );

    let simultaneous = [
        frame(0., 0., 0., 0),
        frame(1500., 0., 0., 5),
        frame(1500., 0., 0., 0),
    ];
    let (_, result) = reconstruct(&simultaneous, &objects[..1], rules()).unwrap();
    assert_eq!(result[0], Association::Unresolved(Rejection::SameTimestamp));

    let incomplete = [frame(1490., 0., 0., 0), frame(1500., 0., 0., 1)];
    let (_, result) = reconstruct(&incomplete, &objects[..1], rules()).unwrap();
    assert_eq!(
        result[0],
        Association::Unresolved(Rejection::IncompleteInput)
    );
}

#[test]
fn two_logical_actions_in_one_frame_do_not_supply_a_known_order() {
    let objects = [circle(1500., 0., 0.)];
    let frames = [frame(0., 0., 0., 0), frame(1500., 0., 0., 3)];

    let (search, result) = reconstruct(&frames, &objects, rules()).unwrap();

    assert_eq!(search.candidates[0].len(), 1);
    assert_eq!(result[0], Association::Unresolved(Rejection::SameTimestamp));
}

#[test]
fn slider_tail_stacking_is_negative_and_skips_spinners() {
    let head = point(0., 0.);
    let tail = point(100., 0.);
    let slider = Object {
        kind: Kind::Slider,
        time_ms: 1000.,
        end_ms: 1450.,
        head,
        tail,
    };
    let spinner = Object {
        kind: Kind::Spinner,
        time_ms: 1450.,
        end_ms: 1490.,
        head: tail,
        tail,
    };
    let near_tail = circle(1500., 100., 0.);
    let geometry = stack_geometry(&[slider, spinner, near_tail], rules()).unwrap();
    assert_eq!(geometry[0].stack_height, 0);
    assert_eq!(geometry[1].stack_height, 0);
    assert_eq!(geometry[2].stack_height, -1);
    assert!(geometry[2].center.x > near_tail.head.x);
}

#[test]
fn rounded_meh_window_stays_separate_from_boundary_validation() {
    let objects = [circle(1500., 0., 0.)];
    let settings = NoMod { od: 9.2, ..rules() };
    let boundary = [frame(0., 0., 0., 0), frame(1607., 0., 0., 1)];
    let (search, result) = reconstruct(&boundary, &objects, settings).unwrap();
    assert_eq!(search.meh_window_ms, 107.5);
    assert_eq!(search.candidates[0].len(), 1);
    assert_eq!(
        result[0],
        Association::Unresolved(Rejection::WindowBoundary)
    );
    let outside = [frame(0., 0., 0., 0), frame(1608., 0., 0., 1)];
    let (search, _) = reconstruct(&outside, &objects, settings).unwrap();
    assert!(search.candidates[0].is_empty());
}
