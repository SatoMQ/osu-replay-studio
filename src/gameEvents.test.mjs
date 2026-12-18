import test from 'node:test';
import assert from 'node:assert/strict';
import { actions, candidates, sampleFiles, lowerBound } from './gameEvents.ts';

test('lazer actions combine overlapping keyboard and mouse bits without double presses', () => {
  const frames = [0,1,5,4,0,2,0].map((keys, i) => ({ keys, time_ms: i*10 }));
  assert.deepEqual(actions(frames.map(f => ({...f, time_ms:f.time_ms-20})), 1, 35), [{count:0,mean:null},{count:1,mean:null}]);
  assert.deepEqual(actions(frames, 2), [{count:1,mean:15},{count:1,mean:5}]);
  assert.deepEqual(actions(frames.slice(1,6), 1), [{count:0,mean:null},{count:1,mean:null}]);
});
test('seek includes simultaneous judgements and skips earlier events', () => {
  const e = [10,30,30,80].map(time => ({time}));
  assert.equal(lowerBound(e,30),1);
  assert.equal(lowerBound(e,31),3);
  assert.equal(lowerBound(e,90),4);
});
test('sample lookup preserves official order, bank index and custom extensions', () => {
  assert.deepEqual(candidates(['Gameplay/Soft-HitClap2','Custom.WAV']),
    ['soft-hitclap2.wav','soft-hitclap2.mp3','soft-hitclap2.ogg','custom.wav']);
});

test('numbered samples never borrow unnumbered map sounds or numbered skin sounds', () => {
  const sample = {names:['Gameplay/soft-hitclap2','Gameplay/soft-hitclap','Gameplay/hitclap'],suffix:'2',universal:'hitclap'};
  assert.deepEqual(sampleFiles(sample,true), candidates(['soft-hitclap2','hitclap']));
  assert.deepEqual(sampleFiles(sample,false), candidates(['soft-hitclap','hitclap']));
  assert.deepEqual(sampleFiles({...sample,useBeatmapSamples:false},true), []);
});

import { emptyAudio, resolveSample, soundEvents } from './gameEvents.ts';

test('bank and additions resolve independently, map is optional, silence is final', () => {
  for (const bank of ['normal','soft','drum']) {
    for (const effect of ['hitnormal','hitwhistle','hitfinish','hitclap','slidertick','sliderslide','sliderwhistle']) {
      const file = bank + '-' + effect;
      const sample = {names:['Gameplay/' + file, 'Gameplay/' + effect], volume:55};
      const map = new Map([[file + '.ogg', 1]]);
      const skin = new Map([[file + '.wav', 0],[effect + '.wav', 3]]);
      assert.equal(resolveSample(sample,map,skin,false,true).buffer,1);
      assert.equal(resolveSample(sample,map,skin,true,true).buffer,0);
      assert.equal(resolveSample({...sample,useBeatmapSamples:false},map,skin,false,true).buffer,0);
      skin.set(file + '.wav',null);
      assert.equal(resolveSample(sample,map,skin,true,true).buffer,null);
      skin.delete(file + '.wav');
      assert.equal(resolveSample(sample,map,skin,true,true).buffer,3);
      assert.equal(resolveSample({...sample,isLayered:true},map,skin,true,false).buffer,null);
    }
  }
  assert.equal(resolveSample({names:['Gameplay/soft-sliderslide']},new Map(),new Map(),true,true).buffer,null);
});

test('zero bytes and valid WAV without frames are intentional silence', () => {
  assert.ok(emptyAudio(new ArrayBuffer(0)));
  const wav = new Uint8Array(44);
  for (const [pos,tag] of [[0,'RIFF'],[8,'WAVEfmt '],[36,'data']]) wav.set(new TextEncoder().encode(tag),pos);
  wav[16] = 16;
  assert.ok(emptyAudio(wav.buffer));
  wav[40] = 1;
  assert.equal(emptyAudio(wav.buffer),false);
  assert.equal(emptyAudio(new ArrayBuffer(8)),false);
});

test('a tracked slide starts once per interval, keeping simultaneous additions and separate objects', () => {
  const events = soundEvents([
    {time:100,objectIndex:1,samples:['normal','clap']},
    {time:100,objectIndex:2,samples:['normal']},
    {time:380,objectIndex:1,samples:[]},
    {time:410,objectIndex:1,samples:['tail'],loops:[{start:100,end:305,samples:['slide','whistle']},{start:330,end:410,samples:['slide']}]}
  ]);
  assert.deepEqual(events.flatMap(e => e.samples), ['normal','clap','normal','slide','whistle','slide','tail']);
});
