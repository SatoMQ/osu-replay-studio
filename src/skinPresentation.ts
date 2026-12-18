/** Prefer @2x, but use logical dimensions and fall back to 1x if decode fails. */
export function assetCandidates<T>(assets: Readonly<Record<string, T>>, base: string) {
  return ['@2x.png', '.png'].flatMap((suffix, index) => {
    const asset = assets[`${base}${suffix}`];
    return asset === undefined ? [] : [{ asset, resolution: index === 0 ? 2 : 1 }];
  });
}

/** Map size stays fixed; only the backing buffer follows the CSS width and DPI. */
export function playfieldResolution(cssWidth: number, devicePixelRatio: number, mapWidth: number): number | undefined {
  if (!Number.isFinite(cssWidth) || cssWidth <= 0) return undefined;
  const density = Number.isFinite(devicePixelRatio) && devicePixelRatio > 0 ? devicePixelRatio : 1;
  // Quantize upwards so dragging the analysis panel doesn't reallocate on every pixel.
  return Math.min(3, Math.max(0.5, Math.ceil(cssWidth * density / mapWidth * 4) / 4));
}

export function comboTint(index: number, colours: readonly number[]) {
  // Legacy skin.ini lists Combo1 last in playback, then wraps.
  return colours[(index + 1) % colours.length];
}

/** No judgement inference: derived purely from the map's outgoing repeat span. */
export function nextReverseEndpoint(spans: number, start: number, end: number, time: number): 'head' | 'tail' | null {
  if (spans < 2 || end <= start) return null;
  const span = Math.max(0, Math.floor((time - start) / (end - start) * spans));
  return span >= spans - 1 ? null : span % 2 === 0 ? 'tail' : 'head';
}

/** Evenly sample recorded segments in time without bridging large gaps. */
export function cursorTrailPoints<T extends { x: number; y: number; time_ms: number }>(
  frames: readonly T[], now: number, duration = 180, maxPoints = 28,
): { x: number; y: number; time_ms: number }[] {
  if (frames.length < 2 || duration <= 0 || maxPoints < 2) return [];
  const first = Math.max(now - duration, frames[0].time_ms);
  const last = Math.min(now, frames[frames.length - 1].time_ms);
  if (first >= last) return [];
  const points: { x: number; y: number; time_ms: number }[] = [];
  let index = 0;
  for (let i = 0; i < maxPoints; i++) {
    const time = first + (last - first) * i / (maxPoints - 1);
    while (index + 1 < frames.length && frames[index + 1].time_ms < time) index++;
    const a = frames[index], b = frames[index + 1];
    if (!b || b.time_ms <= a.time_ms || b.time_ms - a.time_ms > 80) continue;
    const weight = (time - a.time_ms) / (b.time_ms - a.time_ms);
    points.push({ x: a.x + (b.x - a.x) * weight, y: a.y + (b.y - a.y) * weight, time_ms: time });
  }
  return points;
}

/** The active textures outlive in-flight loads; detached textures never remain
 * referenced by pooled sprites after they have been destroyed. */
export class SkinSlot<T extends { destroy: () => void }> {
  current: T | null = null;
  replace(next: T | null, detach: () => void) {
    if (next === this.current) return;
    const previous = this.current;
    detach();
    this.current = next;
    previous?.destroy();
  }
}

// Measure ink once during skin load. Some legacy skins use almost transparent,
// very wide suffixes to position unrelated decorations in the original HUD.
export function inkBounds(pixels: Uint8ClampedArray, width: number, height: number) {
  let left = width, top = height, right = -1, bottom = -1;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      if (pixels[(y * width + x) * 4 + 3] < 16) continue;
      left = Math.min(left,x);
      right = Math.max(right,x);
      top = Math.min(top,y);
      bottom = Math.max(bottom,y);
    }
  }
  return right < left ? undefined : {x:left,y:top,width:right-left+1,height:bottom-top+1};
}

export function hasReadableInk(pixels: Uint8ClampedArray, minimumAlpha = 16) {
  for (let i = 3; i < pixels.length; i += 4) {
    if (pixels[i] >= minimumAlpha) return true;
  }
  return false;
}

type Glyph = {width:number; height:number};
export function hudLayout(value: string, resolve: (char:string) => Glyph | undefined, overlap: number, width: number) {
  const digits = Array.from('0123456789', resolve).filter((g):g is Glyph => !!g);
  const median = (values: number[]) => values.sort((a,b) => a-b)[Math.floor(values.length/2)];
  const reference = median(digits.map(g => g.height)) || 20;
  // Fixed advance for digits keeps the score steady. Trimmed bearings already
  // account for most positive skin overlap. Never let adjacent ink collide.
  const gap = Math.min(.25, Math.max(.07, .13 - overlap/reference)) * 20;
  const advance = Math.min(20, Math.max(10, (median(digits.map(g => g.width)) || 12) / reference * 20));
  const items = Array.from(value, char => {
    const glyph = resolve(char);
    const dot = char === '.';
    const digit = /[0-9]/.test(char);
    const maxWidth = digit ? advance : dot ? 7 : char === 'x' ? 45 : 24;
    const target = dot ? 5 : char === 'x' ? 15 : 20;
    const scale = glyph ? Math.min(target/glyph.height, maxWidth/glyph.width) : 1;
    const size = glyph ? glyph.width*scale : dot ? 6 : char === '%' ? 20 : 13;
    const fallback = !glyph || glyph.height*scale < target*.58;
    return { char, fallback, scale, width: digit ? Math.max(advance, fallback ? 13 : size) : fallback ? (dot ? 6 : char === '%' ? 20 : 13) : size };
  });
  const total = items.reduce((sum,g) => sum + g.width + gap, -gap);
  const fit = Math.min(1, width / total);
  let x = -total/2;
  return items.map(g => {
    const center = (x + g.width/2)*fit;
    x += g.width+gap;
    return { ...g, x:center, y:g.char === '.' && !g.fallback ? 7.5*fit : 0, scale:g.scale*fit, fontSize:24*fit };
  });
}
