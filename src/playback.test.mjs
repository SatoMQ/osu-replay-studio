import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { frameIndexAt, loopTarget, playableDuration, playbackRate } from './playback.ts';

test('frame lookup holds last snapshot, including duplicate timestamps', () => {
  const frames = [{ time_ms: 100 }, { time_ms: 250 }, { time_ms: 250 }, { time_ms: 500 }];
  assert.equal(frameIndexAt([], 100), -1);
  assert.equal(frameIndexAt(frames, 99), -1);
  assert.equal(frameIndexAt(frames, 100), 0);
  assert.equal(frameIndexAt(frames, 250), 2);
  assert.equal(frameIndexAt(frames, 999), 3);
});
test('audio clock is map seconds and mod speed is applied once', () => {
  assert.equal(playbackRate(1.5, 0.75), 1.125);
  assert.equal(playbackRate(1, 1), 1);
  assert.equal(playableDuration(120, 80), 80);
  assert.equal(playableDuration(80, 120), 80);
  assert.equal(playableDuration(80, null), 0);
});
test('loop is half-open and empty or disabled ranges do not seek', () => {
  assert.equal(loopTarget(1, 2, 4, true), 2);
  assert.equal(loopTarget(2, 2, 4, true), null);
  assert.equal(loopTarget(4, 2, 4, true), 2);
  assert.equal(loopTarget(4, 2, 4, false), null);
  assert.equal(loopTarget(4, 4, 4, true), null);
});

test('cursor interpolation never alters or invents raw snapshots', async () => {
  const { cursorAt, pressEdges } = await import('./playback.ts');
  const frames = [{ time_ms: 100, x: 0, y: 10, keys: 0 }, { time_ms: 200, x: 100, y: 30, keys: 4 }, { time_ms: 200, x: 120, y: 40, keys: 12 }];
  assert.equal(cursorAt(frames, 99), undefined);
  assert.deepEqual(cursorAt(frames, 150), { x: 50, y: 20 });
  assert.deepEqual(cursorAt(frames, 200), { x: 120, y: 40 });
  assert.deepEqual(cursorAt(frames, 300), { x: 120, y: 40 });
  assert.equal(pressEdges(frames, 1), 4);
  assert.equal(pressEdges(frames, 2), 8);
  assert.equal(frames[1].x, 100);
});
test('effective CS and AR produce map-space geometry and preempt', async () => {
  const { circleRadius, approachTime } = await import('./playback.ts');
  assert.ok(Math.abs(circleRadius(5) - 32) < 1e-9);
  assert.equal(approachTime(0), 1800);
  assert.equal(approachTime(5), 1200);
  assert.equal(approachTime(10), 450);
});
test('slider ball traverses distance, reverses and finishes on alternating ends', async () => {
  const { sliderPosition } = await import('./playback.ts');
  const path = [{ x: 0, y: 0 }, { x: 30, y: 0 }, { x: 30, y: 70 }];
  assert.deepEqual(sliderPosition(path, 0, 1000, 2, 250), { x: 30, y: 20 });
  assert.deepEqual(sliderPosition(path, 0, 1000, 2, 500), { x: 30, y: 70 });
  assert.deepEqual(sliderPosition(path, 0, 1000, 2, 1000), { x: 0, y: 0 });
  assert.equal(sliderPosition([], 0, 1, 1, 0), undefined);
});

test('software audio/render clock discrepancy is signed and rejects unavailable clocks', async () => {
  const { renderClockDifferenceMs } = await import('./playback.ts');
  assert.ok(Math.abs(renderClockDifferenceMs(10.025, 10) - 25) < 1e-9);
  assert.ok(Math.abs(renderClockDifferenceMs(2, 2.01) + 10) < 1e-9);
  assert.equal(renderClockDifferenceMs(NaN, 0), null);
});
