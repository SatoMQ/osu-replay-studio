import type { FormEvent } from 'react';
import { Glyph } from '../GraphiteIcons';
import { ModTags, ReplayDate, modLabel } from '../Library';
import { replayAccuracyText } from '../graphitePresentation';
import { profileUrChart } from './profileUrChart';
import {
  chartableAttempts, latestTimingBreakdown, localDayKey, profilePeriods, profileTrendMinAttempts, profileTrendMinSamples,
  type LocalProfileAnalytics, type LocalProfileCohort, type LocalProfileCoverage,
  type ProfilePeriod, type ProfileRange,
} from './localProfileData';

export type LinkedReplay = {
  id: string;
  map_title: string;
  played_at_ms: number;
  mods: number;

};
export type LocalIdentity = { name: string | null; imported: number; analyzed: number; history: LinkedReplay[] };

const number = new Intl.NumberFormat('ru-RU');
const decimal = new Intl.NumberFormat('ru-RU', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const signed = new Intl.NumberFormat('ru-RU', { minimumFractionDigits: 2, maximumFractionDigits: 2, signDisplay: 'exceptZero' });
const month = new Intl.DateTimeFormat('ru-RU', { month: 'long', year: 'numeric' });
const calendarDate = new Intl.DateTimeFormat('ru-RU', { weekday: 'long', day: 'numeric', month: 'long' });
const longDate = new Intl.DateTimeFormat('ru-RU', { dateStyle: 'medium', timeStyle: 'short' });
const noData = '—';
const format = (n: number | null | undefined, f = decimal) => n == null || !Number.isFinite(n) ? noData : f.format(n);
const stat = (n: number | null | undefined) => format(n, number);
const delta = (n: number | null | undefined) => n == null || !Number.isFinite(n) ? noData : signed.format(n) + ' мс';

export function ProfileIdentity({ identity, coverage, period, onLibrary, onImport, linkAction }: {
  identity: LocalIdentity;
  coverage?: LocalProfileCoverage;
  period: ProfilePeriod;
  onLibrary: () => void;
  onImport: () => void;
  linkAction?: React.ReactNode;
}) {
  const hasScope = !!coverage?.linked;
  return <section className="g-catalog-surface g-local-identity">
    <div className="g-profile-avatar"><Glyph name="profile" size={44} /></div>
    <div className="g-local-name">
      <h2>{identity.name ?? 'Локальный профиль'}</h2>
      <p>Локальный профиль · osu!standard</p>
      <small>Данные из связанных .osr</small>
      {linkAction}
    </div>
    {hasScope && coverage && <dl className="g-local-kpis">
      <div><dt>Связано за {period} дн.</dt><dd>{stat(coverage.linked)}</dd></div>
      <div><dt>Актуальных отчётов</dt><dd>{stat(coverage.current)} из {stat(coverage.linked)}</dd></div>
      <div><dt>С измерениями тайминга</dt><dd>{stat(coverage.timing)}</dd></div>
    </dl>}
    {!identity.imported && <div className="g-local-identity-actions">
      <button type="button" className="secondary g-icon-label" onClick={onImport}><Glyph name="plus" size={15} />Открыть .osr</button>
      <button type="button" className="time-link g-icon-label" onClick={onLibrary}><Glyph name="library" size={15} />В библиотеку</button>
    </div>}
  </section>;
}

export function ProfileNameForm({ identity, name, setName, submit, saving, error, onLibrary }: {
  identity: LocalIdentity;
  name: string;
  setName: (name: string) => void;
  submit: (event: FormEvent<HTMLFormElement>) => void;
  saving: boolean;
  error: string | null;
  onLibrary: () => void;
}) {
  const form = <><p className="g-local-muted">Сохрани имя из реплея. Затем нажми «Найти по нику» в профиле или привяжи отдельную попытку в библиотеке.</p>
    <form className="g-local-form" onSubmit={submit}>
      <label>Имя в реплеях <input type="text" value={name} onChange={(event) => setName(event.target.value)} maxLength={64} required /></label>
      <button type="submit" className="secondary" disabled={saving || !name.trim() || name.trim() === identity.name}>{saving ? 'Сохранение…' : 'Сохранить'}</button>
    </form>
    {error && <p className="error" role="alert">{error}</p>}
    {!!identity.name && !identity.imported && <button type="button" className="time-link" onClick={onLibrary}>Перейти к реплеям</button>}
  </>;
  return identity.imported
    ? <details className="g-catalog-surface g-local-name-form"><summary>Локальный профиль и привязка</summary>{form}</details>
    : <section className="g-catalog-surface g-local-name-form"><h3>{identity.name ? 'Связать попытки' : 'Настроить локальный профиль'}</h3>{form}</section>;
}

export function ProfileCalendar({ snapshot, range, nowMs }: {
  snapshot: LocalProfileAnalytics;
  range: ProfileRange;
  nowMs: number;
}) {
  const now = new Date(nowMs);
  const year = now.getFullYear(), m = now.getMonth();
  const first = new Date(year, m, 1);
  const offset = (first.getDay() + 6) % 7;
  const length = new Date(year, m + 1, 0).getDate();
  const days = new Map(snapshot.activity.map(day => [localDayKey(day.start_ms), day.count]));
  const today = localDayKey(nowMs);
  return <section className="g-catalog-surface g-profile-calendar g-local-calendar" aria-labelledby="local-profile-activity">
    <div className="g-local-panel-head"><h3 id="local-profile-activity" className="g-icon-label"><Glyph name="calendar" size={15} />Локальная активность</h3><span>{month.format(now)}</span></div>
    {snapshot.coverage.linked === 0 ? <p className="g-local-muted">За выбранный период связанных попыток нет.</p> : <>
      <div className="g-calendar-grid" aria-label="Связанные попытки по дате игры">
        {['Пн','Вт','Ср','Чт','Пт','Сб','Вс'].map(day => <small key={day}>{day}</small>)}
        {Array.from({ length: offset }, (_, i) => <span key={'blank'+i} aria-hidden="true" />)}
        {Array.from({ length }, (_, i) => {
          const day = new Date(year, m, i + 1);
          const key = localDayKey(day.getTime());
          const inRange = day.getTime() >= range.start_ms && day.getTime() < range.end_ms;
          const count = inRange ? (days.get(key) ?? 0) : null;
          const text = count === null ? 'вне выбранного периода' : 'связанных попыток: ' + stat(count);
          return <span key={key} className="g-calendar-day" data-level={Math.min(count ?? 0, 4)} data-outside={count === null}
            aria-current={key === today ? 'date' : undefined} title={calendarDate.format(day) + ' · ' + text}
            aria-label={calendarDate.format(day) + ' · ' + text}>{i + 1}</span>;
        })}
      </div>
      <small>По дате игры · за период связано {stat(snapshot.coverage.linked)}.</small>
    </>}
  </section>;
}

function TimingHistory({ cohort }: { cohort: LocalProfileCohort }) {
  const data = chartableAttempts(cohort.attempts);
  if (!cohort.trend || data.length < profileTrendMinAttempts) return null;
  const chart = profileUrChart(data.map(p => ({ at: p.played_at_ms, ur: p.timing!.ur_ms! })));
  if (!chart || chart.count < profileTrendMinAttempts) return null;
  return <section className="g-local-trend" aria-label="Тайминг совместимых попыток">
    <dl><div><dt>Медиана UR</dt><dd>{format(cohort.trend.median_ur_ms)}</dd></div><div><dt>Медиана смещения</dt><dd>{delta(cohort.trend.median_ms)}</dd></div></dl>
    <figure className="g-local-trend-chart" aria-labelledby="profile-ur-caption">
      <figcaption id="profile-ur-caption"><strong>История UR</strong><span>Чем ниже, тем ровнее тайминг · попыток: {stat(chart.count)}</span></figcaption>
      <div className="g-ur-grid">
        <div className="g-ur-y" aria-hidden="true">{chart.yTicks.map(t => <span key={t.value} style={{ top: t.y + '%' }}>{stat(t.value)}</span>)}</div>
        <svg viewBox="0 0 800 100" preserveAspectRatio="none" role="img" aria-label={'UR: ' + stat(chart.count) + ' совместимых попыток, по времени игры'}>
          {chart.yTicks.map(t => <path key={t.value} d={`M0 ${t.y} H800`} />)}
          {chart.lines.map(segment => <polyline key={segment[0].at} points={segment.map(p => (p.x * 8).toFixed(3) + ',' + p.y.toFixed(3)).join(' ')} />)}
          {chart.points.map(p => <circle key={p.at + ':' + p.ur} cx={p.x * 8} cy={p.y} r={2}>
            <title>{longDate.format(p.at)} · UR {format(p.ur)}{p.count > 1 ? ' · попыток: ' + stat(p.count) : ''}</title></circle>)}
        </svg>
        <div className="g-ur-x" aria-label="Временная ось">{chart.time.ticks.map(t => <span key={t.x} data-at={t.x} style={{ left: t.x + '%' }}>{t.label}</span>)}</div>
      </div>
      <div className="g-ur-axis-note">{chart.time.hint}{chart.sameInstant ? ' · Все попытки записаны в один момент.' : ''}</div>
    </figure>
  </section>;
}

export function ProfileComparison({ snapshot, cohort, onOpen, period, setPeriod, filters }: {
  snapshot?: LocalProfileAnalytics;
  cohort: LocalProfileCohort | undefined;
  onOpen: (id: string) => void;
  period: ProfilePeriod;
  setPeriod: (period: ProfilePeriod) => void;
  filters: React.ReactNode;
}) {
  const timingCount = cohort ? chartableAttempts(cohort.attempts).length : 0;
  const attempts = cohort?.attempts ?? [];
  const visible = attempts.slice(-5);
  const latestTiming = latestTimingBreakdown(visible);
  const coverage = snapshot?.coverage;
  return <section className="g-catalog-surface g-local-comparison" aria-labelledby="local-profile-comparable">
    <div className="g-local-panel-head"><h3 id="local-profile-comparable">Сопоставимые попытки</h3>
      <label className="g-local-period"><span>Период</span> <select value={period} onChange={(event) => setPeriod(Number(event.target.value) as ProfilePeriod)}>
        {profilePeriods.map(days => <option key={days} value={days}>{days} дней</option>)}
      </select></label>
    </div>
    {filters}
    {snapshot && !cohort && <p className="g-local-muted">{coverage?.linked
      ? 'Нет совместимых попыток с текущим полным отчётом по этому набору.'
      : 'За выбранный период нет связанных попыток.'}</p>}
    {cohort && <>
      {!cohort.trend && <p className="g-local-notice"><Glyph name="details" size={14} /><span><b>Тренд UR не построен.</b> Подходящих попыток: {stat(timingCount)} из {profileTrendMinAttempts}. Нужно не меньше {profileTrendMinSamples} измерений на попытку.</span></p>}
      <TimingHistory cohort={cohort} />
      {visible.length > 0 && <div className="g-local-table g-catalog-table" role="region" aria-label="Измерения совместимых попыток" tabIndex={0}>
        <table><thead><tr><th>Попытка</th><th>UR</th><th>Медиана смещения</th><th>Точность</th><th>Промахи</th></tr></thead>
          <tbody>{visible.map((row, i) => <tr key={row.id}><td>
            {attempts.length === 2 && <span className="g-local-attempt-tag" aria-hidden="true">{i === 0 ? 'A' : 'B'}</span>}
            <button type="button" className="time-link g-local-attempt" onClick={() => onOpen(row.id)}
              aria-label={'Открыть попытку от ' + longDate.format(row.played_at_ms)}><ReplayDate ms={row.played_at_ms} /></button></td>
            <td>{format(row.timing?.ur_ms)}</td><td>{delta(row.timing?.median_ms)}</td>
            <td>{replayAccuracyText(row.accuracy)}</td>
            <td title={row.judgements ? stat(row.judgements.misses) + ' из ' + stat(row.judgements.count) + ' проверенных основных объектов' : undefined}>{stat(row.judgements?.misses)}</td>
          </tr>)}</tbody>
        </table>
      </div>}
      <div className="g-local-compare-note">
        {latestTiming && <small className="g-local-timing-breakdown">Тайминг {longDate.format(latestTiming.played_at_ms)} (n = {stat(latestTiming.timing.count)}): раньше {stat(latestTiming.timing.early)} · позже {stat(latestTiming.timing.late)} · ровно {stat(latestTiming.timing.zero)}.</small>}
        <small>Минус в смещении означает раньше. Промахи по основным объектам, без частей слайдера.</small>
        {attempts.length === 2 && <small>Две попытки не доказывают тренд.</small>}
        {attempts.length > visible.length && <small>В таблице последние {visible.length} попыток набора из {stat(attempts.length)}.</small>}
      </div>
    </>}
    {!!coverage?.linked && <small className="g-local-coverage">За период: {stat(coverage.timing)} с таймингом, {stat(coverage.accuracy)} с точностью.
      {coverage.linked > coverage.current ? ' Без актуального отчёта: ' + stat(coverage.linked - coverage.current) + '.' : ''}
      {coverage.partial > 0 ? ' Неполные: ' + stat(coverage.partial) + '.' : ''}
      {(coverage.mismatched ?? 0) > 0 ? ' Расхождения с записью: ' + stat(coverage.mismatched) + '.' : ''}
      {(coverage.invalid ?? 0) > 0 ? ' Некорректные отчёты: ' + stat(coverage.invalid) + '.' : ''}
    </small>}
  </section>;
}

export function RecentLinkedReplays({ entries, accuracies, onOpen, onLibrary }: {
  entries: readonly LinkedReplay[];
  accuracies: ReadonlyMap<string, number>;
  onOpen: (id: string) => void;
  onLibrary: () => void;
}) {
  return <section className="g-catalog-surface" aria-labelledby="local-profile-recent">
    <div className="g-local-panel-head"><h3 id="local-profile-recent">Последние локальные разборы</h3>
      <button type="button" className="time-link g-icon-label" onClick={onLibrary}><Glyph name="library" size={15} />В библиотеку</button></div>
    {!entries.length ? <p className="g-local-muted">Нет связанных разборов за выбранный период.</p> :
      <div className="g-local-table g-catalog-table" role="region" aria-label="Связанные разборы за период" tabIndex={0}>
        <table><thead><tr><th>Карта</th><th>Моды</th><th>Точность</th><th>Дата игры</th></tr></thead>
          <tbody>{entries.map(row => <tr key={row.id}>
            <td><button type="button" className="time-link g-local-replay-title" onClick={() => onOpen(row.id)}>{row.map_title}</button></td>
            <td><ModTags bits={row.mods} /></td>
            <td title={accuracies.has(row.id) ? 'Точность реконструкции, сверенная с итогом .osr' : undefined}>{replayAccuracyText(accuracies.get(row.id))}</td>
            <td><ReplayDate ms={row.played_at_ms} /></td>
          </tr>)}</tbody>
        </table>
      </div>}
  </section>;
}

export function CohortFilters({ cohorts, selected, mapDigest, setMap, mods, setMods, setCohort }: {
  cohorts: readonly LocalProfileCohort[];
  selected?: LocalProfileCohort;
  mapDigest: string;
  setMap: (digest: string) => void;
  mods: string;
  setMods: (mods: string) => void;
  setCohort: (id: string) => void;
}) {
  if (!cohorts.length) return null;
  const maps = [...new Map(cohorts.map(cohort => [cohort.map_digest, cohort.map_title])).entries()];
  const matchingMap = cohorts.filter(cohort => cohort.map_digest === mapDigest);
  const matchingMods = matchingMap.filter(cohort => !mods || String(cohort.mods) === mods);
  const modOptions = [...new Set(matchingMap.map(cohort => cohort.mods))].sort((a, b) => a - b);
  return <div className="g-local-filters" role="group" aria-label="Фильтры совместимости">
    <label>Карта<select value={mapDigest} onChange={(event) => setMap(event.target.value)}>
      {maps.map(([digest, title]) => <option key={digest} value={digest}>{title}{maps.filter(([, other]) => other === title).length > 1 ? ' · ' + digest.slice(0, 8) : ''}</option>)}
    </select></label>
    <label>Моды<select value={mods} onChange={(event) => setMods(event.target.value)}>
      <option value="">Все</option>{modOptions.map(bits => <option key={bits} value={String(bits)}>{modLabel(bits)}</option>)}
    </select></label>
    {matchingMods.length > 1 && <label>Набор<select value={selected?.id ?? ''} onChange={(event) => setCohort(event.target.value)}>
      {matchingMods.map((cohort, index) => <option key={cohort.id} value={cohort.id}>Группа {index + 1} · {modLabel(cohort.mods)} · {stat(cohort.clock_rate)}× · попыток: {stat(cohort.attempts.length)}</option>)}
    </select></label>}
    {selected && <><span className="g-local-cohort-meta"><ModTags bits={selected.mods} /><span>{stat(selected.clock_rate)}×</span></span>
      <details className="g-local-cohort-details"><summary>Условия сравнения</summary>
        <dl><div><dt>Клиент и сборка</dt><dd>{selected.client} · {selected.client_version}</dd></div>
          <div><dt>Движок реконструкции</dt><dd>{selected.engine_version || noData}</dd></div>
          {selected.engine_revision && <div><dt>Ревизия движка</dt><dd>{selected.engine_revision}</dd></div>}
          <div><dt>Версия анализа</dt><dd>{selected.analysis_version} · контракт {selected.contract_version}</dd></div>
          <div><dt>Отпечаток карты</dt><dd>{selected.map_digest}</dd></div></dl>
      </details></>}
  </div>;
}
