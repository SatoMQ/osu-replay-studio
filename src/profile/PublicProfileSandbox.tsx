/// <reference types="vite/client" />
import { useEffect, useState, useSyncExternalStore, type FormEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Glyph } from '../GraphiteIcons';
import { rankHistoryPaths } from './osuProfileAdapter';
import { asDate, describeFault, nick, percent, publicSandboxController, rankDateTicks, scenarios,
  type Envelope, type Lookup, type PublicPlayer, type PublicScore, type Scenario } from './publicSandboxClient';
import roseArt from '../../src-tauri/src/public_profile/mock/art/rose-circuit.svg?no-inline';
import slateArt from '../../src-tauri/src/public_profile/mock/art/slate-echo.svg?no-inline';
import './publicProfileSandbox.css';

const number = new Intl.NumberFormat('ru-RU', { maximumFractionDigits: 2 });
const day = new Intl.DateTimeFormat('ru-RU',{year:'numeric',month:'short',day:'numeric',timeZone:'UTC'});
const localTime = new Intl.DateTimeFormat('ru-RU',{dateStyle:'medium',timeStyle:'short'});
const countries = new Intl.DisplayNames('ru-RU',{type:'region'});
const score = (n: number | null) => n === null || !Number.isFinite(n) ? '—' : number.format(n);
const rank = (n: number | null) => n === null || !Number.isSafeInteger(n) || n < 1 ? '—' : '#' + number.format(n);
const country = (code: string) => /^[A-Z]{2}$/.test(code) ? countries.of(code) ?? code : 'Страна не указана';
const scenarioLabels: Record<Scenario,string> = {
  ok:'Обычный ответ',unauthorized_once:'401 один раз',unauthorized:'401 повторно',forbidden:'403 · доступ закрыт',
  not_found:'404 · нет игрока',rate_limited:'429 · лимит запросов',server_error:'5xx · сбой сервера',network_error:'Нет связи с источником',
};
const cacheLabels: Record<Lookup['status'],string> = {fresh_cache:'Из локального кеша',refreshed:'Обновлено из тестового источника',
  stale_cache:'Устаревший кеш',error:'Профиль не загружен'};
const art: Record<string,string> = {'rose-circuit':roseArt,'slate-echo':slateArt};

