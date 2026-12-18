import test from 'node:test';
import assert from 'node:assert/strict';
import { coachProvider, coachProviderLabel, localCoachSettings, segmentScope, validQuestion, validRange } from './coachSession.ts';

test('questions respect the native UTF-8 byte limit and control-character rules', () => {
  assert.equal(validQuestion('  тайминг?\nещё вопрос\t  '), true);
  assert.equal(validQuestion(' '), false);
  assert.equal(validQuestion('а'.repeat(1000)), true);
  assert.equal(validQuestion('а'.repeat(1001)), false);
  assert.equal(validQuestion('вопрос\u0000скрытый текст'), false);
  assert.equal(validQuestion('вопрос\u0085скрытый текст'), false);
});

test('coach scopes validate finite absolute map time and reject unavailable ranges', () => {
  assert.deepEqual(segmentScope('0', '1.5', 1500), { kind: 'segment', start_ms: 0, end_ms: 1500 });
  for (const [start, end] of [['', '1'], ['0', ''], ['0', '0'], ['2', '1'], ['0', 'NaN'], ['-1', '1'], ['0', '2']]) {
    assert.equal(segmentScope(start, end, 1500), null);
  }
  assert.equal(validRange(1500, 1500, 1500), true);
  assert.equal(validRange(0, 1501, 1500), false);
  assert.equal(validRange(0, 1500, Infinity), false);
});

test('local provider configuration never includes URL, model or auth data', () => {
  assert.deepEqual(coachProvider({ ...localCoachSettings, model: 'unused', baseUrl: 'ignored' }), { kind: 'local' });
  assert.equal(coachProviderLabel({ ...localCoachSettings, baseUrl: 'ignored' }), 'Локальные измерения · без сети');
});

test('network providers encode only the explicit destination and chosen model', () => {
  assert.deepEqual(coachProvider({ kind: 'open_ai', model: ' model ', baseUrl: 'ignored' }), { kind: 'open_ai', model: 'model' });
  assert.deepEqual(coachProvider({ kind: 'compatible', model: ' model ', baseUrl: 'http://127.0.0.1:8080/v1' }),
    { kind: 'compatible', model: 'model', base_url: 'http://127.0.0.1:8080/v1' });
});
