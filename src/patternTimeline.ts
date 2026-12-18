import type { AnalysisReport, HitObject, Pattern } from './analysis';

// Additional lanes preserve the original tempo-based segments, including UNKNOWN.
// A transition needs two recognised patterns sharing the same boundary object.
export function performanceTimeline(report: AnalysisReport, objects: HitObject[]) {
  const segments = [...report.patterns];
  objects.forEach((object, i) => {
    if (object.kind !== 'slider' || object.end_time_ms == null) return;
    segments.push({ pattern_type: 'slider', start_index:i, end_index:i, object_count:1,
      start_time_ms:object.time_ms, end_time_ms:object.end_time_ms });
  });
  report.patterns.forEach((b, i) => {
    const a = report.patterns[i-1];
    if (!a || a.end_index !== b.start_index || a.pattern_type === b.pattern_type ||
      a.pattern_type === 'unknown' || b.pattern_type === 'unknown') return;
    segments.push({ ...a, pattern_type:'mixed', end_index:b.end_index, end_time_ms:b.end_time_ms,
      object_count:b.end_index - a.start_index + 1 });
  });
  const results = report.gameplay?.reconstructed.objects;
  return segments.sort((a,b) => a.start_time_ms - b.start_time_ms).map((segment: Pattern) => {
    const slice = results?.slice(segment.start_index, segment.end_index+1) ?? [];
    const missed = slice.filter(o => o.result === 'Miss');
    const weak = slice.find(o => o.result === 'Meh' || o.result === 'Ok');
    const offsets = slice.flatMap(o => o.timeOffset == null ? [] : [o.timeOffset]);
    return {...segment, misses:missed.length, measured:slice.filter(o => o.result != null).length,
      focus:missed[0]?.objectIndex ?? weak?.objectIndex ?? segment.start_index,
      mean:offsets.length ? offsets.reduce((a,b) => a+b,0)/offsets.length : null};
  });
}
