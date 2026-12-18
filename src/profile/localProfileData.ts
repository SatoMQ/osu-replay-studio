export const profilePeriods = [7, 30, 90] as const;
export type ProfilePeriod = typeof profilePeriods[number];

export type ProfileEpisodeTarget = {
  replay_id: string;
  projection_fingerprint: string;
  start_ms: number;
  object_index: number | null;
};

export function profileEpisodePosition(target: ProfileEpisodeTarget, loaded: {
  library_id: string | null;
  projection_fingerprint: string;
  duration_ms: number;
  object_count: number;
}) {
  if (target.replay_id !== loaded.library_id || !target.projection_fingerprint ||
      target.projection_fingerprint !== loaded.projection_fingerprint ||
      !Number.isFinite(loaded.duration_ms) || !Number.isFinite(target.start_ms) ||
      target.start_ms < 0 || target.start_ms > loaded.duration_ms) return null;
  const index = target.object_index;
  if (index !== null && (!Number.isInteger(index) || index < 0 || index >= loaded.object_count)) return null;
  return { seconds: target.start_ms / 1000, index };
}

export type ProfileRange = {
  start_ms: number;
  end_ms: number;
  day_boundaries_ms: number[];
};

export type LocalProfileCoverage = {
  linked: number;
  current: number;
  complete: number;
  partial: number;
  eligible: number;
  timing: number;
  accuracy: number;
  judgements: number;
  mismatched: number;
  invalid: number;
};

export type LocalProfileAttempt = {
  id: string;
  played_at_ms: number;
  timing: { count: number; median_ms: number; ur_ms: number | null; early: number; late: number; zero: number } | null;
  accuracy: number | null;
  judgements: { count: number; misses: number } | null;
};

export type LocalProfileCohort = {
  id: string;
  map_digest: string;
  map_title: string;
  mode: string | number;
  client: string;
  client_version: number;
  mods: number;
  clock_rate: number;
  analysis_version: string;
  contract_version: number;
  engine_version: string;
  engine_revision: string;
  attempts: LocalProfileAttempt[];
  trend: { attempt_count: number; median_ms: number | null; median_ur_ms: number | null } | null;
};

export type LocalProfileActivity = { start_ms: number; end_ms: number; count: number };
export type LocalProfileAnalytics = {
  coverage: LocalProfileCoverage;
  activity: LocalProfileActivity[];
  cohorts: LocalProfileCohort[];
};

/** Only display accuracy from the reconciled native projection, never from a legacy list summary. */
export function profileReplayAccuracies(snapshot: LocalProfileAnalytics | undefined) {
  const values = new Map<string, number>();
  for (const cohort of snapshot?.cohorts ?? []) for (const attempt of cohort.attempts) {
    const accuracy = attempt.accuracy;
    if (accuracy !== null && Number.isFinite(accuracy) && accuracy >= 0 && accuracy <= 1) values.set(attempt.id, accuracy);
  }
  return values;
}

/** Build calendar boundaries in the visible local timezone, not 24-hour UTC steps. */
export function localProfileRange(period: ProfilePeriod, nowMs: number): ProfileRange {
  const local = new Date(nowMs);
  const day_boundaries_ms = Array.from({ length: period + 1 }, (_, index) =>
    new Date(local.getFullYear(), local.getMonth(), local.getDate() - period + 1 + index).getTime());
  return { start_ms: day_boundaries_ms[0], end_ms: day_boundaries_ms[period], day_boundaries_ms };
}

export function inProfileRange(ms: number, range: ProfileRange) {
  return Number.isFinite(ms) && ms >= range.start_ms && ms < range.end_ms;
}

export function localDayKey(ms: number) {
  const date = new Date(ms);
  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, '0');
  return y + '-' + m + '-' + String(date.getDate()).padStart(2, '0');
}



export const profileTrendMinAttempts = 5;
export const profileTrendMinSamples = 20;

/** Use only the newest displayed row with a nonempty native timing distribution. */
export function latestTimingBreakdown(attempts: readonly LocalProfileAttempt[]) {
  let latest: { played_at_ms: number; timing: NonNullable<LocalProfileAttempt['timing']> } | undefined;
  for (const { played_at_ms, timing } of attempts) {
    if (!timing || !Number.isFinite(played_at_ms) || (latest && played_at_ms < latest.played_at_ms)) continue;
    const { count, early, late, zero } = timing;
    if (!Number.isSafeInteger(count) || count < 1 ||
        [early, late, zero].some(value => !Number.isSafeInteger(value) || value < 0) ||
        early + late + zero !== count) continue;
    latest = { played_at_ms, timing };
  }
  return latest;
}

/** The native projection supplies measurements. This is just the display gate for a single cohort. */
export function chartableAttempts(attempts: readonly LocalProfileAttempt[]) {
  return attempts.filter(attempt => attempt.timing !== null &&
    attempt.timing.count >= profileTrendMinSamples &&
    attempt.timing.ur_ms !== null && Number.isFinite(attempt.timing.ur_ms) &&
    Number.isFinite(attempt.played_at_ms))
    .sort((a, b) => a.played_at_ms - b.played_at_ms || a.id.localeCompare(b.id));
}