function ProfileHeading({player}: {player:PublicPlayer}) {
  const img = Object.prototype.hasOwnProperty.call(art,player.avatar_key) ? art[player.avatar_key] : undefined;
  const stats = [['Глобальный ранг',rank(player.global_rank)],['Ранг страны',rank(player.country_rank)],
    ['Очки (pp)',score(player.pp)],['Точность',percent(player.accuracy)]];
  return <section id="pubmock-overview" data-user-id={player.id} className="g-catalog-surface pm-identity" aria-label="Статистика публичного профиля">
    <div className="pm-person"><span className="pm-avatar">{img ? <img src={img} width="64" height="64" alt="" /> : <Glyph name="profile" size={38}/>}</span>
      <div><h2>{player.username}</h2><p>{country(player.country_code)} <span>· osu!standard</span></p><small>ID {String(player.id)}</small></div>
    </div>
    <dl className="pm-metrics">{stats.map(([name,value])=><div key={name}><dt>{name}</dt><dd>{value}</dd></div>)}</dl>
  </section>;
}
function PublicRank({player}:{player:PublicPlayer}) {
  const chart = rankHistoryPaths(player.rank_history);
  const ticks = rankDateTicks(player.rank_history_end_ms,player.rank_history.length);
  const end = asDate(player.rank_history_end_ms);
  return <section id="pubmock-chart" className="g-catalog-surface pm-rank" aria-labelledby="pm-rank-title">
    <div className="pm-section-head"><h3 id="pm-rank-title">История глобального ранга</h3>
      {chart.points.length > 0 && <span>{end ? 'По ' + day.format(end) : 'По дням наблюдения'}</span>}</div>
    {chart.points.length ? <figure aria-label={'Лучший ранг ' + rank(chart.best) + ', худший ' + rank(chart.worst)}>
      <div className="pm-y-ticks" aria-hidden="true">{chart.best === chart.worst ? <span className="pm-rank-constant">{rank(chart.best)}</span> :
        <><span>{rank(chart.best)}</span><span>{rank(chart.worst)}</span></>}</div>
      <svg viewBox="0 0 320 92" preserveAspectRatio="none" role="img" aria-label={'Глобальный ранг, ' + chart.points.length + ' наблюдений'}>
        <path className="pm-gridline" d="M5 5h310 M5 46h310 M5 87h310"/>
        {chart.paths.map((line,i)=><polyline key={i} points={line} className="pm-series"/>)}
        {chart.points.map(p=><circle key={p.x} cx={p.x} cy={p.y} r="1.25" className="pm-dot"/>)}
      </svg>
      <figcaption className="pm-x-ticks">{ticks.map(t=><span key={t.x} data-at={t.x} style={{left:t.x+'%'}}>{t.label}</span>)}</figcaption>
    </figure> : <p className="pm-muted">История ранга не сохранена.</p>}
  </section>;
}
function PublicScores({player}:{player:PublicPlayer}) {
  const [tab,setTab]=useState<'best'|'recent'>('best');
  const list:PublicScore[] = player[tab];
  return <section className="g-catalog-surface pm-results" aria-label="Результаты игрока">
    <div className="pm-result-switch" role="group" aria-label="Набор результатов">
      <button id="pubmock-best" type="button" aria-pressed={tab === 'best'} onClick={()=>setTab('best')}><Glyph name="best" size={15}/>Лучшие результаты</button>
      <button id="pubmock-recent" type="button" aria-pressed={tab === 'recent'} onClick={()=>setTab('recent')}><Glyph name="recent" size={15}/>Недавние</button>
    </div>
    <div id="pubmock-results" className="g-catalog-table pm-table" role="region" aria-label={tab === 'best' ? 'Лучшие результаты' : 'Недавние результаты'} tabIndex={0} data-tab={tab}>
      {list.length ? <table><thead><tr><th>Карта</th><th>Оценка</th><th>Моды</th><th>Точность</th><th>pp</th><th>Дата</th></tr></thead>
        <tbody>{list.map(play=><tr key={play.id}><td><strong>{play.title}</strong><small>{play.difficulty}</small></td>
          <td>{play.grade || '—'}</td><td>{play.mods.length ? play.mods.join(' · ') : 'NM'}</td>
          <td>{percent(play.accuracy)}</td><td>{score(play.pp)}</td><td>{asDate(play.played_at_ms) ? day.format(play.played_at_ms) : '—'}</td></tr>)}</tbody>
      </table> : <p className="pm-muted">В этом наборе нет результатов.</p>}
    </div>
  </section>;
}
function RetryTime({until,onExpired}:{until:number;onExpired:()=>void}) {
  const [now,setNow]=useState(Date.now);
  useEffect(()=>{
    if (!until) return;
    const update=()=>{const t=Date.now(); setNow(t); if(t >= until) onExpired();};
    update();
    const id=window.setInterval(update,1000);return ()=>window.clearInterval(id);
  },[until,onExpired]);
  return until > now ? <> Повторить через {Math.ceil((until-now)/1000)} с.</> : null;
}

