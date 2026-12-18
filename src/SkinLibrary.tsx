import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Playfield } from './Playfield';
import { previewSound } from './hitsounds';
import { type SkinInfo } from './skin';
import './skin.css';

const demo = {
  circle_size: 4, approach_rate: 5,
  objects: [
    { time_ms: 900, kind: 'circle', x: 82, y: 120, end_time_ms: null, combo_number: 1, path: [], spans: 1 },
    { time_ms: 1300, kind: 'slider', x: 175, y: 252, end_time_ms: 1950, combo_number: 2,
      path: [{x:175,y:252},{x:235,y:221},{x:310,y:221},{x:385,y:255}], spans: 1 },
    { time_ms: 1730, kind: 'circle', x: 335, y: 90, end_time_ms: null, combo_number: 3, path: [], spans: 1 },
    { time_ms: 1810, kind: 'circle', x: 434, y: 175, end_time_ms: null, combo_number: 4, path: [], spans: 1 },
  ],
  frames: Array.from({length: 150}, (_, i) => ({time_ms:i*10, x:82+Math.max(i-90,-20)*2.32, y:120+Math.max(i-90,-20)*3.3, keys:0})),
};
const demoEvents = [{time:900, objectIndex:0, result:'Great', x:82,y:120, combo:42,score:128450,accuracy:.9865,samples:[]}];

function Preview({id, volume}: {id:string; volume:number}) {
  const audio = useRef<HTMLAudioElement>(null);
  const context = useRef<AudioContext | null>(null);
  const [label, setLabel] = useState('');
  const [time, setTime] = useState(1.1);
  useEffect(() => {
    const timer = setInterval(() => setTime(1.11 + .105 * Math.sin(performance.now()/480)), 40);
    return () => { clearInterval(timer); void context.current?.close(); };
  }, []);
  const listen = async (bank:string) => {
    const ctx = context.current ??= new AudioContext();
    try {
      await ctx.resume();
      setLabel(await previewSound(id, bank, ctx, volume));
    } catch { setLabel('Звук недоступен'); }
  };
  return <figure className="skin-preview">
    <Playfield skinId={id} data={demo} audio={audio} time={time} hud={demoEvents[0]} demoEvents={demoEvents}/>
    <figcaption className="skin-actions">Звук удара
      {['normal','soft','drum'].map(bank => <button key={bank} onClick={() => void listen(bank)}>{bank}</button>)}
      <small role="status">{label}</small>
    </figcaption>
  </figure>;
}

export function SkinLibrary({ activeId, onActivate, volume }: {
  volume: number;
  activeId: string | null;
  onActivate: (id: string | null) => void;
}) {
  const [skins, setSkins] = useState<SkinInfo[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [confirmId, setConfirmId] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [message, setMessage] = useState('');
  const showError = useCallback((error: unknown) => setMessage(error instanceof Error ? error.message : String(error)), []);
  const refresh = useCallback(async () => setSkins(await invoke<SkinInfo[]>('list_skins')), []);
  useEffect(() => { void refresh().catch(showError); }, [refresh, showError]);


  const install = async (command: 'import_skin_archive' | 'import_skin_folder') => {
    setPending(true); setMessage('');
    try {
      const installed = await invoke<SkinInfo | null>(command);
      if (installed) {
        await refresh();
        setSelectedId(installed.id);
        setMessage(`Установлен скин: ${installed.name}`);
      }
    } catch (error) { showError(error); }
    finally { setPending(false); }
  };
  const remove = async (id: string) => {
    setPending(true); setMessage('');
    try {
      await invoke('delete_skin', { id });
      if (id === activeId) onActivate(null);
      if (id === selectedId) setSelectedId(null);
      await refresh();
    } catch (error) { showError(error); }
    finally { setPending(false); setConfirmId(null); }
  };
  return <section className="skin-library">
    <header className="section-title">
      <div><h2>Библиотека скинов</h2><p>PNG и звуки WAV, OGG, MP3. Для новых шрифтов, оценок и звуков старого скина импортируйте его ещё раз.</p></div>
    </header>
    <div className="skin-actions">
      <button disabled={pending} onClick={() => void install('import_skin_archive')}>Импорт OSK</button>
      <button disabled={pending} onClick={() => void install('import_skin_folder')}>Импорт папки</button>
      <button disabled={pending || !activeId} onClick={() => onActivate(null)}>Восстановить стандартный</button>
    </div>
    {message && <p role="status">{message}</p>}
    <div className="skin-list">
      <article className="panel skin-row"><div><strong>Стандартный аналитический рендер</strong><p>Встроенный · без внешних текстур</p></div>{!activeId && <span className="tag">Активен</span>}</article>
      {skins.map((skin) => <article key={skin.id} className="panel skin-row">
        <div><strong>{skin.name}</strong><p>{skin.author || 'Автор не указан'} · Версия {skin.version} · {skin.assetCount} ресурсов{skin.skippedAssets > 0 && ` · Пропущено: ${skin.skippedAssets}`}</p></div>
        <div className="skin-actions">
          <button aria-pressed={selectedId === skin.id} onClick={() => setSelectedId(selectedId === skin.id ? null : skin.id)}>Предпросмотр</button>
          {activeId === skin.id ? <span className="tag">Активен</span> : <button disabled={pending} onClick={() => onActivate(skin.id)}>Активировать</button>}
          {confirmId === skin.id
            ? <><button disabled={pending} onClick={() => void remove(skin.id)}>Подтвердить удаление</button><button onClick={() => setConfirmId(null)}>Отмена</button></>
            : <button disabled={pending} onClick={() => setConfirmId(skin.id)}>Удалить</button>}
        </div>
      </article>)}
    </div>
    {selectedId && <Preview key={selectedId} id={selectedId} volume={volume} />}
  </section>;
}
