import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { assetCandidates, comboTint, hasReadableInk, hudLayout, inkBounds, nextReverseEndpoint, playfieldResolution, SkinSlot } from './skinPresentation.ts';

test('backing density fits CSS dimensions and 125% DPI without changing map coordinates', () => {
  assert.equal(playfieldResolution(0, 1.25, 512), undefined);
  assert.equal(playfieldResolution(512, 1.25, 512), 1.25);
  assert.equal(playfieldResolution(500, 1.25, 512), 1.25);
  assert.equal(playfieldResolution(519, 1.25, 512), 1.5);
  assert.equal(playfieldResolution(1900, 2, 512), 3);
});

test('2x variants preserve logical dimensions and fall back to original assets', () => {
  const assets = { 'cursor@2x.png': { width: 96 }, 'cursor.png': { width: 48 }, 'approachcircle.png': { width: 128 } };
  const cursor = assetCandidates(assets, 'cursor');
  assert.deepEqual(cursor.map(({ resolution }) => resolution), [2, 1]);
  assert.deepEqual(cursor.map(({ asset, resolution }) => asset.width / resolution), [48, 48]);
  assert.equal(assetCandidates(assets, 'approachcircle')[0].resolution, 1);
  assert.deepEqual(assetCandidates(assets, 'missing'), []);
});

test('HUD glyph layout stays inside its viewport when skin glyph metrics vary', () => {
  const glyphs = new Map([
    ['0', { width: 40, height: 60 }], ['1', { width: 18, height: 60 }],
    ['2', { width: 42, height: 60 }], ['.', { width: 8, height: 20 }],
    ['%', { width: 50, height: 60 }],
  ]);
  const layout = hudLayout('012.50%', char => glyphs.get(char), 30, 148);
  assert.equal(layout.length, 7);
  for (const item of layout) {
    const renderedWidth = (glyphs.get(item.char)?.width ?? item.width) * item.scale;
    assert.ok(item.x - renderedWidth / 2 >= -74 - 1e-6);
    assert.ok(item.x + renderedWidth / 2 <= 74 + 1e-6);
  }
  assert.ok(layout.every(item => Number.isFinite(item.x) && Number.isFinite(item.scale)));
});

test('transparent HUD padding is excluded from measured ink bounds', () => {
  const pixels = new Uint8ClampedArray(5 * 4 * 4);
  pixels[(1 * 5 + 2) * 4 + 3] = 255;
  pixels[(2 * 5 + 3) * 4 + 3] = 255;
  assert.deepEqual(inkBounds(pixels, 5, 4), { x: 2, y: 1, width: 2, height: 2 });
  assert.equal(inkBounds(new Uint8ClampedArray(5 * 4 * 4), 5, 4), undefined);
});

test('near-invisible HUD glyphs fall back to readable text', () => {
  const faintPercent = new Uint8ClampedArray(8 * 8 * 4);
  faintPercent[(4 * 8 + 4) * 4 + 3] = 1;
  assert.equal(hasReadableInk(faintPercent), false);
  faintPercent[(4 * 8 + 4) * 4 + 3] = 64;
  assert.equal(hasReadableInk(faintPercent), true);
});

test('legacy combo palette begins on Combo2 and wraps to Combo1', () => {
  const palette = [0xffab00, 0x008800, 0x0000aa];
  assert.deepEqual([0, 1, 2, 3].map((index) => comboTint(index, palette)), [palette[1], palette[2], palette[0], palette[1]]);
  assert.equal(comboTint(4, [palette[0]]), palette[0]);
});

test('reverse indicator alternates by span and disappears on the final span', () => {
  const reverse = (time) => nextReverseEndpoint(3, 1000, 4000, time);
  assert.deepEqual([999, 1000, 1999, 2000, 2999, 3000, 4000].map(reverse), ['tail', 'tail', 'tail', 'head', 'head', null, null]);
  assert.equal(nextReverseEndpoint(1, 0, 3000, 1500), null);
  assert.equal(nextReverseEndpoint(3, 3000, 3000, 3000), null);
});

test('skin resources detach before destruction and identical swaps are ignored', () => {
  const slot = new SkinSlot();
  const events = [];
  const first = { destroy: () => events.push('destroy first') };
  const last = { destroy: () => events.push('destroy last') };
  const detach = () => events.push('detach');
  slot.replace(first, detach);
  assert.equal(slot.current, first);
  slot.replace(first, detach);
  slot.replace(last, detach);
  assert.equal(slot.current, last);
  slot.replace(null, detach);
  slot.replace(null, detach);
  assert.equal(slot.current, null);
  assert.deepEqual(events, ['detach', 'detach', 'destroy first', 'detach', 'destroy last']);
});
test('cursor trail interpolates bounded points and does not bridge missing frames', async () => {
  const { cursorTrailPoints } = await import('./skinPresentation.ts');
  const points = cursorTrailPoints([
    { time_ms: 0, x: 0, y: 0 },
    { time_ms: 50, x: 50, y: 100 },
    { time_ms: 200, x: 200, y: 0 },
    { time_ms: 250, x: 250, y: 100 },
  ], 250, 250, 11);
  assert.ok(points.length <= 11);
  assert.ok(points.some(point => point.time_ms === 25 && point.x === 25 && point.y === 50));
  assert.ok(points.every(point => point.time_ms <= 50 || point.time_ms >= 200));
});
