import { memo, useId, useMemo, useState } from 'react';
import { type Circle, type Crossing, type Frame, type HitObject, type InputEvent, circleLabels, mapTime, measurement, NO_DATA, reasonLabels, timeSlice } from './analysis';
import { DataTable } from './DataTable';

const actionNames = { left: 'Левое (M1/K1)', right: 'Правое (M2/K2)', both: 'Оба' };
const kindNames: Record<string, string> = { circle: 'Круг', slider: 'Слайдер', spinner: 'Спиннер' };

function crossingLabel(crossing: Crossing | null | undefined) {
  return crossing ? `${mapTime(crossing.from_ms)}–${mapTime(crossing.to_ms)} (кадры ${crossing.from_frame}–${crossing.to_frame})` : NO_DATA;
}

function RecordedPath({ frames, object, circle, press, target }: { press?: {x:number;y:number}; target?: {x:number;y:number}; frames: Frame[]; object: HitObject; circle?: Circle }) {
  const arrow = useId();
  if (!frames.length && !circle?.center) return <p className="hint">Нет кадров траектории в этом диапазоне.</p>;
  const center = target ?? circle?.center ?? object;
  const radius = circle?.radius ?? 0;
  let left = center.x - radius, right = center.x + radius, top = center.y - radius, bottom = center.y + radius;
  for (const { x, y } of press ? [...frames, press] : frames) {
    left = Math.min(left, x); right = Math.max(right, x);
    top = Math.min(top, y); bottom = Math.max(bottom, y);
  }
  const pad = Math.max(right - left, bottom - top) * .06 + 4;
  const unit = Math.max(right - left, bottom - top, 24) / 100;
  const last = frames.at(-1);
  let beforeLast = frames.length - 2;
  while (beforeLast >= 0 && frames[beforeLast].x === last?.x && frames[beforeLast].y === last?.y) beforeLast--;
  const previous = frames[beforeLast];
  return <svg className="inspector-path" role="img" aria-label="Траектория по записанным кадрам, направление и положение объекта"
      viewBox={`${left - pad} ${top - pad} ${right - left + 2 * pad} ${bottom - top + 2 * pad}`}>
    <defs><marker id={arrow} viewBox="0 0 8 8" refX={7} refY={4} markerWidth={5} markerHeight={5} orient="auto-start-reverse"><path d="M0 0 L8 4 L0 8" fill="#b7aaff" /></marker></defs>
    {circle?.radius != null && circle.center && <circle cx={center.x} cy={center.y} r={circle.radius} fill="none" stroke="#67e4d1" strokeWidth={unit} strokeDasharray={`${2 * unit} ${unit}`} />}
    <circle cx={center.x} cy={center.y} r={1.5 * unit} fill="#67e4d1" />
    {frames.length > 1 && <polyline points={frames.map(({ x, y }) => `${x},${y}`).join(' ')} fill="none" stroke="#b7aaff" strokeWidth={unit} />}
    {previous && last && <line x1={previous.x} y1={previous.y} x2={last.x} y2={last.y} stroke="#b7aaff" strokeWidth={unit} markerEnd={`url(#${arrow})`} />}
    {frames.map(({ x, y }, index) => <circle key={index} cx={x} cy={y} r={unit * .9} fill="#b7aaff" />)}
    {press && <circle cx={press.x} cy={press.y} r={2.6 * unit} fill="#f2ce88" stroke="#17171f" strokeWidth={unit * .5} />}
  </svg>;
}

type InspectorProps = {
  gameplay?: import('./Gameplay').Report | null;
  objects: HitObject[];
  frames: Frame[];
  input: InputEvent[];
  selectedIndex: number | null;
  circle?: Circle;
  onSelect: (index: number) => void;
  onSeek: (ms: number) => void;
};

