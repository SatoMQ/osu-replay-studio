import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { drawSliderStroke, sliderBounds } from './sliderRender.ts';

test('extreme slider paths stay bounded without spreading path points onto the stack', () => {
  const path = Array(200000).fill({x: 20, y: 80});
  path.push({x: 900000, y: -900000});
  const box = sliderBounds(path, 32);
  assert.ok(box.width <= 1024 && box.height <= 1024);
  assert.ok(box.left <= -12 && box.top <= 48);
});

test('slider stroke is composed as one opaque joined canvas path', () => {
  const calls = [];
  const context = {
    lineCap: '', lineJoin: '', lineWidth: 0, strokeStyle: '', globalAlpha: 0.3,
    beginPath() { calls.push(['begin']); },
    moveTo(x, y) { calls.push(['move', x, y]); },
    lineTo(x, y) { calls.push(['line', x, y]); },
    stroke() { calls.push(['stroke', this.globalAlpha, this.lineWidth, this.lineCap, this.lineJoin]); },
  };
  drawSliderStroke(context, [{ x: 2, y: 3 }, { x: 20, y: 30 }, { x: 40, y: 4 }], 12, '#fff');
  assert.deepEqual(calls, [
    ['begin'], ['move', 2, 3], ['line', 20, 30], ['line', 40, 4],
    ['stroke', 1, 12, 'round', 'round'],
  ]);
});
