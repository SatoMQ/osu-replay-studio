import { useState, type ReactNode } from 'react';
import { replayAccuracyText } from '../graphitePresentation';
import { Glyph } from '../GraphiteIcons';
import {
  defaultProfilePreferences, loadProfilePreferences, osuProfileAdapter, parsePublicProfileRef,
  rankHistoryPaths, readPreview, refreshPreview, saveProfilePreferences,
  type ProfilePlay, type PublicProfileRef, type PublicProfileSnapshot,
} from './osuProfileAdapter';
import './osuProfile.css';

const number = new Intl.NumberFormat('ru-RU', { maximumFractionDigits: 2 });

const date = new Intl.DateTimeFormat('ru-RU', { dateStyle: 'medium' });
const timestamp = new Intl.DateTimeFormat('ru-RU', { dateStyle: 'medium', timeStyle: 'short' });
const show = (value: number | null) => value === null ? '—' : number.format(value);
const rank = (value: number | null) => value === null ? '—' : `#${show(value)}`;

const playTime = (seconds: number | null) => seconds === null ? '—'
  : `${number.format(Math.floor(seconds / 3600))} ч ${Math.floor((seconds % 3600) / 60)} мин`;

function profilePreferences() {
  try { return loadProfilePreferences(localStorage); }
  catch { return defaultProfilePreferences; }
}

function useProfileState() {
  const [prefs, setPrefs] = useState(profilePreferences);
  const [error, setError] = useState('');
  function commit(value: typeof prefs) {
    try {
      saveProfilePreferences(localStorage, value);
      setPrefs(value);
      setError('');
      return true;
    } catch {
      setError('Не удалось сохранить настройки профиля.');
      return false;
    }
  }
  return { prefs, error, commit };
}

function ProfilePlays({ title, plays }: { title: string; plays: ProfilePlay[] }) {
  return <section className="osu-profile-plays" aria-label={title}>
    {plays.length ? <div className="g-catalog-table" tabIndex={0} role="region" aria-label={title}>
      <table><thead><tr><th>Карта</th><th>Оценка</th><th>Точность</th><th>pp</th><th>Дата</th></tr></thead>
        <tbody>{plays.map((play) => <tr key={play.id}>
          <td><strong>{play.map}</strong></td>
          <td><span className="osu-profile-grade" aria-label={play.grade ? 'Оценка ' + play.grade : 'Оценка недоступна'}>{play.grade ?? '—'}</span></td>
          <td>{replayAccuracyText(play.accuracy)}</td><td>{show(play.pp)}</td>
          <td>{play.playedAt === null ? '—' : date.format(new Date(play.playedAt))}</td>
        </tr>)}</tbody>
      </table>
    </div> : <p className="hint">Нет записей.</p>}
  </section>;
}

function RankHistory({ history, demoToggle }: { history: PublicProfileSnapshot['rankHistory']; demoToggle: ReactNode }) {
  const { paths, points, best, worst } = rankHistoryPaths(history);
  return <section className="osu-profile-history">
    <div className="osu-profile-heading g-profile-rank-heading"><h3>История глобального ранга</h3>{demoToggle}</div>
    {paths.length ? <>
      <div className="g-rank-plot"><div className="g-rank-axis" aria-hidden="true"><span>{rank(best)}</span><span>{rank(worst)}</span></div><svg viewBox="0 0 320 92" preserveAspectRatio="none" role="img" aria-label={`История ранга: лучший ${rank(best)}, худший ${rank(worst)}`}>
        <path d="M5 5h310M5 46h310M5 87h310" className="osu-profile-chart-grid" />
        {paths.map((path, index) => <polyline key={index} points={path} className="osu-profile-chart-line" />)}
        {points.map(({ x, y }) => <circle key={x} cx={x} cy={y} r={1.6} className="osu-profile-chart-point" />)}
      </svg></div>
      <p className="osu-profile-range"><span>Ранние записи</span><span>Последние записи</span></p>
    </> : <p className="hint">История ранга недоступна.</p>}
  </section>;
}

function ProfileFixture({ profile, demoToggle }: { profile: PublicProfileSnapshot; demoToggle: ReactNode }) {
  const [results, setResults] = useState<'best' | 'recent'>('best');
  return <div className="osu-profile-fixture">
    <RankHistory history={profile.rankHistory} demoToggle={demoToggle} />
    <div className="g-profile-results">
      <div className="g-profile-tabs" role="group" aria-label="Результаты профиля">
        <button type="button" className="g-icon-label" aria-pressed={results === 'best'} onClick={() => setResults('best')}><Glyph name="best" size={15} />Лучшие результаты</button>
        <button type="button" className="g-icon-label" aria-pressed={results === 'recent'} onClick={() => setResults('recent')}><Glyph name="recent" size={15} />Недавние</button>
      </div>
      <ProfilePlays title={results === 'best' ? 'Лучшие игры' : 'Недавние игры'} plays={profile[results]} />
    </div>
  </div>;
}

