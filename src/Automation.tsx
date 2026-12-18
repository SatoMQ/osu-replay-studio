import { Channel, invoke } from '@tauri-apps/api/core';
import { useEffect, useRef, useState } from 'react';

type Kind = 'maps' | 'replays';
type Progress = { visited: number; maps: number; replays: number; skipped: number };
type Root = { id: string; kind: Kind; path: string; available: boolean };
type Status = { roots: Root[]; progress: Progress };
type Replay = { id: string; name: string; hash: string; map_indexed: boolean };
type BatchProgress = { total: number; completed: number; succeeded: number; failed: number; cancelled: boolean; last_error: string | null };

export async function resolveReplayMap(file: File): Promise<Uint8Array> {
  const header = new Uint8Array(await file.slice(0, 39).arrayBuffer());
  return new Uint8Array(await invoke<ArrayBuffer>('automation_resolve_map', { header: [...header] }));
}

const audioMime: Record<string, string> = {
  mp3: 'audio/mpeg', ogg: 'audio/ogg', wav: 'audio/wav', m4a: 'audio/mp4',
  flac: 'audio/flac', opus: 'audio/ogg',
};

export async function loadIndexedAudio(hash: string, filename: string): Promise<File | null> {
  const name = filename.split(/[\\/]/).at(-1);
  if (!name) return null;
  const type = audioMime[name.split('.').at(-1)?.toLowerCase() ?? ''];
  if (!type) return null;
  try {
    const bytes = await invoke<ArrayBuffer>('automation_audio', { hash, filename });
    return new File([bytes], name, { type });
  } catch {
    // Removing/moving the source leaves replay playback and manual audio import available.
    return null;
  }
}

export async function readIndexedReplay(id: string, name: string): Promise<File> {
  return new File([await invoke<ArrayBuffer>('automation_read_replay', { id })], name);
}

export function AutomationSettings() {
  const [status, setStatus] = useState<Status | null>(null);
  const [operation, setOperation] = useState<'picker' | 'scan' | null>(null);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [error, setError] = useState('');

  useEffect(() => {
    let active = true;
    void invoke<Status>('automation_status').then(value => {
      if (active) setStatus(value);
    }, reason => { if (active) setError(String(reason)); });
    return () => { active = false; };
  }, []);

  const modify = async (command: 'automation_choose_root' | 'automation_remove_root', args: Record<string, string>) => {
    setOperation('picker'); setError('');
    try { setStatus(await invoke<Status>(command, args)); }
    catch (reason) { setError(String(reason)); }
    finally { setOperation(null); }
  };

  const scan = async () => {
    setOperation('scan'); setError(''); setProgress(null);
    const channel = new Channel<Progress>();
    channel.onmessage = setProgress;
    try {
      const current = await invoke<Progress>('automation_index', { progress: channel });
      setStatus(await invoke<Status>('automation_status'));
      setProgress(current);
    } catch (reason) { setError(String(reason)); }
    finally { setOperation(null); }
  };
  const cancel = async () => {
    try { await invoke('automation_cancel_index'); }
    catch (reason) { setError(String(reason)); }
  };
  const summary = operation === 'scan' ? progress : status?.progress;
  return <section className="settings-section">
    <h2>Local Sources</h2>
    <p>Выберите Songs, папку экспортов или коллекцию архивов карт и папку реплеев. Базы и файлы игры не изменяются.</p>
    <p className="hint">osu!lazer — автоматический поиск карты и музыки через Realm и хешированное хранилище. Достаточно открыть .osr.</p>
    <div className="coach-actions">
      <button type="button" className="secondary" disabled={operation !== null} onClick={() => void modify('automation_choose_root', { kind: 'maps' })}>Папка карт</button>
      <button type="button" className="secondary" disabled={operation !== null} onClick={() => void modify('automation_choose_root', { kind: 'replays' })}>Папка реплеев</button>
      <button type="button" disabled={operation !== null || !status?.roots.length} onClick={() => void scan()}>Обновить индекс</button>
      {operation === 'scan' && <button type="button" className="secondary" onClick={() => void cancel()}>Отменить индексацию</button>}
    </div>
    {!!status?.roots.length && <ul>
      {status.roots.map(root => <li key={root.id}>
        <p>{root.kind === 'maps' ? 'Карты' : 'Реплеи'} · {root.available ? 'доступна' : 'недоступна'}<br /><small style={{ overflowWrap: 'anywhere' }}>{root.path}</small></p>
        <button type="button" className="secondary" disabled={operation !== null} onClick={() => void modify('automation_remove_root', { id: root.id })}>Убрать из индекса</button>
      </li>)}
    </ul>}
    <div role="status">{summary && <p>Просмотрено: {summary.visited} · карт: {summary.maps} · реплеев: {summary.replays} · пропущено: {summary.skipped}</p>}</div>
    {error && <p className="error" role="alert">{error}</p>}
  </section>;
}

