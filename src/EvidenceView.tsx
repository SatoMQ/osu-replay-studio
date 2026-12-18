import { memo, useState } from 'react';
import { evaluateEntry, type Pair } from './attempt';
import { AttemptPicker, playDate } from './AttemptPicker';
import { mapTime, measurement, patternLabels, type PatternType, type ReplayMap } from './analysis';
import { timingNotes, type ObjectFinding, type Note, type VisualContext, type ViewKind } from './visualEvidence';
import { practiceLoop, repeatAnalogue } from './analysisSelection';
import './evidence.css';

export type Review = { context: VisualContext; visuals: ViewKind[]; retests: string[] };
export type ReviewActions = {
  replayKey?:string;
  pair?:{context:VisualContext;value:Pair};
  setPair:(pair?:{context:VisualContext;value:Pair})=>void;
  openAttempt:(pair:Pair,note:Note)=>void;
  data: ReplayMap; index: number | null; audioSeconds: number | null;
  target: (index: number, ms: number, comparison?: VisualContext) => void;
  origin?: VisualContext;
  repeat: (start: number, end: number) => void;
  back?: () => void; inspect?: (review: Review) => void;
  search?: (first: number, last: number) => void;
};

const gradeLabel = (s: string) => ({miss:'Промах',hit:'Взят',unknown:'—'}[s] ?? s);
const offset = (ms: number | null) => ms === null ? '—' : measurement(ms, '', true);

function NoteRow({notes, actions, max, other, attempt}: {notes: Note[]; actions: ReviewActions; max: number; other?: VisualContext;attempt?:Pair}) {
  return <div className="note-row" data-series={attempt?'attempt':other ? 'b' : 'a'}>
    {notes.map((n,i) => {
      const h = n.offset === null ? 0 : Math.abs(n.offset) / max * 46;
      const label = `Нота ${i+1}, ${mapTime(n.ms)}, ${gradeLabel(n.grade)}, ${n.offset === null ? 'нет смещения' : offset(n.offset)+' мс'}`;
      const target=attempt?`Открыть вторую попытку. ${label}`:label;
      return <button key={n.index} data-root={n.index} title={target} aria-label={target} aria-pressed={!attempt && actions.index === n.index}
        onClick={() => attempt ? actions.openAttempt(attempt,n) : actions.target(n.index, n.ms, other)}>
        <small>{i+1}</small><span className="deviation">{offset(n.offset)}</span>
        <span className="stem">{n.offset !== null && <i style={{height:`${h}%`,top:`${n.offset < 0 ? 50 : 50-h}%`}} />}</span>
        <span>{n.grade === 'miss' ? '×' : n.grade}</span>
      </button>;
    })}
  </div>;
}

function EventMarks({f, actions, visuals}: {f:ObjectFinding; actions:ReviewActions; visuals:ViewKind[]}) {
  const s = f.samples;
  const rate = actions.data.clock_rate;
  const mark = (label: string, ms: number, result = '') => <button key={label} className="event-mark" onClick={() => actions.target(f.index, ms)}>
    <span>{label}</span><span>{result}</span><time>{mapTime(ms)}</time></button>;
  return <>
    <strong>Объект #{f.index + 1} · {gradeLabel(f.grade)}</strong>
    {s && visuals.includes('miss') && <>
      {s.press_radii != null && <div className="radius-chart">
        <span>Курсор при нажатии</span><strong>{measurement(s.press_radii)} R</strong>
        <div style={{'--edge':`${100 / Math.max(1.5,s.press_radii*1.1)}%`} as React.CSSProperties}>
          <b style={{width:`${100*s.press_radii / Math.max(1.5,s.press_radii*1.1)}%`}} />
        </div><small>Центр</small><small>Граница цели · 1 R</small>
      </div>}
      <small>{s.sample_count} отсчётов, наибольший интервал {measurement(s.max_gap_real_ms,'мс')}. Между кадрами положение неизвестно.</small>
      {!!(s.competing || s.boundary || s.incomplete || (s.rises ?? 0) > 1) && <small>Неполные или неоднозначные данные. Нажатие могло относиться к другой цели.</small>}
      {s.press_real_ms != null && mark('Нажатие', f.start_ms+s.press_real_ms*rate, `${offset(s.press_real_ms)} мс`)}
      {s.first_inside_real_ms != null && mark('Первый кадр внутри', f.start_ms+s.first_inside_real_ms*rate,s.held_at_entry ? 'Зажато' : '')}
    </>}
    {mark('Начало', f.start_ms)}
    {f.judged_ms != null && mark(f.grade === 'miss' ? 'Засчитан промах' : 'Оценка', f.judged_ms,
      f.parts?.some(([part,ms]) => part === 'head' && ms === f.judged_ms) ? 'Голова' : '')}
    {visuals.includes('slider') && f.parts?.map(([part,ms,result],i) => part === 'head' && ms === f.judged_ms ? null :
      <div key={i}>{mark(({head:'Голова',tick:'Тик',repeat:'Повтор',tail:'Хвост'})[part], ms, gradeLabel(result))}</div>)}
    {f.slider?.tracking_ms?.map(([a,b],i) => <small key={i}>Ведение {mapTime(a)}–{mapTime(b)}</small>)}
  </>;
}

