//! Chat ranks examples only after measuring the entire selected population.
use super::*;
use std::ops::Range;

const SECTION_MS: f64 = 10_000.0;

#[derive(Default)]
struct Summary {
    objects: usize,
    grades: [usize; 4],
    first_miss: Option<f64>,
    last_miss: Option<f64>,
    aim_count: usize,
    distance_sum: f64,
    offsets: Vec<f64>,
    parts: usize,
    part_misses: usize,
    examined: usize,
    outside: usize,
    no_rise: usize,
    ambiguous: usize,
}

impl Summary {
    fn add(&mut self, time: f64, event: &Outcome) {
        self.objects += 1;
        match event.grade.as_str() {
            "Great" => self.grades[0] += 1,
            "Ok" => self.grades[1] += 1,
            "Meh" => self.grades[2] += 1,
            "Miss" => {
                self.grades[3] += 1;
                self.first_miss.get_or_insert(time);
                self.last_miss = Some(time);
            }
            _ => {}
        }
        self.offsets.extend(event.offset_ms);
        if let Some(distance) = event.distance_radii {
            self.aim_count += 1;
            self.distance_sum += distance;
        }
        self.parts += event.slider_parts;
        self.part_misses += event.slider_part_misses;
        if let Some(o)=&event.observation {
            self.examined+=1;
            if o.ambiguous() { self.ambiguous+=1; }
            else {
                self.outside+=usize::from(o.closest_radii>1.);
                self.no_rise+=usize::from(o.rises==0 && !o.held_at_open);
            }
        }
    }

    fn distance(&self) -> Option<f64> {
        (self.aim_count > 0).then(|| self.distance_sum / self.aim_count as f64)
    }

    fn metrics(&self) -> BTreeMap<&'static str, Option<f64>> {
        let timing = timing_stats(&self.offsets);
        let measured = self.grades.iter().sum();
        let mut metrics = BTreeMap::from([
            ("object_count", count(self.objects)),
            ("judged_roots", count(measured)),
            ("count", count(self.offsets.len())),
            ("mean_ms", timing.map(|s| s.mean_ms)),
            ("ur_ms", timing.and_then(|s| s.ur_ms)),
            ("aim_count", count(self.aim_count)),
            ("mean_distance_radii", self.distance()),
        ]);
        if measured > 0 {
            metrics.extend(["great", "ok", "meh", "miss"].into_iter().zip(self.grades.map(count)));
            if self.first_miss.is_some() {
                metrics.insert("examined_misses", count(self.examined));
                metrics.insert("unexamined_misses",count(self.grades[3]-self.examined));
                if self.examined>0 {
                    metrics.insert("ambiguous_misses",count(self.ambiguous));
                    metrics.insert("sampled_outside_only",count(self.outside));
                    metrics.insert("no_rise_unheld",count(self.no_rise));
                }
                metrics.insert("first_miss_ms", self.first_miss);
                metrics.insert("last_miss_ms", self.last_miss);
            }
            if self.parts > 0 {
                metrics.insert("slider_parts", count(self.parts));
                metrics.insert("slider_part_misses", count(self.part_misses));
            }
        }
        metrics
    }
}

struct Focus {
    pattern: Option<&'static str>,
    timing: bool,
    aim: bool,
    sliders: bool,
    input: bool,
}

impl Focus {
    fn new(question: &str) -> Self {
        let q = question.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| q.contains(w));
        let pattern = [
            ("stream", ["stream", "стрим"]),
            ("jump", ["jump", "джамп"]),
            ("burst", ["burst", "бурст"]),
            ("triple", ["triple", "трипл"]),
            ("double", ["double", "дабл"]),
        ].into_iter().find(|(_, words)| has(words)).map(|(name, _)| name);
        Self {
            pattern,
            timing: has(&["тайм", "разброс", "рано", "раньше", "позд", "timing", "offset", "early", "late", "unstable rate"]),
            aim: has(&["аим", "эйм", "навед", "курсор", "позици", "aim", "cursor", "spatial"]),
            sliders: has(&["слайд", "slider"]),
            input: has(&["тап", "клавиш", "паль", "finger", "tap", "input"]),
        }
    }

    // Relevance is a sorting key, never a confidence or skill estimate.
    fn relevance(&self, summary: &Summary) -> f64 {
        if self.timing {
            if let Some(s) = timing_stats(&summary.offsets) {
                return s.ur_ms.unwrap_or_default() / 10.0 + s.mean_ms.abs();
            }
        } else if self.aim {
            return summary.distance().unwrap_or_default();
        } else if self.sliders {
            return summary.part_misses as f64;
        }
        let [_, ok, meh, miss] = summary.grades;
        (miss + summary.part_misses) as f64 + (ok + meh) as f64 / summary.objects.max(1) as f64
    }
}

