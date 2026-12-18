import { useDeferredValue, useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { measurement } from './analysis';
import type { Candidate } from './attempt';
import { Glyph } from './GraphiteIcons';
import { replayAccuracyText } from './graphitePresentation';

import './graphite-catalog.css';

type Entry = {
  id: string; player: string; map_title: string; beatmap_hash: string; played_at_ms: number;
  mods: number; client: string; client_version: number; analysis_status: string;
  analysis_version: string; stale: boolean; map_available: boolean; audio_available: boolean; linked: boolean;
  frame_count: number; circle_count: number; reconstructed_count: number;
  timing_count: number; mean_offset_ms: number | null;
  gameplay_summary?: { source: 'recorded' | 'reconstructed'; accuracy: number; max_combo: number; misses: number } | null;
};
type Profile = { name: string | null; imported: number; analyzed: number; history: Entry[] };
type LibraryProps = { onOpen: (id: string) => void };
type Order = 'newest' | 'oldest' | 'map';
const PAGE_SIZE = 100;
const showAccuracy = (e: Entry) => replayAccuracyText(e.gameplay_summary?.accuracy);
const showCombo = (e: Entry) => e.gameplay_summary ? e.gameplay_summary.max_combo + '×' : '—';
const summarySource = (e: Entry) => !e.gameplay_summary ? 'Итог недоступен' : e.gameplay_summary.source === 'recorded' ? 'Итог из .osr' : 'По реконструкции';
const date = new Intl.DateTimeFormat('ru-RU', { dateStyle: 'medium', timeStyle: 'short' });
const shortDay = new Intl.DateTimeFormat('ru-RU', { day: '2-digit', month: '2-digit', year: 'numeric' });
const shortClock = new Intl.DateTimeFormat('ru-RU', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });

export function ReplayDate({ ms }: { ms: number }) {
  const instant = new Date(ms);
  if (!Number.isFinite(instant.getTime())) return <span aria-label="Дата недоступна">—</span>;
  return <time className="g-catalog-date" dateTime={instant.toISOString()} title={date.format(instant)}>
    {shortDay.format(instant)}{' '}<span>{shortClock.format(instant)}</span>
  </time>;
}
const mods = [[1, 'NF'], [2, 'EZ'], [8, 'HD'], [16, 'HR'], [32, 'SD'], [64, 'DT'], [256, 'HT'], [512, 'NC'], [16384, 'PF'], [2 ** 29, 'V2']] as const;


export function modLabel(bits: number) {
  const unknown = bits & ~mods.reduce((sum, [bit]) => sum | bit, 0);
  const known = mods.filter(([bit]) => (bits & bit) && !(bit === 64 && (bits & 512)) && !(bit === 32 && (bits & 16384)));
  const labels = known.map(([, label]) => label).join(' ');
  return unknown ? `${labels} +0x${(unknown >>> 0).toString(16)}`.trim() : labels || 'NM';
}

function analysisLabel(entry: Entry) {
  return entry.stale ? 'Устаревший' : entry.analysis_status === 'partial' ? 'Частичная реконструкция' : 'Наблюдения';
}


function ReplayMark() {
  return <span className="g-catalog-art" aria-hidden="true"><Glyph name="replayMark" size={14} /></span>;
}
export function ModTags({ bits }: { bits: number }) {
  return <span className="g-catalog-mods">{modLabel(bits).split(' ').map(value => <span key={value}>{value}</span>)}</span>;
}

function ShortHistory({ entries, onOpen }: LibraryProps & { entries: Entry[] }) {
  if (!entries.length) return <p className="hint">Сохранённых реплеев пока нет.</p>;
  return <div className="table-scroll" tabIndex={0} role="region" aria-label="Последние реплеи">
    <table><thead><tr><th>Карта</th><th>Игрок</th><th>Дата</th><th>Анализ</th></tr></thead>
      <tbody>{entries.map((entry) => <tr key={entry.id}>
        <td><button className="time-link" type="button" onClick={() => onOpen(entry.id)}>{entry.map_title}</button></td>
        <td>{entry.player}</td><td>{date.format(entry.played_at_ms)}</td>
        <td>{analysisLabel(entry)}</td>
      </tr>)}</tbody>
    </table>
  </div>;
}

