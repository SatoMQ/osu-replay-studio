import { useState, useSyncExternalStore } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Glyph } from '../GraphiteIcons';
import { ReplayDate } from '../Library';
import { createProfileLinkFlow, type LinkPreview, type LinkView } from './profileLinkFlow';
import './profileLinkReview.css';

const number = new Intl.NumberFormat('ru-RU');
const plural = new Intl.PluralRules('ru-RU');
const replayWord = (n: number) => ({one:'реплей', few:'реплея', many:'реплеев', other:'реплея'} as Record<string, string>)[plural.select(n)];

export function useProfileLinkReview() {
  const [flow] = useState(() => createProfileLinkFlow({
    preview: () => invoke<LinkPreview>('library_preview_profile_links'),
    confirm: snapshot => invoke<{ linked: number }>('library_confirm_profile_links', { snapshot }),
  }));
  const view = useSyncExternalStore(flow.subscribe, flow.getSnapshot);
  return { flow, view };
}

export function ProfileLinkTrigger({ view, onSearch }: { view: LinkView; onSearch: () => void }) {
  return <button id="profile-bulk-preview" type="button" className="time-link g-icon-label g-bulk-search"
    onClick={onSearch} disabled={view.kind === 'reading' || view.kind === 'saving'}
    aria-controls={view.kind === 'idle' ? undefined : 'profile-bulk-review'} aria-expanded={view.kind !== 'idle'}>
    <Glyph name="search" size={14} />Найти по нику
  </button>;
}

export function ProfileLinkReview({ view, onConfirm, onCancel, onRefresh, onLibrary }: {
  view: LinkView; onConfirm: () => void; onCancel: () => void; onRefresh: () => void; onLibrary: () => void;
}) {
  if (view.kind === 'idle') return null;
  const reviewing = view.kind === 'review' || view.kind === 'saving';
  const n = reviewing || view.kind === 'done' ? view.count : view.kind === 'empty' ? 0 : undefined;
  return <section id="profile-bulk-review" className="g-catalog-surface g-bulk-link" data-state={view.kind} data-count={n}
    aria-labelledby="profile-bulk-heading" aria-busy={view.kind === 'reading' || view.kind === 'saving'}>
    <h3 id="profile-bulk-heading">Привязка по нику</h3>
    {view.kind === 'reading' && <p className="g-local-muted" role="status">Ищу несвязанные реплеи в локальной библиотеке…</p>}
    {view.kind === 'empty' && <p className="g-local-muted" role="status">Для «{view.name}» нет новых совпадений за всё время.</p>}
    {view.kind === 'done' && <p role="status">Привязано к «{view.name}»: {number.format(view.count)}.</p>}
    {view.kind === 'error' && <><p role="alert">{view.message}</p><button className="time-link" type="button" onClick={onRefresh}>Обновить профиль</button></>}
    {reviewing && <>
      <p>Совпадения по имени «{view.name}» за всё время: <b>{number.format(view.count)}</b>. Проверь, что это твои попытки.</p>
      <div className="g-bulk-examples">
        <small>{view.count > view.examples.length ? 'Показаны последние ' + number.format(view.examples.length) + ' из ' + number.format(view.count) : 'Найденные реплеи'}</small>
        <ul id="profile-bulk-examples">{view.examples.map(row => <li key={row.id}><span>{row.map_title}</span><ReplayDate ms={row.played_at_ms} /></li>)}</ul>
      </div>
      <p className="g-local-muted">Подтверждение свяжет все найденные реплеи. Отдельные попытки можно выбрать <button type="button"
        className="time-link" disabled={view.kind === 'saving'} onClick={onLibrary}>в библиотеке</button>.</p>
      <div className="g-bulk-actions">
        <button type="button" id="profile-bulk-confirm" onClick={onConfirm} disabled={view.kind === 'saving'}>
          {view.kind === 'saving' ? 'Привязка…' : 'Привязать ' + number.format(view.count) + ' ' + replayWord(view.count)}
        </button>
        <button type="button" id="profile-bulk-cancel" className="secondary" onClick={onCancel} disabled={view.kind === 'saving'}>Отмена</button>
      </div>
    </>}
    {['empty','done','error','reading'].includes(view.kind) && <button className="time-link g-bulk-close" type="button" onClick={onCancel}>Скрыть</button>}
  </section>;
}