impl CoachEvidenceSource {
    pub(super) fn coaching_summary(
        &self,
        mut context: CoachContext,
        range: Range<usize>,
        question: &str,
        limit: usize,
    ) -> Result<CoachContext, String> {
        context.contract_version = 3;
        let focus = Focus::new(question);
        let accuracy = ["accuracy","точност","аккур","акк "].iter().any(|word|question.to_lowercase().contains(word));
        if let Some(game) = &self.game {
            context.contract_version=4;
            context.findings=serde_json::json!({"grades":{"great":300,"ok":100,"meh":50,"miss":0}});
            if let Some(selected)=self.focused_finding(game,context.scope,range.clone(),focus.pattern) {
                context.findings["focus"]=selected;
            }
        }
        let span = (context.start_ms, context.end_ms);
        let official = self.game.is_some();
        let fallback;
        let events = if let Some(game) = &self.game {
            context.status = if game.mismatch { "gameplay_mismatch" } else { "gameplay" };
            context.limitations.clear();
            if game.mismatch {
                context.limitations.push("recorded_mismatch");
                context.limitations.extend(&game.discrepancies);
            }
            &game.events[range.clone()]
        } else {
            // A missing association has no grade, including when a tap is absent.
            let mut rows = vec![Outcome::default(); range.len()];
            for circle in &self.circles {
                if range.contains(&circle.index) {
                    if let Some(tap) = circle.tap {
                        let event = &mut rows[circle.index - range.start];
                        event.offset_ms = Some(tap.offset_ms);
                        event.distance_radii = Some(tap.distance_radii);
                    }
                }
            }
            fallback = rows;
            &fallback[..]
        };
        let add = |summary: &mut Summary, i: usize| {
            summary.add(self.object_times[i], &events[i - range.start]);
        };
        let mut all = Summary::default();
        let mut sections = Vec::new();
        let mut first = range.start;
        // Anchor to the scope. Iterate occupied bins only, even after long breaks.
        while first < range.end {
            let bin = |i: usize| ((self.object_times[i] - span.0) / SECTION_MS).floor();
            let mut end = first;
            let mut summary = Summary::default();
            while end < range.end && bin(end) == bin(first) {
                add(&mut summary, end);
                add(&mut all, end);
                end += 1;
            }
            sections.push((first..end, summary));
            first = end;
        }

        context.limitations.push("timestamps_map_ms_offsets_real_ms");
        if accuracy && matches!(context.scope,CoachScope::Map {}) {
            if let Some(loss)=self.accuracy_finding(sections.iter().map(|(r,_)|r.clone())) {
                context.findings["accuracy"]=loss;
            }
        }
        let successful = count(all.grades[..3].iter().sum());
        let eligible = count(events.iter().zip(&self.object_kinds[range.clone()]).filter(|(e,k)| {
            **k != "spinner" && matches!(e.grade.as_str(), "Great" | "Ok" | "Meh")
        }).count());
        let mut optional = Vec::new();
        let mut globals = Vec::new();
        for mut entry in context.entries.drain(..) {
            match entry.id.as_str() {
                "gameplay" => {
                    entry.metrics.extend(all.metrics());
                    entry.metrics.retain(|key,_| !matches!(*key,"count"|"mean_ms"|"ur_ms"|"aim_count"|"mean_distance_radii"));
                    entry.metrics.insert("section_count", count(sections.len()));
                }
                "timing" if official => {
                    entry.kind = "successful_ur_events";
                    entry.metrics.insert("successful_roots", successful);
                    entry.metrics.insert("eligible_hits", eligible);
                    entry.metrics.insert("early_count", count(all.offsets.iter().filter(|&&t| t < 0.).count()));
                    entry.metrics.insert("late_count", count(all.offsets.iter().filter(|&&t| t > 0.).count()));
                }
                "position" if official => {
                    entry.kind = "successful_hit_positions";
                    entry.metrics = BTreeMap::from([
                        ("successful_roots", successful),
                        ("eligible_hits", eligible),
                        ("count", count(all.aim_count)), ("mean_distance_radii", all.distance())
                    ]);
                }
                "coverage" => {
                    entry.id = "circle-association".into();
                    entry.metric = "circle_tap_association";
                    entry.kind = "heuristic";
                    entry.metrics.remove("reconstruction_fraction");
                    entry.metrics.remove("object_count");
                    let accepted = entry.metrics.remove("reconstructed_count").flatten();
                    entry.metrics.insert("associated_circles", accepted);
                }
                "timing" | "position" => {
                    entry.kind = "associated_taps";
                    entry.metrics.remove("reconstruction_fraction");
                }
                _ => {
                    optional.push((if focus.input { 1 } else { 6 }, entry));
                    continue;
                }
            }
            globals.push(entry);
        }
        context.entries = globals;
        // Keep navigation for the actual finding even when ranked examples are omitted.
        let selected = &context.findings["focus"];
        let section = &context.findings["accuracy"]["worst_section"];
        let (item, metric, kind) = if section.is_object() {
            (section, "section", "reconstructed")
        } else if selected["pattern"].is_string() {
            (selected, "pattern", "heuristic")
        } else {
            (selected, "event", "reconstructed")
        };
        if let Some(start) = item["start_ms"].as_f64() {
            let end = item["end_ms"].as_f64().unwrap_or(start);
            let mut anchor = CoachEvidence::new("focus", kind, metric, (start, end), []);
            anchor.object_index = item["index"]
                .as_u64()
                .or_else(|| item["indices"][0].as_u64())
                .map(|i| i as usize);
            if let Some(i) = anchor.object_index {
                if metric == "pattern" {
                    anchor.pattern = self
                        .patterns
                        .iter()
                        .find(|p| p.first == i && item["pattern"] == p.kind)
                        .map(|p| p.kind);
                }
                let last = item["indices"][1].as_u64().map_or(i, |n| n as usize);
                let mut stats = Summary::default();
                for j in i..=last {
                    add(&mut stats, j);
                }
                anchor.metrics = stats.metrics();
                anchor.metrics.retain(|k, v| {
                    matches!(*k, "great" | "ok" | "meh" | "miss" | "object_count") && *v != Some(0.)
                });
            }
            context.entries.push(anchor);
        }
        if all.examined>0 {
            context.limitations.push("sampled_frames_stacked_targets_no_input_assignment");
            let mut misses:Vec<_>=events.iter().enumerate().filter_map(|(i,e)|e.observation.as_deref().map(|o|(range.start+i,o))).collect();
            // Prefer examples from the densest failure cluster, then preserve time order.
            let cluster=sections.iter().max_by_key(|(_,s)|s.grades[3]).map(|(r,_)|r);
            misses.sort_by_key(|(i,_)| !cluster.is_some_and(|r|r.contains(i)));
            let omitted=misses.len().saturating_sub(MAX_CIRCLE_EXAMPLES);
            context.omitted_entries+=omitted;
            context.omitted_by_metric.insert("miss_observation",omitted);
            for (i,o) in misses.into_iter().take(MAX_CIRCLE_EXAMPLES) {
                let t=self.object_times[i];
                let mut e=CoachEvidence::new(format!("miss-{i}"),"observed","miss_observation",(t,t),o.metrics());
                e.object_index=Some(i);
                e.hypotheses=o.hypotheses(context.status=="gameplay_mismatch");
                optional.push((if focus.pattern.is_some(){2}else{1},e));
            }
        }

        // Families may share a boundary. Count an object once within a family,
        // and never use family totals to derive the scope totals above.
        let mut families = BTreeMap::new();
        let mut examples = Vec::new();
        for p in &self.patterns {
            if p.kind == "unknown" || p.last < range.start || p.first >= range.end {
                continue;
            }
            if matches!(context.scope, CoachScope::Object { .. })
                || (matches!(context.scope, CoachScope::Pattern { .. })
                    && (p.first != range.start || p.last + 1 != range.end))
            {
                continue;
            }
            let clip = p.first.max(range.start)..(p.last + 1).min(range.end);
            let (total, seen, n, partial) = families.entry(p.kind)
                .or_insert((Summary::default(), 0, 0, 0));
            *n += 1;
            *partial += usize::from(clip.len() != p.object_count);
            let mut summary = Summary::default();
            for i in clip.clone() {
                add(&mut summary, i);
                if i >= *seen {
                    add(total, i);
                    *seen = i + 1;
                }
            }
            examples.push((p.kind, clip, focus.relevance(&summary)));
        }
        if !families.is_empty() {
            context.limitations.extend(["patterns_heuristic_unstacked_circle_runs", "pattern_outcomes_overlap"]);
        }
        for (kind, (total, _, n, partial)) in families {
            let mut entry = CoachEvidence::new(format!("outcome-{kind}"), "heuristic", "pattern_outcome", span, total.metrics());
            entry.pattern = Some(kind);
            entry.metrics.insert("pattern_count", count(n));
            entry.metrics.insert("partial_count", count(partial));
            optional.push((if Some(kind) == focus.pattern || matches!(context.scope, CoachScope::Pattern { .. }) { 1 } else { 4 }, entry));
        }

        let detail = |r: &Range<usize>, stats: &Summary, pattern: Option<&'static str>| {
            let (id, kind, metric) = if pattern.is_some() {
                (format!("pattern-{}-{}", r.start, r.end - 1), "heuristic", "pattern")
            } else {
                let kind = if !official && stats.offsets.is_empty() { "unresolved" } else { "reconstructed" };
                (format!("section-{}", r.start), kind, "section")
            };
            let mut entry = CoachEvidence::new(id, kind, metric,
                (self.object_times[r.start], self.object_times[r.end - 1]), stats.metrics());
            entry.object_index = Some(r.clone().find(|&i| events[i - range.start].grade == "Miss").unwrap_or(r.start));
            entry.pattern = pattern;
            entry
        };
        examples.sort_by(|a,b| {
            (Some(b.0) == focus.pattern).cmp(&(Some(a.0) == focus.pattern))
                .then_with(|| b.2.total_cmp(&a.2))
        });
        let omitted_patterns = examples.len().saturating_sub(MAX_PATTERN_EXAMPLES);
        context.omitted_entries += omitted_patterns;
        *context.omitted_by_metric.entry("pattern").or_default() += omitted_patterns;
        for (kind, clip, _) in examples.into_iter().take(MAX_PATTERN_EXAMPLES) {
            let mut summary = Summary::default();
            for i in clip.clone() { add(&mut summary, i); }
            optional.push((if Some(kind) == focus.pattern { 1 } else { 7 }, detail(&clip, &summary, Some(kind))));
        }