export function IndexedReplays({ onOpen }: {
  onOpen: (id: string, name: string) => void;
}) {
  const [replays, setReplays] = useState<Replay[]>([]);
  const [offset, setOffset] = useState(0);
  const [refresh, setRefresh] = useState(0);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [selected, setSelected] = useState<string[]>([]);
  const [batchProgress, setBatchProgress] = useState<BatchProgress | null>(null);
  const page = useRef(0);
  useEffect(() => {
    const version = ++page.current;
    void invoke<Replay[]>('automation_replays', { offset }).then(value => {
      if (version === page.current) setReplays(value);
    }, reason => { if (version === page.current) setError(String(reason)); });
    return () => { page.current++; };
  }, [offset, refresh]);

  const batch = async () => {
    setError(''); setBusy(true); setBatchProgress(null);
    const channel = new Channel<BatchProgress>();
    channel.onmessage = setBatchProgress;
    try {
      setBatchProgress(await invoke<BatchProgress>('automation_import_batch', { ids: selected, progress: channel }));
      setSelected([]);
    }
    catch (reason) { setError(String(reason)); }
    finally { setBusy(false); }
  };
  const cancelBatch = async () => {
    try { await invoke('automation_cancel_batch'); }
    catch (reason) { setError(String(reason)); }
  };
  return <section className="panel" style={{ marginTop: 12 }}>
    <div className="section-title"><div><h2>Найденные реплеи</h2><p>Локальный индекс, не история анализа.</p></div>
      <button type="button" className="secondary" disabled={busy} onClick={() => { setError(''); setRefresh(i => i + 1); }}>Обновить список</button></div>
    {!replays.length && <p className="hint">Добавьте папку реплеев и обновите индекс в Settings.</p>}
    {!!replays.length && <div className="table-scroll"><table><thead><tr><th>Выбор</th><th>Реплей</th><th>Карта</th><th>Действие</th></tr></thead>
      <tbody>{replays.map(row => <tr key={row.id}>
        <td><input aria-label={`Выбрать ${row.name}`} type="checkbox" disabled={!row.map_indexed || busy || (selected.length >= 16 && !selected.includes(row.id))} checked={selected.includes(row.id)} onChange={event => {
          const checked = event.currentTarget.checked;
          setSelected(ids => checked ? [...ids, row.id] : ids.filter(id => id !== row.id));
        }} /></td>
        <td>{row.name}</td><td>{row.map_indexed ? 'Есть в индексе' : 'Не найдена'}</td>
        <td><button type="button" className="secondary" disabled={busy} onClick={() => onOpen(row.id, row.name)}>Открыть</button></td>
      </tr>)}</tbody></table></div>}
    {(offset > 0 || replays.length === 100) && <div className="pagination">
      <button type="button" disabled={offset === 0 || busy} onClick={() => { setSelected([]); setOffset(offset - 100); }}>Назад</button>
      <button type="button" disabled={replays.length < 100 || busy} onClick={() => { setSelected([]); setOffset(offset + 100); }}>Далее</button>
    </div>}
    {!!selected.length && <button type="button" disabled={busy} onClick={() => void batch()}>Импортировать выбранные ({selected.length})</button>}
    {busy && <button type="button" className="secondary" disabled={!batchProgress} onClick={() => void cancelBatch()}>Отменить импорт</button>}
    {batchProgress && <div role="status"><p>Обработано {batchProgress.completed} из {batchProgress.total} · сохранено {batchProgress.succeeded} · ошибок {batchProgress.failed}{batchProgress.cancelled ? ' · отменено' : ''}</p>
      <progress value={batchProgress.completed} max={batchProgress.total} />
      {batchProgress.last_error && <p className="error">Последняя ошибка: {batchProgress.last_error}</p>}
    </div>}
    {error && <p className="error" role="alert">{error}</p>}
  </section>;
}
