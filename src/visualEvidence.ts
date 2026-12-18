import type { HitObject } from './analysis';

export type ViewKind = 'timing' | 'analogue' | 'miss' | 'slider' | 'accuracy';
export type Population = {
  source: 'engine_roots' | 'selected_300' | 'recorded_samples' | 'engine_components' | 'lazer_nm';
  unit: 'real_ms' | 'map_ms' | 'radii' | 'base_points';
  eligible: number; measured: number; excluded: number; reason?: 'no_offset' | 'unresolved_or_capped';
};
export type Catalog = { version: 1; findings: ('focus' | 'accuracy')[]; visuals: ViewKind[]; populations: Population[]; retests: 'entry'[] };
type Span = { indices: [number, number]; start_ms: number; end_ms: number };
export type Series = Span & { offset_ms: (number | null)[]; grades?: string[]; count_300?: number };
export type PatternFinding = Series & { pattern: string; bpm?: number; late_100: number; comparison?: Series; late_100_run?: [number, number]; sequence_omitted?: boolean };
export type ObjectFinding = {
  index: number; start_ms: number; judged_ms: number | null; grade: string;
  samples?: Partial<Record<string, number>>;
  parts?: ['head' | 'tail' | 'tick' | 'repeat', number, string][];
  slider?: { head: string | null; tail: string | null; tracking_ms?: [number, number][] };
};
export type AccuracyFinding = { earned: number; possible: number; total_lost: number; loss: Record<string, number>; worst_section: Span & { lost: number } };
export type VisualContext = {
  start_ms: number; end_ms: number; catalog?: Catalog; status: string;
  findings?: { focus?: PatternFinding | ObjectFinding; accuracy?: AccuracyFinding };
};
export type Note = { index: number; ms: number; offset: number | null; grade: string };

export function timingNotes(row: Series, objects: HitObject[], [start, end]: [number, number]): Note[] {
  const [first, last] = row.indices;
  const n = last - first + 1;
  if (!Number.isSafeInteger(first) || !Number.isSafeInteger(last) || n < 2 || n > 16 ||
      row.start_ms < start || row.end_ms > end || objects[first]?.time_ms !== row.start_ms ||
      objects[last]?.time_ms !== row.end_ms || row.offset_ms?.length !== n ||
      (row.grades ? row.grades.length !== n : row.count_300 !== n || !row.offset_ms.every(Number.isFinite))) return [];
  return row.offset_ms.map((offset, i) => ({ index: first + i, ms: objects[first + i].time_ms,
    offset, grade: row.grades?.[i] ?? '300' }));
}
