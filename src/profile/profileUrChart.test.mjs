import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { profileUrChart, timeAxis } from './profileUrChart.ts';

const t = new Date(2026, 11, 12, 14).getTime();

test('UR points use elapsed play time, not sequence or equal spacing', () => {
  const chart = profileUrChart([{at:t+300_000, ur:140},{at:t,ur:151},{at:t+60_000,ur:149}]);
  assert.deepEqual(chart.points.map(p=>p.x), [0,20,100]);
  assert.deepEqual(chart.time.ticks.map(p=>p.x),[0,50,100]);
  assert.match(chart.time.ticks[0].label,/14:00/);
  assert.match(chart.time.ticks.at(-1).label,/14:05/);
  assert.match(chart.time.hint,/местное время/);
  assert.equal(chart.count,3);
});

test('same timestamp never implies a fake chronology or motion', () => {
  const chart = profileUrChart([{at:t,ur:139},{at:t,ur:140},{at:t,ur:139}]);
  assert.equal(chart.count,3);
  assert.equal(chart.sameInstant,true);
  assert.deepEqual(chart.points.map(({x,count})=>[x,count]),[[50,2],[50,1]]);
  assert.deepEqual(chart.lines,[]);
  assert.deepEqual(chart.time.ticks.map(p=>p.x),[50]);
  const near=profileUrChart([{at:t-5,ur:120},{at:t,ur:130},{at:t,ur:140},{at:t+5,ur:122}]);
  assert.deepEqual(near.lines,[]); // no joining or arbitrary ordering through an ambiguous timestamp
});

test('rounded Y scale includes all points, zero is real, tiny jitter is not exaggerated', () => {
  for(const sample of [[0,0],[100,100],[150,150.01],[3,80],[139.61,151.75]]) {
    const chart=profileUrChart(sample.map((ur,i)=>({at:t+i*1000,ur})));
    assert.ok(chart.yTicks.length>=2 && chart.yTicks.length<=6);
    assert.ok(chart.yTicks[0].value>=0 && chart.yTicks[0].value<=Math.min(...sample));
    assert.ok(chart.yTicks.at(-1).value>=Math.max(...sample));
    assert.ok(chart.yTicks.at(-1).value-chart.yTicks[0].value>=10);
    assert.ok(chart.points.every(p=>Number.isFinite(p.y)&&p.y>=0&&p.y<=100));
  }
  assert.equal(profileUrChart([{at:NaN,ur:9},{at:1,ur:-1},{at:8.7e15,ur:40},{at:t,ur:Infinity}]),null);
});

test('axis disambiguates milliseconds, local dates and year boundaries', () => {
  const tight=timeAxis(t+121,t+123);
  assert.equal(new Set(tight.ticks.map(p=>p.label)).size,3);
  assert.match(tight.ticks[0].label,/121$/);
  const start=new Date(2026,11,30,22).getTime(), end=new Date(2027,0,4,22).getTime();
  const crossYear=timeAxis(start,end);
  assert.match(crossYear.ticks[0].label,/2026/);
  assert.match(crossYear.ticks.at(-1).label,/2027/);
  const midnight=timeAxis(new Date(2026,11,12,23,59).getTime(),new Date(2026,11,13,0,1).getTime());
  assert.notEqual(midnight.ticks[0].label,midnight.ticks.at(-1).label);
});

test('repeated local time at DST fallback remains unambiguous', async () => {
  const old=process.env.TZ;
  try {
    process.env.TZ='America/New_York';
    const {timeAxis:axis}=await import('./profileUrChart.ts?ny');
    const ticks=axis(Date.parse('2026-11-01T05:30:00Z'),Date.parse('2026-11-01T06:30:00Z')).ticks;
    assert.match(ticks[0].label,/01:30 UTC−4/);
    assert.match(ticks.at(-1).label,/01:30 UTC−5/);
  } finally { if(old===undefined) delete process.env.TZ; else process.env.TZ=old; }
});
