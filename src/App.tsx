import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Playfield } from './Playfield';
import { SkinLibrary } from './SkinLibrary';
import { ReplayLibrary, RecentReplays } from './Library';
import PlayerProfile from './profile/PlayerProfile';
import { profileEpisodePosition, type ProfileEpisodeTarget } from './profile/localProfileData';
import { AutomationSettings, IndexedReplays, resolveReplayMap, loadIndexedAudio, readIndexedReplay } from './Automation';
import { defaultSkinRenderOptions, type SkinRenderOptions } from './skin';
import { localCoachSettings, type CoachProviderSettings } from './coachSession';
import { frameIndexAt, loopTarget, playableDuration as getPlayableDuration, playbackRate } from './playback';
import { mapSecondsForSeek, mapTime, type Circle, type Frame, type HitObject, type ReplayMap } from './analysis';
import { ObjectInspector } from './ObjectInspector';
import { measureFingerTiming, type FingerTiming } from './fingerTiming';

import { Provider, modeLabel } from './Provider';
import { actions, lowerBound } from './gameEvents';
import { useHitsounds } from './hitsounds';
import Coach from './Coach';
import { EvidenceView, type Review, type ReviewActions } from './EvidenceView';
import type { Jump, Pair } from './attempt';
import { eventAddress, outsideLoop, practiceLoop, returnToPattern } from './analysisSelection';

import Gameplay from './Gameplay';
import { ChartStrip, MapSketch, RailItem, Rings, ScoreOverview, fillStyle } from './GraphiteStudio';
import { Glyph } from './GraphiteIcons';
import { playbackClockText } from './graphitePresentation';
import './graphite-shell.css';
const Analytics = lazy(() => import('./Analytics'));
const sideTabs = ['overview', 'analytics', 'coach'] as const;
const pageNames = { overview:'Обзор', profile:'Профиль игрока', workspace:'Анализ реплея', library:'Библиотека реплеев', skins:'Скины', settings:'Настройки' };


function frameAt(frames: Frame[], timeMs: number): Frame | undefined {
  return frames[frameIndexAt(frames, timeMs)];
}