export function RecentReplays({ onOpen }: LibraryProps) {
  const [entries, setEntries] = useState<Entry[] | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    let current = true;
    void invoke<Entry[]>('library_list').then(
      (rows) => { if (current) setEntries(rows.slice(0, 5)); },
      (reason) => { if (current) setError(String(reason)); },
    );
    return () => { current = false; };
  }, []);
  return <section className="panel" aria-labelledby="latest-local-replays">
    <div className="section-title"><h2 id="latest-local-replays">Последние локальные анализы</h2></div>
    {error ? <p role="alert" className="error">{error}</p> : entries ? <ShortHistory entries={entries} onOpen={onOpen} /> : <p role="status">Загрузка…</p>}
  </section>;
}

export function ReplayLibrary({ onOpen }: LibraryProps) {
  const [entries, setEntries] = useState<Entry[]>([]);
  const [profile, setProfile] = useState<Profile | null>(null);
  const [order, setOrder] = useState<Order>('newest');
  const [query, setQuery] = useState('');
  const [offset, setOffset] = useState(0);
  const [refresh, setRefresh] = useState(0);
  const [confirmation, setConfirmation] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const search = useDeferredValue(query);

  useEffect(() => {
    let current = true;
    setLoading(true);
    void Promise.all([
      invoke<Entry[]>('library_list', { query: search, order, offset }),
      invoke<Profile>('library_profile'),
    ]).then(([rows, user]) => {
      if (!current) return;
      if (!rows.length && offset > 0) setOffset(Math.max(0, offset - PAGE_SIZE));
      setEntries(rows);
      setProfile(user);
    }, (reason) => { if (current) setError(String(reason)); })
      .finally(() => { if (current) setLoading(false); });
    return () => { current = false; };
  }, [search, order, offset, refresh]);

  async function mutate(command: 'library_delete' | 'library_link', entry: Entry) {
    setBusy(true);
    setError('');
    try {
      await invoke(command, { id: entry.id, ...(command === 'library_link' ? { linked: !entry.linked } : {}) });
      setConfirmation(null);
      setRefresh((value) => value + 1);
    } catch (reason) { setError(String(reason)); }
    finally { setBusy(false); }
  }


  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [details, setDetails] = useState(false);
  const [modFilter, setModFilter] = useState('all');
  const visible = modFilter === 'all' ? entries : entries.filter((entry) => modLabel(entry.mods).split(' ').includes(modFilter));
  const selected = visible.find((entry) => entry.id === selectedId) ?? visible[0];
  const canLink = !!selected && profile?.name?.toLowerCase() === selected.player.toLowerCase();
  const [comparison, setComparison] = useState<{ selected: string; peer?: Entry; message?: string; pending?: boolean } | null>(null);
  const currentComparison = comparison?.selected === selected?.id ? comparison : null;
  async function findComparison(entry: Entry) {
    setComparison({ selected: entry.id, pending: true });
    const stillCurrent = (next: { peer?: Entry; message?: string }) => {
      setComparison((previous) => previous?.selected === entry.id ? { selected: entry.id, ...next } : previous);
    };
    try {
      const newer = await invoke<Candidate[]>('library_attempts', { original: entry.id });
      const sameMap = (await invoke<Entry[]>('library_list', { query: entry.map_title })).filter(
        (row) => row.id !== entry.id && row.beatmap_hash === entry.beatmap_hash && row.linked && !row.stale &&
          row.mods === entry.mods && row.client === entry.client && row.client_version === entry.client_version &&
          row.analysis_version === entry.analysis_version,
      );
      const next = newer.map((candidate) => sameMap.find((row) => row.id === candidate.id)).find(Boolean);
      if (next) { stillCurrent({ peer: next }); return; }
      // The native matcher returns subsequent games only. Verify the reverse relationship for a newer selection.
      for (const older of sameMap.filter((row) => row.played_at_ms < entry.played_at_ms).slice(0, 5)) {
        const after = await invoke<Candidate[]>('library_attempts', { original: older.id });
        if (after.some((candidate) => candidate.id === entry.id)) { stillCurrent({ peer: older }); return; }
      }
      stillCurrent({ message: 'В найденных реплеях нет подтверждённой пары. Для сравнения нужны две привязанные игры без модов на одной карте и версии lazer.' });
    } catch (reason) { stillCurrent({ message: String(reason) }); }
  }
  return <section className="g-catalog" aria-labelledby="replay-library-title">
    <div className="g-catalog-main g-catalog-surface">
      <h2 id="replay-library-title">Библиотека реплеев</h2>
      <div className="g-catalog-filters">
        <label className="g-catalog-search"><Glyph name="search" size={18} />
          <input type="search" aria-label="Поиск по карте или игроку" value={query} maxLength={200} placeholder="Поиск по карте или игроку"
            onChange={(event) => { setQuery(event.target.value); setOffset(0); setConfirmation(null); setError(''); }} />
        </label>
        <label className="g-catalog-sort g-catalog-filter">
          <Glyph name="sliders" size={15} /><select aria-label="Фильтр модов на странице" title="Фильтр модов на текущей странице" value={modFilter}
            onChange={(event) => { setModFilter(event.target.value); setSelectedId(null); setConfirmation(null); setDetails(false); }}>
            <option value="all">Все моды</option><option>NM</option>{mods.map(([, label]) => <option key={label}>{label}</option>)}
          </select>
        </label>
        <label className="g-catalog-sort"><Glyph name="sort" size={15} /><span>Сортировка</span><select aria-label="Сортировка реплеев" value={order}
          onChange={(event) => { setOrder(event.target.value as Order); setOffset(0); setConfirmation(null); }}>
          <option value="newest">Сначала новые</option><option value="oldest">Сначала старые</option><option value="map">По карте</option>
        </select></label>
      </div>
      {loading && <p className="hint" role="status">Загрузка…</p>}
      {error && <p className="error" role="alert">{error}</p>}
      {!loading && !error && !entries.length && <p className="g-catalog-empty">{query ? 'По этому запросу ничего не найдено.' : 'Библиотека пуста. Откройте файл .osr, чтобы добавить попытку.'}</p>}
        {!loading && entries.length > 0 && visible.length === 0 && <p className="g-catalog-empty">На этой странице нет реплеев с выбранным модом.</p>}
    {visible.length > 0 && <div className="g-catalog-table" tabIndex={0} role="region" aria-label="Импортированные реплеи">
        <table><thead><tr><th>Карта</th><th>Моды</th><th>Точность</th><th>Макс. комбо</th><th>Промахи</th><th>Дата</th></tr></thead>
          <tbody>{visible.map((entry) => <tr key={entry.id} data-selected={entry.id === selected?.id} title={summarySource(entry)}
            onClick={() => { setSelectedId(entry.id); setDetails(false); setConfirmation(null); }}>
            <td><div className="g-catalog-map-cell">
              <button className="g-catalog-select" type="button" aria-pressed={entry.id === selected?.id}
                aria-label={'Выбрать: ' + entry.map_title}
                onClick={(event) => { event.stopPropagation(); setSelectedId(entry.id); setDetails(false); setConfirmation(null); }}><ReplayMark /></button>
              <span><button className="time-link g-catalog-map-title" type="button"
                onClick={(event) => { event.stopPropagation(); onOpen(entry.id); }}>{entry.map_title}</button>
              <small>{entry.player}</small></span>
            </div></td>
            <td><ModTags bits={entry.mods} /></td><td>{showAccuracy(entry)}</td><td>{showCombo(entry)}</td><td>{entry.gameplay_summary?.misses ?? '—'}</td>
            <td><ReplayDate ms={entry.played_at_ms} /></td>
          </tr>)}</tbody>
        </table>
      </div>}
      {(offset > 0 || entries.length === PAGE_SIZE) && <div className="pagination">
        <button type="button" className="secondary" disabled={loading || offset === 0} onClick={() => { setConfirmation(null); setOffset(offset - PAGE_SIZE); }}>Назад</button>
        <span>Страница {1 + offset / PAGE_SIZE}</span>
        <button type="button" className="secondary" disabled={loading || entries.length < PAGE_SIZE} onClick={() => { setConfirmation(null); setOffset(offset + PAGE_SIZE); }}>Далее</button>
      </div>}
    </div>
    <aside className="g-catalog-side g-catalog-surface" aria-label="Выбранный реплей">
      {selected ? <>
        <div className="g-catalog-selection">
          <h3 className="g-catalog-selection-title">{selected.map_title}</h3>
          <p className="g-catalog-muted">{selected.player}</p>
          <div className="g-catalog-meta"><ModTags bits={selected.mods} /><ReplayDate ms={selected.played_at_ms} /><span>{summarySource(selected)}</span></div>
        </div>
        <dl className="g-catalog-stats">
          <div><dt>Точность</dt><dd>{showAccuracy(selected)}</dd></div><div><dt>Макс. комбо</dt><dd>{showCombo(selected)}</dd></div><div><dt>Промахи</dt><dd>{selected.gameplay_summary?.misses ?? '—'}</dd></div>
        </dl>
        <div className="g-catalog-coverage">
          <div><span>Реконструкция кругов</span><strong>{selected.reconstructed_count} из {selected.circle_count}</strong></div>
          {selected.circle_count > 0 && <meter min={0} max={selected.circle_count} value={Math.min(selected.circle_count, selected.reconstructed_count)} aria-label="Доля реконструированных кругов" />}
        </div>
        <div className="g-catalog-actions"><button type="button" className="g-catalog-open g-icon-label" onClick={() => onOpen(selected.id)}><Glyph name="play" size={15} />Открыть анализ</button>
        <button type="button" className="secondary g-catalog-open g-icon-label" disabled={currentComparison?.pending}
          aria-expanded={!!currentComparison} onClick={() => currentComparison ? setComparison(null) : void findComparison(selected)}><Glyph name="compare" size={15} />{currentComparison?.pending ? 'Ищу пару…' : 'Сравнить'}</button>
          <button type="button" className="g-catalog-more g-icon-label" aria-expanded={details} onClick={() => setDetails(!details)}><Glyph name="details" size={14} />Сведения о реплее</button></div>
        {currentComparison?.message && <p className="hint g-compare-status" role="status">{currentComparison.message}</p>}
        {currentComparison?.peer && <section className="g-catalog-compare" aria-label="Сравнение итогов двух реплеев">
          <h3>Итоги двух попыток</h3>
          <table><thead><tr><th>Дата</th><th>Точность</th><th>Макс. комбо</th><th>Промахи</th></tr></thead>
          <tbody>{[selected, currentComparison.peer].sort((a,b) => a.played_at_ms-b.played_at_ms).map(row => <tr key={row.id}><td><ReplayDate ms={row.played_at_ms} /><small>{summarySource(row)}</small></td>
            <td>{showAccuracy(row)}</td><td>{showCombo(row)}</td><td>{row.gameplay_summary?.misses ?? '—'}</td></tr>)}</tbody></table>
          <p className="hint">Покадровое сравнение доступно для подходящего стрима в AI Coach.</p>
          <button className="time-link" type="button" onClick={() => onOpen(currentComparison.peer!.id)}>Открыть вторую попытку</button>
        </section>}
        {details && <div className="g-catalog-details">
          <p>Клиент: {selected.client} {selected.client_version} · {selected.analysis_version}</p>
          <p>{analysisLabel(selected)} · Среднее смещение: {measurement(selected.mean_offset_ms, 'мс', true)}</p>
          <p>Карта: {selected.map_available ? 'есть' : 'нет'} · Аудио: {selected.audio_available ? 'есть' : 'нет'}</p>
          {selected.linked || canLink
            ? <button className="secondary" type="button" disabled={busy || loading} onClick={() => void mutate('library_link', selected)}>{selected.linked ? 'Отвязать' : 'Привязать'}</button>
            : <small>{profile?.name ? 'Имя не совпадает' : 'Нет локального профиля'}</small>}
          {confirmation === selected.id ? <div role="group" aria-label="Подтверждение удаления">
            <p>Удалить локальную копию? Оригинальные файлы не изменятся.</p>
            <button type="button" disabled={busy} onClick={() => void mutate('library_delete', selected)}>Подтвердить</button>{' '}
            <button className="secondary" type="button" disabled={busy} onClick={() => setConfirmation(null)}>Отмена</button>
          </div> : <button className="secondary" type="button" disabled={busy || loading} onClick={() => setConfirmation(selected.id)}>Удалить</button>}
        </div>}
      </> : <p className="hint">Здесь появятся сведения о выбранном реплее.</p>}
    </aside>
  </section>;
}
