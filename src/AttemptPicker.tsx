import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { Candidate, Pair } from './attempt';
import type { ReviewActions } from './EvidenceView';
import type { VisualContext } from './visualEvidence';

export const playDate = new Intl.DateTimeFormat('ru-RU',{day:'numeric',month:'short',year:'numeric',hour:'2-digit',minute:'2-digit',second:'2-digit'});

export function AttemptPicker({actions,context,indices}:{actions:ReviewActions;context:VisualContext;indices:[number,number]}) {
  const [options,setOptions]=useState<Candidate[]>();
  const [choice,setChoice]=useState('');
  const [error,setError]=useState('');
  const [busy,setBusy]=useState(false);
  const [stopping,setStopping]=useState(false);
  const cancelled=useRef('');
  const current=useRef('');
  function cancel() {
    const token=current.current;
    current.current='';
    if (token) void invoke('cancel_comparison',{token}).catch(()=>{});
  }
  useEffect(()=>()=>cancel(),[context]);
  async function load(other?:string) {
    const original=actions.replayKey;
    if (!original) {setError('Сначала сохраните запись в библиотеку.');return;}
    const token=crypto.randomUUID(); current.current=token; cancelled.current='';
    setError(''); setBusy(true);
    try {
      if (!other) {
        const rows=await invoke<Candidate[]>('attempts',{original});
        if (current.current!==token || cancelled.current===token) return;
        setOptions(rows);setChoice(rows[0]?.id??'');
        if (!rows.length) setError('Нет подходящей следующей игры. В библиотеке привяжите обе попытки к одному профилю. Нужны та же карта и версия lazer, без модов, с актуальным анализом.');
      } else {
        const fingerprint=actions.data.projection_fingerprint;
        const value=await invoke<Pair>('compare_attempt',{request:{original,other,fingerprint,indices,token}});
        if(current.current!==token || cancelled.current===token) return;
        if(value.original!==original || value.fingerprint!==fingerprint || value.candidate.id!==other ||
          value.series.indices.some((n,i)=>indices[i]!==n)) throw Error('Попытка изменилась. Повторите сравнение.');
        actions.setPair({context,value});
      }
    } catch(reason) {if(current.current===token && cancelled.current!==token) setError(String(reason));}
    finally {if(current.current===token){
      if(cancelled.current===token) setError('Сравнение отменено.');
      current.current='';setBusy(false);setStopping(false);
    }}
  }
  return <div className="attempt-picker">
    {busy ? <button className="secondary" disabled={stopping} onClick={()=>{
      cancelled.current=current.current;setStopping(true);
      void invoke('cancel_comparison',{token:current.current}).catch(()=>{});
    }}>{stopping?'Остановка…':'Отменить сравнение'}</button> :
      options?.length ? <><label>Следующая игра<select value={choice} onChange={e=>setChoice(e.target.value)}>
        {options.map((o,i)=><option key={o.id} value={o.id}>{i+1}. {playDate.format(o.played_at_ms)}</option>)}
      </select></label><button onClick={()=>void load(choice)}>Проверить совет</button></> :
        <button className="secondary" onClick={()=>void load()}>Сравнить попытки</button>}
    {error && <small role="status">{error}</small>}
  </div>;
}
