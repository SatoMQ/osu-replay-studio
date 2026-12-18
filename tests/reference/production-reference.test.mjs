import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { approachTime, circleRadius, playbackRate, playableDuration, renderClockDifferenceMs } from '../../src/playback.ts';

const fixtures = JSON.parse(await readFile(new URL('./osu-standard.json', import.meta.url), 'utf8'));
const close = (actual, expected, label) => assert.ok(Math.abs(actual - expected) < 1e-10, `${label}: ${actual} != ${expected}`);

test('production playback timing and geometry are checked against the reference vectors', () => {
  const vectors = fixtures.independentVectors.difficultyAndMods;
  const base = vectors.find(({ id }) => id === 'base-od5');
  const hr = vectors.find(({ id }) => id === 'hard-rock-caps-and-mirror');
  const ez = vectors.find(({ id }) => id === 'easy-halves-difficulty-settings');

  assert.equal(approachTime(base.input.ar), base.expected.preemptMsMap);
  assert.equal(approachTime(hr.expected.effectiveAr), hr.expected.preemptMsMap);
  assert.equal(approachTime(ez.expected.effectiveAr), ez.expected.preemptMsMap);
  // Production uses the nominal CS formula; the reference separately applies
  // the legacy widescreen correction, so retain the known delta explicitly.
  close(circleRadius(base.input.cs), 32, 'production CS5 radius');
  close(base.expected.circleRadiusOsuPixels - circleRadius(base.input.cs), 0.01312, 'base reference correction');
  close(circleRadius(hr.expected.effectiveCs), 9.6, 'production HR radius');
  close(hr.expected.circleRadiusOsuPixels - circleRadius(hr.expected.effectiveCs), 0.003936, 'HR reference correction');
});

test('production playback clock rate and duration respect DT/HT reference time domains', () => {
  const v = fixtures.independentVectors.difficultyAndMods.find(({ id }) => id === 'dt-and-ht-map-time');
  const { rates, objectTimeMapMs } = v.input;
  close(objectTimeMapMs / playbackRate(rates.DT, 1), v.expected.dtObjectTimeRealMs, 'DT real object time');
  close(objectTimeMapMs / playbackRate(rates.HT, 1), v.expected.htObjectTimeRealMs, 'HT real object time');
  close(approachTime(v.input.ar) / playbackRate(rates.DT, 1), v.expected.dtPreemptMsReal, 'DT real preempt');
  close(approachTime(v.input.ar) / playbackRate(rates.HT, 1), v.expected.htPreemptMsReal, 'HT real preempt');
  assert.equal(playableDuration(objectTimeMapMs, objectTimeMapMs / rates.DT), v.expected.dtObjectTimeRealMs);
  close(renderClockDifferenceMs(2, 1.5), 500, 'render clock difference');
});
