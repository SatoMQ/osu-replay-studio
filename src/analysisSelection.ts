export type Address = { index: number; ms: number };

type PatternRange = { indices: [number,number]; start_ms: number; end_ms: number };

export function returnToPattern(a: PatternRange, index: number | null, ms: number) {
  const [first,last] = a.indices;
  if (ms < a.start_ms || ms > a.end_ms) return { index:first, ms:a.start_ms };
  return { index:index != null && index >= first && index <= last ? index : null, ms };
}

export function repeatAnalogue(a: {index:number}[], b: {index:number}[], selected: number | null) {
  return b.length > 0 && (!a.length || b.some(note => note.index === selected));
}

export function patternOptions<T extends { pattern_type: string; start_index: number; end_index: number }>(patterns: readonly T[], id: string) {
  const options = patterns.filter(p => p.pattern_type !== 'unknown');
  const index = options.findIndex(p => `${p.start_index}:${p.end_index}` === id);
  return index >= 1000 ? [...options.slice(0, 999), options[index]] : options.slice(0, 1000);
}

export function eventAddress(index: number, ms: number, count: number, durationMs: number): Address | null {
  return Number.isSafeInteger(index) && index >= 0 && index < count && Number.isFinite(ms) && ms >= 0 && ms <= durationMs
    ? { index, ms } : null;
}

export function outsideLoop(ms: number, [start, end]: [number, number]) {
  return ms / 1000 < start || ms / 1000 >= end;
}

export function practiceLoop(startMs: number, endMs: number, audioSeconds: number | null): [number, number] | null {
  if (!audioSeconds || !(startMs >= 0 && startMs < endMs && endMs <= audioSeconds * 1000)) return null;
  return [Math.max(0, (startMs - 500) / 1000), Math.min(audioSeconds, (endMs + 500) / 1000)];
}
