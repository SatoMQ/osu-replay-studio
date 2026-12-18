import { lazy, Suspense, useEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { mapTime, patternLabels, type PatternType } from '../analysis';
import { Glyph } from '../GraphiteIcons';
import { ProfileLinkReview, ProfileLinkTrigger, useProfileLinkReview } from './ProfileLinkReview';
import {
  inProfileRange, localProfileRange, profileReplayAccuracies, type LocalProfileAnalytics, type LocalProfileCohort, type ProfileEpisodeTarget, type ProfilePeriod,
} from './localProfileData';
import {
  CohortFilters, ProfileCalendar, ProfileComparison, ProfileIdentity, ProfileNameForm, RecentLinkedReplays,
  type LocalIdentity,
} from './ProfilePanels';
import './playerProfile.css';

// A production build must drop the import itself, even if a developer leaves the opt-in set.
const PublicProfileSandbox = import.meta.env.DEV && import.meta.env.VITE_OSU_PROFILE_MOCK === '1'
  ? lazy(() => import('./PublicProfileSandbox')) : null;
const tabs = [
  ...(PublicProfileSandbox ? [{ id: 'public', label: 'Публичный профиль osu!', icon: 'profile' } as const] : []),
  { id: 'local', label: 'Локальная аналитика', icon: 'chart' } as const,
];
type ProfileTab = typeof tabs[number]['id'];

type Episode = ProfileEpisodeTarget & {
  map_title: string;
  thread_id: number;
  turn_id: number;
  evidence_id: string;
  end_ms: number;
  pattern: string | null;
  source: 'gameplay' | 'partial';
};
type CoachProjection = {
  status: 'no_saved_reports' | 'insufficient' | 'available';
  linked_replays: number;
  saved_replays: number;
  saved_turns: number;
  scanned_turns: number;
  verified_turns: number;
  limited: boolean;
  episodes: Episode[];
  retest: null | {
    origin_replay_id: string;
    origin_turn_id: number;
    notes: [number, number];
    compared_attempts: number;
    excluded_attempts: number;
    limited: boolean;
    repeated_attempts: number | null;
    attempts: { replay_id: string; start_ms: number; end_ms: number; repeated_late_100: boolean }[];
  };
};

type Projection<T> = { kind: 'ready'; value: T } | { kind: 'error'; message: string };
function useLocalProjection<T>(command: string, key: string, options?: Record<string, unknown>, enabled = true) {
  const [result, setResult] = useState<{ key: string; projection: Projection<T> }>();
  useEffect(() => {
    if (!enabled) return;
    let active = true;
    void invoke<T>(command, options).then(value => {
      if (active) setResult({ key, projection: { kind: 'ready', value } });
    }, error => {
      if (active) setResult({ key, projection: { kind: 'error', message: String(error) } });
    });
    return () => { active = false; };
  }, [command, key, options, enabled]);
  return enabled && result?.key === key ? result.projection : undefined;
}

const episodeTitle = (episode: Episode) => {
  const pattern = episode.pattern && patternLabels[episode.pattern as PatternType];
  return pattern || (episode.object_index !== null ? 'Объект #' + (episode.object_index + 1) : 'Эпизод');
};
function ProfileCoach({ projection, onEpisode, onOpen, onRetry }: {
  projection?: Projection<CoachProjection>;
  onEpisode: (episode: ProfileEpisodeTarget) => void;
  onOpen: (id: string) => void;
  onRetry: () => void;
}) {
  const data = projection?.kind === 'ready' ? projection.value : undefined;
  const retest = data?.retest;
  const originEpisode = retest && data?.episodes.find(episode =>
    episode.replay_id === retest.origin_replay_id && episode.turn_id === retest.origin_turn_id);
  const checkedRetest = retest && originEpisode && retest.compared_attempts >= 3 &&
    retest.attempts.length === retest.compared_attempts && retest.repeated_attempts !== null &&
    retest.repeated_attempts >= 0 && retest.repeated_attempts <= retest.compared_attempts ? retest : null;
  return <section className="g-catalog-surface g-local-coach" aria-labelledby="local-profile-coach">
    <h3 className="g-icon-label" id="local-profile-coach"><Glyph name="coach" size={15} />Разборы AI Coach</h3>
    {!projection && <p className="g-local-muted" role="status">Загрузка сохранённых эпизодов…</p>}
    {projection?.kind === 'error' && <><p className="g-local-muted" role="alert">Не удалось прочитать сохранённые разборы.</p><button className="time-link" type="button" onClick={onRetry}>Повторить</button></>}
    {data?.status === 'no_saved_reports' && <p className="g-local-muted">Среди проверенных попыток за этот период нет сохранённых разборов Coach.</p>}
    {data?.status === 'insufficient' && <p className="g-local-muted">В доступных разборах не хватило проверенных ссылок на эпизоды.</p>}
    {data && data.episodes.length > 0 && <ul className="g-local-episodes">
      {data.episodes.slice(0, 5).map(episode => <li key={JSON.stringify([episode.replay_id, episode.thread_id, episode.turn_id, episode.evidence_id])}>
        <button type="button" onClick={() => onEpisode(episode)} className="g-local-episode"
          aria-label={'Открыть эпизод: ' + episode.map_title + ', ' + mapTime(episode.start_ms)}>
          <span className="g-local-episode-icon"><Glyph name="smallPlay" size={15} /></span>
          <span><b>{episodeTitle(episode)} <time>{mapTime(episode.start_ms)}</time></b><small>{episode.map_title}{episode.source === 'partial' ? ' · локальное наблюдение' : ''}</small></span>
        </button>
      </li>)}
    </ul>}
    {checkedRetest && originEpisode && <div className="g-local-retest">
      <strong>Поздние сотки, ноты {checkedRetest.notes[0]}–{checkedRetest.notes[1]}</strong>
      <p>Повторились в {checkedRetest.repeated_attempts} из {checkedRetest.compared_attempts} сопоставимых попыток.</p>
      {checkedRetest.excluded_attempts > 0 && <small>Исключено: {checkedRetest.excluded_attempts}.</small>}
      {checkedRetest.limited && <small>Сравнение ограничено доступными проверенными попытками.</small>}
      <button type="button" className="time-link" onClick={() => onEpisode(originEpisode)}>Открыть исходный эпизод</button>
      <details>
        <summary>Проверенные попытки ({checkedRetest.compared_attempts})</summary>
        <ul className="g-local-episodes">
          {checkedRetest.attempts.map((attempt, index) => <li key={attempt.replay_id}>
            <button type="button" className="time-link" onClick={() => onOpen(attempt.replay_id)}>Открыть реплей {index + 1}</button>
            <small>{mapTime(attempt.start_ms)}–{mapTime(attempt.end_ms)} · {attempt.repeated_late_100 ? 'Серия поздних соток повторилась' : 'Поздние сотки не повторились на всех нотах'}</small>
          </li>)}
        </ul>
      </details>
    </div>}
    {data?.limited && <small className="g-local-coverage">Не все сохранённые разборы вошли в проверку.</small>}
  </section>;
}

function latestAttempt(cohort: LocalProfileCohort) {
  return cohort.attempts.reduce((last, attempt) => Math.max(last, attempt.played_at_ms), -Infinity);
}

export default function PlayerProfile({ onOpen, onEpisode, onLibrary, onImport }: {
  onOpen: (id: string) => void;
  onEpisode: (episode: ProfileEpisodeTarget) => void;
  onLibrary: () => void;
  onImport: () => void;
}) {
  const [tab, setTab] = useState<ProfileTab>('local');
  const publicTab = useRef<HTMLButtonElement>(null), localTab = useRef<HTMLButtonElement>(null);
  const [period, setPeriod] = useState<ProfilePeriod>(30);
  const [reload, setReload] = useState(0);
  const [nowMs, setNowMs] = useState(Date.now);
  const [name, setName] = useState('');
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [mapDigest, setMapDigest] = useState('');
  const [modsChoice, setModsChoice] = useState('');
  const [cohortId, setCohortId] = useState('');
  const range = useMemo(() => localProfileRange(period, nowMs), [period, nowMs]);
  const nativeArgs = useMemo(() => ({ request: range }), [range]);
  const coachArgs = useMemo(() => ({ request: { start_ms: range.start_ms, end_ms: range.end_ms } }), [range]);
  const profile = useLocalProjection<LocalIdentity>('library_profile', String(reload));
  const identity = profile?.kind === 'ready' ? profile.value : undefined;
  const { flow: links, view: linkState } = useProfileLinkReview();
  const linkView = linkState.kind !== 'idle' && linkState.name === identity?.name ? linkState : { kind: 'idle' as const };
  const key = reload + ':' + range.start_ms + ':' + range.end_ms + ':' + (identity?.name ?? '');
  const hasLinked = !!identity?.imported;
  const metrics = useLocalProjection<LocalProfileAnalytics>('library_profile_analytics', key, nativeArgs, hasLinked);
  const coach = useLocalProjection<CoachProjection>('library_profile_coach', key, coachArgs, hasLinked);
  const snapshot = metrics?.kind === 'ready' ? metrics.value : undefined;
  const recentAccuracies = useMemo(() => profileReplayAccuracies(snapshot), [snapshot]);
  const cohorts = useMemo(() => [...(snapshot?.cohorts ?? [])].sort((a, b) =>
    latestAttempt(b) - latestAttempt(a) || a.id.localeCompare(b.id)), [snapshot]);
  const selectedMap = cohorts.some(cohort => cohort.map_digest === mapDigest) ? mapDigest : cohorts[0]?.map_digest ?? '';
  const selectedMods = cohorts.some(cohort => cohort.map_digest === selectedMap && String(cohort.mods) === modsChoice) ? modsChoice : '';
  const matching = cohorts.filter(cohort => cohort.map_digest === selectedMap && (!selectedMods || String(cohort.mods) === selectedMods));
  const selected = matching.find(cohort => cohort.id === cohortId) ?? matching[0];
  const recent = (identity?.history ?? []).filter(entry => inProfileRange(entry.played_at_ms, range)).slice(0, 5);
  useEffect(() => {
    setName(identity?.name ?? '');
  }, [identity?.name]);
  useEffect(() => {
    const active = links.getSnapshot();
    if (identity && active.kind !== 'idle' && active.name !== identity.name) links.cancel();
  }, [identity, links]);

  function refresh() { setNowMs(Date.now()); setReload(n => n + 1); }
  function changePeriod(days: ProfilePeriod) { setPeriod(days); setNowMs(Date.now()); }
  function keyboard(event: KeyboardEvent<HTMLDivElement>) {
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
    event.preventDefault();
    const focused = document.activeElement === publicTab.current ? 'public' : 'local';
    const i = tabs.findIndex(item => item.id === focused);
    const nextIndex = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1
      : (i + (event.key === 'ArrowLeft' ? -1 : 1) + tabs.length) % tabs.length;
    const next = tabs[nextIndex].id;
    setTab(next);
    (next === 'public' ? publicTab : localTab).current?.focus();
  }
  async function saveName(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (saving || !name.trim()) return;
    setSaving(true);
    setError(null);
    try { await invoke('library_set_profile', { name }); refresh(); }
    catch (reason) { setError(String(reason)); }
    finally { setSaving(false); }
  }

  return <div className="g-player-profile">
    <div className="g-player-tabs-head">
      <div className="g-player-tabs" role="tablist" aria-label="Источники профиля" onKeyDown={keyboard}>
        {tabs.map(({ id: value, label, icon }) => <button key={value} ref={value === 'public' ? publicTab : localTab} id={`player-${value}-tab`}
          type="button" role="tab" tabIndex={tab === value ? 0 : -1} aria-selected={tab === value}
          aria-controls={`player-${value}-panel`} className="g-icon-label" onClick={() => setTab(value)}>
          <Glyph name={icon} size={15} />{label}
        </button>)}
      </div>
      <span className="g-player-source"><Glyph name="details" size={14} />{PublicProfileSandbox && tab === 'public' ? 'Синтетические данные · без сети' : 'Локальные реплеи'}</span>
    </div>
    <section id="player-local-panel" role="tabpanel" aria-labelledby="player-local-tab" hidden={tab !== 'local'}>
      {!profile && <p className="g-catalog-surface g-local-muted" role="status">Загрузка локального профиля…</p>}
      {profile?.kind === 'error' && <section className="g-catalog-surface"><p role="alert">Не удалось открыть локальный профиль.</p>
        <button type="button" className="time-link" onClick={refresh}>Повторить</button></section>}
      {identity && <div className="g-catalog g-player-grid">
        <div className="g-player-column">
          <ProfileIdentity identity={identity} coverage={snapshot?.coverage} period={period} onLibrary={onLibrary} onImport={onImport}
            linkAction={identity.name ? <ProfileLinkTrigger view={linkView} onSearch={() => { if (identity.name) void links.preview(identity.name); }} /> : undefined} />
          <ProfileLinkReview view={linkView} onCancel={links.cancel} onLibrary={onLibrary} onRefresh={() => { links.cancel(); refresh(); }}
            onConfirm={async () => { if (identity.name && await links.confirm(identity.name)) refresh(); }} />
          {hasLinked && <>
            <ProfileComparison snapshot={snapshot} cohort={selected} onOpen={onOpen} period={period} setPeriod={changePeriod}
              filters={snapshot ? <CohortFilters cohorts={cohorts} selected={selected} mapDigest={selectedMap}
                setMap={digest => { setMapDigest(digest); setModsChoice(''); setCohortId(''); }}
                mods={selectedMods} setMods={value => { setModsChoice(value); setCohortId(''); }} setCohort={setCohortId} /> :
                <div className="g-local-projection-status">
                  {metrics?.kind === 'error' ? <><p className="g-local-muted" role="alert">Не удалось получить измерения за период.</p>
                    <button className="time-link" type="button" onClick={refresh}>Повторить</button></> :
                    <p className="g-local-muted" role="status">Загрузка измерений…</p>}
                </div>} />
            <RecentLinkedReplays entries={recent} accuracies={recentAccuracies} onOpen={onOpen} onLibrary={onLibrary} />
          </>}
          <ProfileNameForm identity={identity} name={name} setName={setName} submit={saveName} saving={saving} error={error} onLibrary={onLibrary} />
        </div>
        <aside className="g-player-column" aria-label="Локальная активность и Coach">
          {snapshot && <ProfileCalendar snapshot={snapshot} range={range} nowMs={nowMs} />}
          {hasLinked ? <ProfileCoach projection={coach} onEpisode={onEpisode} onOpen={onOpen} onRetry={refresh} /> :
            <section className="g-catalog-surface"><h3 className="g-icon-label"><Glyph name="calendar" size={15} />Локальная активность</h3>
              <p className="g-local-muted">Связанных попыток пока нет. Импортируй .osr и явно привяжи свои попытки к локальному профилю.</p></section>}
        </aside>
      </div>}
    </section>
    {PublicProfileSandbox && <section id="player-public-panel" role="tabpanel" aria-labelledby="player-public-tab" hidden={tab !== 'public'}>
      {tab === 'public' && <Suspense fallback={<p className="g-local-muted" role="status">Загрузка тестового профиля…</p>}>
        <PublicProfileSandbox />
      </Suspense>}
    </section>}
  </div>;
}
