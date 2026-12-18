import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { approachTime, circleRadius, playbackRate } from '../../src/playback.ts';

const fixtures = JSON.parse(await readFile(new URL('./osu-standard.json', import.meta.url), 'utf8'));
const close = (actual, expected, message = '') => assert.ok(Math.abs(actual - expected) < 1e-10, `${message}: ${actual} != ${expected}`);

function hitWindows(od) {
  return { '300': 80 - 6 * od, '100': 140 - 8 * od, '50': 200 - 10 * od };
}

function arPreempt(ar) {
  return ar < 5 ? 1200 + 120 * (5 - ar) : ar > 5 ? 1200 - 150 * (ar - 5) : 1200;
}

function radius(cs) {
  return (54.4 - 4.48 * cs) * 1.00041;
}

function populationStdDev(values) {
  const mean = values.reduce((sum, value) => sum + value, 0) / values.length;
  return Math.sqrt(values.reduce((sum, value) => sum + (value - mean) ** 2, 0) / values.length);
}

function judgement(error, windows) {
  const abs = Math.abs(error);
  if (abs < Math.round(windows['300'])) return '300';
  if (abs < Math.round(windows['100'])) return '100';
  if (abs < Math.round(windows['50'])) return '50';
  return 'miss';
}

test('fixture set is self-contained and each vector points to a documented source', () => {
  assert.equal(fixtures.schemaVersion, 1);
  assert.match(fixtures.scope, /no vector claims to be an observed/i);
  assert.equal(Object.keys(fixtures.sources).length, 9);
  for (const [sourceId, source] of Object.entries(fixtures.sources)) {
    assert.ok(source.url.startsWith('https://'), sourceId);
    assert.ok(source.reviewedUtc || source.revision, `${sourceId} must be versioned or dated`);
    assert.ok(source.facts.length > 0, sourceId);
  }
  for (const group of Object.values(fixtures.independentVectors)) {
    for (const vector of group) {
      assert.ok(vector.id);
      assert.ok(vector.evidence.length > 0, vector.id);
      for (const sourceId of vector.evidence) assert.ok(fixtures.sources[sourceId], `${vector.id}: ${sourceId}`);
    }
  }
  assert.ok(fixtures.unverified.length >= 4);
});

test('CS, AR, OD, HR/EZ modifiers and base radius/preempt match pinned formula vectors', () => {
  const cases = fixtures.independentVectors.difficultyAndMods;
  const base = cases.find(({ id }) => id === 'base-od5');
  close(radius(base.input.cs), base.expected.circleRadiusOsuPixels, base.id);
  close(arPreempt(base.input.ar), base.expected.preemptMsMap, base.id);
  assert.deepEqual(hitWindows(base.input.od), base.expected.hitWindowsRawMs);
  for (const item of [cases.find(({ id }) => id === 'hard-rock-caps-and-mirror'), cases.find(({ id }) => id === 'easy-halves-difficulty-settings')]) {
    close(radius(item.expected.effectiveCs), item.expected.circleRadiusOsuPixels, item.id);
    close(arPreempt(item.expected.effectiveAr), item.expected.preemptMsMap, item.id);
    assert.deepEqual(hitWindows(item.expected.effectiveOd), item.expected.hitWindowsRawMs);
  }
  const hr = cases.find(({ id }) => id === 'hard-rock-caps-and-mirror');
  assert.deepEqual({ x: hr.input.object.x, y: 384 - hr.input.object.y }, hr.expected.playfieldObject);
  assert.equal(Math.min(10, 8 * 1.4), hr.expected.effectiveOd);
  const ez = cases.find(({ id }) => id === 'easy-halves-difficulty-settings');
  assert.equal(ez.input.cs / 2, ez.expected.effectiveCs);
  assert.equal(ez.input.ar / 2, ez.expected.effectiveAr);
  assert.equal(ez.input.od / 2, ez.expected.effectiveOd);
});

test('production playback geometry is compared with the reference and known radius mismatch is explicit', () => {
  const cases = fixtures.independentVectors.difficultyAndMods;
  const base = cases.find(({ id }) => id === 'base-od5');
  const hr = cases.find(({ id }) => id === 'hard-rock-caps-and-mirror');
  assert.equal(approachTime(base.input.ar), base.expected.preemptMsMap);
  assert.equal(approachTime(hr.expected.effectiveAr), hr.expected.preemptMsMap);
  close(circleRadius(base.expected.effectiveCs), 32, 'production CS5 radius');
  close(circleRadius(hr.expected.effectiveCs), 9.6, 'production HR CS10 radius');
  close(base.expected.circleRadiusOsuPixels - circleRadius(base.expected.effectiveCs), 0.01312, 'base reference minus production radius');
  close(hr.expected.circleRadiusOsuPixels - circleRadius(hr.expected.effectiveCs), 0.003936, 'HR reference minus production radius');
  assert.equal(playbackRate(hr.input.rate, 1), 1);
  assert.equal(playbackRate(1.5, 1), 1.5);
  assert.equal(playbackRate(0.75, 1), 0.75);
});