        if !sections.is_empty() {
            let ranked = |s: &(Range<usize>, Summary)| focus.relevance(&s.1);
            let mut order: Vec<_> = (0..sections.len()).collect();
            let scores: Vec<_> = sections.iter().map(ranked).collect();
            order.sort_by(|&a,&b| scores[b].total_cmp(&scores[a]));
            let first_miss = sections.iter().position(|(_,s)| s.first_miss.is_some());
            let worst = sections.iter().enumerate().filter(|(_,(_,s))|s.grades[3]>0).max_by_key(|(_,(_,s))|s.grades[3]).map(|(i,_)|i);
            let slider_loss = sections.iter().rposition(|(_,s)|s.part_misses>0);
            let rare_grade = sections.iter().rposition(|(_,s)|s.grades[2]>0);
            let clean = order.iter().rev().copied().find(|&i| {
                let s = &sections[i].1;
                s.grades[0] == s.objects && s.parts == 0 && s.offsets.len() >= 2
            });
            let mut selected = Vec::new();
            let protected = [Some(order[0]),Some(sections.len()-1),Some(0),worst,slider_loss,rare_grade,first_miss];
            for i in protected.into_iter().flatten().chain(clean).chain(order) {
                if !selected.contains(&i) { selected.push(i); }
                if selected.len() >= MAX_WINDOWS { break; }
            }
            let omitted_sections = sections.len() - selected.len();
            context.omitted_entries += omitted_sections;
            *context.omitted_by_metric.entry("section").or_default() += omitted_sections;
            for i in selected {
                let (r, stats) = &sections[i];
                let mut entry=detail(r, stats, None);
                if limit < 8000 {
                    entry.metrics.retain(|key,v| match *key {
                        "object_count"|"miss"|"slider_part_misses"|"first_miss_ms"=>true,
                        "meh"=>*v!=Some(0.),
                        "mean_ms"|"ur_ms"|"count"=>focus.timing || !official,
                        "aim_count"|"mean_distance_radii"=>focus.aim,
                        _=>false,
                    });
                }
                optional.push((if protected.contains(&Some(i)) { 0 } else { 5 }, entry));
            }
        }
        if range.len() > 1 && span.1 - span.0 <= SECTION_MS {
            let mut ordered: Vec<_> = range.clone().collect();
            ordered.sort_by_key(|i| match events[i - range.start].grade.as_str() {
                "Miss" => 0, "Meh" => 1, "Ok" => 2, _ => 3
            });
            let omitted_events = ordered.len().saturating_sub(MAX_CIRCLE_EXAMPLES);
            context.omitted_entries += omitted_events;
            *context.omitted_by_metric.entry("event").or_default() += omitted_events;
            for i in ordered.into_iter().take(MAX_CIRCLE_EXAMPLES) {
                let mut summary = Summary::default();
                add(&mut summary, i);
                let mut entry = detail(&(i..i+1), &summary, None);
                entry.id = format!("event-{i}");
                entry.metric = "event";
                optional.push((3, entry));
            }
        }
        if sections.len() > 1 { context.limitations.push("section_examples_ranked"); }
        context.limitations.sort_unstable();
        context.limitations.dedup();
        optional.sort_by_key(|(priority,_)| *priority);
        context.omitted_entries += optional.len();
        let size = |v: &CoachContext| serde_json::to_vec(v)
            .map(|bytes| bytes.len()).map_err(|_| "Не удалось собрать свидетельства.") ;
        // Count every candidate up front. Accepting one can only shrink the counters.
        for (_,entry) in &optional { *context.omitted_by_metric.entry(entry.metric).or_default()+=1; }
        context.catalog = visual::Catalog::for_context(&context);
        if size(&context)? > limit {
            context.catalog = None;
            if let Some(focus) = context.findings.get_mut("focus").and_then(|v| v.as_object_mut()) {
                focus.remove("parts");
            }
        }
        let mut remaining = limit.checked_sub(size(&context)?).ok_or("Слишком малый лимит свидетельств.")?;
        let has_focus=context.findings.get("focus").is_some() || context.findings.get("accuracy").is_some();
        for (priority, entry) in optional {
            let bytes = serde_json::to_vec(&entry).map_err(|_| "Не удалось собрать свидетельства.")?.len() + 1;
            if bytes <= remaining {
                remaining -= bytes;
                context.omitted_entries -= 1;
                *context.omitted_by_metric.get_mut(entry.metric).unwrap()-=1;
                context.entries.push(entry);
            } else if priority==0 && !has_focus {
                return Err("Важные участки не помещаются. Увеличьте лимит контекста.".into());
            }
        }
        context.omitted_by_metric.retain(|_,v|*v>0);
        if serde_json::to_vec(&context)
            .map_err(|_| "Не удалось собрать свидетельства.".to_owned())?
            .len()
            > limit
        {
            return Err("Контекст помощника превышает выбранный предел размера.".into());
        }
        Ok(context)
    }
}