export default function PublicProfileSandbox() {
  const [client]=useState(()=>publicSandboxController((name,args)=>invoke<Envelope>(name,args)));
  const view=useSyncExternalStore(client.subscribe,client.get);
  const [name,setName]=useState('Rose Circuit');
  const [expired,setExpired]=useState(0);
  useEffect(()=>{void client.run('status');},[client]);
  const data=view.data, lookup=data?.lookup ?? null, player=lookup?.profile ?? null;
  const waiting=!!view.busy, cooling=view.retryAt > Math.max(Date.now(),expired);
  const [initialName,setInitialName]=useState(false);
  useEffect(()=>{if(!initialName && data && !waiting){if(player)setName(player.username);setInitialName(true);}},[data,player,waiting,initialName]);
  function search(event:FormEvent) {event.preventDefault();if(!waiting && nick(name))void client.run('lookup',name);}
  return <div className="pm-public" aria-label="Прототип публичного профиля" aria-busy={waiting}>
    <div className="pm-source-line"><span id="pubmock-source" className="pm-source"><Glyph name="details" size={14}/>Синтетические данные</span>
      <span>Офлайн-каталог · без связи с osu!</span></div>
    {view.message && <div role="alert" className="pm-fault" id="pubmock-error" data-kind="ipc"><Glyph name="details" size={15}/>
      <span>{view.message}</span><button type="button" className="time-link" disabled={waiting} onClick={()=>void client.recheck()}>Проверить</button></div>}
    {!data ? !view.message && <p className="pm-muted" role="status">Читаю состояние тестового клиента…</p> :
    !data.connected ? <section className="g-catalog-surface pm-welcome">
      <h2>Публичный профиль osu!</h2><p>Проверь поиск игрока, историю ранга и результаты на двух вымышленных профилях. Тестовый клиент работает без интернета.</p>
      <button type="button" id="pubmock-connect" className="secondary g-icon-label" disabled={waiting} onClick={()=>void client.run('connect')}>
        <Glyph name="plus" size={15}/>{view.busy === 'connect' ? 'Подключение…' : 'Подключить тестовый клиент'}</button>
      <small>Будут созданы только тестовые ключи в Диспетчере учётных данных Windows. Вход в аккаунт не выполняется.</small>
    </section> :
    <div className="g-catalog pm-workspace">
      <div className="pm-column">
        {lookup?.error && <div className="pm-fault" role="alert" id="pubmock-error" data-kind={lookup.error.kind}><Glyph name="details" size={16}/>
          <span>{describeFault(lookup.error.kind)}{lookup.status === 'stale_cache' ? ' Ниже показан последний сохранённый снимок.' : ''}
            {view.retryAt > 0 && <RetryTime until={view.retryAt} onExpired={()=>setExpired(view.retryAt)}/>}</span></div>}
        {player ? <><ProfileHeading player={player}/><PublicRank player={player}/><PublicScores key={player.id} player={player}/></> :
          <section className="g-catalog-surface pm-empty"><h2>Публичный профиль</h2>
            <p>{lookup?.error ? 'Снимок этого игрока недоступен.' : 'Найди игрока в тестовом каталоге, чтобы посмотреть его статистику.'}</p>
            <small>Поиск не подтверждает владение аккаунтом и не привязывает реплеи.</small></section>}
      </div>
      <aside className="pm-column" aria-label="Управление источником">
        <section className="g-catalog-surface pm-controls"><h3>Поиск игрока</h3>
          <form onSubmit={search}><label htmlFor="pubmock-name">Никнейм</label><div className="pm-search">
            <input id="pubmock-name" maxLength={32} value={name} onChange={e=>setName(e.target.value)} autoComplete="off" spellCheck={false}/>
            <button type="submit" id="pubmock-search" className="secondary g-icon-label" disabled={waiting || !nick(name)}><Glyph name="search" size={14}/>Найти</button></div></form>
          <small>В каталоге: Rose Circuit и Slate Echo.</small>
          {player && <p className="pm-fine">Выбран публичный профиль, а не владелец аккаунта. Локальные реплеи не изменены.</p>}
        </section>
        <section className="g-catalog-surface pm-controls"><h3>Источник данных</h3><p className="pm-client-state">Тестовый клиент готов</p>
          {lookup && <div id="pubmock-cache" data-status={lookup.status} className="pm-cache" role="status"><b>{cacheLabels[lookup.status]}</b>
            {asDate(lookup.updated_at_ms) && <time dateTime={new Date(lookup.updated_at_ms!).toISOString()}>{localTime.format(lookup.updated_at_ms!)}</time>}</div>}
          {data.selected_id !== null && <button type="button" id="pubmock-refresh" className="secondary g-icon-label" disabled={waiting || cooling} onClick={()=>void client.run('refresh')}>
            <Glyph name="refresh" size={14}/>{view.busy === 'refresh' ? 'Обновление…' : 'Обновить данные'}</button>}
          <button type="button" id="pubmock-disconnect" className="time-link" disabled={waiting} onClick={()=>void client.run('disconnect')}>Отключить и удалить тестовые данные</button>
        </section>
        <details id="pubmock-diagnostics" className="pm-diagnostics"><summary>Тестовые сценарии</summary>
          <label htmlFor="pubmock-scenario">Ответ мок-транспорта</label><select id="pubmock-scenario" value={data.scenario} disabled={waiting}
            onChange={e=>void client.run('mock_scenario',e.target.value)}>{scenarios.map(key=><option key={key} value={key}>{scenarioLabels[key]}</option>)}</select>
          <small>Выбери сценарий, затем нажми «Обновить данные» или выполни новый поиск. Свежий кеш может не требовать обращения к источнику.</small>
        </details>
      </aside>
    </div>}
  </div>;
}