export default function App() {
  const picker = useRef<HTMLInputElement>(null);
  const [apiKey, setKey] = useState('');
  const [music, setMusic] = useState(() => Number(localStorage.getItem('music') ?? .65));
  const [ignoreBeatmapHitsounds, setIgnoreBeatmapHitsounds] = useState(() => localStorage.getItem('ignore-beatmap-hitsounds') !== 'false');
  const [hits, setHits] = useState(() => Number(localStorage.getItem('hits') ?? .8));
  const audio = useRef<HTMLAudioElement>(null);
  const [replayFile, setReplayFile] = useState<File | null>(null);
  const [mapFile, setMapFile] = useState<File | null>(null);
  const [audioFile, setAudioFile] = useState<File | null>(null);
  const [audioDuration, setAudioDuration] = useState<number | null>(null);
  const [data, setData] = useState<(ReplayMap & { fingerTiming: FingerTiming }) | null>(null);
  const [time, setTime] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [rate, setRate] = useState(() => { const value = Number(localStorage.getItem('playback-rate')); return [0.5, 0.75, 1, 1.25, 1.5, 2].includes(value) ? value : 1; });
  const [page, setPage] = useState<'overview' | 'profile' | 'workspace' | 'library' | 'skins' | 'settings'>(
    import.meta.env.PROD ? 'profile' : 'workspace'
  );
  const [navCollapsed, setNavCollapsed] = useState(() => localStorage.getItem('nav-collapsed') !== 'false');
  const [coachVisible, setCoachVisible] = useState(false);
  const [coachSending, setCoachSending] = useState(false);
  const [review,setReview] = useState<Review>();
  const [returnPlay,setReturnPlay] = useState<Jump>();
  const [pair,setPair] = useState<{context:Review['context']; value:Pair}>();
  const [draftFocus,setDraftFocus] = useState<{index:number|null; ms:number}>();
  const [origin,setOrigin] = useState<{context:Review['context']; index:number|null; ms:number; loop:boolean; start:number; end:number}>();
  const sidebar = useRef<HTMLElement>(null);
  const showCoach = useCallback((show:boolean) => {
    if(show) { setCoachOpened(true); setSidebarCollapsed(false); }
    setCoachVisible(show);
    sidebar.current?.scrollTo(0,0);
  }, []);
  const clearFocus = useCallback(() => setDraftFocus(undefined), []);
  const inspectReview = useCallback((item: Review) => {
    setReview(item);
    setSideTab('analytics');
    showCoach(false);
  }, [showCoach]);
  const [replayKey, setReplayKey] = useState<string | undefined>();
  const [providerSettings, setProviderSettings] = useState<CoachProviderSettings>(() => { try { const saved = JSON.parse(localStorage.getItem('coach-provider') || '{}'); return { kind: ['local', 'mock', 'open_ai', 'compatible'].includes(saved.kind) ? saved.kind : 'local', model: typeof saved.model === 'string' ? saved.model.slice(0, 128) : '', baseUrl: typeof saved.baseUrl === 'string' ? saved.baseUrl.slice(0, 1024) : '' }; } catch { return localCoachSettings; } });
  const [skinId, setSkinId] = useState<string | null>(() => localStorage.getItem('active-skin'));
  const [skinOptions, setSkinOptions] = useState<SkinRenderOptions>(() => { try { const saved = JSON.parse(localStorage.getItem('skin-options') || '{}'); return { cursorScale: typeof saved.cursorScale === 'number' && saved.cursorScale >= .5 && saved.cursorScale <= 2 ? saved.cursorScale : 1, trail: typeof saved.trail === 'boolean' ? saved.trail : true, backgroundDim: typeof saved.backgroundDim === 'number' && saved.backgroundDim >= 0 && saved.backgroundDim <= 1 ? saved.backgroundDim : defaultSkinRenderOptions.backgroundDim, overlays: typeof saved.overlays === 'boolean' ? saved.overlays : true }; } catch { return defaultSkinRenderOptions; } });
  const [loop, setLoop] = useState(false);
  const [loopStart, setLoopStart] = useState(0);
  const [loopEnd, setLoopEnd] = useState(0);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(false);
  const [importStage, setImportStage] = useState('');
  const [importsOpen, setImportsOpen] = useState(false);
  const [selectedIndex, setSelectedIndex] = useState<number | null>(null);
  const [sideTab, setSideTab] = useState<'overview' | 'analytics'>('overview');
  const [coachOpened, setCoachOpened] = useState(false);
  const [sidebarWidth, setSidebarWidth] = useState(() => Math.max(25,Math.min(60,Number(localStorage.getItem('panel-width')) || 35)));
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const tabRefs = { overview: useRef<HTMLButtonElement>(null), analytics: useRef<HTMLButtonElement>(null), coach: useRef<HTMLButtonElement>(null) };
  const request = useRef(0);
  const audioChoice = useRef(0);
  const lastTime = useRef(0);
  const report = data?.analytics?.contract_version === 1 ? data.analytics : null;
  const events = useMemo(() => [...(report?.gameplay?.reconstructed.playback ?? [])].sort((a,b) => a.time-b.time), [report]);
  const scoreEvents = useMemo(() => events.filter(e => !e.result.startsWith('Ignore')), [events]);
  const [classic, setClassic] = useState(false);
  const hud = scoreEvents[lowerBound(scoreEvents, time * 1000 + .00001) - 1];
  const input = useMemo(() => data ? actions(data.frames, data.clock_rate, data.duration_ms) : [], [data]);
  useHitsounds(audio, events, data?.beatmap_hash ?? '', skinId, hits, ignoreBeatmapHitsounds, loop && loopEnd > loopStart ? loopEnd : Infinity);
  useEffect(() => {
    localStorage.setItem('panel-width', String(sidebarWidth));
    localStorage.setItem('music', String(music));
    localStorage.setItem('ignore-beatmap-hitsounds', String(ignoreBeatmapHitsounds));
    localStorage.setItem('hits', String(hits));
    if (audio.current) audio.current.volume = music;
  }, [sidebarWidth, music, hits, ignoreBeatmapHitsounds]);
  useEffect(() => {
    const open = (event: KeyboardEvent) => {
      if (event.ctrlKey && event.code === 'KeyO') { event.preventDefault(); picker.current?.click(); }
    };
    window.addEventListener('keydown', open);
    return () => window.removeEventListener('keydown', open);
  }, []);
  const circleByIndex = useMemo(() => new Map(report?.circles.map((circle) => [circle.object_index, circle])), [report]);
  const selectedCircle = selectedIndex !== null ? circleByIndex.get(selectedIndex) : undefined;
  const selectedObject = selectedIndex !== null ? data?.objects[selectedIndex] : undefined;
  const duration = data ? Math.max(0, data.duration_ms / 1000) : 0;
  const playableDuration = getPlayableDuration(duration, audioDuration);
  const seekDuration = audioDuration === null ? duration : playableDuration;
  const safeLoopStart = Math.min(loopStart, playableDuration);
  const safeLoopEnd = Math.min(loopEnd, playableDuration);
  const currentFrame = data && frameAt(data.frames, time * 1000);

  useEffect(() => { lastTime.current = time; }, [time]);
  useEffect(() => { localStorage.setItem('playback-rate', String(rate)); }, [rate]);
  useEffect(() => { localStorage.setItem('nav-collapsed', String(navCollapsed)); }, [navCollapsed]);
  useEffect(() => { if (skinId) localStorage.setItem('active-skin', skinId); else localStorage.removeItem('active-skin'); }, [skinId]);
  useEffect(() => { localStorage.setItem('skin-options', JSON.stringify(skinOptions)); }, [skinOptions]);
  useEffect(() => { let baseUrl = ''; try { const url = new URL(providerSettings.baseUrl); if (!url.username && !url.password && !url.search && !url.hash) baseUrl = url.toString(); } catch { /* Do not persist incomplete or sensitive URLs. */ } localStorage.setItem('coach-provider', JSON.stringify({ ...providerSettings, baseUrl })); }, [providerSettings]);
  const getCurrentMs = useCallback(() => lastTime.current * 1000, []);
  useEffect(() => {
    const element = audio.current;
    if (!element || !audioFile) return;
    const url = URL.createObjectURL(audioFile);
    element.src = url;
    element.load();
    return () => { element.pause(); element.removeAttribute('src'); element.load(); URL.revokeObjectURL(url); };
  }, [audioFile]);
  useEffect(() => {
    if (audioDuration === null || !data) return;
    setLoopStart((value) => Math.min(value, playableDuration));
    setLoopEnd((value) => Math.min(value, playableDuration));
    if (audio.current && audio.current.currentTime > playableDuration) {
      audio.current.currentTime = playableDuration;
      setTime(playableDuration);
    }
  }, [audioDuration, data, playableDuration]);
  useEffect(() => { if (audio.current) audio.current.playbackRate = playbackRate(data?.clock_rate ?? 1, rate); }, [data, rate, audioFile]);
  useEffect(() => {
    if (!playing) return;
    let frame = 0;
    const tick = () => {
      const element = audio.current;
      if (element) {
        const target = loopTarget(element.currentTime, safeLoopStart, safeLoopEnd, loop);
        if (target !== null) element.currentTime = target;
        if (playableDuration > 0 && element.currentTime >= playableDuration) {
          element.currentTime = playableDuration;
          element.pause();
        }
        setTime(element.currentTime);
      }
      frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [playing, loop, safeLoopStart, safeLoopEnd, playableDuration]);
  const resetImport = () => {
    if (loading) void invoke('cancel_import').catch(reason => setError(String(reason)));
    request.current++;
    audio.current?.pause();
    setLoop(false);
    setData(null);
    setReturnPlay(undefined); setPair(undefined);
    setReview(undefined); setOrigin(undefined); setDraftFocus(undefined);
    setReplayKey(undefined);
    setLoading(false);
    setSelectedIndex(null);
    setError('');
    lastTime.current = 0;
    setTime(0);
  };
  const importFiles = async (replay = replayFile, map = mapFile, allowIndexedAudio = !audioFile) => {
    if (!replay) return;
    resetImport();
    const generation = request.current;
    const audioGeneration = audioChoice.current;
    setLoading(true);
    try {
      setImportStage(map ? 'Чтение файлов…' : 'Поиск карты в локальной коллекции…');
      const [replayBytes, mapBytes] = await Promise.all([replay.arrayBuffer(), map ? map.arrayBuffer() : resolveReplayMap(replay)]);
      if (generation !== request.current) return;
      setImportStage('Реконструкция и анализ реплея…');
      const result = await invoke<ReplayMap & { library_id: string | null; library_warning: string | null }>('import_replay_map', { replayBytes: Array.from(new Uint8Array(replayBytes)), mapBytes: Array.from(new Uint8Array(mapBytes)) });
      if (generation !== request.current) return;
      if (result.contract_version !== 2) throw new Error(`Неподдерживаемая версия контракта: ${result.contract_version}`);
      setImportsOpen(false);
      setReplayKey(result.library_id ?? undefined);
      if (result.library_warning) setError(`Реплей открыт, но не сохранён в библиотеку: ${result.library_warning}`);
      setData({ ...result, fingerTiming: measureFingerTiming(result.input_events, result.clock_rate) }); setLoopStart(0); setLoopEnd(Math.max(0, result.duration_ms / 1000));
      if (audio.current && audioDuration !== null) audio.current.currentTime = 0;
      if (allowIndexedAudio && result.audio_filename) {
        setImportStage('Поиск аудио…');
        const found = await loadIndexedAudio(result.beatmap_hash, result.audio_filename);
        if (generation !== request.current || audioGeneration !== audioChoice.current) return;
        if (found) {
          setAudioDuration(null);
          setAudioFile(found);
        } else {
          setImportsOpen(true);
          setError('Аудио не найдено. Выберите его в дополнительных параметрах.');
        }
      }
    } catch (reason) {
      if (generation === request.current) { setImportsOpen(true); setError(`Ошибка импорта: ${String(reason)}. При необходимости выберите карту в дополнительных параметрах.`); }
    } finally {
      if (generation === request.current) setLoading(false);
    }
  };
  const openIndexed = async (id: string, name: string) => {
    resetImport(); setPage('workspace'); setLoading(true); setAudioFile(null); setAudioDuration(null); audioChoice.current++;
    const generation = request.current;
    try {
      const file = await readIndexedReplay(id, name);
      if (generation !== request.current) return;
      setReplayFile(file); setMapFile(null); await importFiles(file, null, true);
    } catch (reason) { if (generation === request.current) { setError(`Ошибка открытия: ${String(reason)}`); setLoading(false); } }
  };
  const openLibrary = async (id: string, force = false, jump?:Jump, back?:Jump, profileEpisode?: ProfileEpisodeTarget) => {
    resetImport(); setPage('workspace'); setLoading(true);
    if (!force) { setAudioFile(null); setAudioDuration(null); }
    if (force && audio.current) audio.current.currentTime = 0;
    const generation = request.current;
    const audioGeneration = ++audioChoice.current;
    try {
      const result = await invoke<ReplayMap & { library_id: string | null; library_warning: string | null }>('library_open', { id, force });
      if (generation !== request.current) return;
      if (result.contract_version !== 2) throw new Error('Неподдерживаемая версия контракта');
      setImportsOpen(false);
      setReplayKey(result.library_id ?? id);
      setData({ ...result, fingerTiming: measureFingerTiming(result.input_events, result.clock_rate) });
      setLoopStart(0); setLoopEnd(Math.max(0, result.duration_ms / 1000));
      if (jump) {
        setReturnPlay(back);
        if (result.library_id===jump.id && result.projection_fingerprint===jump.fingerprint && jump.ms<=result.duration_ms &&
          (jump.index===null || result.objects[jump.index])) {
          lastTime.current=jump.ms/1000; setTime(lastTime.current); setSelectedIndex(jump.index);
          setLoopStart(jump.start); setLoopEnd(jump.end); setLoop(jump.loop);
        } else setError('Анализ изменился. Откройте разбор заново.');
      }
      if (result.library_warning) setError(result.library_warning);
      if (profileEpisode) {
        const position = profileEpisodePosition(profileEpisode, { ...result, object_count: result.objects.length });
        setSideTab('overview'); setSidebarCollapsed(false); showCoach(false);
        if (position) {
          lastTime.current = position.seconds; setTime(position.seconds); setSelectedIndex(position.index);
        } else {
          setError('Сохранённый эпизод изменился. Реплей открыт без перехода.');
        }
      }
      if ((!force || !audioFile) && result.audio_filename) { try { const found = await loadIndexedAudio(result.beatmap_hash, result.audio_filename); if (generation === request.current && audioGeneration === audioChoice.current && found) setAudioFile(found); } catch { /* Playback remains available after manual audio selection. */ } }
    } catch (reason) { if (generation === request.current) setError(`Ошибка открытия: ${String(reason)}`); }
    finally { if (generation === request.current) setLoading(false); }
  };
  const seekMapTime = useCallback((ms: number) => {
    const target = mapSecondsForSeek(ms, seekDuration);
    if (target === null) return;
    const element = audio.current;
    if (element && audioDuration !== null && element.readyState > 0) element.currentTime = target;
    lastTime.current = target;
    setTime(target);
  }, [audioDuration, seekDuration]);
  const inspectTime = useCallback((ms: number) => {
    audio.current?.pause();
    if (outsideLoop(ms,[safeLoopStart,safeLoopEnd])) setLoop(false);
    seekMapTime(ms);
  }, [seekMapTime,safeLoopStart,safeLoopEnd]);
  const seekFromChart = useCallback((ms: number) => {
    setOrigin(undefined);
    setSelectedIndex(null);
    inspectTime(ms);
  }, [inspectTime]);
  const selectObject = useCallback((index: number) => {
    const object = data?.objects[index];
    if (!object) return;
    setOrigin(undefined);
    setSelectedIndex(index);
    const inspector = document.querySelector<HTMLDetailsElement>('.inspect-toggle');
    if (inspector) { inspector.open = true; inspector.parentElement?.scrollTo(0, 0); }
    inspectTime(object.time_ms);
  }, [data, inspectTime]);
  const coachLoop = useCallback((startMs: number, endMs: number) => {
    const range = practiceLoop(startMs,endMs,audioDuration === null ? null : playableDuration);
    if (!range) return;
    const [start,end] = range;
    if (selectedObject && (selectedObject.time_ms < startMs || selectedObject.time_ms > endMs)) {
      setSelectedIndex(null);
      setOrigin(undefined);
    }
    setLoopStart(start); setLoopEnd(end); setLoop(true);
    audio.current?.pause(); seekMapTime(start*1000);
  }, [audioDuration, playableDuration, seekMapTime, selectedObject]);
  const reviewActions = useMemo<ReviewActions | undefined>(() => data ? ({
    replayKey, pair, setPair,
    openAttempt(value,note) {
      if (replayKey!==value.original || data.projection_fingerprint!==value.fingerprint) return;
      const ms=lastTime.current*1000;
      const destination={id:value.candidate.id,fingerprint:value.otherFingerprint,index:note.index,ms:note.ms,loop:false,start:0,end:data.duration_ms/1000};
      void openLibrary(destination.id,false,destination,{id:replayKey,fingerprint:value.fingerprint,index:selectedIndex,ms,
        loop:loop && !outsideLoop(ms,[loopStart,loopEnd]),start:loopStart,end:loopEnd});
    },
    data, index:selectedIndex, audioSeconds:audioDuration === null ? null : playableDuration,
    target(index,ms,comparison) {
      if (!eventAddress(index, ms, data.objects.length, data.duration_ms)) return;
      if (!comparison) setOrigin(undefined);
      else if (origin?.context !== comparison) {
        const focus = comparison.findings?.focus;
        if (focus && 'pattern' in focus) {
          const position = returnToPattern(focus, selectedIndex, lastTime.current * 1000);
          setOrigin({context:comparison, ...position, loop:loop && !outsideLoop(position.ms,[loopStart,loopEnd]), start:loopStart, end:loopEnd});
        }
      }
      setSelectedIndex(index); inspectTime(ms);
      if (ms > seekDuration*1000) setError('Отметка за границей доступного аудио. Открыт только объект.');
    },
    repeat:coachLoop,
    origin:origin?.context,
    back:origin ? () => {
      if (origin.ms <= seekDuration*1000) {
        audio.current?.pause(); setSelectedIndex(origin.index); seekMapTime(origin.ms);
        setLoopStart(origin.start); setLoopEnd(origin.end); setLoop(origin.loop && origin.end<=playableDuration);
      }
      setOrigin(undefined);
    } : undefined,
  }) : undefined,[data, replayKey,pair,selectedIndex, audioDuration, playableDuration,loop,loopStart,loopEnd,inspectTime,coachLoop,origin,seekDuration,seekMapTime]);
  const toggle = async () => {
    const element = audio.current;
    if (loading || !element || !data || !audioFile) return;
    if (!element.paused) { element.pause(); return; }
    const target = loopTarget(element.currentTime, safeLoopStart, safeLoopEnd, loop);
    if (target !== null) seekMapTime(target * 1000);
    else if (element.ended || element.currentTime >= playableDuration) seekMapTime(0);
    try { await element.play(); setError(''); } catch { setError('Не удалось воспроизвести выбранное аудио.'); }
  };
  const openFile = (file?: File) => {
    if (!file) return;
    setPage('workspace');
    if (!/\.osr$/i.test(file.name)) { setError('Выберите файл .osr'); return; }
    setReplayFile(file); setMapFile(null); setAudioFile(null); setAudioDuration(null);
    setImportsOpen(false); audioChoice.current++;
    void importFiles(file, null, true);
  };
  const activeTab = coachVisible ? 'coach' : sideTab;
  function chooseTab(next: typeof sideTabs[number]) {
    if (next === 'coach') showCoach(true);
    else { setSideTab(next); showCoach(false); setSidebarCollapsed(false); }
  }
  function skipObject(forward:boolean) {
    if (!data?.objects.length) return;
    let low=0, high=data.objects.length;
    const target=lastTime.current*1000+(forward ? .5 : -.5);
    while(low<high) { const mid=(low+high)>>>1; if(data.objects[mid].time_ms<target) low=mid+1; else high=mid; }
    const index=forward?Math.min(data.objects.length-1,low):Math.max(0,low-1);
    seekFromChart(data.objects[index].time_ms);
  }
  const mismatch = data && audioFile && data.audio_filename.replace(/\\/g, '/').split('/').pop()?.toLowerCase() !== audioFile.name.toLowerCase();
  return <main onDragOver={e => e.preventDefault()} onDrop={e => { e.preventDefault(); openFile(e.dataTransfer.files[0]); }} className={`app graphite-app${navCollapsed ? ' nav-compact' : ''}`}>
    <input hidden ref={picker} data-testid="replay-file" type="file" accept=".osr"
      onChange={e => { openFile(e.target.files?.[0]); e.target.value = ''; }} />
    <nav className="activity graphite-rail" aria-label="Основная навигация">
      <button className="g-brand" type="button" onClick={()=>setPage('overview')} title="Overview" aria-label="Replay Studio: обзор"><Rings/><span className="nav-label">Replay Studio</span></button>
      <div className="nav-group">
        <RailItem icon="profile" label="Профиль игрока" title="Player Profile" active={page==='profile'} onClick={()=>setPage('profile')}/>
        <RailItem icon="library" label="Библиотека реплеев" title="Replay Library" active={page==='library'} onClick={()=>setPage('library')}/>
        <RailItem icon="play" label="Анализ реплея" title="Replay Workspace" active={page==='workspace'&&activeTab==='overview'} onClick={()=>{setPage('workspace');chooseTab('overview')}}/>
        <RailItem icon="chart" label="Аналитика" title="Analytics" active={page==='workspace'&&activeTab==='analytics'} onClick={()=>{setPage('workspace');chooseTab('analytics')}}/>
        <RailItem icon="coach" label="AI Coach" title="AI Coach" active={page==='workspace'&&activeTab==='coach'} onClick={()=>{setPage('workspace');chooseTab('coach')}}/>
      </div>
      <div className="nav-bottom">
        <RailItem icon="expand" label={navCollapsed?'Развернуть меню':'Свернуть меню'} title={navCollapsed?'Развернуть меню':'Свернуть меню'} onClick={()=>setNavCollapsed(!navCollapsed)}/>
        <RailItem icon="skin" label="Скины" title="Skins" active={page==='skins'} onClick={()=>setPage('skins')}/>
        <RailItem icon="settings" label="Настройки" title="Settings" active={page==='settings'} onClick={()=>setPage('settings')}/>
        <button type="button" className="g-account" onClick={()=>setPage('profile')} aria-label="Открыть локальный профиль" title="Локальный профиль"><span><Glyph name="profile" size={23}/></span><b className="nav-label">Локальный профиль</b></button>
      </div>
    </nav>
    <div className="main-content">
    <header className="graphite-bar"><div className="g-breadcrumb"><b>Replay Studio</b><i aria-hidden="true">/</i><span>{pageNames[page]}</span></div>
      <button className="open-file" type="button" title="Открыть реплей · Ctrl+O" onClick={()=>picker.current?.click()}><Glyph name="plus" size={16}/> Открыть .osr</button>
    </header>
    {page === 'overview' && <section className="page-content g-home"><div className="page-heading"><h1>Обзор</h1></div><div className="overview-intro"><h2>Открыть реплей</h2><p>Выбери .osr, чтобы посмотреть попытку и разобрать её по времени.</p><button onClick={()=>picker.current?.click()}>Выбрать файл</button></div><RecentReplays onOpen={(id)=>void openLibrary(id)}/></section>}
    {page === 'profile' && <section className="page-content graphite-profile-page"><PlayerProfile onOpen={(id)=>void openLibrary(id)}
      onEpisode={(episode)=>void openLibrary(episode.replay_id,false,undefined,undefined,episode)}
      onLibrary={()=>setPage('library')} onImport={()=>picker.current?.click()} /></section>}
    {page === 'library' && <section className="page-content graphite-library-page"><ReplayLibrary onOpen={(id)=>void openLibrary(id)}/><IndexedReplays onOpen={(id,name)=>void openIndexed(id,name)}/></section>}
    {page === 'skins' && <section className="page-content"><div className="page-heading"><h1>Скины</h1><p>Локальные скины osu! · поддерживается подмножество legacy-элементов</p></div><SkinLibrary volume={hits} activeId={skinId} onActivate={setSkinId} /></section>}
    {page === 'settings' && <section className="page-content"><div className="page-heading"><h1>Настройки</h1><p>Изменения сохраняются автоматически.</p></div>
    <div className="settings-section"><h2>Интерфейс</h2>
      <label><input type="checkbox" checked={navCollapsed} onChange={(e) => setNavCollapsed(e.target.checked)} /> Компактная навигация</label></div>
    <div className="settings-section"><h2>Воспроизведение</h2>
    <label>Музыка<input type="range" min="0" max="1" step=".01" value={music} onChange={e => setMusic(e.target.valueAsNumber)} />{Math.round(music*100)}%</label>
    <label><input type="checkbox" checked={ignoreBeatmapHitsounds} onChange={e => setIgnoreBeatmapHitsounds(e.target.checked)} /> Ignore beatmap hitsounds</label>
    <label>Hitsounds<input type="range" min="0" max="1" step=".01" value={hits} onChange={e => setHits(e.target.valueAsNumber)} />{Math.round(hits*100)}%</label><label>Скорость воспроизведения <select value={rate} onChange={(e) => setRate(Number(e.target.value))}>{[0.5, 0.75, 1, 1.25, 1.5, 2].map(value => <option key={value} value={value}>{value}×</option>)}</select></label></div><div className="settings-section"><h2>Скины</h2><label>Размер курсора <input type="range" min="0.5" max="2" step="0.1" value={skinOptions.cursorScale} onChange={(e) => setSkinOptions({ ...skinOptions, cursorScale: e.target.valueAsNumber })} /> {skinOptions.cursorScale.toFixed(1)}×</label><label>Затемнение поля <input type="range" min="0" max="1" step="0.05" value={skinOptions.backgroundDim} onChange={(e) => setSkinOptions({ ...skinOptions, backgroundDim: e.target.valueAsNumber })} /> {Math.round(skinOptions.backgroundDim * 100)}%</label><label><input type="checkbox" checked={skinOptions.trail} onChange={(e) => setSkinOptions({ ...skinOptions, trail: e.target.checked })} /> Cursor trail</label><label><input type="checkbox" checked={skinOptions.overlays} onChange={(e) => setSkinOptions({ ...skinOptions, overlays: e.target.checked })} /> Аналитические overlays</label></div><AutomationSettings /><Provider settings={providerSettings} change={setProviderSettings} apiKey={apiKey} setKey={setKey} /></section>}
    <div className="workspace-page graphite-workspace" hidden={page !== 'workspace'}>
    {importsOpen && <div className="panel imports"><div className="file-inputs">
      <label>Карта (.osu)<input data-testid="map-file" type="file" accept=".osu" onChange={(event) => { resetImport(); setMapFile(event.target.files?.[0] ?? null); }} /></label>
      <label>Аудио карты<input type="file" accept="audio/*,.mp3,.ogg,.wav" onChange={(event) => { audioChoice.current++; setError(''); setAudioDuration(null); setAudioFile(event.target.files?.[0] ?? null); }} /></label>
      <button data-testid="import-replay" type="button" disabled={!replayFile || loading} onClick={() => void importFiles()}>{loading ? 'Импорт…' : 'Импортировать'}</button>
    </div>
    {mismatch && <p className="warning" role="alert">Имя аудио не совпадает с картой: ожидается «{data.audio_filename}», выбрано «{audioFile.name}».</p>}
    {error && <p className="error" role="alert">{error}</p>}</div>}
    {loading && <><p role="status">{importStage}</p><button className="secondary" type="button" onClick={resetImport}>Отменить импорт</button></>}
    {!importsOpen && error && <p className="error" role="alert">{error}</p>}
    <audio ref={audio} onLoadedMetadata={(event) => { const value = event.currentTarget.duration; setAudioDuration(Number.isFinite(value) ? Math.max(0, value) : null);
      const target = Number.isFinite(value) ? mapSecondsForSeek(lastTime.current * 1000, Math.min(value, duration)) : null;
      if (target !== null) { event.currentTarget.currentTime = target; setTime(target); } }} onPlay={() => setPlaying(true)} onPause={() => setPlaying(false)} onEnded={(event) => {
      if (!loading && loop && safeLoopEnd > safeLoopStart && safeLoopStart < event.currentTarget.duration) { event.currentTarget.currentTime = safeLoopStart; setTime(safeLoopStart); void event.currentTarget.play().catch(() => setError('Не удалось воспроизвести выбранное аудио.')); }
      else { setPlaying(false); setTime(event.currentTarget.currentTime); }
    }} onError={() => { if (audioFile) { setAudioDuration(null); setError('Выбранное аудио недоступно или не поддерживается.'); } }} />
    {!data ? <section className="panel empty g-empty-player"><div className="g-empty-glyph"><Glyph name="file" size={35}/></div><h2>{coachVisible?'Разбор реплея':'Открой реплей'}</h2><p>{coachVisible?'Открой .osr, чтобы задать AI Coach вопрос о конкретной попытке.':'Перетащи файл .osr сюда или выбери попытку из библиотеки.'}</p><div><button disabled={loading} onClick={()=>picker.current?.click()}><Glyph name="plus" size={16}/> Открыть .osr</button><button className="secondary" onClick={()=>setPage('library')}>Библиотека реплеев</button></div><button className="g-empty-import" type="button" onClick={()=>setImportsOpen(!importsOpen)} aria-expanded={importsOpen}>Карта и аудио</button></section> :
    <div className={`layout g-work-grid${sidebarCollapsed ? ' analysis-collapsed' : ''}`} style={{ "--analysis-width": `${sidebarWidth}%` } as CSSProperties}><section className="panel playback" data-selected={selectedIndex ?? ''}>
      <div className="workspace-heading"><MapSketch objects={data.objects}/><div className="g-map-title"><h1 title={data.map_title}>{data.map_title}</h1>
          <div className="g-map-subline"><p>{data.player}</p>{scoreEvents.length > 0 && <span className="g-hud-context">Точность на поле — текущая</span>}</div>
        </div>
        <div className="g-map-tools"><button type="button" className="secondary" aria-label="Карта и аудио" title="Карта и аудио" aria-expanded={importsOpen} onClick={()=>setImportsOpen(!importsOpen)}><Glyph name="sliders" size={17}/></button><button type="button" className="secondary" aria-label={sidebarCollapsed?'Показать анализ':'Скрыть анализ'} title={sidebarCollapsed?'Показать анализ':'Скрыть анализ'} aria-expanded={!sidebarCollapsed} onClick={()=>setSidebarCollapsed(!sidebarCollapsed)}><Glyph name="panel" size={17}/></button></div>
      </div><div className="field-box">
      <Playfield hud={classic && hud?.classicScore != null ? {...hud, score:hud.classicScore} : hud} skinId={skinId} options={skinOptions} data={data} time={time} audio={audio} selectedObject={selectedObject} circle={selectedCircle} /></div>
      <div className="g-transport">
        <div className="g-time-row">
          <ChartStrip objects={data.objects} events={scoreEvents} durationMs={seekDuration*1000}/>
          <label htmlFor="seek" className="time">{playbackClockText(time)} <span>/ {playbackClockText(seekDuration)}</span></label>
          <input id="seek" aria-label="Время карты" type="range" min="0" max={seekDuration} step="any" value={Math.min(time,seekDuration)} disabled={!seekDuration} style={fillStyle(seekDuration>0?time/seekDuration*100:0)} onChange={event=>{setOrigin(undefined);setSelectedIndex(null);seekMapTime(event.target.valueAsNumber*1000)}}/></div>
        <div className="g-transport-row"><div className="controls g-controls">
          <button type="button" className="g-play" data-testid="toggle-playback" disabled={!audioFile||!playableDuration} aria-label={playing?'Пауза':'Воспроизвести'} title={playing?'Пауза':'Воспроизвести'} onClick={()=>void toggle()}><Glyph name={playing?'pause':'go'} size={18}/><span className="g-sr">{playing?'Пауза':'Воспроизвести'}</span></button>
          <button type="button" className="g-previous" title="Предыдущий объект" aria-label="Предыдущий объект" onClick={()=>skipObject(false)}><Glyph name="prev" size={17}/></button>
          <button type="button" className="g-back" title="Назад на 5 секунд" aria-label="Назад на 5 секунд" onClick={()=>seekFromChart((time-5)*1000)}><Glyph name="smallPlay" size={12}/></button>
          <button type="button" className="g-forward" title="Вперёд на 5 секунд" aria-label="Вперёд на 5 секунд" onClick={()=>seekFromChart((time+5)*1000)}><Glyph name="smallPlay" size={12}/></button>
          <button type="button" className="g-next" title="Следующий объект" aria-label="Следующий объект" onClick={()=>skipObject(true)}><Glyph name="next" size={17}/></button>
        </div><div className="playback-options g-options">
          <label><span className="g-sr">Темп</span><select aria-label="Темп" value={rate} onChange={e=>setRate(Number(e.target.value))}>{[.5,.75,1,1.25,1.5,2].map(value=><option key={value} value={value}>{value}×</option>)}</select></label>
          <label className="g-loop"><Glyph name="repeat" size={16}/> Повтор <input type="checkbox" checked={loop} onChange={e=>setLoop(e.target.checked)}/></label>
          <div className="g-loop-bounds" hidden={!loop}><label>От <input type="number" min={0} max={safeLoopEnd} step={.1} value={safeLoopStart} onChange={e=>{const v=e.currentTarget.valueAsNumber;if(Number.isFinite(v))setLoopStart(Math.max(0,Math.min(safeLoopEnd,v)))}}/></label><label>До <input type="number" min={safeLoopStart} max={playableDuration} step={.1} value={safeLoopEnd} onChange={e=>{const v=e.currentTarget.valueAsNumber;if(Number.isFinite(v))setLoopEnd(Math.min(playableDuration,Math.max(safeLoopStart,v)))}}/></label></div>
        </div></div>
        {!audioFile && <small className="g-audio-tip"><button type="button" onClick={()=>setImportsOpen(true)}>Выбрать аудио карты</button> для воспроизведения</small>}
      </div></section>
    {!sidebarCollapsed && <div className="divider" role="separator" aria-label="Ширина аналитики" aria-orientation="vertical" tabIndex={0}
      aria-valuenow={Math.round(sidebarWidth)} aria-valuemin={25} aria-valuemax={60}
      onKeyDown={e => { if (['ArrowLeft','ArrowRight'].includes(e.key)) setSidebarWidth(Math.max(25,Math.min(60,sidebarWidth+(e.key==='ArrowLeft'?2:-2)))); }}
      onPointerDown={e => e.currentTarget.setPointerCapture(e.pointerId)}
      onPointerMove={e => { if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
        const rect = e.currentTarget.parentElement!.getBoundingClientRect();
        setSidebarWidth(Math.max(25,Math.min(60,(rect.right-e.clientX)/rect.width*100))); }} />}
    <aside ref={sidebar} id="replay-sidebar" className={`panel analysis${sidebarCollapsed ? ' mobile-collapsed' : ''}`} aria-label="Данные и аналитика реплея" style={fillStyle(duration>0?time/duration*100:0)}>
      <div className="g-aside-sticky">
        {returnPlay && <button onClick={()=>void openLibrary(returnPlay.id,false,returnPlay)}>К первой попытке</button>}
        <div role="tablist" aria-label="Данные реплея" className="g-tablist" onKeyDown={event=>{
          if(!['ArrowLeft','ArrowRight','Home','End'].includes(event.key)) return;
          event.preventDefault();
          const focused=sideTabs.find(tab=>tabRefs[tab].current===document.activeElement)??activeTab;
          const next=event.key==='Home'?'overview':event.key==='End'?'coach':sideTabs[(sideTabs.indexOf(focused)+(event.key==='ArrowRight'?1:sideTabs.length-1))%sideTabs.length];
          chooseTab(next);tabRefs[next].current?.focus();
        }}>
          {sideTabs.map(t=><button key={t} role="tab" ref={tabRefs[t]} id={t+'-tab'} aria-selected={activeTab===t} aria-controls={t+'-panel'} tabIndex={activeTab===t?0:-1} type="button" onClick={()=>chooseTab(t)}>{t==='overview'?'Обзор':t==='analytics'?'Аналитика':'AI Coach'}</button>)}
        </div>
      </div>
      <div className="coach-dock" id="coach-panel" role="tabpanel" aria-labelledby="coach-tab" hidden={!coachVisible}>{coachOpened && <>
        <div className="coach-toolbar"><strong className="mode">{modeLabel(providerSettings)}</strong><button className="time-link" onClick={() => setPage('settings')}>Настроить</button></div>
        <Coach key={JSON.stringify(providerSettings)} reviewActions={reviewActions} draftFocus={draftFocus} clearFocus={clearFocus} onSending={setCoachSending}
          onInspect={inspectReview} apiKey={apiKey} providerSettings={providerSettings} getCurrentMs={getCurrentMs} selectedIndex={selectedIndex} patterns={report?.patterns} replayKey={replayKey} durationMs={data.duration_ms} loopStart={loopStart} loopEnd={loopEnd} onSeek={seekFromChart} onSelect={selectObject} onLoop={coachLoop} />
      </>}</div>
      <div hidden={coachVisible}>
      <div role="tabpanel" id="overview-panel" aria-labelledby="overview-tab" hidden={sideTab!=='overview'}>
        <ScoreOverview durationMs={data.duration_ms} seekDurationMs={seekDuration*1000} analysis={report} events={scoreEvents} onSeek={seekFromChart}/>
      </div>
      <div className="coach-toolbar"><button className="time-link" type="button" data-testid="ask-current-moment" disabled={coachSending} onClick={() => {setDraftFocus({index:selectedIndex,ms:getCurrentMs()}); showCoach(true)}}>Спросить об этом моменте</button>
        {selectedIndex !== null && <span>#{selectedIndex+1} · {mapTime(time*1000)}</span>}
        {review && <button className="time-link" onClick={() => setReview(undefined)}>Убрать график</button>}
      </div>
      {review && reviewActions && !coachVisible && <EvidenceView review={review} actions={reviewActions}/>}

      {sideTab==='analytics' && scoreEvents[0]?.classicScore!=null && <label className="g-hud-option">Счёт в плеере <select aria-label="Счёт HUD" title="Classic — приближённая шкала HUD osu!lazer" value={classic?'classic':'lazer'} onChange={e=>setClassic(e.target.value==='classic')}><option value="lazer">HUD · lazer</option><option value="classic">HUD · Classic</option></select></label>}
      <details className="inspect-toggle" open={selectedIndex !== null || undefined}>
        <summary>Инспектор объектов</summary>
        <ObjectInspector gameplay={report?.gameplay} objects={data.objects} frames={data.frames} input={data.input_events} selectedIndex={selectedIndex} circle={selectedCircle} onSelect={selectObject} onSeek={inspectTime} />
      </details>
      {sideTab==='overview' && <details className="g-input-detail"><summary>Игровой ввод</summary><div className="status"><h3>Действия с начала карты</h3>
        {input.map((side,i)=><p key={i}>{i?'Правое':'Левое'} · {side.count} нажатий · {side.mean?.toFixed(1)??'—'} мс удержание {currentFrame && !!(currentFrame.keys & (i?10:5)) && '●'}</p>)}
        <small>Реплей не позволяет определить физические клавиши.</small></div></details>}
      <div role="tabpanel" id="analytics-panel" aria-labelledby="analytics-tab" hidden={sideTab !== 'analytics'}>
      <Gameplay report={report?.gameplay ?? null} error={report?.gameplay_error ?? null} onSeek={seekFromChart}
        onRecalculate={replayKey ? () => void openLibrary(replayKey, true) : undefined} />

        {sideTab === 'analytics' && !coachVisible && !sidebarCollapsed && page === 'workspace' && (report ? <>
          {selectedObject && selectedIndex !== null && <a className="inspector-link" href="#inspector-title">К инспектору #{selectedIndex + 1} · {mapTime(selectedObject.time_ms)}</a>}
          <p>Левое действие · {input[0].count} нажатий　 Правое · {input[1].count}</p>
          <Suspense fallback={<p className="hint" role="status">Загрузка графиков…</p>}>
            <Analytics objects={data.objects} report={report} fingerTiming={data.fingerTiming} timeMs={time * 1000} durationMs={data.duration_ms} selectedIndex={selectedIndex} onSelect={selectObject} onSeek={seekFromChart} />
          </Suspense>
        </> : <section className="empty"><h2>Аналитика недоступна</h2><p>Импорт не вернул поддерживаемую версию контракта аналитики.</p></section>)}
      </div>
      </div></aside></div>}
    </div>

    </div>

  </main>;
}
