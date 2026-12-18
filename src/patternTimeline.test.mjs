import test from 'node:test';
import assert from 'node:assert/strict';
import { performanceTimeline } from './patternTimeline.ts';

test('transitions need a recognised shared endpoint, slider and missed object remain addressable', () => {
  const patterns = ['jump','triple','unknown'].map((pattern_type,i) => ({
    pattern_type, start_index:i, end_index:i+1, start_time_ms:i*100, end_time_ms:i*100+100,
  }));
  const objects = ['Great','Ok','Miss','Great','Meh'].map((result,objectIndex) => ({
    result, objectIndex, timeOffset: result === 'Miss' ? null : -10,
  }));
  const rows = performanceTimeline({patterns, gameplay:{reconstructed:{objects}}},
    [...objects.slice(0,4), {kind:'slider',time_ms:500,end_time_ms:900}]);
  const mixed = rows.filter(r=>r.pattern_type === 'mixed');
  assert.equal(mixed.length,1);
  assert.deepEqual([mixed[0].focus,mixed[0].mean,mixed[0].misses],[2,-10,1]);
  assert.equal(rows.at(-1).pattern_type,'slider');
  assert.equal(rows.at(-1).end_time_ms,900);
  assert.equal(patterns.length,3);
});
