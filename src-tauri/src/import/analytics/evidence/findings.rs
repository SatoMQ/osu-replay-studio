//! Compact findings computed from the same engine events as the playback view.
use super::*;
use crate::gameplay::{Event, Run, Target};
use serde_json::{json, Value};
use std::ops::Range;

fn grade(result: &str) -> &'static str {
    match result {
        "Great" => "300",
        "Ok" => "100",
        "Meh" => "50",
        "Miss" => "miss",
        "LargeTickHit" => "hit",
        "LargeTickMiss" => "miss",
        _ => "unknown",
    }
}

#[derive(Clone, Default, Serialize)]
pub(super) struct Slider {
    head: Option<&'static str>,
    tail: Option<&'static str>,
    ticks: usize,
    ticks_lost: usize,
    repeats: usize,
    repeats_lost: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tracking_ms: Vec<[f64; 2]>,
    tracking_intervals: usize,
}

impl Slider {
    pub(super) fn from_event(event: &Event) -> Self {
        let mut s = Self::default();
        for part in &event.judgements {
            let result = part.result.as_str();
            let lost = matches!(result, "LargeTickMiss" | "SmallTickMiss");
            let tick = lost || matches!(result, "LargeTickHit" | "SmallTickHit");
            match part.kind.as_str() {
                "SliderHeadCircle" => s.head = Some(grade(result)),
                "SliderTailCircle" => {
                    s.tail = match result {
                        "SliderTailHit" | "SmallTickHit" => Some("hit"),
                        "IgnoreMiss" | "LargeTickMiss" | "SmallTickMiss" => Some("miss"),
                        _ => None,
                    }
                }
                "SliderTick" if tick => {
                    s.ticks += 1;
                    s.ticks_lost += usize::from(lost);
                }
                "SliderRepeat" if tick => {
                    s.repeats += 1;
                    s.repeats_lost += usize::from(lost);
                }
                _ => {}
            }
        }
        s
    }
    pub(super) fn parts(&self) -> usize {
        self.ticks + self.repeats + usize::from(self.tail.is_some())
    }
    pub(super) fn losses(&self) -> usize {
        self.ticks_lost + self.repeats_lost + usize::from(self.tail == Some("miss"))
    }
}

pub(super) fn project(
    run: &Run,
    frames: &[Frame],
    rate: f64,
    radius: f64,
    cs: f32,
    plain_lazer: bool,
    budget: &mut usize,
) -> Vec<Outcome> {
    let mut rows: Vec<_> = run
        .objects
        .iter()
        .map(|e| Outcome::from_game(e, rate, radius))
        .collect();
    // A no-mod lazer slider head shares the map's circle window. Require a
    // consistent engine window and a matching absolute head judgement.
    let mut windows = run
        .objects
        .iter()
        .filter_map(|e| e.target.as_ref())
        .filter(|t| t.valid(rate, cs))
        .map(|t| t.window_map_ms);
    let window = windows
        .next()
        .filter(|w| plain_lazer && windows.all(|v| v == *w));
    for event in &run.playback {
        let i = event.object_index;
        let Some(o) = rows.get_mut(i) else { continue };
        if event.result == o.grade {
            o.judged_ms = Some(event.time);
        }
        let Some(slider) = &mut o.slider else {
            continue;
        };
        // Only attach an absolute time when the playback result identifies one
        // component kind unambiguously. A repeated tick is not a repeat point.
        if o.parts.len() < 31 || matches!(event.result.as_str(), "SliderTailHit" | "SmallTickHit" | "IgnoreMiss" | "SmallTickMiss" | "LargeTickMiss") {
            let mut kinds = run.objects[i].judgements.iter()
                .filter(|part| part.result == event.result)
                .map(|part| part.kind.as_str());
            if let Some(kind) = kinds.next().filter(|k| kinds.all(|other| other == *k)) {
                let label = match kind {
                    "SliderHeadCircle" => Some("head"),
                    "SliderTailCircle" => Some("tail"),
                    "SliderTick" => Some("tick"),
                    "SliderRepeat" => Some("repeat"),
                    _ => None,
                };
                let result = match event.result.as_str() {
                    "SliderTailHit" | "SmallTickHit" => "hit",
                    "IgnoreMiss" | "SmallTickMiss" => "miss",
                    other => grade(other),
                };
                if let Some(label) = label.filter(|l| result != "unknown" && (o.parts.len() < 31 || *l == "tail" && o.parts.len() == 31)) {
                    o.parts.push((label, event.time, result));
                }
            }
        }
        for span in &event.loops {
            slider.tracking_intervals += 1;
            if slider.tracking_ms.len() < 4 {
                slider.tracking_ms.push([span.start, span.end]);
            }
        }
        if slider.head != Some("miss") || event.result != "Miss" {
            continue;
        }
        let (Some(x), Some(y), Some(w)) = (event.x, event.y, window) else {
            continue;
        };
        let root = &run.objects[i];
        if !root.judgements.iter().any(|p| {
            p.kind == "SliderHeadCircle"
                && p.result == "Miss"
                && (root.start_time + p.time_offset - event.time).abs() < 0.001
        }) {
            continue;
        }
        let target = Target {
            x,
            y,
            radius,
            window_map_ms: w,
            rate: Some(rate),
        };
        if target.valid(rate, cs) {
            o.observation =
                diagnostics::observe_target(frames, &run.objects, i, rate, cs, budget, &target)
                    .map(Box::new);
        }
    }
    for (i, o) in rows.iter_mut().enumerate() {
        if o.grade == "Miss" && run.objects[i].object_type == "HitCircle" {
            o.observation =
                diagnostics::observe(frames, &run.objects, i, rate, cs, budget).map(Box::new);
        }
    }
    rows
}

