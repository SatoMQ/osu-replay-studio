import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { heatPoints, mapSecondsForSeek, mapTime, measurement, NO_DATA, timeSlice } from './analysis.ts';
import { histogramOption, localOption, patternOption } from './chartOptions.ts';

test('null is shown as unavailable but observed zero remains numeric', () => {
  assert.equal(measurement(null, 'мс'), NO_DATA);
  assert.equal(measurement(undefined), NO_DATA);
  assert.equal(measurement(0, 'мс', true), '0 мс');
  assert.equal(measurement(10, 'мс', true), '+10 мс');
  assert.equal(mapTime(null), NO_DATA);
  assert.equal(mapTime(59999.8), '1:00.000');
  assert.equal(mapTime(-5000), '−0:05.000');
});

test('selection uses map milliseconds without a mod or playback rate multiplier', () => {
  assert.equal(mapSecondsForSeek(1025, 120), 1.025);
  assert.equal(mapSecondsForSeek(-5000, 120), 0);
  assert.equal(mapSecondsForSeek(15000, 10.25), 10.25);
  assert.equal(mapSecondsForSeek(Infinity, 120), null);
});

test('heat map uses only assigned points and preserves zero, external index, and source time', () => {
  const circles = [
    { object_index: 0, status: 'unassessed', tap: null },
    { object_index: 2, status: 'ambiguous', tap: null, candidates: [{ dx_radii: 0.1, dy_radii: 0.2 }] },
    { object_index: 5, status: 'reconstructed', tap: { dx_radii: 0, dy_radii: -0.5, time_ms: 5100 } },
  ];
  assert.deepEqual(heatPoints(circles), [{ objectIndex: 5, x: 0, y: -0.5, timeMs: 5100 }]);
});

test('inspector range keeps every recorded observation at boundary timestamps', () => {
  const samples = [0, 10, 10, 20, 20, 21].map((time_ms, index) => ({ time_ms, index }));
  const slice = timeSlice(samples, 10, 20);
  assert.equal(slice.first, 1);
  assert.deepEqual(slice.items, samples.slice(1, 5));
  assert.deepEqual(timeSlice(samples, 11, 19).items, []);
});

test('histogram keeps original endpoints, counts, and zero-centered axis', () => {
  const options = histogramOption([{ start_ms: -20, end_ms: -10, count: 2 }, { start_ms: -10, end_ms: 0, count: 0 }]);
  assert.equal(options.xAxis.min, -20);
  assert.equal(options.xAxis.max, 20);
  assert.deepEqual(options.series[0].data, [[-20, -10, 2], [-10, 0, 0]]);
});

test('local UR preserves unknowns, measured zero, and actual map time', () => {
  const options = localOption([{ start_ms: -5000, ur_ms: null }, { start_ms: 0, ur_ms: 0 }, { start_ms: 5000, ur_ms: 10 }], 20000);
  assert.equal(options.xAxis.min, -5000);
  assert.deepEqual(options.series[0].data, [[-5000, null], [0, 0], [5000, 10]]);
  assert.equal(options.series[0].connectNulls, false);
  assert.equal(options.series[0].lineStyle.opacity, 0);
});

test('pattern timeline retains exact intervals including unknown and equal-time segments', () => {
  const options = patternOption([
    { start_time_ms: 1100, end_time_ms: 1100, pattern_type: 'unknown' },
    { start_time_ms: 2500, end_time_ms: 3000, pattern_type: 'triple' },
  ], 15000);
  assert.deepEqual(options.series[0].data, [[1100, 1100, 7, 0], [2500, 3000, 1, 0]]);
});