type LocalIdentity = { name: string | null; imported: number | null; analyzed: number | null };
export function OsuProfilePanel({ local }: { local: LocalIdentity }) {
  const { prefs, error, commit } = useProfileState();
  const view = readPreview(prefs, Date.now());
  const bindingState = prefs.publicRef ? osuProfileAdapter.read({ kind: 'public-profile', ref: prefs.publicRef }) : null;
  const demo = view.kind === 'mock' ? view.profile : null;
  const stats = demo ? [
    ['Глобальный ранг', rank(demo.globalRank)], ['Ранг страны', rank(demo.countryRank)],
    ['pp', show(demo.pp)], ['Точность', replayAccuracyText(demo.accuracy)],
  ] : [['Связано', show(local.imported)], ['С анализом', show(local.analyzed)]];
  const demoToggle = prefs.preview
    ? <button className="secondary g-icon-label" type="button" onClick={() => commit({ ...prefs, preview: false })}><Glyph name="hide" size={14} />Скрыть демо</button>
    : <button className="secondary g-icon-label" type="button" onClick={() => commit(refreshPreview({ ...prefs, preview: true }, Date.now()))}><Glyph name="show" size={14} />Открыть демо</button>;
  return <>
    <div className="g-catalog-surface g-profile-identity">
      <div className="g-profile-avatar" aria-hidden="true"><Glyph name="profile" size={44} /></div>
      <div className="g-profile-name"><h2>{demo?.username ?? local.name ?? 'Локальный профиль'}</h2>
        <p className="g-catalog-muted">{demo ? 'Демо · не данные osu!' : 'osu!standard · локальные данные'}</p></div>
      <dl className="g-catalog-stats" data-demo={!!demo}>{stats.map(([name,value]) => <div key={name}><dt>{name}</dt><dd>{value}</dd></div>)}</dl>
    </div>
    <section className="panel osu-profile" aria-label="Публичный профиль osu!">

    {prefs.publicRef && bindingState?.kind === 'network-disabled' && <p className="osu-profile-binding">
      Локальный указатель: <strong>{prefs.publicRef.kind === 'userId' ? 'ID ' : '@'}{prefs.publicRef.value}</strong>
      <small>Не проверен · данных API нет</small>
    </p>}
    {error && <p className="error" role="alert">{error}</p>}
    {view.kind === 'offline-no-cache' && <p className="hint" role="status">Демонстрационный кэш пуст. Выключите офлайн-режим в настройках профиля, чтобы создать его без сети.</p>}
    {view.kind !== 'mock' && <section className="g-profile-rank-empty"><div className="osu-profile-heading g-profile-rank-heading"><h3>История ранга</h3>{demoToggle}</div><p className="hint">Данные osu! недоступны в офлайн-режиме.</p></section>}
    {view.kind === 'mock' && <>
      <ProfileFixture profile={view.profile} demoToggle={demoToggle} />
      <details className="g-profile-preview-details">
        <summary>О демоданных</summary>
        <p className="hint">Игр: {show(view.profile.playCount)} · Время игры: {playTime(view.profile.playTimeSeconds)}</p>
        <div className="osu-profile-status">
          <span role="status">{view.freshness === 'offline' ? 'Офлайн-кэш' : view.freshness === 'stale' ? 'Кэш устарел' : 'Локальный кэш'} · {timestamp.format(new Date(view.capturedAt))}</span>
          {!prefs.offline && <button className="secondary g-icon-label" type="button" onClick={() => commit(refreshPreview(prefs, Date.now()))}><Glyph name="refresh" size={14} />Обновить демо</button>}
        </div>
      </details>
    </>}
    </section>
  </>;
}
export function OsuProfileSettings() {
  const { prefs, error, commit } = useProfileState();
  const [kind, setKind] = useState<PublicProfileRef['kind']>(prefs.publicRef?.kind ?? 'username');
  const [value, setValue] = useState(prefs.publicRef?.value ?? '');
  const [status, setStatus] = useState('');
  const ref = parsePublicProfileRef(kind, value);
  return <section className="settings-section osu-profile" aria-label="Настройки публичного профиля osu!">
    <h2>Публичный профиль osu!</h2>
    <p>Сохраните username или osu! user ID как локальный указатель. Приложение не проверяет его и не входит в аккаунт.</p>
    <form className="osu-profile-form" onSubmit={(event) => {
      event.preventDefault();
      if (ref && commit({ ...prefs, publicRef: ref })) setStatus('Локальный указатель сохранён.');
    }}>
      <label>Тип указателя <select value={kind} onChange={(event) => {
        setKind(event.target.value === 'userId' ? 'userId' : 'username');
        setStatus('');
      }}><option value="username">Username</option><option value="userId">osu! user ID</option></select></label>
      <label>Значение <input autoComplete="off" spellCheck={false} inputMode={kind === 'userId' ? 'numeric' : 'text'} maxLength={32}
        placeholder={kind === 'userId' ? 'Числовой ID' : 'Имя пользователя'} value={value}
        onChange={(event) => { setValue(event.target.value); setStatus(''); }} /></label>
      <div className="osu-profile-actions">
        <button type="submit" disabled={!ref}>Сохранить указатель</button>
        {prefs.publicRef && <button type="button" className="secondary" onClick={() => {
          if (commit({ ...prefs, publicRef: null })) { setValue(''); setStatus('Указатель удалён.'); }
        }}>Удалить указатель</button>}
      </div>
    </form>
    <label><input type="checkbox" checked={prefs.offline} onChange={(event) => {
      const updated = { ...prefs, offline: event.target.checked };
      commit(!updated.offline && updated.previewSnapshotAt === null ? refreshPreview(updated, Date.now()) : updated);
    }} /> Офлайн-режим предпросмотра (только сохранённый кэш)</label>
    <p>Client ID и Client Secret пока не запрашиваются и не сохраняются: сетевой клиент не поставляется.</p>
    {error ? <p className="error" role="alert">{error}</p> : status && <p role="status">{status}</p>}
  </section>;
}
