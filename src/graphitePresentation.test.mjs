import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { densityBins, localTimingPoints, missEvents, playbackClockText, replayAccuracyText, timingPlot } from './graphitePresentation.ts';
test('the replay shell uses consistent local percent formatting and preserves unavailable values',()=>{
  assert.equal(replayAccuracyText(0.9218), '92,18\u00a0%');
  assert.equal(replayAccuracyText(0.9), '90,00\u00a0%');
  assert.equal(replayAccuracyText(0), '0,00\u00a0%');
  assert.equal(replayAccuracyText(null), '—');
  assert.equal(replayAccuracyText(undefined), '—');
  assert.equal(replayAccuracyText(Infinity), '—');
});
test('the clock rolls over the minute on display rounding',()=>{
  assert.equal(playbackClockText(59.96),'01:00.0');
  assert.equal(playbackClockText(69.91),'01:09.9');
  assert.equal(playbackClockText(NaN),'00:00.0');
});
test('density preserves counts at inclusive endpoints and excludes non-replay observations',()=>{
  assert.deepEqual(densityBins([0,24,25,100,-1,101,NaN],100,4),[2,1,0,1]);
  assert.deepEqual(densityBins([0,1],0,2),[0,0]);
});
test('miss marks only represent genuine dated Miss events',()=>{
  assert.deepEqual(missEvents([{result:'Miss',time:4},{result:'IgnoreMiss',time:5},{result:'Miss',time:-1},{result:'Miss',time:NaN}]),[{result:'Miss',time:4}]);
});
test('local timing plots use only accepted tap links and real input-clock offsets',()=>{
  const tap={offset_ms:0,offset_map_ms:7};
  assert.deepEqual(localTimingPoints([
    {time_ms:100,status:'reconstructed',tap},{time_ms:120,status:'ambiguous',tap},
    {time_ms:200,status:'unmatched',tap:null},{time_ms:300,status:'reconstructed',tap:{offset_ms:-3}},
  ]),[{startTime:100,timeOffset:0},{startTime:300,timeOffset:-3}]);
});
test('timing excludes null offsets but retains genuine zero, preserves signed range and samples across full duration',()=>{
  const plot=timingPlot([{startTime:0,timeOffset:0},{startTime:100,timeOffset:-77},{startTime:50,timeOffset:null}],100);
  assert.equal(plot.points,2); assert.equal(plot.limit,100); assert.match(plot.path,/M1\.00 46\.00/); assert.match(plot.path,/M299\.00 79\.88/);
  const long=timingPlot(Array.from({length:10000},(_,i)=>({startTime:i,timeOffset:3})),9999);
  assert.equal(long.points,10000); assert.ok(long.path.split('M').length<=901); assert.match(long.path,/M299\.00/);
  assert.equal(timingPlot([{startTime:0,timeOffset:2}],0).points,0);
});
