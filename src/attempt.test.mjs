import test from 'node:test';
import assert from 'node:assert/strict';
import {evaluateEntry} from './attempt.ts';

const series = (entry, middle=32) => [entry,20,31,middle,34,36,28,18].map((offset,i)=>({
  index:20+i,ms:10397+i*71+(i>0?1:0),offset,grade:offset===null?'miss':Math.abs(offset)>28?'100':'300'
}));
test('a more accurate entry alone did not resolve the four late 100s',()=>{
  assert.deepEqual(evaluateEntry(series(42),series(-4),[3,6]),{before:4,after:4,outcome:'insufficient'});
  assert.equal(evaluateEntry(series(42),series(-55),[3,6]).outcome,'unchanged');
  assert.equal(evaluateEntry(series(42),series(4,0),[3,6]).outcome,'fewer');
  assert.equal(evaluateEntry(series(42),series(4,55).map((n,i)=>i===3?{...n,grade:'50'}:n),[3,6]).outcome,'worse');
});
test('incomplete or misaligned measurements never imply progress',()=>{
  for(const b of [series(4,null),series(4).slice(1),series(4).reverse(),series(4).map(n=>({...n,ms:n.ms+1}))])
    assert.equal(evaluateEntry(series(42),b,[3,6]),null);
});