export const EvidenceView = memo(function EvidenceView({ review, actions }: { review: Review; actions: ReviewActions }) {
  const { context: c, visuals, retests } = review;
  const f = c.findings?.focus;
  const acc = c.findings?.accuracy;
  const p = f && 'pattern' in f ? f : undefined;
  const bounds: [number,number] = [c.start_ms, c.end_ms];
  const notes = p && visuals.includes('timing') ? timingNotes(p, actions.data.objects, bounds) : [];
  const pair=actions.pair?.context===c?actions.pair.value:undefined;
  const later=pair?timingNotes(pair.series,actions.data.objects,bounds):[];
  const result=pair && p?.late_100_run ? evaluateEntry(notes,later,p.late_100_run) : null;
  const other = !pair && p?.comparison && visuals.includes('analogue') ? timingNotes(p.comparison, actions.data.objects, bounds) : [];
  const selected = [...notes,...other].find(n => n.index === actions.index);
  const scale = Math.max(10,...[...notes,...other,...later].map(n => Math.abs(n.offset ?? 0)));
  const span = repeatAnalogue(notes, other, actions.index) ? p?.comparison : p ?? acc?.worst_section;
  const [expanded,setExpanded] = useState(false);
  if (!visuals.length || !c.catalog) return null;
  return <section className="visual-evidence" aria-label="Измерения эпизода">
    {c.status === 'gameplay_mismatch' && <strong>Итоги движка расходятся с записью</strong>}
    {p && (notes.length > 0 || other.length > 0) && <>
      <strong>{patternLabels[p.pattern as PatternType] ?? 'Паттерн'} {p.bpm && `${p.bpm} BPM`} · {mapTime(p.start_ms)}</strong>
      <small>Отклонение, мс · выше нуля — позже, ниже — раньше</small>
      <div className="note-scroll"><div style={{minWidth:`${Math.max(notes.length,other.length)*32}px`}}>
        {notes.length > 0 && <><span>{pair?`Первая · ${playDate.format(pair.candidate.original_ms)}`:'А'} · {notes.filter(n => n.grade === '300').length}/{notes.length} на 300</span><NoteRow notes={notes} actions={actions} max={scale}/></>}
        {pair && <><span>Следующая · {playDate.format(pair.candidate.played_at_ms)} · {later.filter(n=>n.grade==='300').length}/{later.length} на 300</span><NoteRow notes={later} actions={actions} max={scale} attempt={pair}/></>}
        {other.length > 0 && <><span>Б · Удачный пример, {other.length}/{other.length} на 300</span><NoteRow notes={other} actions={actions} max={scale} other={c}/></>}
      </div></div>
      <span aria-live="polite">{selected ? `#${selected.index+1} · ${mapTime(selected.ms)} · ${gradeLabel(selected.grade)}${selected.offset == null ? '' : ' · '+offset(selected.offset)+' мс'}` : 'Выбор ноты открывает измерения'}</span>
      {other.length > 0 && <small>Пример подобран по ритму и расстояниям. Направление и подход могут отличаться.</small>}
      {!p.comparison && actions.search && <button className="time-link" onClick={() => actions.search?.(...p.indices)}>Найти похожий на карте</button>}
      {actions.origin === c && actions.back && <button className="secondary" onClick={actions.back}>Назад к А</button>}
      {pair && p.late_100_run ? <>
        <div className="attempt-result" role="status">{result ? <>
          <strong>Вход {offset(notes[0].offset)} → {offset(later[0].offset)} мс</strong>
          <p>Ноты {p.late_100_run.join('–')} · поздние сотки {result.before} → {result.after} из {result.before}.</p>
          <p>{{insufficient:'Вход стал точнее, но одного этого недостаточно. Стоит проверить интервалы в середине.',unchanged:'Вход не стал точнее. Проверить гипотезу пока нельзя.',fewer:'Поздних соток меньше. Две игры не доказывают, что помог именно вход.',worse:'В середине есть оценка 50. Снижение числа соток не означает улучшение.'}[result.outcome]}</p>
        </> : <p>Не хватает измерений. Смещения есть у {later.filter(n=>n.offset!=null).length} из {notes.length} нот второй попытки.</p>}</div>
        <small>lazer {pair.build} без модов · 1×. Нота нижнего ряда открывает вторую игру.</small>
        <button className="time-link" onClick={()=>actions.setPair()}>Вернуться к разбору</button>
      </> : retests.includes('entry') && p.late_100_run && <>
        <p>В следующей игре стоит сыграть первую ноту точнее. Если на нотах {p.late_100_run.join('–')} останутся поздние сотки, одного изменения входа недостаточно.</p>
        {p.pattern==='stream' && <AttemptPicker context={c} actions={actions} indices={p.indices}/>}
      </>}
    </>}
    {f && 'index' in f && <EventMarks f={f} actions={actions} visuals={visuals}/>}
    {c.catalog.populations.filter(pop => pop.excluded > 0).map(pop => <small key={pop.source}>{pop.source === 'engine_components' ? 'Компоненты с точной отметкой' : 'Измеренные смещения'} · {pop.measured} из {pop.eligible}</small>)}
    {acc && visuals.includes('accuracy') && <>
      <strong>Потери точности · {measurement(acc.total_lost)} очков</strong>
      <small>Набрано {measurement(acc.earned)} из {measurement(acc.possible)}</small>
      {Object.entries(acc.loss).sort((a,b) => b[1]-a[1]).map(([k,v]) => v > 0 && <div key={k} className="loss-row">
        <span>{({miss:'Промах',tail:'Хвост',tick:'Тик',repeat:'Повтор'} as Record<string,string>)[k] ?? k}</span>
        <meter max={acc.total_lost} value={v}/><span>{measurement(v)}</span></div>)}
      <button className="time-link" onClick={() => actions.target(acc.worst_section.indices[0],acc.worst_section.start_ms)}>Участок с наибольшей потерей · {mapTime(acc.worst_section.start_ms)}</button>
    </>}
    <div className="coach-actions">
      {span && <button className="secondary" disabled={!practiceLoop(span.start_ms,span.end_ms,actions.audioSeconds)} onClick={() => actions.repeat(span.start_ms,span.end_ms)}>Повторить участок</button>}
      {actions.inspect && <button className="time-link" onClick={() => actions.inspect?.(review)}>К измерениям</button>}
    </div>
    {span && !practiceLoop(span.start_ms,span.end_ms,actions.audioSeconds) && <small>Для повтора нужно аудио всего участка.</small>}
    {p && <details open={expanded} onToggle={event => setExpanded(event.currentTarget.open)}><summary>Таблица нот</summary>
      {[...notes,...other].map(n => <button className="event-mark" key={n.index} onClick={() => actions.target(n.index,n.ms,other.includes(n) ? c : undefined)}><span>#{n.index+1}</span><span>{gradeLabel(n.grade)} · {offset(n.offset)}</span><time>{mapTime(n.ms)}</time></button>)}
    </details>}
  </section>;
});
