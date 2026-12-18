import test from 'node:test';
import assert from 'node:assert/strict';
import { timingNotes } from './visualEvidence.ts';
import fixture from '../tests/reference/visual-v1.json' with { type: 'json' };

test('note navigation preserves root identity, missing offsets and scope', () => {
  const objects = [10, 20, 20, 30].map(time_ms => ({ time_ms }));
  const series = {indices:[1,3], start_ms:20, end_ms:30, offset_ms:[-1,null,3], grades:['300','miss','100']};
  const notes = timingNotes(series, objects, [20,30]);
  assert.deepEqual(timingNotes(fixture.incomplete,objects,[20,30]),[]);
  assert.deepEqual(notes.map(n => [n.index,n.ms,n.offset]), [[1,20,-1],[2,20,null],[3,30,3]]);
  assert.deepEqual(timingNotes(series,objects,[20,29]),[]);
  assert.deepEqual(timingNotes({...series, grades:['300']},objects,[20,30]),[]);
  assert.deepEqual(timingNotes({...series,indices:[0,2]},objects,[10,30]),[]);
});