export const ObjectInspector = memo(function ObjectInspector({ gameplay, objects, frames, input, selectedIndex, circle, onSelect, onSeek }: InspectorProps) {
  const event = selectedIndex === null ? undefined : gameplay?.reconstructed.objects[selectedIndex];
  const object = selectedIndex !== null ? objects[selectedIndex] : undefined;
  const details = useMemo(() => {
    if (!object) return null;
    // At least ±150 map-ms for context. Include the actual applicable window and
    // use source indices for all reported points.
    const delta = Math.max(150, circle?.window_map_ms ?? 0);
    const start = object.time_ms - delta, end = object.time_ms + delta;
    const frameRange = timeSlice(frames, start, end);
    return { start, end, frameRange, inputRange: timeSlice(input, start, end).items };
  }, [object, circle, frames, input]);
  const press = event ? (event.hitX != null && event.hitY != null ? {x:event.hitX,y:event.hitY} : undefined) : circle?.tap ?? undefined;
  const target = event?.centerX != null && event.centerY != null ? {x:event.centerX,y:event.centerY} : circle?.center ?? object;
  const distance = press && target ? Math.hypot(press.x-target.x, press.y-target.y) : null;
  const offset = event ? event.timeOffset : circle?.tap?.offset_map_ms;
  const hit = event ? event.hitTime ?? (event.timeOffset != null ? event.startTime + event.timeOffset : undefined) : circle?.tap?.time_ms;
  const [typedIndex, setTypedIndex] = useState('');
  return <section className="inspector status" aria-labelledby="inspector-title">
    <h3 id="inspector-title">Инспектор объектов</h3>
    <form className="inspector-nav" onSubmit={(event) => {
      event.preventDefault();
      const index = Number(typedIndex) - 1;
      if (Number.isInteger(index) && index >= 0 && index < objects.length) { onSelect(index); setTypedIndex(''); }
    }}>
      <button type="button" className="secondary" aria-label="Предыдущий объект" disabled={selectedIndex === null || selectedIndex === 0} onClick={() => onSelect((selectedIndex ?? 0) - 1)}>←</button>
      <label>№ объекта <input aria-label="Номер объекта" type="number" min={1} max={objects.length} step={1} placeholder={selectedIndex === null ? '1' : String(selectedIndex + 1)} value={typedIndex} onChange={(event) => setTypedIndex(event.target.value)} required /></label>
      <button type="submit" className="secondary" disabled={!objects.length}>Открыть</button>
      <button type="button" className="secondary" aria-label="Следующий объект" disabled={!objects.length || selectedIndex === objects.length - 1} onClick={() => onSelect((selectedIndex ?? -1) + 1)}>→</button>
    </form>
    {!object || !details || selectedIndex === null ? <p>Выберите объект по номеру, на карте позиций или на таймлайне паттернов.</p> : <>
      <div className="inspector-object"><strong>#{selectedIndex + 1} · {kindNames[object.kind.toLowerCase()] ?? object.kind}</strong><button className="time-link" type="button" onClick={() => onSelect(selectedIndex)}>{mapTime(object.time_ms)}</button></div>
      {event && <p>osu!lazer · <strong>{({Great:'300', Ok:'100', Meh:'50', Miss:'Промах'} as Record<string,string>)[event.result ?? ''] ?? event.result ?? NO_DATA}</strong></p>}
      <p>{offset == null ? 'Нет замера нажатия' : offset === 0 ? 'Точно в ритм' : (offset < 0 ? 'Раньше на ' : 'Позже на ') + measurement(Math.abs(offset), 'мс карты')}
        {' · '}От центра — {measurement(distance, 'ед. поля')}</p>
      {hit != null && <button className="secondary" onClick={() => onSeek(hit)}>К нажатию · {mapTime(hit)}</button>}
      {!event && <p><strong>{circle ? circleLabels[circle.status] : 'Не оценивалось'}</strong></p>}
      {!event && circle?.reason && <p>{reasonLabels[circle.reason] ?? circle.reason}. Отсутствие связи не доказывает промах.</p>}
      {!event && !circle && <p>Модель сопоставления не оценивает этот тип объекта.</p>}
      <RecordedPath press={press} target={target} frames={details.frameRange.items.slice(0, 2048)} object={object} circle={circle} />
      <p className="hint">Бирюзовый круг — цель, линия — путь курсора{press && ', жёлтая точка — нажатие'}.</p>
      <details><summary>Расширенные измерения</summary>
      <p className="hint">Бирюзовый — центр и доступная граница; фиолетовый — исходные кадры (линии только связывают их), янтарный — установленный тап. Время карты {mapTime(details.start)}–{mapTime(details.end)}. {details.frameRange.items.length > 2048 && 'На схеме первые 2 048 кадров; в таблице доступны все.'}</p>
      <dl className="facts">
        <dt>{circle?.center ? 'Центр с учётом stacking' : 'Позиция в просмотре'}</dt><dd>{measurement(circle?.center?.x ?? object.x)}; {measurement(circle?.center?.y ?? object.y)}</dd>
        <dt>Радиус модели</dt><dd>{measurement(circle?.radius, 'ед. поля')}</dd>
        <dt>Внешнее окно модели</dt><dd>{circle?.window_map_ms != null ? `±${measurement(circle.window_map_ms, 'мс карты')}` : NO_DATA}</dd>
        <dt>Тап</dt><dd>{circle?.tap ? <><button className="time-link" type="button" onClick={() => onSeek(circle.tap!.time_ms)}>{mapTime(circle.tap.time_ms)}</button> · кадр {circle.tap.frame_index} · {actionNames[circle.tap.action]}</> : 'Тап не установлен'}</dd>
        <dt>Координаты тапа, X; Y</dt><dd>{circle?.tap ? `${measurement(circle.tap.x)}; ${measurement(circle.tap.y)}` : NO_DATA}</dd>
        <dt>Отклонение времени</dt><dd>{circle?.tap ? `${measurement(circle.tap.offset_map_ms, 'мс карты', true)} / ${measurement(circle.tap.offset_ms, 'реальных мс', true)}` : NO_DATA}</dd>
        <dt>От центра при тапе</dt><dd>{measurement(circle?.tap?.distance_radii, 'R')}</dd>
        <dt>Вход в круг, между кадрами</dt><dd>{crossingLabel(circle?.entry)}</dd>
        <dt>Выход из круга, между кадрами</dt><dd>{crossingLabel(circle?.exit)}</dd>
        <dt>Пары в окне / вне R / в R</dt><dd>{circle ? `${measurement(circle.in_window_count)} / ${measurement(circle.outside_radius_count)} / ${measurement(circle.candidate_count)}` : NO_DATA}</dd>
        <dt>Механический диагноз</dt><dd>UNKNOWN</dd>
      </dl>
      {circle?.candidates_truncated && <p>Показана только часть кандидатов; счётчик учитывает все доступные модели пары.</p>}
      {circle && circle.candidates.length > 0 && <details>
        <summary>Кандидаты модели ({circle.candidates.length} из {circle.candidate_count})</summary>
        <DataTable key={selectedIndex} label="Кандидаты, не игровые оценки" rows={circle.candidates} columns={['Время карты', 'Кадр', 'Δ времени карты', 'От центра', 'Действие']}
          render={(tap) => <><td><button className="time-link" type="button" onClick={() => onSeek(tap.time_ms)}>{mapTime(tap.time_ms)}</button></td><td>{tap.frame_index}</td><td>{measurement(tap.offset_map_ms, 'мс', true)}</td><td>{measurement(tap.distance_radii, 'R')}</td><td>{actionNames[tap.action]}</td></>} />
      </details>}
      <details>
        <summary>События ввода ({details.inputRange.length})</summary>
        <p>Смена записанных битов K1/K2 и M1/M2, не доказательство физической кнопки. Кадры нумеруются с нуля.</p>
        <DataTable key={selectedIndex} label="События ввода" rows={details.inputRange} columns={['Время карты', 'Δ от объекта', 'Кадр', 'Бит', 'Событие']}
          render={(event) => <><td><button className="time-link" type="button" onClick={() => onSeek(event.time_ms)}>{mapTime(event.time_ms)}</button></td><td>{measurement(event.time_ms - object.time_ms, 'мс', true)}</td><td>{event.frame_index}</td><td>{event.key}</td><td>{event.edge === 'press' ? 'Нажатие' : 'Отпускание'}</td></>} />
      </details>
      <details>
        <summary>Записанные кадры ({details.frameRange.items.length})</summary>
        <DataTable key={selectedIndex} label="Записанные кадры" rows={details.frameRange.items} columns={['Время карты', 'Кадр', 'X', 'Y']}
          render={(frame, index) => <><td><button className="time-link" type="button" onClick={() => onSeek(frame.time_ms)}>{mapTime(frame.time_ms)}</button></td><td>{details.frameRange.first + index}</td><td>{measurement(frame.x)}</td><td>{measurement(frame.y)}</td></>} />
      </details>
      </details>
    </>}
  </section>;
});
