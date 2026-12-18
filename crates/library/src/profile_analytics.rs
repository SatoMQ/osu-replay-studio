//! Read-only projection of explicitly linked osu!standard replays. The only
//! source of performance metrics is the current, checked gameplay report.

use super::{replay_id, Error, Library, Result, PROFILE_ID};
use replay_telemetry::timing_stats;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const DAY_BOUNDARY_LIMIT: usize = 367;
const MAX_JS_TIME_MS: i64 = 8_640_000_000_000_000;
const TREND_MIN_ATTEMPTS: usize = 5;
const TREND_MIN_OFFSETS: usize = 20;
const MODE: &str = "osu!standard"; // The existing importer accepts only standard.
const ROOT_GRADES: [&str; 4] = ["Great", "Ok", "Meh", "Miss"];
const MISS: usize = 3;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalProfileAnalyticsRequest {
    /// UTC epoch milliseconds; the window is [start_ms, end_ms).
    pub start_ms: i64,
    pub end_ms: i64,
    /// Optional local-midnight boundaries, expressed as UTC timestamps by the
    /// caller. They need not be exactly 24h apart or cover the whole window.
    #[serde(default)]
    pub day_boundaries_ms: Vec<i64>,
}

impl LocalProfileAnalyticsRequest {
    fn activity(&self) -> Result<Vec<LocalProfileActivity>> {
        let boundaries = &self.day_boundaries_ms;
        if self.start_ms < -MAX_JS_TIME_MS
            || self.end_ms > MAX_JS_TIME_MS
            || self.start_ms >= self.end_ms
            || boundaries.len() == 1
            || boundaries.len() > DAY_BOUNDARY_LIMIT
            || boundaries.first().is_some_and(|&v| v < self.start_ms)
            || boundaries.last().is_some_and(|&v| v > self.end_ms)
            || boundaries.windows(2).any(|p| p[0] >= p[1])
        {
            return Err(Error::InvalidProfileWindow);
        }
        Ok(boundaries
            .windows(2)
            .map(|pair| LocalProfileActivity {
                start_ms: pair[0],
                end_ms: pair[1],
                count: 0,
            })
            .collect())
    }
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct LocalProfileCoverage {
    pub linked: usize,
    pub current: usize,
    pub complete: usize,
    /// Current analyses without a readable, completed gameplay report.
    pub partial: usize,
    pub eligible: usize,
    /// Complete reports with a recorded/reconstructed mismatch.
    pub mismatched: usize,
    /// Complete reports for which provenance or reconciliation is insufficient.
    pub invalid: usize,
    /// Counts of attempts, not counts of timing measurements or objects.
    pub timing: usize,
    pub accuracy: usize,
    pub judgements: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct LocalProfileActivity {
    pub start_ms: i64,
    pub end_ms: i64,
    pub count: usize,
}

#[derive(Debug, Serialize)]
pub struct LocalProfileAnalytics {
    pub coverage: LocalProfileCoverage,
    pub activity: Vec<LocalProfileActivity>,
    pub cohorts: Vec<LocalProfileCohort>,
}

impl LocalProfileAnalytics {
    /// Valid empty result for a fresh install with no replay database yet.
    /// It does not open, create, or migrate a database.
    pub fn empty(request: &LocalProfileAnalyticsRequest) -> Result<Self> {
        Ok(Self {
            coverage: LocalProfileCoverage::default(),
            activity: request.activity()?,
            cohorts: Vec::new(),
        })
    }

    /// Internal handoff to a read-only Coach lookup. IDs are from the native
    /// selection, not the WebView. This is not a projection fingerprint.
    pub fn eligible_replays(&self) -> impl Iterator<Item = (&str, i64)> + '_ {
        self.cohorts
            .iter()
            .flat_map(|group| &group.attempts)
            .map(|attempt| (attempt.id.as_str(), attempt.played_at_ms))
    }
}

#[derive(Debug, Serialize)]
pub struct LocalProfileCohort {
    pub id: String,
    pub map_digest: String,
    pub map_title: String,
    pub mode: &'static str,
    pub client: String,
    pub client_version: u32,
    pub mods: u32,
    pub clock_rate: f64,
    pub analysis_version: String,
    pub contract_version: u32,
    pub engine: String,
    pub engine_version: String,
    pub engine_revision: String,
    pub protocol_version: u32,
    pub map_format: i32,
    pub execution_mode: String,
    pub reference_step_ms: u32,
    /// Oldest first, SHA-256 replay id breaks equal timestamp ties.
    pub attempts: Vec<LocalProfileAttempt>,
    pub trend: Option<LocalProfileTrend>,
}

#[derive(Debug, Serialize)]
pub struct LocalProfileAttempt {
    pub id: String,
    pub played_at_ms: i64,
    pub timing: Option<LocalProfileTiming>,
    /// Reconstructed accuracy reconciled with the explicit recorded value, [0, 1].
    pub accuracy: Option<f64>,
    pub judgements: Option<LocalProfileJudgements>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct LocalProfileTiming {
    pub count: usize,
    /// Actual played-speed milliseconds, not unscaled map milliseconds.
    pub median_ms: f64,
    pub ur_ms: Option<f64>,
    pub early: usize,
    pub late: usize,
    pub zero: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct LocalProfileJudgements {
    /// Judged root objects, not individual slider ticks, tails, or repeats.
    pub count: usize,
    pub misses: usize,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct LocalProfileTrend {
    pub attempt_count: usize,
    /// Equal weight per attempt. These are medians, not pooled UR or evidence
    /// of an improvement. The 5/20 gate is a display policy, not a significance test.
    pub median_ms: f64,
    pub median_ur_ms: f64,
}

// For the current importer, custom lazer mod settings are rejected. Ignore only
// implied legacy flags for Nightcore/Perfect; preserve the actual mods played.
fn canonical_mods(bits: u32, rate: f64) -> Option<u32> {
    const EZ: u32 = 1 << 1;
    const HR: u32 = 1 << 4;
    const SD: u32 = 1 << 5;
    const DT: u32 = 1 << 6;
    const HT: u32 = 1 << 8;
    const NC: u32 = 1 << 9;
    const PF: u32 = 1 << 14;
    const ALLOWED: u32 =
        (1 << 0) | EZ | (1 << 3) | HR | SD | DT | HT | NC | (1 << 10) | (1 << 12) | PF | (1 << 29);
    let fast = bits & (DT | NC) != 0;
    let slow = bits & HT != 0;
    let expected = if fast {
        1.5
    } else if slow {
        0.75
    } else {
        1.0
    };
    if bits & !ALLOWED != 0 || bits & (EZ | HR) == (EZ | HR) || fast && slow || rate != expected {
        return None;
    }
    let mut canonical = bits;
    if bits & NC != 0 {
        canonical &= !DT;
    }
    if bits & PF != 0 {
        canonical &= !SD;
    }
    Some(canonical)
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct CohortKey {
    map_digest: String,
    client: String,
    client_version: u32,
    mods: u32,
    clock_rate_bits: u64,
    contract_version: u32,
    map_format: i32,
    engine: String,
    engine_version: String,
    engine_revision: String,
    protocol_version: u32,
    execution_mode: String,
    reference_step_ms: u32,
}

impl CohortKey {
    fn finish(
        self,
        version: &str,
        map_title: String,
        attempts: Vec<LocalProfileAttempt>,
    ) -> Result<LocalProfileCohort> {
        let id = replay_id(
            &serde_json::to_vec(&(MODE, version, &self)).map_err(|_| Error::InvalidAnalysis)?,
        );
        let trend = cohort_trend(&attempts);
        Ok(LocalProfileCohort {
            id,
            map_digest: self.map_digest,
            map_title,
            mode: MODE,
            client: self.client,
            client_version: self.client_version,
            mods: self.mods,
            clock_rate: f64::from_bits(self.clock_rate_bits),
            analysis_version: version.to_owned(),
            contract_version: self.contract_version,
            engine: self.engine,
            engine_version: self.engine_version,
            engine_revision: self.engine_revision,
            protocol_version: self.protocol_version,
            map_format: self.map_format,
            execution_mode: self.execution_mode,
            reference_step_ms: self.reference_step_ms,
            attempts,
            trend,
        })
    }
}

// This narrow view skips raw frames, candidate/Coach data, nested slider parts,
// playback, etc. It does not interpret local heuristic timing/coverage fields.
#[derive(Deserialize)]
struct Report {
    contract_version: Option<u32>,
    provenance: Option<Provenance>,
    gameplay: Option<Gameplay>,
}

#[derive(Deserialize)]
struct Provenance {
    client: String,
    client_version: u32,
    clock_rate: f64,
    map_format: i32,
    interpolated: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Gameplay {
    status: String,
    engine: Option<String>,
    engine_version: Option<String>,
    engine_revision: Option<String>,
    protocol_version: Option<u32>,
    runtime: Option<Runtime>,
    source: Option<Source>,
    recorded: Option<Metrics>,
    reconstructed: Run,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Runtime {
    execution_mode: String,
    reference_step_ms: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    client: String,
    replay_format_version: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metrics {
    accuracy: Option<f64>,
    judgement_counts: Option<BTreeMap<String, usize>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    completed: bool,
    mismatch: Option<Mismatch>,
    accuracy: Option<f64>,
    judgement_counts: Option<BTreeMap<String, usize>>,
    timing: Option<EngineTiming>,
    #[serde(default)]
    objects: Vec<Root>,
}

#[derive(Deserialize)]
struct Mismatch {
    detected: bool,
    #[serde(default)]
    metrics: BTreeMap<String, Option<bool>>,
}

#[derive(Deserialize)]
struct EngineTiming {
    count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Root {
    object_index: usize,
    result: String,
    time_offset: Option<f64>,
}

impl Gameplay {
    fn cohort(
        &self,
        report: &Report,
        map_digest: String,
        client: String,
        client_version: u32,
        mods: u32,
    ) -> Option<CohortKey> {
        let contract = report.contract_version?;
        let meta = report.provenance.as_ref()?;
        let source = self.source.as_ref()?;
        let runtime = self.runtime.as_ref()?;
        let mismatch = self.reconstructed.mismatch.as_ref()?;
        let engine = self.engine.as_ref()?;
        let engine_version = self.engine_version.as_ref().filter(|v| !v.is_empty())?;
        let engine_revision = self.engine_revision.as_ref().filter(|v| !v.is_empty())?;
        let protocol_version = self.protocol_version?;
        let matched = |key| mismatch.metrics.get(key) == Some(&Some(false));
        if contract != 1
            || engine != "ppy-osu"
            || protocol_version != 3
            || runtime.reference_step_ms == 0
            || runtime.execution_mode.is_empty()
            || meta.map_format <= 0
            || meta.interpolated
            || !matches!(client.as_str(), "stable" | "lazer")
            || source.client != client
            || meta.client != client
            || source.replay_format_version != client_version
            || meta.client_version != client_version
            || !matched("accuracy")
            || !matched("judgementCounts")
            || !matched("maxCombo")
            || client == "lazer" && !matched("score")
        {
            return None;
        }
        Some(CohortKey {
            map_digest,
            client,
            client_version,
            mods: canonical_mods(mods, meta.clock_rate)?,
            clock_rate_bits: meta.clock_rate.to_bits(),
            contract_version: contract,
            map_format: meta.map_format,
            engine: engine.clone(),
            engine_version: engine_version.clone(),
            engine_revision: engine_revision.clone(),
            protocol_version,
            execution_mode: runtime.execution_mode.clone(),
            reference_step_ms: runtime.reference_step_ms,
        })
    }

    fn attempt(&self, id: String, played_at_ms: i64, rate: f64) -> LocalProfileAttempt {
        let (timing, judgements) = self.measured_roots(rate).unwrap_or_default();
        let accuracy = judgements
            .as_ref()
            .and(self.recorded.as_ref())
            .and_then(|recorded| {
                let before = recorded.accuracy?;
                let after = self.reconstructed.accuracy?;
                ((0.0..=1.0).contains(&before)
                    && (0.0..=1.0).contains(&after)
                    && (before - after).abs() <= 1e-6)
                    .then_some(after)
            });
        LocalProfileAttempt {
            id,
            played_at_ms,
            timing,
            accuracy,
            judgements,
        }
    }

    fn measured_roots(
        &self,
        rate: f64,
    ) -> Option<(Option<LocalProfileTiming>, Option<LocalProfileJudgements>)> {
        let run = &self.reconstructed;
        if run.objects.is_empty() {
            return None;
        }
        let mut totals = [0; 4];
        let mut offsets = Vec::new();
        let mut timing_consistent = true;
        for (index, root) in run.objects.iter().enumerate() {
            // Sidecar roots are in exact map order. A duplicate/missing root
            // would corrupt both the denominator and the timing sample.
            if root.object_index != index {
                return None;
            }
            let grade = ROOT_GRADES.iter().position(|&g| g == root.result)?;
            totals[grade] += 1;
            if let Some(offset) = root.time_offset {
                let real_ms = offset / rate;
                if grade == MISS || !real_ms.is_finite() {
                    timing_consistent = false;
                } else {
                    offsets.push(real_ms);
                }
            }
        }
        let agrees = |counts: &BTreeMap<String, usize>| {
            ROOT_GRADES
                .iter()
                .enumerate()
                .all(|(i, grade)| counts.get(*grade).copied().unwrap_or(0) == totals[i])
        };
        let judgements = (run.judgement_counts.as_ref().is_some_and(agrees)
            && self
                .recorded
                .as_ref()
                .and_then(|r| r.judgement_counts.as_ref())
                .is_some_and(agrees))
        .then_some(LocalProfileJudgements {
            count: run.objects.len(),
            misses: totals[MISS],
        });
        // The sidecar selects the game's UR-eligible hits; do not unlock
        // extra offsets or replace missing game timing with heuristic taps.
        let timing = if judgements.is_some()
            && timing_consistent
            && run
                .timing
                .as_ref()
                .is_some_and(|stats| stats.count == offsets.len())
        {
            attempt_timing(&mut offsets)
        } else {
            None
        };
        Some((timing, judgements))
    }
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    let half = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        values[half - 1] * 0.5 + values[half] * 0.5
    } else {
        values[half]
    })
}

fn attempt_timing(offsets: &mut [f64]) -> Option<LocalProfileTiming> {
    let stats = timing_stats(offsets)?;
    let early = offsets.iter().filter(|&&v| v < 0.0).count();
    let late = offsets.iter().filter(|&&v| v > 0.0).count();
    Some(LocalProfileTiming {
        count: stats.count,
        median_ms: median(offsets)?,
        ur_ms: stats.ur_ms,
        early,
        late,
        zero: stats.count - early - late,
    })
}

fn cohort_trend(attempts: &[LocalProfileAttempt]) -> Option<LocalProfileTrend> {
    let mut bias = Vec::new();
    let mut ur = Vec::new();
    for point in attempts.iter().filter_map(|a| a.timing.as_ref()) {
        if let Some(value) = point.ur_ms.filter(|_| point.count >= TREND_MIN_OFFSETS) {
            bias.push(point.median_ms);
            ur.push(value);
        }
    }
    if bias.len() < TREND_MIN_ATTEMPTS {
        return None;
    }
    Some(LocalProfileTrend {
        attempt_count: bias.len(),
        median_ms: median(&mut bias)?,
        median_ur_ms: median(&mut ur)?,
    })
}

impl Library {
    pub fn local_profile_analytics(
        &self,
        version: &str,
        request: &LocalProfileAnalyticsRequest,
    ) -> Result<LocalProfileAnalytics> {
        let mut activity = request.activity()?;
        let mut coverage = LocalProfileCoverage::default();
        let mut groups = BTreeMap::<CohortKey, (String, Vec<LocalProfileAttempt>)>::new();
        // replays.id is content-addressed and (replay_id, version) is unique.
        // No PAGE_SQL, scan of other profile IDs, replay bytes, or analysis cache.
        let mut stmt = self.db.prepare(
            "SELECT r.id, r.played_at_ms, r.map_digest, r.map_title, r.mods, r.client,
                    r.client_version, a.report_json
             FROM replays r
             LEFT JOIN analyses a ON a.replay_id = r.id AND a.version = ?1
             WHERE r.profile_id = ?2 AND r.played_at_ms >= ?3 AND r.played_at_ms < ?4
             ORDER BY r.played_at_ms, r.id",
        )?;
        let mut rows = stmt.query(params![
            version,
            PROFILE_ID,
            request.start_ms,
            request.end_ms
        ])?;
        while let Some(row) = rows.next()? {
            let played_at_ms = row.get(1)?;
            coverage.linked += 1;
            let bucket_index = activity.partition_point(|b| b.end_ms <= played_at_ms);
            if let Some(bucket) = activity
                .get_mut(bucket_index)
                .filter(|b| b.start_ms <= played_at_ms)
            {
                bucket.count += 1;
            }
            let Some(json): Option<String> = row.get(7)? else {
                continue;
            };
            coverage.current += 1;
            let Ok(report) = serde_json::from_str::<Report>(&json) else {
                continue;
            };
            let Some(game) = report
                .gameplay
                .as_ref()
                .filter(|g| g.status == "ok" && g.reconstructed.completed)
            else {
                continue;
            };
            coverage.complete += 1;
            if game
                .reconstructed
                .mismatch
                .as_ref()
                .is_some_and(|m| m.detected || m.metrics.values().any(|v| *v == Some(true)))
            {
                coverage.mismatched += 1;
                continue;
            }
            let Some(key) =
                game.cohort(&report, row.get(2)?, row.get(5)?, row.get(6)?, row.get(4)?)
            else {
                coverage.invalid += 1;
                continue;
            };
            coverage.eligible += 1;
            let attempt = game.attempt(
                row.get(0)?,
                played_at_ms,
                f64::from_bits(key.clock_rate_bits),
            );
            coverage.timing += usize::from(attempt.timing.is_some());
            coverage.accuracy += usize::from(attempt.accuracy.is_some());
            coverage.judgements += usize::from(attempt.judgements.is_some());
            let group = groups.entry(key).or_default();
            group.0 = row.get(3)?;
            group.1.push(attempt);
        }
        coverage.partial = coverage.current - coverage.complete;
        let mut cohorts = groups
            .into_iter()
            .map(|(key, (title, attempts))| key.finish(version, title, attempts))
            .collect::<Result<Vec<_>>>()?;
        // Expose the most recently played comparable environment first.
        cohorts.sort_unstable_by(|a, b| {
            b.attempts
                .last()
                .map(|p| p.played_at_ms)
                .cmp(&a.attempts.last().map(|p| p.played_at_ms))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(LocalProfileAnalytics {
            coverage,
            activity,
            cohorts,
        })
    }
}

#[cfg(test)]
mod tests;
