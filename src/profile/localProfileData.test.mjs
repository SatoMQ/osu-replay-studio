import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import {
  chartableAttempts, inProfileRange, latestTimingBreakdown, localDayKey, localProfileRange, profileEpisodePosition, profileReplayAccuracies,
} from './localProfileData.ts';

test('local dates use half-open local-midnight ranges even when DST changes day length', () => {
  const prior = process.env.TZ;
  try {
    process.env.TZ = 'America/New_York';
    const range = localProfileRange(7, Date.parse('2026-03-10T18:15:00Z'));
    const days = range.day_boundaries_ms;
    assert.equal(days.length, 8);
    assert.equal(localDayKey(range.start_ms), '2026-03-04');
    assert.equal(localDayKey(range.end_ms), '2026-03-11');
    assert.ok(days.every(day => new Date(day).getHours() === 0));
    assert.ok(days.some((day, index) => index > 0 && day - days[index - 1] === 23 * 60 * 60 * 1000));
    assert.equal(inProfileRange(range.start_ms - 1, range), false);
    assert.equal(inProfileRange(range.start_ms, range), true);
    assert.equal(inProfileRange(range.end_ms - 1, range), true);
    assert.equal(inProfileRange(range.end_ms, range), false);
  } finally {
    if (prior === undefined) delete process.env.TZ;
    else process.env.TZ = prior;
  }
});

test('the trend display admits only data points with at least 20 real observations', () => {
  const attempt = (id, played_at_ms, count, ur_ms) => ({
    id, played_at_ms, timing: { count, median_ms: 0, ur_ms, early: 0, late: 0, zero: count },
    accuracy: null, judgements: null,
  });
  const result = chartableAttempts([
    attempt('later', 10, 21, 100), attempt('early', 2, 20, 0), attempt('thin', 3, 19, 42),
    attempt('missing', 4, 20, null), attempt('infinite', 8, 24, Infinity),
  ]);
  assert.deepEqual(result.map(row => row.id), ['early','later']);
  assert.equal(result[0].timing.ur_ms, 0);
});

test('timing breakdown uses the newest visible row with a valid distribution, even below the trend gate', () => {
  const valid = { count: 3, median_ms: 0, ur_ms: null, early: 0, late: 2, zero: 1 };
  const rows = [
    { played_at_ms: 12, timing: null },
    { played_at_ms: 9, timing: valid },
    { played_at_ms: 7, timing: { ...valid, early: 1, late: 1 } },
    { played_at_ms: 10, timing: { ...valid, count: 5 } },
    { played_at_ms: 11, timing: { ...valid, early: -1, late: 3 } },
  ];
  assert.deepEqual(latestTimingBreakdown(rows), { played_at_ms: 9, timing: valid });
  assert.equal(latestTimingBreakdown(rows.slice(3)), undefined);
});

test('recent accuracy is available only for validated attempts in the real selected projection', () => {
  const values = profileReplayAccuracies({ cohorts: [{ attempts: [
    { id: 'real-zero', accuracy: 0 }, { id: 'real-full', accuracy: 1 },
    { id: 'unknown', accuracy: null, gameplay_summary: { accuracy: 0.9 } },
    { id: 'invalid', accuracy: 99 },
  ] }] });
  assert.deepEqual([...values], [['real-zero', 0], ['real-full', 1]]);
  assert.equal(profileReplayAccuracies(undefined).size, 0);
});

test('a saved episode can seek only in the exact opened replay and projection', () => {
  const target = { replay_id: 'a', projection_fingerprint: 'verified', start_ms: 8558, object_index: 17 };
  const loaded = { library_id: 'a', projection_fingerprint: 'verified', duration_ms: 18000, object_count: 40 };
  assert.deepEqual(profileEpisodePosition(target, loaded), { seconds: 8.558, index: 17 });
  assert.deepEqual(profileEpisodePosition({ ...target, start_ms: 0, object_index: null }, loaded), { seconds: 0, index: null });
  assert.equal(profileEpisodePosition(target, { ...loaded, library_id: 'b' }), null);
  assert.equal(profileEpisodePosition(target, { ...loaded, projection_fingerprint: 'stale' }), null);
  assert.equal(profileEpisodePosition(target, { ...loaded, duration_ms: 5000 }), null);
  assert.equal(profileEpisodePosition({ ...target, start_ms: -1 }, loaded), null);
  assert.equal(profileEpisodePosition({ ...target, start_ms: NaN }, loaded), null);
  assert.equal(profileEpisodePosition({ ...target, object_index: 999 }, loaded), null);
  assert.equal(profileEpisodePosition({ ...target, object_index: 2.5 }, loaded), null);
});
