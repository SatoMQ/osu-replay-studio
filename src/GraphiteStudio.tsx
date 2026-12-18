import { memo, useMemo, type CSSProperties } from 'react';
import { mapTime, type AnalysisReport, type HitObject } from './analysis';
import type { GameEvent } from './gameEvents';
import { densityBins, localTimingPoints, missEvents, replayAccuracyText, timingPlot, type TimingPoint } from './graphitePresentation';

import { Glyph, type GlyphName } from './GraphiteIcons';

export function Rings() {
  return <svg viewBox="0 0 44 44" width="38" height="38" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.8"><circle cx="22" cy="22" r="20"/><circle cx="22" cy="22" r="13"/><circle cx="22" cy="22" r="6"/></svg>;
}
export function RailItem({icon, label, title, active, onClick}: {icon:GlyphName; label:string; title:string; active?:boolean; onClick:()=>void}) {
  return <button className={'nav-item'+(active?' active':'')} type="button" title={title} aria-label={label} aria-current={active?'page':undefined} onClick={onClick}><Glyph name={icon} size={23}/><span className="nav-label">{label}</span></button>;
}

// Real first-object positions, not decorative cover art or an inferred beatmap image.
export const MapSketch = memo(function MapSketch({objects}:{objects:HitObject[]}) {
  const points = objects.slice(0,15).filter(o=>Number.isFinite(o.x)&&Number.isFinite(o.y));
  return <svg className="g-map-sketch" role="img" aria-label="Схема первых объектов карты" viewBox="0 0 152 77" preserveAspectRatio="xMidYMid slice">
    <rect width="152" height="77" fill="#26262c"/>
    {points.length>0 && <g transform="translate(9 5) scale(.26 .17)"><polyline points={points.map(o=>o.x+','+o.y).join(' ')} fill="none" stroke="#82818d" vectorEffect="non-scaling-stroke" strokeWidth="1"/>
    {points.filter((_,i)=>i%3===0).map((o,i)=><ellipse key={i} cx={o.x} cy={o.y} rx={i===0?19:12} ry={i===0?29:18} fill="#303036" stroke={i===0?'#d1ccd9':'#8d8a98'} strokeWidth="1" vectorEffect="non-scaling-stroke"/>)}</g>}
  </svg>;
});
export const ChartStrip = memo(function ChartStrip({objects,events,durationMs}:{objects:HitObject[];events:GameEvent[];durationMs:number}) {
  const {count,path,miss} = useMemo(()=>{
    const bars = densityBins(objects.map(o=>o.time_ms),durationMs,160);
    const max = Math.max(...bars,1);
    const path = bars.map((count,i)=>count?'M'+(i*4+1)+' 30v-'+(count/max*23+1).toFixed(2):'').join(' ');
    const miss = durationMs>0 ? missEvents(events).filter(e=>e.time<=durationMs).map(e=>'M'+(640*e.time/durationMs).toFixed(2)+' 1v9').join(' ') : '';
    return {count:bars.reduce((s,n)=>s+n,0),path,miss};
  },[objects,events,durationMs]);

  return <div className="g-density" role="img" aria-label={'Плотность на шкале воспроизведения: '+count+' объектов'+(miss?'; отметки промахов':'')}>
    <svg viewBox="0 0 640 32" preserveAspectRatio="none" aria-hidden="true"><path d={path} stroke="var(--g-dim)" strokeWidth="1.5"/>{durationMs>0 && <path d={miss} stroke="var(--g-miss)" strokeWidth="1.7"/>}</svg>
  </div>;
});
const n = new Intl.NumberFormat('ru-RU',{maximumFractionDigits:2});
const signed = new Intl.NumberFormat('ru-RU',{maximumFractionDigits:2,signDisplay:'exceptZero'});

