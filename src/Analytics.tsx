import { performanceTimeline } from './patternTimeline';
import { memo, useMemo, useState } from 'react';
import { type AnalysisReport, type PatternType, circleLabels, heatPoints, mapTime, measurement, NO_DATA, patternLabels, reasonLabels } from './analysis';
import { Chart } from './Chart';
import { heatmapOption, histogramOption, localOption, patternOption } from './chartOptions';
import { DataTable } from './DataTable';
import type { FingerTiming } from './fingerTiming';

const limitationLabels: Record<string, string> = {
  ...reasonLabels,
  recorded_input_bits_not_physical_keys: 'Биты записи не идентифицируют физическую кнопку.',
  game_judgements_unavailable: 'Игровые оценки и точность osu! недоступны.',
  slider_and_spinner_judgements_unavailable: 'Оценки слайдеров и спиннеров недоступны.',
  partial_circle_association: 'Модель принимает лишь часть связей с кругами.',
  integer_replay_time_and_drawable_dispatch: 'Точность ограничена целочисленными метками и неизвестным порядком игровых событий.',
  no_candidate_is_not_a_miss: 'Отсутствие кандидата не означает промах.',
  timing_uses_accepted_subset_only: 'Статистика тайминга использует только принятые связи.',
  crossings_bracketed_by_nearby_recorded_frames: 'Вход и выход определяются интервалами между близкими исходными кадрами.',
  patterns_heuristic_unstacked_circle_runs: 'Паттерны — предварительная эвристика по положениям кругов без учёта смещения наложенных объектов.',
  pattern_context_unavailable: 'Разметка паттернов недоступна для этой карты.',
  candidate_details_truncated: 'Часть списков кандидатов сокращена; счётчики не сокращены.',
};

const modelLabels: Record<string, string> = {
  lazer_no_mod_sequential_v1: 'Последовательное сопоставление для lazer без модов',
  unstacked_circle_run_heuristic_v1: 'Эвристика последовательностей кругов без смещения',
};

const thresholdLabels: Record<string, [string, string]> = {
  max_series_interval_beats: ['Максимальный интервал серии', 'долей'],
  series_interval_tolerance_beats: ['Допуск интервала серии', 'долей'],
  stream_min_objects: ['Минимум объектов в стриме', ''],
  max_jump_interval_beats: ['Максимальный интервал джампа', 'долей'],
  min_jump_spacing: ['Минимальное расстояние джампа', 'ед. поля'],
};

function Model({ id }: { id: string | null }) {
  return id === null ? NO_DATA : <>{modelLabels[id] ?? 'Неизвестная модель'} <code>({id})</code></>;
}

