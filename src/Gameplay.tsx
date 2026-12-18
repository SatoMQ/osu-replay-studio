import { memo } from 'react';
import { DataTable } from './DataTable';
import { mapTime, measurement } from './analysis';

type Summary = {
  score: number | null;
  accuracy: number | null;
  maxCombo: number | null;
  judgementCounts: Record<string, number> | null;
};

type Judgement = {
  result: string | null;
  timeOffset: number | null;
};

export type GameObject = Judgement & {
  hitX?: number | null; hitY?: number | null; hitTime?: number | null;
  centerX?: number | null; centerY?: number | null;
  objectIndex: number;
  objectType: string;
  startTime: number;
  judgements: (Judgement & { type: string })[];
};

export type Report = {
  engineVersion: string;
  source: { client: 'stable' | 'lazer' | 'unknown' };
  recorded: Summary;
  reconstructed: Summary & {
    finalCombo?: number;
    completed: boolean;
    mismatch: { detected: boolean; metrics: Record<string, boolean | null> };
    playback: import('./gameEvents').GameEvent[];
    objects: GameObject[];
    timing: { count: number; meanMs: number | null; urMs: number | null };
  };
};

const kinds: Record<string, string> = { circle: 'Круг', hitcircle: 'Круг', slider: 'Слайдер', spinner: 'Спиннер' };
const primaryResults = ['Great', 'Ok', 'Meh', 'Miss'];
const comparisonLabels: Record<string, string> = {
  score: 'score',
  accuracy: 'точность',
  maxCombo: 'максимальное комбо',
  judgementCounts: 'оценки',
};
const whole = new Intl.NumberFormat('ru-RU', { maximumFractionDigits: 0 });
const percent = new Intl.NumberFormat('ru-RU', { style: 'percent', maximumFractionDigits: 4 });
const number = (value: number | null) => value === null ? '—' : whole.format(value);
const accuracy = (value: number | null) => value === null ? '—' : percent.format(value);
const results = (counts: Record<string, number> | null) => counts
  ? primaryResults.map((result) => number(counts[result] ?? 0)).join(' / ')
  : '—';

function GameplayReport({ report, onSeek }: { report: Report; onSeek: (ms: number) => void }) {
  const { recorded, reconstructed: run } = report;
  const stable = report.source.client === 'stable';
  const differences = Object.entries(run.mismatch.metrics).filter(([, differs]) => differs === true)
    .map(([metric]) => comparisonLabels[metric] ?? metric);
  return <>
    <small>osu!lazer {report.engineVersion}{stable ? ' · Classic' : ''}</small>
    {!run.completed && <p role="status">Разбор прервался до конца карты.</p>}
    {run.mismatch.detected && <p role="status">Расхождения с реплеем ({differences.join(', ')}).</p>}
    {stable && <p>Для stable движок воспроизводит игру с Classic. Записанный счёт указан в шкале stable. Оценки Classic могут отличаться от оригинала.</p>}
    <DataTable label="Сверка с реплеем" columns={['Показатель', 'Реконструкция', 'Реплей']} rows={[
      [stable ? 'Score (lazer / stable)' : 'Score', number(run.score), number(recorded.score)],
      ['Точность', accuracy(run.accuracy), accuracy(recorded.accuracy)],
      ['Макс. комбо', number(run.maxCombo), number(recorded.maxCombo)],
      ['Комбо в конце', number(run.finalCombo ?? null), '—'],
      ['300 / 100 / 50 / промах', results(run.judgementCounts), results(recorded.judgementCounts)],
    ]} render={([label, reconstructed, original]) => <><th scope="row">{label}</th><td>{reconstructed}</td><td>{original}</td></>} />
    <dl className="facts">
      <dt>Замеры попаданий</dt><dd>{number(run.timing.count)}</dd>
      <dt>Средняя ошибка</dt><dd>{measurement(run.timing.meanMs, 'мс карты', true)}</dd>
      <dt>UR</dt><dd>{measurement(run.timing.urMs)}</dd>
    </dl>
    <div className="miss-links">{run.playback?.filter(e => e.result === 'Miss').map(e =>
      <button key={e.objectIndex} className="time-link" onClick={() => onSeek(e.time)}>Промах · {mapTime(e.time)}</button>)}</div>
    <details>
      <summary>Оценки по объектам</summary>
      <DataTable label="Оценки по объектам" columns={['Время карты', 'Объект', 'Оценка', 'Δ, мс карты']} rows={run.objects}
        render={(object) => <>
          <td><button className="time-link" type="button" onClick={() => onSeek(object.startTime)}>{mapTime(object.startTime)}</button></td>
          <td>{kinds[object.objectType.toLowerCase()] ?? object.objectType} #{object.objectIndex + 1}</td>
          <td>{object.result ?? '—'}
            {object.judgements.length > 0 && <details><summary>Части объекта</summary>
              <ul>{object.judgements.map((part, index) => <li key={index}>{part.type} · {part.result ?? '—'} · {measurement(part.timeOffset, 'мс', true)}</li>)}</ul>
            </details>}
          </td>
          <td>{measurement(object.timeOffset, '', true)}</td>
        </>}
      />
    </details>
  </>;
}

export default memo(function Gameplay({ report, error, onSeek, onRecalculate }: {
  report: Report | null;
  error: string | null;
  onSeek: (ms: number) => void;
  onRecalculate?: () => void;
}) {
  return <section className="analytics-card" data-testid="gameplay">
    <h3>Игровые оценки и счёт</h3>
    {error && <p role="alert">{error}. Доступны локальные наблюдения.</p>}
    {report && <GameplayReport report={report} onSeek={onSeek} />}
    {onRecalculate && <button title="Заново запустить движок" className="secondary" type="button" onClick={onRecalculate}>Пересчитать в osu!lazer</button>}
  </section>;
});
