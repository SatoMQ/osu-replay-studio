/** Presentation coordinates for one verified cohort; never computes a new measure of skill. */
export type URObservation = { at: number; ur: number };
type Point = URObservation & { x: number; y: number; count: number };

const DAY = 86_400_000;
const pattern = (options: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat('ru-RU', options);
const clockMinute = pattern({ hour: '2-digit', minute: '2-digit' });
const clockSecond = pattern({ hour: '2-digit', minute: '2-digit', second: '2-digit' });
const dayMonth = pattern({ day: 'numeric', month: 'short' });
const fullDay = pattern({ day: 'numeric', month: 'short', year: 'numeric' });

function sameDay(a: number, b: number) {
  const first = new Date(a), last = new Date(b);
  return first.getFullYear() === last.getFullYear() && first.getMonth() === last.getMonth() && first.getDate() === last.getDate();
}

function timeText(at: number, withSeconds: boolean, withMillis: boolean) {
  const text = (withSeconds ? clockSecond : clockMinute).format(at);
  return withMillis ? text + ',' + String(new Date(at).getMilliseconds()).padStart(3, '0') : text;
}

export function timeAxis(first: number, last: number) {
  const span = last - first, oneDate = sameDay(first, last);
  const hint = oneDate ? fullDay.format(first) + ' · местное время' : 'Дата и время игры · местное время';
  const crossesClockChange = new Date(first).getTimezoneOffset() !== new Date(last).getTimezoneOffset() && span < 3 * DAY;
  const tick = (at: number) => {
    const offset = -new Date(at).getTimezoneOffset();
    const zone = crossesClockChange ? ' UTC' + (offset < 0 ? '−' : '+') + Math.floor(Math.abs(offset) / 60) +
      (Math.abs(offset) % 60 ? ':' + String(Math.abs(offset) % 60).padStart(2, '0') : '') : '';
    const time = timeText(at, span < 180_000, (span > 0 && span < 2000) || (span === 0 && at % 1000 !== 0)) + zone;
    if (oneDate) return time;
    if (span < 3 * DAY) return dayMonth.format(at) + ' · ' + time;
    if (new Date(first).getFullYear() !== new Date(last).getFullYear()) return fullDay.format(at);
    return dayMonth.format(at);
  };
  if (span === 0) return { hint, ticks: [{ x: 50, label: tick(first) }] };
  const mid = first + Math.floor(span / 2);
  const items = [{ x: 0, label: tick(first) }, { x: 50, label: tick(mid) }, { x: 100, label: tick(last) }];
  // Avoid repeated labels for tight ranges or local clocks that repeat at a DST transition.
  return { hint, ticks: items.filter((item, index) => index !== 1 || (item.label !== items[0].label && item.label !== items[2].label)) };
}

function scale(low: number, high: number) {
  // A nearly constant UR should not fill the entire height with a one-point change.
  const span = Math.max(high - low, 10, high * 0.06);
  const magnitude = 10 ** Math.floor(Math.log10(span / 3));
  const relative = span / (3 * magnitude);
  const step = ([1, 2, 2.5, 5, 10].find(n => n >= relative) ?? 10) * magnitude;
  const centre = low + (high - low) / 2;
  const min = Math.max(0, Math.floor(Math.min(low, centre - span / 2) / step) * step);
  const max = Math.ceil(Math.max(min + span, high, centre + span / 2) / step) * step;
  if (!Number.isFinite(max)) return { min: 0, max: high, ticks: [0, high / 2, high] };
  const count = Math.round((max - min) / step);
  return { min, max, ticks: Array.from({ length: count + 1 }, (_, i) => min + step * i) };
}

export function profileUrChart(input: readonly URObservation[]) {
  const ordered = input.filter(p => Number.isSafeInteger(p.at) && Number.isFinite(new Date(p.at).getTime()) &&
    Number.isFinite(p.ur) && p.ur >= 0).sort((a, b) => a.at - b.at || a.ur - b.ur);
  if (!ordered.length) return null;
  const first = ordered[0].at, last = ordered[ordered.length - 1].at;
  let low = ordered[0].ur, high = low;
  for (const p of ordered) { low = Math.min(low, p.ur); high = Math.max(high, p.ur); }
  const yScale = scale(low, high);
  const y = (v: number) => (yScale.max - v) / (yScale.max - yScale.min) * 100;
  const x = (v: number) => last === first ? 50 : 100 * (v - first) / (last - first);
  const groups: Point[][] = [];
  for (const p of ordered) {
    let group = groups.at(-1);
    if (!group || group[0].at !== p.at) { group = []; groups.push(group); }
    const lastPoint = group.at(-1);
    if (lastPoint && lastPoint.ur === p.ur) { lastPoint.count++; continue; }
    group.push({ ...p, x: x(p.at), y: y(p.ur), count: 1 });
  }
  // A timestamp with multiple distinct URs has no trustworthy order: show its dots without connecting them.
  const lines: Point[][] = [];
  let segment: Point[] = [];
  for (const group of groups) {
    if (group.length === 1) segment.push(group[0]);
    else { if (segment.length > 1) lines.push(segment); segment = []; }
  }
  if (segment.length > 1) lines.push(segment);
  return { points: groups.flat(), lines, yTicks: yScale.ticks.map(value => ({ value, y: y(value) })),
    time: timeAxis(first, last), sameInstant: last === first, count: ordered.length };
}