function Coverage({ report }: { report: AnalysisReport }) {
  const { coverage, provenance } = report;
  return <section className="analytics-card">
    <h3>Покрытие и происхождение</h3>
    <p>{report.status === 'partial' ? 'Частичная реконструкция связей тапов с кругами.' : 'Только наблюдения: сопоставление с кругами недоступно.'} {report.gameplay ? 'Оценки получены отдельно из osu!lazer.' : 'Официальные оценки недоступны.'}</p>
    <dl className="facts">
      <dt>Записанные кадры</dt><dd>{measurement(coverage.frame_count)} · {mapTime(coverage.first_frame_ms)}–{mapTime(coverage.last_frame_ms)}</dd>
      <dt>Круги всего</dt><dd>{measurement(coverage.circle_count)}</dd>
      <dt>Связей по эвристике</dt><dd>{measurement(coverage.reconstructed)}</dd>
      <dt>Неоднозначно</dt><dd>{measurement(coverage.ambiguous)}</dd>
      <dt>Нет кандидата</dt><dd>{measurement(coverage.unmatched)}</dd>
      <dt>Не оценивалось</dt><dd>{measurement(coverage.unassessed)}</dd>
      <dt>Точность osu!</dt><dd>{measurement(report.accuracy, '%')}</dd>
    </dl>
    <details>
      <summary>Версии, единицы и ограничения</summary>
      <dl className="facts">
        <dt>Источник</dt><dd>osu!{provenance.client} · версия {provenance.client_version}</dd>
        <dt>Формат карты</dt><dd>v{provenance.map_format}</dd>
        <dt>Контракт аналитики</dt><dd>v{report.contract_version}</dd>
        <dt>Модель реконструкции</dt><dd><Model id={provenance.reconstruction} /></dd>
        <dt>Модель паттернов</dt><dd><Model id={provenance.pattern_model} /></dd>
        <dt>Скорость оригинала</dt><dd>{measurement(provenance.clock_rate)}×</dd>
        <dt>Координаты</dt><dd>{provenance.interpolated ? 'Интерполированы' : 'Исходные кадры, без интерполяции'}</dd>
      </dl>
      <p>Отклонения и удержание в реальных мс: мс карты ÷ скорость оригинала. Скорость просмотра не меняет статистику. UR = 10 × стандартное отклонение генеральной совокупности; минимум 2 сопоставления.</p>
      {provenance.pattern_thresholds && <dl className="facts">{Object.entries(provenance.pattern_thresholds).map(([name, value]) => {
        const [label, unit] = thresholdLabels[name] ?? ['Неизвестный параметр', ''];
        return <div className="fact-row" key={name} data-code={name}><dt>{label}</dt><dd>{measurement(value, unit)}</dd></div>;
      })}</dl>}
      {report.limitations.length > 0 && <ul>{report.limitations.map((limitation) => <li key={limitation} data-code={limitation}>{limitationLabels[limitation] ?? 'Описание ограничения недоступно.'}</li>)}</ul>}
    </details>
  </section>;
}

const Distribution = memo(function Distribution({ timing, official }: { official: boolean; timing: AnalysisReport['timing'] }) {
  const option = useMemo(() => histogramOption(timing.histogram), [timing]);
  return <section className="analytics-card">
    <h3>Распределение отклонений</h3>
    <p>{official ? 'Hit errors osu!lazer' : 'Связи нажатий'}: {measurement(timing.count)}. Минус — раньше, плюс — позже. Шкала в реальных мс.</p>
    {!official && <dl className="facts"><dt>Среднее отклонение</dt><dd>{measurement(timing.mean_ms, 'мс', true)}</dd><dt>UR</dt><dd>{measurement(timing.ur_ms)}</dd></dl>}
    {timing.count > 0 ? <>
      <Chart label="Гистограмма отклонений, ранние слева от нуля" option={option} />
      <details><summary>Числа гистограммы</summary>
        <DataTable label="Числа гистограммы" rows={timing.histogram} columns={['От, мс (вкл.)', 'До, мс (не вкл.)', 'Тапы']}
          render={(bin) => <><td>{measurement(bin.start_ms, '', true)}</td><td>{measurement(bin.end_ms, '', true)}</td><td>{measurement(bin.count)}</td></>} />
      </details>
    </> : <p className="hint">Нет сопоставленных тапов.</p>}
  </section>;
});