impl CoachEvidenceSource {
    // Timing points are not in PlaybackData v7. Read only the timing section
    // of the already matched map, on both fresh imports and cache hits.
    pub(crate) fn with_timing_points(mut self, map: &[u8]) -> Self {
        use rosu_map::section::timing_points::TimingPoints;
        if let Ok(points) = rosu_map::from_bytes::<TimingPoints>(map) {
            self.tempos = points
                .control_points
                .timing_points
                .into_iter()
                .map(|p| (p.time, p.beat_len))
                .collect();
        }
        self.fingerprint = self.projection_hash(map);
        self
    }

    fn beat(&self, p: &PatternEvidence) -> Option<f64> {
        let start = self.tempos.partition_point(|(t, _)| *t <= p.start_ms);
        let (_, beat) = *self.tempos.get(start.checked_sub(1)?)?;
        (beat.is_finite() && beat > 0. && self.tempos.get(start).is_none_or(|(t, _)| *t > p.end_ms))
            .then_some(beat)
    }

    fn aligned_gap(&self, pair: &[Outcome]) -> Option<f64> {
        let (a, b) = (pair[0].judged_ms?, pair[1].judged_ms?);
        if a >= b || pair.iter().any(|o| o.offset_ms.is_none()) {
            return None;
        }
        // Require exactly one rise at each endpoint and no extra rises between.
        let mut hits = [0, 0];
        for times in &self.press_times {
            let lo = times.partition_point(|&t| t < a);
            let hi = times.partition_point(|&t| t <= b);
            if hi - lo > 2 {
                return None;
            }
            for &t in &times[lo..hi] {
                if t == a {
                    hits[0] += 1;
                } else if t == b {
                    hits[1] += 1;
                } else {
                    return None;
                }
            }
        }
        (hits == [1, 1]).then_some((b - a) / self.provenance.clock_rate)
    }

