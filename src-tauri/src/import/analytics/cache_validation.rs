//! Validate the relationships consumed by playback, charts and local Coach.
use super::*;

impl Report {
    pub(in crate::import) fn valid_cache(&self, data: &super::super::PlaybackData) -> bool {
        let frames = &data.frames;
        let objects = &data.objects;
        let coverage = &self.coverage;
        let p = &self.provenance;
        let lazer = data.client_version >= rosu_replay::Replay::FIRST_LAZER_VERSION;
        let partial = self.status == "partial";
        if self.contract_version != 1
            || p.client != if lazer { "lazer" } else { "stable" }
            || p.client_version != data.client_version
            || p.clock_rate != data.clock_rate
            || p.interpolated
            || (partial && (!lazer || p.map_format < 6))
            || partial != p.reconstruction.is_some()
            || p.pattern_model.is_some() != p.pattern_thresholds.is_some()
            || self.accuracy
                != self
                    .gameplay
                    .as_ref()
                    .map(|g| g.reconstructed.accuracy * 100.0)
            || coverage.frame_count != frames.len()
            || coverage.first_frame_ms != frames.first().map(|f| f.time_ms as f64)
            || coverage.last_frame_ms != frames.last().map(|f| f.time_ms as f64)
            || coverage.circle_count != self.circles.len()
            || self.local.len() > self.circles.len() * 2
            || self.patterns.len() > objects.len()
        {
            return false;
        }
        if let Some(t) = &p.pattern_thresholds {
            if !(0.0..=1.0).contains(&t.max_series_interval_beats)
                || !(0.0..=1.0).contains(&t.series_interval_tolerance_beats)
                || !(2..=MAX_OBJECTS).contains(&t.stream_min_objects)
                || !(0.0..=8.0).contains(&t.max_jump_interval_beats)
                || !(0.0..=512.0).contains(&t.min_jump_spacing)
            {
                return false;
            }
        } else if !self.patterns.is_empty() {
            return false;
        }

        let mut counts = [0; 4];
        let mut candidate_budget = CANDIDATES_PER_REPORT;
        let mut circles = self.circles.iter();
        for (index, object) in objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.kind == "circle")
        {
            let Some(circle) = circles.next() else {
                return false;
            };
            if circle.object_index != index
                || circle.time_ms != object.time_ms
                || !circle.valid_cache(frames, data.clock_rate, partial, &mut candidate_budget)
            {
                return false;
            }
            counts[match circle.status {
                "reconstructed" => 0,
                "ambiguous" => 1,
                "unmatched" => 2,
                _ => 3,
            }] += 1;
        }
        let sample_count = self
            .gameplay
            .as_ref()
            .map_or(counts[0], |g| g.reconstructed.timing.count);
        if circles.next().is_some()
            || counts
                != [
                    coverage.reconstructed,
                    coverage.ambiguous,
                    coverage.unmatched,
                    coverage.unassessed,
                ]
            || self.timing.timing.count != sample_count
            || !self.timing.timing.valid(sample_count)
            || !self.timing.valid_histogram()
        {
            return false;
        }
        let mut local_counts = (0, 0);
        let mut previous_local = f64::NEG_INFINITY;
        for window in &self.local {
            if !(1..=self.circles.len()).contains(&window.circle_count)
                || !window.start_ms.is_finite()
                || window.start_ms <= previous_local
                || window.start_ms < objects[0].time_ms - LOCAL_WINDOW_MAP_MS
                || window.start_ms > data.duration_ms
                || window.start_ms % LOCAL_STEP_MAP_MS != 0.0
                || window.end_ms != window.start_ms + LOCAL_WINDOW_MAP_MS
                || window.accuracy.is_some()
                || !window.timing.valid(window.circle_count)
            {
                return false;
            }
            previous_local = window.start_ms;
            local_counts.0 += window.circle_count;
            local_counts.1 += window.timing.count;
        }
        let circle_hits = self.gameplay.as_ref().map_or(counts[0], |game| {
            self.circles
                .iter()
                .filter(|circle| {
                    game.reconstructed.objects[circle.object_index]
                        .time_offset
                        .is_some()
                })
                .count()
        });
        local_counts == (self.circles.len() * 2, circle_hits * 2)
            && self.fingers.iter().zip(["K1", "K2"]).all(|(finger, key)| {
                finger.key == key
                    && finger.press_count < frames.len()
                    && finger.hold_count <= finger.press_count
                    && finger.mean_hold_ms.is_some() == (finger.hold_count != 0)
                    && finger.mean_hold_ms.is_none_or(|v| {
                        v.is_finite()
                            && v >= 0.0
                            && v <= (frames.last().unwrap().time_ms - frames[0].time_ms) as f64
                                / data.clock_rate
                    })
                    && finger.timing.valid(counts[0])
            })
            && self.patterns.iter().all(|pattern| pattern.valid(objects))
    }
}

impl Timing {
    fn valid(&self, max_count: usize) -> bool {
        self.count <= max_count
            && self.mean_ms.is_some() == (self.count != 0)
            && self.mean_ms.is_none_or(|v| (-300.0..=300.0).contains(&v))
            && self.ur_ms.is_some() == (self.count >= 2)
            && self.ur_ms.is_none_or(|v| (0.0..=3000.0).contains(&v))
    }
}