const Heatmap = memo(function Heatmap({ circles, selectedIndex, onSelect }: {
  circles: AnalysisReport['circles']; selectedIndex: number | null; onSelect: (index: number) => void;
}) {
  const points = useMemo(() => heatPoints(circles), [circles]);
  const option = useMemo(() => heatmapOption(points, selectedIndex), [points, selectedIndex]);
  return <section className="analytics-card">
    <h3>Карта плотности позиций</h3>
    <p>{measurement(points.length)} реконструированных тапов. Каждая точка — исходный кадр; при наложении точки ярче. Пунктир — граница R = 1, Y направлена вниз.</p>
    <p>Показаны только нажатия с найденной связью. Промахи отмечены в игровых оценках.</p>
    {points.length > 0 ? <>
      <Chart label="Плотность позиций тапов относительно центра круга в радиусах" className="square-chart" option={option}
        onPoint={(index) => { if (points[index]) onSelect(points[index].objectIndex); }} />
      <details><summary>Позиции и переход к объекту</summary>
        <DataTable label="Позиции тапов" rows={points} columns={['Объект', 'Время тапа', 'ΔX (R)', 'ΔY (R)']}
          render={(point) => <><td><button className="time-link" type="button" aria-pressed={selectedIndex === point.objectIndex} onClick={() => onSelect(point.objectIndex)}>#{point.objectIndex + 1}</button></td><td>{mapTime(point.timeMs)}</td><td>{measurement(point.x, '', true)}</td><td>{measurement(point.y, '', true)}</td></>} />
      </details>
    </> : <p className="hint">Нет сопоставленных позиций.</p>}
  </section>;
});

const Fingers = memo(function Fingers({ fingers, inputTiming, onSeek }: {
  fingers: AnalysisReport['fingers']; inputTiming: FingerTiming; onSeek: (ms: number) => void;
}) {
  const { transitions, overlaps } = inputTiming;
  return <section className="analytics-card">
    <h3>Тайминг K1/K2</h3>
    <p>Нажатия по битам записи, не физические клавиши. Удержания учитываются только с записанными началом и концом. Тайминг — по сопоставлениям с фронтом соответствующего бита, без событий только M1/M2.</p>
    <DataTable label="Тайминг K1 и K2" rows={fingers} columns={['Бит', 'Нажатия', 'Выборка тайминга', 'Среднее, мс', 'UR', 'Удержания', 'Среднее удержание, мс']}
      render={(row) => <><th scope="row">{row.key}</th><td>{measurement(row.press_count)}</td><td>{measurement(row.timing.count)}</td><td>{measurement(row.timing.mean_ms, '', true)}</td><td>{measurement(row.timing.ur_ms)}</td><td>{measurement(row.hold_count)}</td><td>{measurement(row.mean_hold_ms)}</td></>} />
    <dl className="facts">
      <dt>Средний интервал между нажатиями</dt><dd>{measurement(inputTiming.meanIntervalMs, 'мс')} · пар: {transitions.length}</dd>
      <dt>Смена / повтор записанного бита</dt><dd>{inputTiming.alternated} / {inputTiming.repeated} · смена: {measurement(inputTiming.alternationPercent, '%')}</dd>
      <dt>Перекрытие завершённых удержаний</dt><dd>{measurement(inputTiming.observedOverlapMs, 'мс')} · интервалов: {overlaps.length}</dd>
    </dl>
    <p>Длительности указаны в реальных мс. Группы нажатий с одинаковой меткой карты ({inputTiming.ambiguousPressTimes}) прерывают последовательность: порядок не восстанавливается. Перекрытия — пересечения двух удержаний с известными границами, не ошибки.</p>
    <details>
      <summary>Интервалы и чередование ({transitions.length})</summary>
      <DataTable label="Интервалы нажатий K1/K2" rows={transitions} columns={['Начало карты', 'Конец карты', 'Биты', 'Кадры', 'Интервал, мс', 'Переход']}
        render={(row) => <><td><button className="time-link" type="button" onClick={() => onSeek(row.from.mapMs)}>{mapTime(row.from.mapMs)}</button></td><td>{mapTime(row.to.mapMs)}</td><td>{row.from.key} → {row.to.key}</td><td>{row.from.frame}–{row.to.frame}</td><td>{measurement(row.intervalMs)}</td><td>{row.alternated ? 'Смена' : 'Повтор'}</td></>} />
    </details>
    <details>
      <summary>Перекрытия K1/K2 ({overlaps.length})</summary>
      <DataTable label="Перекрытия K1/K2" rows={overlaps} columns={['Начало карты', 'Конец карты', 'Кадры K1', 'Кадры K2', 'Длительность, мс']}
        render={(row) => <><td><button className="time-link" type="button" onClick={() => onSeek(row.startMapMs)}>{mapTime(row.startMapMs)}</button></td><td>{mapTime(row.endMapMs)}</td><td>{row.k1.start.frame}–{row.k1.end.frame}</td><td>{row.k2.start.frame}–{row.k2.end.frame}</td><td>{measurement(row.durationMs)}</td></>} />
    </details>
  </section>;
});

const Local = memo(function Local({ data, durationMs, timeMs, onSeek }: {
  data: AnalysisReport['local']; durationMs: number; timeMs: number; onSeek: (ms: number) => void;
}) {
  const option = useMemo(() => localOption(data, durationMs), [data, durationMs]);
  const hasUr = useMemo(() => data.some((window) => window.ur_ms !== null), [data]);
  return <section className="analytics-card">
    <h3>Скользящий UR</h3>
    <p>Круги в окнах по 10 секунд карты с шагом 5 секунд. Точка стоит в начале окна; пустые значения не соединяются и не заменяются нулём. Переход выбирает время карты.</p>
    {hasUr ? <Chart label="Скользящий UR, отдельные точки по окнам" option={option} timeMs={timeMs} onSeek={onSeek}
      onPoint={(index) => { if (data[index]) onSeek(data[index].start_ms); }} /> : <p className="hint">Ни в одном окне нет двух сопоставлений для расчёта UR.</p>}
    <details><summary>Окна и размеры выборок</summary>
      <DataTable label="Окна локальной аналитики" rows={data} columns={['Старт (вкл.)', 'Конец (не вкл.)', 'Круги', 'Замеры', 'Среднее, мс', 'UR']}
        render={(row) => <><td><button type="button" className="time-link" onClick={() => onSeek(row.start_ms)}>{mapTime(row.start_ms)}</button></td><td>{mapTime(row.end_ms)}</td><td>{measurement(row.circle_count)}</td><td>{measurement(row.count)}</td><td>{measurement(row.mean_ms, '', true)}</td><td>{measurement(row.ur_ms)}</td></>} />
    </details>
  </section>;
});

const PatternTimeline = memo(function PatternTimeline({ patterns, durationMs, timeMs, selectedIndex, onSelect, onSeek }: {
  patterns: ReturnType<typeof performanceTimeline>; durationMs: number; timeMs: number; selectedIndex: number | null;
  onSelect: (index: number) => void; onSeek: (ms: number) => void;
}) {
  const [filter, setFilter] = useState<PatternType | 'all'>('all');
  const [missesOnly, setMissesOnly] = useState(false);
  const filtered = useMemo(() => patterns.filter(p => (!missesOnly || p.misses) && (filter === 'all' || p.pattern_type === filter)), [patterns, filter, missesOnly]);
  const option = useMemo(() => patternOption(filtered, durationMs), [filtered, durationMs]);
  return <section className="analytics-card">
    <h3>Таймлайн паттернов</h3>
    <p>Красный — промах по реконструкции. Нажмите на сегмент, чтобы открыть промах, слабое попадание или первый объект.</p>
    <p className="hint">Переход объединяет два разных паттерна с общим объектом. UNKNOWN — одиночный круг или интервал без уверенного признака серии или джампа.</p>
    <div className="g-analysis-filters" role="group" aria-label="Фильтры таймлайна">
      <label className="analysis-filter"><input type="checkbox" checked={missesOnly} onChange={e => setMissesOnly(e.target.checked)} /> Только с промахами</label>
      {patterns.length > 0 && <label className="analysis-filter">Тип паттерна <select value={filter} onChange={(event) => setFilter(event.target.value as typeof filter)}>
        <option value="all">Все</option>{Object.entries(patternLabels).map(([value, name]) => <option value={value} key={value}>{name}</option>)}
      </select></label>}
    </div>
    {patterns.length > 0 ? <>
      {filtered.length > 0 && <Chart label="Сегменты паттернов на времени карты" option={option} timeMs={timeMs} onSeek={onSeek}
        onPoint={(index) => { if (filtered[index]) onSelect(filtered[index].focus); }} />}
      <details><summary>Сегменты ({filtered.length})</summary>
        <DataTable key={filter + missesOnly} label="Сегменты паттернов" rows={filtered} columns={['Начало', 'Конец', 'Паттерн', 'Промахи / оценки', 'Среднее, мс карты']}
          render={(row) => <><td><button type="button" className="time-link" aria-pressed={selectedIndex === row.focus} onClick={() => onSelect(row.focus)}>{mapTime(row.start_time_ms)}</button></td><td>{mapTime(row.end_time_ms)}</td><td>{patternLabels[row.pattern_type]}</td><td>{row.measured ? row.misses + ' / ' + row.measured : '—'}</td><td>{measurement(row.mean, '', true)}</td></>} />
      </details>
    </> : <p className="hint">Паттерны недоступны.</p>}
  </section>;
});

const Circles = memo(function Circles({ circles, selectedIndex, onSelect }: {
  circles: AnalysisReport['circles']; selectedIndex: number | null; onSelect: (index: number) => void;
}) {
  const [filter, setFilter] = useState<'all' | keyof typeof circleLabels>('all');
  const filtered = useMemo(() => filter === 'all' ? circles : circles.filter((circle) => circle.status === filter), [circles, filter]);
  return <section className="analytics-card">
    <h3>Круги и сопоставления</h3>
    <p>Статус относится к связи объекта с тапом, не к результату osu!.</p>
    <label className="analysis-filter">Состояние <select value={filter} onChange={(event) => setFilter(event.target.value as typeof filter)}>
      <option value="all">Все</option>{Object.entries(circleLabels).map(([value, name]) => <option value={value} key={value}>{name}</option>)}
    </select></label>
    <DataTable key={filter} label="Круги и сопоставления" rows={filtered} columns={['Объект', 'Время карты', 'Состояние', 'Причина']}
      render={(row) => <><td><button className="time-link" type="button" aria-pressed={selectedIndex === row.object_index} onClick={() => onSelect(row.object_index)}>#{row.object_index + 1}</button></td><td>{mapTime(row.time_ms)}</td><td>{circleLabels[row.status]}</td><td>{row.reason ? reasonLabels[row.reason] ?? row.reason : '—'}</td></>} />
  </section>;
});

type AnalyticsProps = {
  objects: import('./analysis').HitObject[];
  report: AnalysisReport;
  fingerTiming: FingerTiming;
  timeMs: number;
  durationMs: number;
  selectedIndex: number | null;
  onSelect: (index: number) => void;
  onSeek: (ms: number) => void;
};

const AnalysisSummary = memo(function AnalysisSummary({ report, fingerTiming, selectedIndex, onSelect, onSeek }: Pick<AnalyticsProps, 'report' | 'fingerTiming' | 'selectedIndex' | 'onSelect' | 'onSeek'>) {
  return <>
    <details><summary>Источники и ограничения</summary><Coverage report={report} /></details>
    <Distribution official={!!report.gameplay} timing={report.timing} />
    <details><summary>Эвристика · положение и связь нажатий с кругами</summary>
    <Heatmap circles={report.circles} selectedIndex={selectedIndex} onSelect={onSelect} />
    {report.provenance.client === 'stable' && <Fingers fingers={report.fingers} inputTiming={fingerTiming} onSeek={onSeek} />}
    <Circles circles={report.circles} selectedIndex={selectedIndex} onSelect={onSelect} /></details>
  </>;
});

export default function Analytics({ objects, report, fingerTiming, timeMs, durationMs, selectedIndex, onSelect, onSeek }: AnalyticsProps) {
  const segments = useMemo(() => performanceTimeline(report, objects), [report, objects]);
  return <section className="analytics-workspace" aria-labelledby="analytics-title">
    <h2 id="analytics-title">Тайминг и паттерны</h2>
    <div className="analytics-grid">
      <PatternTimeline patterns={segments} durationMs={durationMs} timeMs={timeMs} selectedIndex={selectedIndex} onSelect={onSelect} onSeek={onSeek} />
      <Local data={report.local} durationMs={durationMs} timeMs={timeMs} onSeek={onSeek} />
      <AnalysisSummary report={report} fingerTiming={fingerTiming} selectedIndex={selectedIndex} onSelect={onSelect} onSeek={onSeek} />
    </div>
  </section>;
}
