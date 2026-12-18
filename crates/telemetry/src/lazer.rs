//! Partial reconstruction for modern osu!standard lazer no-mod exports.
//! Rules and stacking adapted from ppy/osu (MIT, docs/licenses/ppy-osu-MIT.txt),
//! revision bb7db0e03949bd6b4b4842c4e5b17614477802b7. See docs/PROGRESS.md.
//! No judgement or hardware input identity is inferred.
use crate::{Frame, Point};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Circle,
    Slider,
    Spinner,
}

#[derive(Clone, Copy, Debug)]
pub struct Object {
    pub kind: Kind,
    pub time_ms: f64,
    pub end_ms: f64,
    pub head: Point,
    pub tail: Point,
}

#[derive(Clone, Copy, Debug)]
pub struct NoMod {
    pub map_format: i32,
    pub cs: f32,
    pub ar: f32,
    pub od: f32,
    pub stack_leniency: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidSettings,
    InvalidObjects,
    InvalidFrames,
    WorkLimit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub center: Point,
    pub stack_height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Action {
    pub frame_index: usize,
    /// Bit 0/1 = reconstructed left/right action, not physical M/K identity.
    pub rising: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub frame_index: usize,
    pub offset_ms: f64,
    pub distance: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    UnsupportedObject,
    IncompleteInput,
    NoActionInWindow,
    OutsideRadius,
    MultipleActions,
    SameTimestamp,
    WindowBoundary,
    CompetingReceptor,
    PriorEarlyAttempt,
    PreviousHeadNotStarted,
    PossibleEarlierForceMiss,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Association {
    Reconstructed(Candidate),
    Unresolved(Rejection),
}

#[derive(Debug, Default)]
pub struct SearchCounts {
    pub in_window_pairs: usize,
    pub outside_radius_pairs: usize,
    pub inside_radius_pairs: usize,
}

/// Candidate search uses the successful head window. Validation separately
/// searches for events that *could* affect the receiver or notelock state.
#[derive(Debug)]
pub struct Search {
    pub actions: Vec<Action>,
    pub geometry: Vec<Geometry>,
    pub counts: Vec<SearchCounts>,
    pub candidates: Vec<Vec<Candidate>>,
    pub radius: f64,
    pub meh_window_ms: f64,
    pub preempt_ms: f64,
    // By action, object indices of spatial receivers in their conservative alive interval.
    receivers: Vec<Vec<usize>>,
}

// Bound dense degenerate inputs rather than allocating unbounded pair graphs.
const MAX_CHECKS: usize = 4_000_000;
const EARLY_MISS_MS: f64 = 400.0;
const EXPORT_RESOLUTION_MS: f64 = 1.0;

fn between(x: f32, lo: f32, hi: f32) -> bool {
    x.is_finite() && (lo..=hi).contains(&x)
}

fn settings(r: NoMod) -> Result<(f32, f32, f64), Error> {
    if r.map_format < 6
        || ![r.cs, r.ar, r.od].into_iter().all(|v| between(v, 0., 10.))
        || !between(r.stack_leniency, 0., 1.)
    {
        return Err(Error::InvalidSettings);
    }
    let ar = f64::from(r.ar);
    let preempt = if ar <= 5. {
        1800. - ar * 120.
    } else {
        1200. - (ar - 5.) * 150.
    };
    let scale =
        ((1.0 - f64::from(0.7_f32) * ((f64::from(r.cs) - 5.) / 5.)) as f32) * 0.5 * 1.00041_f32;
    let meh = (200. - 10. * f64::from(r.od)).floor() - 0.5;
    Ok((preempt.trunc() as f32, scale, meh))
}

fn dist(a: Point, b: Point) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn finite_point(p: Point) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

pub fn stack_geometry(objects: &[Object], rules: NoMod) -> Result<Vec<Geometry>, Error> {
    let (preempt, scale, _) = settings(rules)?;
    for (i, o) in objects.iter().enumerate() {
        if !o.time_ms.is_finite()
            || !o.end_ms.is_finite()
            || o.end_ms < o.time_ms
            || !finite_point(o.head)
            || !finite_point(o.tail)
            || i > 0 && o.time_ms < objects[i - 1].time_ms
        {
            return Err(Error::InvalidObjects);
        }
    }

    // Adaptation of the full-map (not editor partial-update) reverse stack pass.
    let max_gap = f64::from(preempt * rules.stack_leniency);
    let mut height = vec![0_i32; objects.len()];
    let mut budget = MAX_CHECKS;
    for i in (1..objects.len()).rev() {
        let kind = objects[i].kind;
        if height[i] != 0 || kind == Kind::Spinner {
            continue;
        }
        let mut base = i;
        for previous in (0..i).rev() {
            budget = budget.checked_sub(1).ok_or(Error::WorkLimit)?;
            let p = objects[previous];
            let b = objects[base];
            if p.kind == Kind::Spinner {
                continue;
            }
            if kind == Kind::Circle {
                if b.time_ms.trunc() - p.end_ms.trunc() > max_gap {
                    break;
                }
                if p.kind == Kind::Slider && dist(p.tail, b.head) < 3. {
                    let correction = height[base] - height[previous] + 1;
                    for j in previous + 1..=i {
                        budget = budget.checked_sub(1).ok_or(Error::WorkLimit)?;
                        if objects[j].kind != Kind::Spinner && dist(p.tail, objects[j].head) < 3. {
                            height[j] -= correction;
                        }
                    }
                    break;
                }
                if dist(p.head, b.head) >= 3. {
                    continue;
                }
            } else {
                if b.time_ms - p.time_ms > max_gap {
                    break;
                }
                if dist(p.tail, b.head) >= 3. {
                    continue;
                }
            }
            height[previous] = height[base] + 1;
            base = previous;
        }
    }
    Ok(objects
        .iter()
        .zip(height)
        .map(|(o, stack_height)| {
            let offset = stack_height as f32 * scale * -6.4;
            Geometry {
                center: Point {
                    x: f64::from(o.head.x as f32 + offset),
                    y: f64::from(o.head.y as f32 + offset),
                },
                stack_height,
            }
        })
        .collect())
}

/// lazer decodes legacy button pairs to actions using OR before finding edges.
/// Keep the original frame masks intact; frame zero establishes state only.
pub fn action_edges(frames: &[Frame]) -> Result<Vec<Action>, Error> {
    let mut actions = Vec::new();
    let mut held = 0;
    for (i, f) in frames.iter().enumerate() {
        if !f.time_ms.is_finite()
            || !f.x.is_finite()
            || !f.y.is_finite()
            || i > 0 && f.time_ms < frames[i - 1].time_ms
            || f.keys & !31 != 0
        {
            return Err(Error::InvalidFrames);
        }
        let now = u8::from(f.keys & 5 != 0) | (u8::from(f.keys & 10 != 0) << 1);
        let rising = now & !held;
        if i > 0 && rising != 0 {
            actions.push(Action {
                frame_index: i,
                rising,
            });
        }
        held = now;
    }
    Ok(actions)
}

pub fn find_candidates(
    frames: &[Frame],
    objects: &[Object],
    rules: NoMod,
) -> Result<Search, Error> {
    let (preempt, scale, meh) = settings(rules)?;
    let geometry = stack_geometry(objects, rules)?;
    let actions = action_edges(frames)?;
    let mut search = Search {
        receivers: vec![Vec::new(); actions.len()],
        actions,
        geometry,
        counts: (0..objects.len())
            .map(|_| SearchCounts::default())
            .collect(),
        candidates: vec![Vec::new(); objects.len()],
        radius: f64::from(64. * scale),
        meh_window_ms: meh,
        preempt_ms: f64::from(preempt),
    };
    let mut budget = MAX_CHECKS;
    for (i, o) in objects.iter().enumerate() {
        if o.kind == Kind::Spinner {
            continue;
        }
        let first = o.time_ms - search.preempt_ms.max(EARLY_MISS_MS) - EXPORT_RESOLUTION_MS;
        let last = o.time_ms + meh + EXPORT_RESOLUTION_MS;
        let start = search
            .actions
            .partition_point(|a| frames[a.frame_index].time_ms < first);
        for (j, action) in search.actions.iter().enumerate().skip(start) {
            let frame = frames[action.frame_index];
            if frame.time_ms > last {
                break;
            }
            budget = budget.checked_sub(1).ok_or(Error::WorkLimit)?;
            let offset = frame.time_ms - o.time_ms;
            let distance = dist(
                Point {
                    x: frame.x,
                    y: frame.y,
                },
                search.geometry[i].center,
            );
            let inside = distance <= search.radius;
            if inside {
                search.receivers[j].push(i);
            }
            if offset.abs() <= meh {
                let counts = &mut search.counts[i];
                counts.in_window_pairs += 1;
                if inside {
                    counts.inside_radius_pairs += 1;
                    search.candidates[i].push(Candidate {
                        frame_index: action.frame_index,
                        offset_ms: offset,
                        distance,
                    });
                } else {
                    counts.outside_radius_pairs += 1;
                }
            }
        }
    }
    Ok(search)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeadState {
    Open,
    PossiblyRetired,
    Retired,
}

struct Head {
    state: HeadState,
    group: usize,
    rejection: Option<Rejection>,
    association: Option<Candidate>,
}

struct StartGroup {
    time_ms: f64,
    count: usize,
    possibly_retired: usize,
    retired: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Notelock {
    Open,
    Uncertain,
    Blocked,
}

#[derive(Default)]
struct Retirement {
    // A result on a head can retire all heads with strictly earlier start
    // times, not its same-start peers. Prefixes avoid scanning those heads.
    certain_before: usize,
    possible_before: usize,
}

impl Retirement {
    fn notelock(&self, groups: &[StartGroup], group: usize, time: f64) -> Notelock {
        let Some(previous) = group.checked_sub(1) else {
            return Notelock::Open;
        };
        let prior = &groups[previous];
        if time >= prior.time_ms || previous < self.certain_before || prior.retired == prior.count {
            Notelock::Open
        } else if prior.time_ms - time <= EXPORT_RESOLUTION_MS
            || previous < self.possible_before
            || prior.possibly_retired > 0
        {
            Notelock::Uncertain
        } else {
            Notelock::Blocked
        }
    }

    fn observe(&mut self, head: &mut Head, group: &mut StartGroup, certain: bool) {
        self.possible_before = self.possible_before.max(head.group);
        if head.state == HeadState::Open {
            group.possibly_retired += 1;
        }
        if certain {
            head.state = HeadState::Retired;
            group.retired += 1;
            self.certain_before = self.certain_before.max(head.group);
        } else {
            head.state = HeadState::PossiblyRetired;
        }
    }
}

/// Reconstruct a subset of associations for the same frames and objects used
/// in discovery. Process input in replay order and only retire receivers when
/// there is evidence that the head cannot take a later press. Neither a
/// retirement nor an unassigned action is an exported game judgement.
pub fn reconstruct(
    frames: &[Frame],
    objects: &[Object],
    rules: NoMod,
) -> Result<(Search, Vec<Association>), Error> {
    use Rejection::*;
    let search = find_candidates(frames, objects, rules)?;
    let mut groups: Vec<StartGroup> = Vec::new();
    let mut heads: Vec<Option<Head>> = objects
        .iter()
        .map(|object| {
            if object.kind == Kind::Spinner {
                return None;
            }
            if groups.last().is_none_or(|g| g.time_ms != object.time_ms) {
                groups.push(StartGroup {
                    time_ms: object.time_ms,
                    count: 0,
                    possibly_retired: 0,
                    retired: 0,
                });
            }
            let group = groups.len() - 1;
            groups[group].count += 1;
            let incomplete = frames
                .first()
                .is_none_or(|f| f.time_ms > object.time_ms - search.preempt_ms.max(EARLY_MISS_MS));
            if incomplete {
                groups[group].possibly_retired += 1;
            }
            Some(Head {
                state: if incomplete {
                    HeadState::PossiblyRetired
                } else {
                    HeadState::Open
                },
                group,
                rejection: incomplete.then_some(IncompleteInput),
                association: None,
            })
        })
        .collect();
    let mut retirement = Retirement::default();
    let mut possible = Vec::new();
    for (action, receivers) in search.actions.iter().zip(&search.receivers) {
        let frame = action.frame_index;
        let sample = frames[frame];
        let time = sample.time_ms;
        let ambiguous_action = action.rising.count_ones() != 1
            || frames[frame - 1].time_ms == time
            || frames.get(frame + 1).is_some_and(|f| f.time_ms == time);
        let live_count = receivers
            .iter()
            .filter(|&&i| {
                let head = heads[i].as_ref().unwrap();
                head.state != HeadState::Retired && head.group >= retirement.certain_before
            })
            .count();

        // Assess all competing receivers against the same pre-action state.
        // A hovered receptor can consume dispatch even when notelock only
        // lets it shake, so blocked heads cannot be discarded as competitors.
        possible.clear();
        for &i in receivers {
            let head = heads[i].as_mut().unwrap();
            let offset = time - objects[i].time_ms;
            let success = offset.abs() <= search.meh_window_ms;
            if head.state == HeadState::Retired {
                continue;
            }
            if head.group < retirement.certain_before {
                if success {
                    head.rejection.get_or_insert(PossibleEarlierForceMiss);
                }
                continue;
            }

            let lock = retirement.notelock(&groups, head.group, time);
            let possible_force = head.group < retirement.possible_before;
            let could_retire =
                lock != Notelock::Blocked && offset >= -EARLY_MISS_MS - EXPORT_RESOLUTION_MS;
            let stable_success = search.meh_window_ms - offset.abs() >= EXPORT_RESOLUTION_MS;
            // An unambiguously early input can close the receiver without
            // yielding a successful association. At a window edge only
            // possible closure is safe.
            let stable_early = offset >= -EARLY_MISS_MS + EXPORT_RESOLUTION_MS
                && offset <= -search.meh_window_ms - EXPORT_RESOLUTION_MS;
            let certain = live_count == 1
                && !ambiguous_action
                && lock == Notelock::Open
                && !possible_force
                && head.state == HeadState::Open
                && (stable_success || stable_early);
            if certain {
                if stable_success {
                    head.association = Some(Candidate {
                        frame_index: frame,
                        offset_ms: offset,
                        distance: dist(
                            Point {
                                x: sample.x,
                                y: sample.y,
                            },
                            search.geometry[i].center,
                        ),
                    });
                } else {
                    head.rejection.get_or_insert(PriorEarlyAttempt);
                }
                retirement.observe(head, &mut groups[head.group], true);
                continue;
            }

            if success {
                let rejection = if ambiguous_action {
                    SameTimestamp
                } else if !stable_success {
                    WindowBoundary
                } else if live_count > 1 {
                    CompetingReceptor
                } else if possible_force {
                    PossibleEarlierForceMiss
                } else if lock != Notelock::Open {
                    PreviousHeadNotStarted
                } else {
                    MultipleActions
                };
                head.rejection.get_or_insert(rejection);
            } else if could_retire && offset < -search.meh_window_ms {
                head.rejection.get_or_insert(PriorEarlyAttempt);
            }
            if could_retire {
                possible.push(i);
            }
        }
        for &i in &possible {
            let head = heads[i].as_mut().unwrap();
            retirement.observe(head, &mut groups[head.group], false);
        }
    }

    let associations = heads
        .into_iter()
        .enumerate()
        .map(|(i, head)| match head {
            None => Association::Unresolved(UnsupportedObject),
            Some(h) if h.association.is_some() => {
                Association::Reconstructed(h.association.unwrap())
            }
            Some(h) => Association::Unresolved(
                if h.rejection == Some(IncompleteInput) || !search.candidates[i].is_empty() {
                    h.rejection.unwrap_or(MultipleActions)
                } else if search.counts[i].in_window_pairs == 0 {
                    NoActionInWindow
                } else {
                    OutsideRadius
                },
            ),
        })
        .collect();
    Ok((search, associations))
}
