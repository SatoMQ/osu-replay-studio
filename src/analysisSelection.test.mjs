import test from 'node:test';
import assert from 'node:assert/strict';
import { practiceLoop, eventAddress, outsideLoop, patternOptions } from './analysisSelection.ts';
import * as scope from './coachSession.ts';
import * as selection from './analysisSelection.ts';

test('selection invalidates only an unsent live preview, never an in-flight request', () => {
  assert.equal(scope.invalidatesPreview('moment', false, 'send', true), false);
  assert.equal(scope.invalidatesPreview('object', false, 'prepare', false), true);
  assert.equal(scope.invalidatesPreview('object', false, null, true), true);
  assert.equal(scope.invalidatesPreview('moment', true, null, true), false);
  assert.equal(scope.invalidatesPreview('map', false, null, true), false);
});

test('a comparison entered from a slider returns to A and an analogue-only answer repeats B', () => {
  const a={indices:[20,27],start_ms:10397,end_ms:10895};
  assert.deepEqual(selection.returnToPattern(a,17,8706),{index:20,ms:10397});
  assert.deepEqual(selection.returnToPattern(a,22,10549),{index:22,ms:10549});
  assert.equal(selection.repeatAnalogue([], [{index:36}], null),true);
  assert.equal(selection.repeatAnalogue([{index:20}], [{index:36}], 20),false);
});

test('ask about this keeps the captured object or moment while playback moves', () => {
  assert.deepEqual(scope.focusScope('moment', {index:null, ms:8558}, null,15600,18000), {kind:'moment', time_ms:8558});
  assert.deepEqual(scope.focusScope('object', {index:17, ms:8706}, 36,14947,18000), {kind:'object', object_index:17});
  assert.deepEqual(scope.focusScope('moment', undefined, null,15600,18000), {kind:'moment', time_ms:15600});
  assert.equal(scope.focusScope('object', undefined, null,0,18000), null);
});

test('a focused pattern beyond the dropdown limit remains selectable without exposing unknowns', () => {
  const patterns = Array.from({length:1005}, (_,i) => ({pattern_type:'stream', start_index:i*8, end_index:i*8+7}));
  patterns[1003].pattern_type = 'unknown';
  const choices = patternOptions(patterns, '8032:8039');
  assert.equal(choices.length,1000);
  assert.equal(choices.at(-1),patterns[1004]);
  assert.ok(!patternOptions(patterns,'8024:8031').includes(patterns[1003]));
});

test('review keeps the root at a different map timestamp independent of playback speed', () => {
  for (const ms of [8425,8442,8550,8706]) assert.deepEqual(eventAddress(17,ms,18,9000),{index:17,ms});
  assert.equal(eventAddress(18,8550,18,9000),null);
  assert.equal(eventAddress(17,Infinity,18,9000),null);
  assert.equal(outsideLoop(14000, [9,11]),true);
  assert.equal(outsideLoop(11000, [9,11]),true);
  assert.equal(outsideLoop(10000, [9,11]),false);
});
test('loop has half-second lead-in and never substitutes silence for missing audio', () => {
  assert.deepEqual(practiceLoop(10397,10895,18),[9.897,11.395]);
  assert.deepEqual(practiceLoop(40,10895,11),[0,11]);
  for (const duration of [null,0,10.8]) assert.equal(practiceLoop(10397,10895,duration),null);
  assert.equal(practiceLoop(50,50,30),null);
});