test('DT/HT time and timing windows use explicit playback rates', () => {
  const v = fixtures.independentVectors.difficultyAndMods.find(({ id }) => id === 'dt-and-ht-map-time');
  const { objectTimeMapMs, rates, ar, od } = v.input;
  const e = v.expected;
  close(objectTimeMapMs / rates.DT, e.dtObjectTimeRealMs);
  close(objectTimeMapMs / rates.HT, e.htObjectTimeRealMs);
  const mapPreempt = arPreempt(ar);
  close(mapPreempt, e.basePreemptMsMap);
  close(mapPreempt / rates.DT, e.dtPreemptMsReal);
  close(mapPreempt / rates.HT, e.htPreemptMsReal);
  close(arPreempt(e.dtPerceivedAr), e.dtPerceivedArNominalPreemptMs);
  close(arPreempt(e.htPerceivedAr), e.htPerceivedArNominalPreemptMs);
  const base = hitWindows(od);
  for (const grade of Object.keys(base)) {
    close(base[grade] / rates.DT, e.dtHitWindowsRawMs[grade]);
    close(base[grade] / rates.HT, e.htHitWindowsRawMs[grade]);
  }
});

test('synthetic .osu circle/slider/spinner syntax preserves independent expected fields', () => {
  const v = fixtures.independentVectors.objectAndJudgementCases.find(({ id }) => id === 'osu-file-object-kinds');
  const [cx, cy, ct, ctype] = v.input.circle.split(',');
  const [sx, sy, st, stype, , curve, spans, length] = v.input.slider.split(',');
  const [px, py, pt, ptype, , endTime] = v.input.spinner.split(',');
  assert.deepEqual({ x: +cx, y: +cy, timeMsAudioRelative: +ct, kind: +ctype === 1 ? 'circle' : 'unknown' }, v.expected.circle);
  assert.deepEqual({ x: +sx, y: +sy, timeMsAudioRelative: +st, kind: +stype === 2 ? 'slider' : 'unknown', curve: curve[0], spanCount: +spans, lengthOsuPixels: +length }, v.expected.slider);
  assert.deepEqual({ x: +px, y: +py, timeMsAudioRelative: +pt, kind: +ptype === 8 ? 'spinner' : 'unknown', endTimeMsAudioRelative: +endTime }, v.expected.spinner);
});

test('OD5 errors use strict rounded hit-window boundaries and do not infer client events', () => {
  const v = fixtures.independentVectors.objectAndJudgementCases.find(({ id }) => id === 'od5-circle-error-boundaries');
  const expected = v.expected.flooredMinusHalfWindowJudgements;
  assert.deepEqual(v.input.signedErrorMs.map(error => judgement(error, hitWindows(v.input.od))), expected);
  assert.deepEqual(expected, v.expected.nominalRoundedWindowJudgements);
  const missing = fixtures.independentVectors.objectAndJudgementCases.find(({ id }) => id === 'missing-tap-is-not-a-reconstructed-game-judgement');
  assert.equal(missing.expected.reconstructedTimingErrorMs, null);
  assert.equal(missing.expected.gameJudgement, null);
  assert.equal(missing.expected.miss, null);
});

test('slider, spinner, and UR vectors keep ruleset/version limits explicit', () => {
  const objects = fixtures.independentVectors.objectAndJudgementCases;
  const distinction = objects.find(({ id }) => id === 'slider-spinner-distinguishers');
  assert.equal(distinction.expected.spinnerClearRequirementSpinsPerSecond, 5);
  assert.equal(distinction.expected.actualSpinnerClear, null);
  assert.equal(distinction.expected.lazerSliderJudgement, null);

  const urCases = fixtures.independentVectors.unstableRate;
  const rateVector = urCases.find(({ id }) => id === 'stable-map-time-versus-lazer-real-time');
  const e = rateVector.expected;
  close(populationStdDev(rateVector.input.realTimeErrorsMs), e.populationStdDevMs);
  close(e.populationStdDevMs * 10, e.stableNmUr);
  close(e.stableNmUr * rateVector.input.rates.DT, e.stableDtMapTimeUr);
  close(e.stableNmUr * rateVector.input.rates.HT, e.stableHtMapTimeUr);
  close(e.stableNmUr, e.lazer2023_1130_or_laterUrRegardlessOfRate);
  const consistent = urCases.find(({ id }) => id === 'low-ur-does-not-imply-accuracy');
  close(populationStdDev(consistent.input.errorsMs), consistent.expected.populationStdDevMs);
  close(10 * consistent.expected.populationStdDevMs, consistent.expected.ur);
  assert.equal(consistent.expected.accuracyConclusion, null);
});
