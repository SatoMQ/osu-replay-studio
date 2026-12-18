import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { measureFingerTiming } from './fingerTiming.ts';

const press = (key, time_ms, frame_index) => ({ key, time_ms, frame_index, edge: 'press' });
const release = (key, time_ms, frame_index) => ({ key, time_ms, frame_index, edge: 'release' });

test('intervals compare adjacent recorded K1/K2 presses and normalize original clock once', () => {
  const events = [
    press('K1', 100, 1), release('K1', 150, 2),
    press('M2', 160, 3), release('M2', 175, 4),
    press('K1', 190, 5), press('K2', 220, 6), release('K1', 235, 7), release('K2', 250, 8),
  ];
  const stats = measureFingerTiming(events, 1.5);
  assert.deepEqual(stats.transitions.map(row => [row.from.frame, row.to.frame, row.intervalMs, row.alternated]), [
    [1, 5, 60, false], [5, 6, 20, true],
  ]);
  assert.equal(stats.meanIntervalMs, 40);
  assert.equal(stats.alternationPercent, 50);
  assert.equal(stats.repeated, 1);
  assert.equal(stats.alternated, 1);
  assert.equal(stats.observedOverlapMs, 10);
  assert.deepEqual(stats.overlaps.map(row => [row.startMapMs, row.endMapMs, row.durationMs]), [[220, 235, 10]]);
});

test('same-time presses do not imply alternation or bridge adjacent samples', () => {
  const stats = measureFingerTiming([
    press('K1', 100, 1), release('K1', 110, 2),
    press('K1', 120, 3), press('K2', 120, 3),
    release('K1', 130, 4), release('K2', 140, 5),
    press('K1', 150, 6), release('K1', 160, 7),
    press('K2', 170, 8), release('K2', 180, 9),
  ], 1);
  assert.equal(stats.ambiguousPressTimes, 1);
  assert.deepEqual(stats.transitions.map(row => [row.from.frame, row.to.frame]), [[6, 8]]);
  assert.equal(stats.alternationPercent, 100);
  assert.deepEqual(stats.overlaps.map(row => [row.startMapMs, row.endMapMs]), [[120, 130]]);
});

test('equal-time retriggers across recorded frames are also ambiguous', () => {
  const stats = measureFingerTiming([
    press('K1', 100, 1), release('K1', 100, 2), press('K1', 100, 3),
    release('K1', 105, 4), press('K2', 110, 5), release('K2', 115, 6),
  ], 1);
  assert.equal(stats.ambiguousPressTimes, 1);
  assert.deepEqual(stats.transitions, []);
  assert.equal(stats.meanIntervalMs, null);
  assert.equal(stats.alternationPercent, null);
  assert.equal(stats.observedOverlapMs, 0);
});

test('unknown initial press and absent final release cannot prove overlapping holds', () => {
  const stats = measureFingerTiming([
    press('K2', 20, 1), release('K1', 30, 2), release('K2', 40, 3),
    press('K1', 50, 4), press('K2', 60, 5), release('K2', 70, 6),
  ], 1);
  assert.deepEqual(stats.overlaps, []);
  assert.equal(stats.observedOverlapMs, null);
  assert.equal(stats.transitions.length, 2);
});

test('touching completed holds are an observed zero, not a time interval', () => {
  const stats = measureFingerTiming([
    press('K1', 100, 1), release('K1', 150, 2), press('K2', 150, 2), release('K2', 200, 3),
  ], 1);
  assert.equal(stats.observedOverlapMs, 0);
  assert.equal(stats.overlaps.length, 0);
  assert.equal(stats.transitions[0].intervalMs, 50);
});

test('both sweep cursors advance correctly through nested and equal-end holds', () => {
  const stats = measureFingerTiming([
    press('K1', 10, 1), press('K2', 20, 2), release('K2', 30, 3),
    press('K2', 40, 4), release('K1', 50, 5), release('K2', 50, 5),
    press('K1', 60, 6), press('K2', 70, 7), release('K1', 80, 8), release('K2', 90, 9),
  ], 1);
  assert.equal(stats.observedOverlapMs, 30);
  assert.deepEqual(stats.overlaps.map(row => [row.k1.start.frame, row.k2.start.frame]), [[1, 2], [1, 4], [6, 7]]);
});
