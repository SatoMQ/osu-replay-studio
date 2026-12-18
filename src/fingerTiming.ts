import type { InputEvent } from './analysis';

type FingerKey = 'K1' | 'K2';
type Endpoint = { key: FingerKey; frame: number; mapMs: number };
type Hold = { start: Endpoint; end: Endpoint };
type Transition = { from: Endpoint; to: Endpoint; intervalMs: number; alternated: boolean };
type Overlap = { k1: Hold; k2: Hold; startMapMs: number; endMapMs: number; durationMs: number };

export type FingerTiming = {
  transitions: Transition[];
  overlaps: Overlap[];
  ambiguousPressTimes: number;
  meanIntervalMs: number | null;
  alternated: number;
  repeated: number;
  alternationPercent: number | null;
  observedOverlapMs: number | null;
};

// The IPC stream is ordered by source frame. Its first frame establishes state,
// not an edge. A release without a recorded press cannot supply a hold, and a
// final press without a release is not extended to the end of the replay.
export function measureFingerTiming(events: readonly InputEvent[], clockRate: number): FingerTiming {
  const starts: Partial<Record<FingerKey, Endpoint>> = {};
  const holds: Record<FingerKey, Hold[]> = { K1: [], K2: [] };
  const transitions: Transition[] = [];
  let previous: Endpoint | null = null;
  let group: Endpoint | null = null;
  let groupSize = 0;
  let ambiguousPressTimes = 0, intervalSum = 0, alternated = 0;

  const flushPressTime = () => {
    if (!group) return;
    if (groupSize > 1) {
      // A shared timestamp supplies no strict temporal order for tapping.
      // Break adjacency rather than guessing an order or skipping over it.
      ambiguousPressTimes++;
      previous = null;
    } else {
      if (previous) {
        const intervalMs = (group.mapMs - previous.mapMs) / clockRate;
        const changed = previous.key !== group.key;
        transitions.push({ from: previous, to: group, intervalMs, alternated: changed });
        intervalSum += intervalMs;
        if (changed) alternated++;
      }
      previous = group;
    }
  };

  for (const event of events) {
    if (event.key !== 'K1' && event.key !== 'K2') continue;
    const { key } = event;
    const edge = { key, frame: event.frame_index, mapMs: event.time_ms };
    if (event.edge === 'press') {
      starts[key] = edge;
      if (group?.mapMs === edge.mapMs) groupSize++;
      else { flushPressTime(); group = edge; groupSize = 1; }
    } else {
      const start = starts[key];
      if (start) {
        holds[key].push({ start, end: edge });
        delete starts[key];
      }
    }
  }
  flushPressTime();

  const overlaps: Overlap[] = [];
  let overlapSum = 0;
  for (let i = 0, j = 0; i < holds.K1.length && j < holds.K2.length;) {
    const k1 = holds.K1[i], k2 = holds.K2[j];
    const startMapMs = Math.max(k1.start.mapMs, k2.start.mapMs);
    const endMapMs = Math.min(k1.end.mapMs, k2.end.mapMs);
    if (endMapMs > startMapMs) {
      const durationMs = (endMapMs - startMapMs) / clockRate;
      overlaps.push({ k1, k2, startMapMs, endMapMs, durationMs });
      overlapSum += durationMs;
    }
    if (k1.end.mapMs <= k2.end.mapMs) i++;
    if (k2.end.mapMs <= k1.end.mapMs) j++;
  }

  return {
    transitions, overlaps, ambiguousPressTimes, alternated,
    repeated: transitions.length - alternated,
    meanIntervalMs: transitions.length ? intervalSum / transitions.length : null,
    alternationPercent: transitions.length ? 100 * alternated / transitions.length : null,
    // If either bit lacks a complete hold, no overlap comparison is available.
    observedOverlapMs: holds.K1.length && holds.K2.length ? overlapSum : null,
  };
}
