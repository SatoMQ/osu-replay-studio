export type TimedFrame = { time_ms: number };

// Replay frames are ordered snapshots; no position is assumed before the first.
export function frameIndexAt(frames: TimedFrame[], timeMs: number): number {
  let low = 0, high = frames.length;
  while (low < high) {
    const middle = Math.floor((low + high) / 2);
    if (frames[middle].time_ms <= timeMs) low = middle + 1; else high = middle;
  }
  return low - 1;
}

export function playbackRate(clockRate: number, userRate: number): number {
  return clockRate * userRate;
}

export function playableDuration(mapDuration: number, audioDuration: number | null): number {
  return audioDuration === null ? 0 : Math.min(Math.max(0, mapDuration), Math.max(0, audioDuration));
}

export function loopTarget(time: number, start: number, end: number, enabled: boolean): number | null {
  return enabled && end > start && (time < start || time >= end) ? start : null;
}

export type Point = { x: number; y: number };
export type PositionFrame = TimedFrame & Point;

// The raw snapshots remain unchanged; only the displayed cursor is interpolated.
export function cursorAt(frames: PositionFrame[], timeMs: number): Point | undefined {
  const index = frameIndexAt(frames, timeMs);
  if (index < 0) return undefined;
  const current = frames[index], next = frames[index + 1];
  if (!next || next.time_ms <= current.time_ms) return { x: current.x, y: current.y };
  const t = Math.max(0, Math.min(1, (timeMs - current.time_ms) / (next.time_ms - current.time_ms)));
  return { x: current.x + (next.x - current.x) * t, y: current.y + (next.y - current.y) * t };
}

export function pressEdges(frames: (TimedFrame & { keys: number })[], index: number): number {
  return index < 0 ? 0 : frames[index].keys & ~(frames[index - 1]?.keys ?? 0);
}

export function circleRadius(cs: number): number { return 54.4 - 4.48 * cs; }
export function approachTime(ar: number): number { return ar < 5 ? 1800 - 120 * ar : 1200 - 150 * (ar - 5); }

// Traverse the supplied polyline by distance, reversing on alternate spans.
export function sliderPosition(path: Point[], start: number, end: number, spans: number, time: number): Point | undefined {
  if (!path.length) return undefined;
  const count = Math.max(1, Math.floor(spans));
  const progress = end > start ? Math.max(0, Math.min(1, (time - start) / (end - start))) * count : count;
  const span = Math.min(count - 1, Math.floor(progress));
  let fraction = progress - span;
  if (span % 2) fraction = 1 - fraction;
  const lengths = path.slice(1).map((point, i) => Math.hypot(point.x - path[i].x, point.y - path[i].y));
  let distance = lengths.reduce((sum, length) => sum + length, 0) * fraction;
  for (let i = 0; i < lengths.length; i++) {
    if (distance <= lengths[i] && lengths[i] > 0) {
      const t = distance / lengths[i];
      return { x: path[i].x + (path[i + 1].x - path[i].x) * t, y: path[i].y + (path[i + 1].y - path[i].y) * t };
    }
    distance -= lengths[i];
  }
  return path[path.length - 1];
}

// Signed software clock difference at scene update, in map milliseconds. This does
// not measure DAC latency, display scan-out, or physical audiovisual synchrony.
export function renderClockDifferenceMs(audioSeconds: number, renderedSeconds: number): number | null {
  return Number.isFinite(audioSeconds) && Number.isFinite(renderedSeconds)
    ? (audioSeconds - renderedSeconds) * 1000 : null;
}