    fn comparison(
        &self,
        game: &GameEvidence,
        p: &PatternEvidence,
        beat: f64,
        scope: Range<usize>,
    ) -> Option<Value> {
        let rows = &game.events;
        let n = p.last - p.first + 1;
        if game.mismatch || n < 2 || rows[p.first..=p.last].iter().all(|o| o.grade == "Great") {
            return None;
        }
        let spacing = |i: usize| -> Option<f64> {
            let (x, y) = rows[i].center?;
            let (nx, ny) = rows[i + 1].center?;
            Some((nx - x).hypot(ny - y))
        };
        let approach = |i: usize| i.checked_sub(1).and_then(|j| self.object_kinds.get(j));
        let (other, _) = self
            .patterns
            .iter()
            .filter_map(|q| {
                if q.kind != p.kind
                    || q.last - q.first + 1 != n
                    || q.first < p.last + 1 && p.first <= q.last
                    || !scope.contains(&q.first)
                    || !scope.contains(&q.last)
                    || self.beat(q)? != beat
                    || approach(p.first) != approach(q.first)
                    || !rows[q.first..=q.last]
                        .iter()
                        .all(|o| o.grade == "Great" && o.offset_ms.is_some())
                {
                    return None;
                }
                let mut diff = 0.;
                for j in 0..n - 1 {
                    let (a, b) = (p.first + j, q.first + j);
                    let gap = |i: usize| self.object_times[i + 1] - self.object_times[i];
                    if (gap(a) - gap(b)).abs() > 1.01 {
                        return None;
                    }
                    diff += (spacing(a)? - spacing(b)?).abs();
                }
                Some((q, diff))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        Some(
            json!({"indices":[other.first,other.last],"start_ms":other.start_ms,"end_ms":other.end_ms,"count_300":n,
            "offset_ms":rows[other.first..=other.last].iter().map(|o|o.offset_ms).collect::<Vec<_>>() }),
        )
    }

    // Modern lazer base accuracy, never extrapolated to Classic or a
    // reconstruction whose earned/possible ratio cannot be reconciled.
    pub(super) fn accuracy_finding(
        &self,
        sections: impl Iterator<Item = Range<usize>>,
    ) -> Option<Value> {
        let game = self.game.as_ref()?;
        if game.mismatch
            || self.provenance.client != "lazer"
            || self.provenance.mods != 0
            || game.events.is_empty()
        {
            return None;
        }
        let mut possible = 0usize;
        let mut losses = BTreeMap::from([
            ("100", 0),
            ("50", 0),
            ("miss", 0),
            ("tick", 0),
            ("repeat", 0),
            ("tail", 0),
        ]);
        let mut timing = BTreeMap::new();
        let mut by_index = Vec::with_capacity(game.events.len());
        for o in &game.events {
            possible += 300;
            let g = grade(&o.grade);
            let mut lost = match g {
                "300" => 0,
                "100" => 200,
                "50" => 250,
                "miss" => 300,
                _ => return None,
            };
            if lost != 0 {
                *losses.get_mut(g)? += lost;
            }
            if matches!(g, "100" | "50") {
                if let Some(dt) = o.offset_ms {
                    let counts = timing
                        .entry(g)
                        .or_insert(BTreeMap::from([("early", 0usize), ("late", 0)]));
                    if dt != 0. {
                        *counts.get_mut(if dt < 0. { "early" } else { "late" })? += 1;
                    }
                }
            }
            if let Some(s) = &o.slider {
                if s.head != Some(g) || s.tail.is_none() {
                    return None;
                }
                possible += 150 + 30 * (s.ticks + s.repeats);
                for (key, value) in [
                    ("tick", 30 * s.ticks_lost),
                    ("repeat", 30 * s.repeats_lost),
                    ("tail", 150 * usize::from(s.tail == Some("miss"))),
                ] {
                    *losses.get_mut(key)? += value;
                    lost += value;
                }
            }
            by_index.push(lost);
        }
        let earned = possible.checked_sub(by_index.iter().sum())?;
        if !game.accuracy.is_finite()
            || (earned as f64 / possible as f64 - game.accuracy).abs() > 1e-9
        {
            return None;
        }
        let main = losses
            .iter()
            .max_by_key(|(_, n)| *n)
            .and_then(|(&key, &n)| {
                (n > 0 && losses.values().filter(|&&v| v == n).count() == 1).then_some(key)
            });
        let mut families = BTreeMap::new();
        for p in self.patterns.iter().filter(|p| p.kind != "unknown") {
            let (next, lost) = families.entry(p.kind).or_insert((0, 0usize));
            if *next <= p.last {
                *lost += by_index[p.first.max(*next)..=p.last].iter().sum::<usize>();
            }
            *next = (*next).max(p.last + 1);
        }
        let pattern_loss: BTreeMap<_, _> = families.into_iter().map(|(k, (_, n))| (k, n)).collect();
        let (r, lost) = sections
            .map(|r| {
                let v = by_index[r.clone()].iter().sum::<usize>();
                (r, v)
            })
            .max_by_key(|(_, n)| *n)?;
        let late = game.events[r.clone()]
            .iter()
            .filter(|o| o.grade == "Ok" && o.offset_ms.is_some_and(|t| t > 0.))
            .count();
        Some(
            json!({"basis":"lazer_accuracy_points","main_loss":main,"total_lost":possible-earned,"possible":possible,"earned":earned,"loss":losses,"timing":timing,"pattern_loss":pattern_loss,
            "worst_section":{"indices":[r.start,r.end-1],"start_ms":self.object_times[r.start],"end_ms":self.object_times[r.end-1],"lost":lost,"late_100":late}}),
        )
    }

    pub(super) fn focused_finding(
        &self,
        game: &GameEvidence,
        scope: CoachScope,
        range: Range<usize>,
        family: Option<&str>,
    ) -> Option<Value> {
        let rows = &game.events;
        let index = match scope {
            CoachScope::Moment { time_ms } => {
                let mut matches = range.clone().filter(|&i| {
                    rows[i]
                        .judged_ms
                        .is_some_and(|t| (time_ms - t).abs() <= 0.5)
                });
                let exact = matches.next();
                if matches.next().is_some() {
                    return Some(json!({"ambiguous":true}));
                }
                if family.is_none() && exact.is_some_and(|i| rows[i].grade == "Miss") {
                    exact?
                } else {
                    let mut patterns = self.patterns.iter().filter(|p| {
                        p.kind != "unknown"
                            && family.is_none_or(|k| k == p.kind)
                            && p.start_ms <= time_ms
                            && time_ms <= p.end_ms
                            && range.contains(&p.first)
                            && range.contains(&p.last)
                    });
                    if let Some(p) = patterns.next() {
                        if patterns.next().is_some() {
                            return Some(json!({"ambiguous":true}));
                        }
                        return Some(self.pattern_finding(game, p, range));
                    }
                    exact.or_else(|| {
                        range
                            .clone()
                            .find(|&i| (self.object_times[i] - time_ms).abs() <= 0.5)
                    })?
                }
            }
            CoachScope::PatternMap { first_index, last_index } | CoachScope::Pattern {
                first_index,
                last_index,
            } => {
                return self
                    .patterns
                    .iter()
                    .find(|p| p.first == first_index && p.last == last_index)
                    .map(|p| self.pattern_finding(game, p, range))
            }
            CoachScope::Object { object_index } => object_index,
            _ => return None,
        };
        let o = &rows[index];
        let neighbors: Vec<_> = [index.checked_sub(1), index.checked_add(1)]
            .into_iter()
            .flatten()
            .filter(|i| range.contains(i))
            .map(|i| json!([i, grade(&rows[i].grade), rows[i].offset_ms]))
            .collect();
        let mut f = json!({"index":index,"kind":self.object_kinds[index],"grade":grade(&o.grade),"start_ms":self.object_times[index],"judged_ms":o.judged_ms,"offset_ms":o.offset_ms,"neighbors":neighbors});
        if let Some(s) = &o.slider {
            if !o.parts.is_empty() {
                f["component_count"] = json!(s.parts() + usize::from(s.head.is_some()));
                f["parts"] = json!(o.parts);
            }
            f["slider"] = json!(s);
            if s.head == Some("miss") && s.tail == Some("hit") {
                f["finding"] = json!("head_missed_tail_hit");
            }
        }
        if let Some(obs) = &o.observation {
            f["samples"] = json!(obs.metrics().collect::<BTreeMap<_, _>>());
            f["hypotheses"] = json!(obs.hypotheses(game.mismatch));
        }
        Some(f)
    }

    fn pattern_finding(
        &self,
        game: &GameEvidence,
        p: &PatternEvidence,
        scope: Range<usize>,
    ) -> Value {
        let rows = &game.events[p.first..=p.last];
        let mut f = json!({"pattern":p.kind,"indices":[p.first,p.last],"start_ms":p.start_ms,"end_ms":p.end_ms});
        let rate = self.provenance.clock_rate;
        f["late_100"] = json!(rows
            .iter()
            .filter(|o| o.grade == "Ok" && o.offset_ms.is_some_and(|v| v > 0.))
            .count());
        f["early_100"] = json!(rows
            .iter()
            .filter(|o| o.grade == "Ok" && o.offset_ms.is_some_and(|v| v < 0.))
            .count());
        f["exit_300_run"] = json!(rows.iter().rev().take_while(|o| o.grade == "Great").count());
        f["entry_ms"] = json!(rows[0].offset_ms);
        f["exit_ms"] = json!(rows.last().and_then(|o| o.offset_ms));
        if let Some(beat) = self.beat(p) {
            f["bpm"] = json!((60000. * rate / beat * 100.).round() / 100.);
            if rows.len() <= 16 {
                let targets: Vec<_> = self.object_times[p.first..=p.last]
                    .windows(2)
                    .map(|pair| (pair[1] - pair[0]) / rate)
                    .collect();
                let inputs: Vec<_> = rows.windows(2).map(|pair| self.aligned_gap(pair)).collect();
                let drift: Vec<_> = rows
                    .windows(2)
                    .zip(inputs.iter().zip(&targets))
                    .map(|(pair, (input, target))| {
                        let change = pair[1].offset_ms? - pair[0].offset_ms?;
                        (*target > 0. && (change - ((*input)? - target)).abs() < 0.001)
                            .then_some(change)
                    })
                    .collect();
                if !game.mismatch
                    && !self.provenance.interpolated
                    && matches!(p.kind, "burst" | "stream")
                    && rows.len() >= 3
                    && drift.iter().all(Option::is_some)
                {
                    let entry = rows[0].offset_ms.unwrap_or_default();
                    let exit = rows.last().and_then(|o| o.offset_ms).unwrap_or_default();
                    if entry >= 0. && drift.iter().flatten().all(|&d| d > 0.) {
                        f["progression"] = json!("increasing_lateness");
                    } else if entry > 0.
                        && rows[0].grade == "Ok"
                        && rows.last().is_some_and(|o| o.grade == "Great")
                        && exit.abs() < entry
                    {
                        f["progression"] = json!("late_entry_recovered");
                    }
                }
                f["drift_ms"] = json!(drift);
                f["target_gaps_ms"] = json!(targets);
                f["input_gaps_ms"] = json!(inputs);
                if let Some(comparison) = self.comparison(game, p, beat, scope) {
                    f["comparison"] = comparison;
                }
            }
        }
        if rows.len() <= 16 {
            let late = |o: &Outcome| o.grade == "Ok" && o.offset_ms.is_some_and(|v| v > 0.);
            if let Some((start, len)) = rows
                .iter()
                .enumerate()
                .filter(|(_, o)| late(o))
                .map(|(i, _)| (i, rows[i..].iter().take_while(|o| late(o)).count()))
                .max_by_key(|&(_, len)| len)
                .filter(|&(_, len)| len >= 2)
            {
                f["late_100_run"] = json!([start + 1, start + len]);
            }
            f["grades"] = json!(rows.iter().map(|o| grade(&o.grade)).collect::<Vec<_>>());
            f["offset_ms"] = json!(rows.iter().map(|o| o.offset_ms).collect::<Vec<_>>());
        } else {
            f["sequence_omitted"] = json!(true);
        }
        f
    }
}