impl Distribution {
    fn valid_histogram(&self) -> bool {
        if self.timing.count == 0 {
            return self.histogram.is_empty();
        }
        let mut sum = 0usize;
        let extent = self.histogram.len() / 2;
        !self.histogram.is_empty()
            && self.histogram.len() <= MAX_HISTOGRAM_BINS
            && self.histogram.len() % 2 == 1
            && self.histogram.iter().enumerate().all(|(i, bin)| {
                let center = (i as f64 - extent as f64) * HISTOGRAM_BIN_MS;
                sum = sum.saturating_add(bin.count);
                bin.start_ms == center - HISTOGRAM_BIN_MS / 2.0
                    && bin.end_ms == center + HISTOGRAM_BIN_MS / 2.0
            })
            && sum == self.timing.count
    }
}

impl Circle {
    fn valid_cache(
        &self,
        frames: &[PlaybackFrame],
        rate: f64,
        partial: bool,
        budget: &mut usize,
    ) -> bool {
        let accepted = self.status == "reconstructed";
        if self.tap.is_some() != accepted
            || self.reason.is_none() != accepted
            || self.judgement.is_some()
            || (!accepted && (self.entry.is_some() || self.exit.is_some()))
        {
            return false;
        }
        if !partial {
            return self.status == "unassessed"
                && self.center.is_none()
                && self.radius.is_none()
                && self.window_map_ms.is_none()
                && self.in_window_count.is_none()
                && self.outside_radius_count.is_none()
                && self.candidate_count.is_none()
                && self.candidates.is_empty()
                && !self.candidates_truncated;
        }
        let (Some(center), Some(radius), Some(window), Some(in_window), Some(outside), Some(count)) = (
            self.center,
            self.radius,
            self.window_map_ms,
            self.in_window_count,
            self.outside_radius_count,
            self.candidate_count,
        ) else {
            return false;
        };
        if !center.x.is_finite()
            || !center.y.is_finite()
            || !(1.0..=64.0).contains(&radius)
            || !(99.5..=199.5).contains(&window)
            || in_window >= frames.len()
            || count.checked_add(outside) != Some(in_window)
            || self.candidates.len() != count.min(CANDIDATES_PER_CIRCLE).min(*budget)
            || self.candidates_truncated != (self.candidates.len() < count)
            || (accepted && count == 0)
        {
            return false;
        }
        *budget -= self.candidates.len();
        let valid = |tap: &Tap| tap.valid(frames, self.time_ms, center, radius, window, rate);
        self.candidates.iter().all(valid)
            && self.tap.is_none_or(|tap| {
                valid(&tap)
                    && self
                        .entry
                        .as_ref()
                        .is_none_or(|b| b.to_frame <= tap.frame_index && b.valid(frames))
                    && self
                        .exit
                        .as_ref()
                        .is_none_or(|b| b.from_frame >= tap.frame_index && b.valid(frames))
            })
    }
}

impl Tap {
    fn valid(
        &self,
        frames: &[PlaybackFrame],
        object_time: f64,
        center: Position,
        radius: f64,
        window: f64,
        rate: f64,
    ) -> bool {
        let Some((frame, before)) = frames
            .get(self.frame_index)
            .zip(self.frame_index.checked_sub(1).and_then(|i| frames.get(i)))
        else {
            return false;
        };
        let rising = |mask| frame.keys & mask != 0 && before.keys & mask == 0;
        let action = match (rising(5), rising(10)) {
            (true, false) => "left",
            (false, true) => "right",
            (true, true) => "both",
            _ => return false,
        };
        self.time_ms == frame.time_ms as f64
            && self.x == f64::from(frame.x)
            && self.y == f64::from(frame.y)
            && self.offset_map_ms == self.time_ms - object_time
            && self.offset_map_ms.abs() <= window
            && self.offset_ms == self.offset_map_ms / rate
            && self.dx_radii == (self.x - center.x) / radius
            && self.dy_radii == (self.y - center.y) / radius
            && (0.0..=1.0).contains(&self.distance_radii)
            && self.action == action
    }
}

impl CrossingBracket {
    fn valid(&self, frames: &[PlaybackFrame]) -> bool {
        self.from_frame.checked_add(1) == Some(self.to_frame)
            && frames
                .get(self.from_frame)
                .is_some_and(|f| self.from_ms == f.time_ms as f64)
            && frames
                .get(self.to_frame)
                .is_some_and(|f| self.to_ms == f.time_ms as f64)
    }
}

impl Pattern {
    fn valid(&self, objects: &[PlaybackObject]) -> bool {
        self.start_index <= self.end_index
            && objects
                .get(self.start_index)
                .zip(objects.get(self.end_index))
                .is_some_and(|(start, end)| {
                    start.kind == "circle"
                        && end.kind == "circle"
                        && self.start_time_ms == start.time_ms
                        && self.end_time_ms == end.time_ms
                        && self.object_count == self.end_index - self.start_index + 1
                })
    }
}
