// Presentation-only projections of existing replay data. No inference and no IPC.
const replayAccuracyPercent = new Intl.NumberFormat('ru-RU', {
  style: 'percent', minimumFractionDigits: 2, maximumFractionDigits: 2,
});
export function replayAccuracyText(value: number | null | undefined): string {
  return value == null || !Number.isFinite(value) ? '—' : replayAccuracyPercent.format(value);
}
export function playbackClockText(seconds:number): string {
  const tenths=Math.round((Number.isFinite(seconds)?Math.max(0,seconds):0)*10);
  return String(Math.floor(tenths/600)).padStart(2,'0')+':'+((tenths%600)/10).toFixed(1).padStart(4,'0');
}
export function densityBins(times: readonly number[], durationMs: number, bins: number) {
  const values = Array.from({length:Math.max(1, Math.min(256,Math.floor(bins)||1))},()=>0);
  if (!(Number.isFinite(durationMs)&&durationMs>0)) return values;
  for (const ms of times) if (Number.isFinite(ms)&&ms>=0&&ms<=durationMs)
    values[Math.min(values.length-1,Math.floor(ms/durationMs*values.length))]++;
  return values;
}
export function missEvents<T extends {result:string;time:number}>(events:readonly T[]) {
  return events.filter(e=>e.result==='Miss'&&Number.isFinite(e.time)&&e.time>=0);
}
export type TimingPoint = {startTime:number;timeOffset:number|null};

export function localTimingPoints(circles: readonly {time_ms:number;status:string;tap:{offset_ms:number}|null}[]): TimingPoint[] {
  return circles.flatMap(circle => circle.status==='reconstructed'&&circle.tap!==null
    ? [{startTime:circle.time_ms,timeOffset:circle.tap.offset_ms}]
    : []);
}

export function timingPlot(objects: readonly TimingPoint[],durationMs:number) {
  const samples = objects.filter(o=>Number.isFinite(o.startTime)&&o.startTime>=0&&o.startTime<=durationMs&&o.timeOffset!==null&&Number.isFinite(o.timeOffset));
  let limit=50;
  for(const sample of samples) limit=Math.max(limit,Math.ceil(Math.abs(sample.timeOffset!)/25)*25);
  const x = (ms:number)=>(1+Math.min(1,Math.max(0,ms/durationMs))*298).toFixed(2);
  // One representative from each consecutive interval; unlike truncation, long maps still span the chart.
  const path = samples.filter((_,i)=>Math.floor((i+1)*Math.min(1,900/samples.length))!==Math.floor(i*Math.min(1,900/samples.length))).map(o=>'M'+x(o.startTime)+' '+(46-44*o.timeOffset!/limit).toFixed(2)+'h.01').join(' ');
  return {path:durationMs>0?path:'',limit,points:durationMs>0?samples.length:0};
}