const TimingScatter = memo(function TimingScatter({series,durationMs,mean,ur,local}:{series:readonly TimingPoint[];durationMs:number;mean:number|null;ur:number|null;local:boolean}) {
  const {path,limit,points} = useMemo(()=>timingPlot(series,durationMs),[series,durationMs]);
  const unit = local ? 'реальных мс' : 'мс карты';
  return <section className="g-stat-block g-timing">
    <div className="g-stat-title"><h2 title={unit}>Тайминг</h2><span title={unit}>{mean==null?'—':signed.format(mean)+' мс'}</span><span>UR {ur==null?'—':n.format(ur)}</span></div>
    {!points ? <p className="g-state-copy">{local?'Нет сопоставленных нажатий.':'Нет измеренных попаданий.'}</p> : <div className="g-plot" role="img" aria-label={'Отклонения от −'+limit+' до +'+limit+' '+unit+'. Измерений: '+points}>
      <div className="g-plot-labels"><span>+{limit} мс</span><span>0 мс</span><span>−{limit} мс</span></div>
      <div className="g-plot-data"><svg viewBox="0 0 300 92" preserveAspectRatio="none" aria-hidden="true"><path d="M0 2H300 M0 24H300 M0 68H300 M0 90H300" stroke="var(--g-line)" strokeDasharray="2 4" fill="none"/><path d="M0 46H300" stroke="#66656e" strokeDasharray="3 3" fill="none"/><path d={path} className="g-points" stroke="var(--g-accent)" fill="none" strokeLinecap="round" strokeWidth="2.35" vectorEffect="non-scaling-stroke"/></svg><i aria-hidden="true"/></div>
    </div>}
    {local && points>0 && <small className="g-timing-source">Локально сопоставлено нажатий: {n.format(points)}. Отклонения в реальных мс.</small>}
  </section>;
});
export const ScoreOverview = memo(function ScoreOverview({durationMs,seekDurationMs,analysis,events,onSeek}:{
  durationMs:number;seekDurationMs:number;analysis:AnalysisReport|null;events:GameEvent[];onSeek:(ms:number)=>void;
}) {
  const report=analysis?.gameplay;
  const misses=useMemo(()=>missEvents(events),[events]);
  const localPoints=useMemo(()=>report ? [] : localTimingPoints(analysis?.circles??[]),[analysis?.circles,report]);
  if(!report) return <div className="g-overview">
    <div className="g-stat-block"><h2>Игровые оценки недоступны</h2><p className="g-state-copy">Нет результата реконструкции osu!lazer.</p></div>
    {analysis && <TimingScatter series={localPoints} durationMs={durationMs} mean={analysis.timing.mean_ms} ur={analysis.timing.ur_ms} local/>}
  </div>;
  const r=report.recorded, counts=r.judgementCounts, timing=report.reconstructed.timing;
  return <div className="g-overview">
    <section className="g-score-summary" aria-labelledby="graphite-result-source">
      <h2 className="g-score-source" id="graphite-result-source">Итог из .osr</h2>
      <div className="g-kpis">
        <div><strong>{replayAccuracyText(r.accuracy)}</strong><span>Точность</span></div>
        <div><strong>{r.maxCombo==null?'—':n.format(r.maxCombo)+'×'}</strong><span>Макс. комбо</span></div>
        <div><strong>{counts==null?'—':counts.Miss??0}</strong><span>Промахи</span></div>
      </div>
    </section>
    <dl className="g-judgements" aria-label="Оценки из записи">{[['Great','300','#a3c18c'],['Ok','100','#88a9d8'],['Meh','50','#ae9dd3'],['Miss','Miss','var(--g-miss)']].map(([key,label,colour])=><div key={key}><dt><i style={{background:colour}}/>{label}</dt><dd>{counts==null?'—':n.format(counts[key]??0)}</dd></div>)}</dl>
    <TimingScatter series={report.reconstructed.objects} durationMs={durationMs} mean={timing.meanMs} ur={timing.urMs} local={false}/>
    <section className="g-stat-block g-misses"><div className="g-stat-title"><h2 title="Промахи, отмеченные при реконструкции">Промахи</h2><span>{misses.length}</span></div>
      {misses.length===0 ? <p className="g-state-copy">{report.reconstructed.completed ? 'В реконструкции промахов нет.' : 'Нет зарегистрированных промахов.'}</p> : <div className="g-miss-list">{misses.map((e,i)=><button type="button" key={e.objectIndex+':'+e.time+':'+i} onClick={()=>onSeek(e.time)} disabled={e.time>seekDurationMs} title={e.time>seekDurationMs?'Отметка за границей доступного аудио':undefined} aria-label={'Перейти к промаху '+mapTime(e.time)}><Glyph name="smallPlay" size={15}/><time>{mapTime(e.time)}</time><span>#{e.objectIndex+1}</span></button>)}</div>}
    </section>
    {(!report.reconstructed.completed||report.reconstructed.mismatch.detected)&&<p className="g-state-copy" role="status">{!report.reconstructed.completed?'Реконструкция не завершилась. ':''}{report.reconstructed.mismatch.detected?'Есть расхождения с записью. ':''}Сверка показателей доступна в аналитике.</p>}
  </div>;
});
export const fillStyle=(n:number)=>({'--g-fill':Math.min(100,Math.max(0,Number.isFinite(n)?n:0))+'%'} as CSSProperties);
