import { useEffect, useMemo, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { coachProvider, type CoachProviderSettings as Settings } from './coachSession';

export function modeLabel({ kind, model }: Settings) {
  if (kind === 'mock') return 'Mock · тестовый режим без реального ИИ';
  if (kind === 'local') return 'Локальные измерения · без ИИ';
  return (kind === 'open_ai' ? 'OpenAI' : 'Совместимый API') + ' · ' + (model.trim() || 'модель не выбрана');
}

export function Provider({ settings, change, apiKey, setKey }: {
  settings: Settings; change: (s: Settings) => void; apiKey: string; setKey: (s: string) => void;
}) {
  const { kind, baseUrl, model } = settings;
  const remote = kind === 'open_ai' || kind === 'compatible';
  const [stored, setStored] = useState(false);
  const [busy, setBusy] = useState(false);
  const [models, setModels] = useState<string[]>([]);
  const [message, status] = useState('');
  // Credential scope depends only on the endpoint. Discovery precedes model selection.
  const config = useMemo(() => coachProvider({ kind, baseUrl, model: 'discovery' }), [kind, baseUrl]);
  useEffect(() => {
    let current = true;
    if (remote && (kind === 'open_ai' || baseUrl)) {
      invoke<{stored:boolean}>('coach_chat_key_status', { config }).then(v => {
        if (current) setStored(v.stored);
      }).catch(() => { if (current) setStored(false); });
    }
    return () => { current = false; };
  }, [config]);
  function endpoint(next: Settings) {
    setKey(''); setStored(false); setModels([]); status(''); change(next);
  }
  async function run(action: 'save'|'delete'|'list'|'probe') {
    setBusy(true); status('');
    try {
      if (action === 'save' || action === 'delete') {
        await invoke('coach_chat_key_' + action, { config, ...(action === 'save' ? { apiKey } : {}) });
        setStored(action === 'save'); setKey('');
        status(action === 'save' ? 'Ключ сохранён в Windows Credential Manager.' : 'Ключ удалён.');
      } else if (action === 'probe') {
        status(await invoke<string>('coach_probe', { config: coachProvider(settings), apiKey, useStored: stored && !apiKey }));
      } else {
        const ids = await invoke<string[]>('coach_models', { config, apiKey, useStored: stored && !apiKey });
        setModels(ids.sort());
        status('Получен список /models. Генерация не проверялась. Моделей — ' + ids.length +
          (model && !ids.includes(model.trim()) ? '. Выбранная модель не указана в списке.' : ''));
      }
    } catch (reason) { status(String(reason)); }
    finally { setBusy(false); }
  }
  return <section className="settings-section provider"><h2>AI Provider</h2>
    <fieldset disabled={busy}>
      <label>Провайдер<select value={kind} onChange={e => endpoint({ ...settings, kind: e.target.value as Settings['kind'], model: '' })}>
        <option value="local">Локальные измерения · без ИИ</option>
        <option value="mock">Mock · тестовый режим без реального ИИ</option>
        <option value="open_ai">OpenAI</option><option value="compatible">OpenAI-совместимый</option>
      </select></label>
      {remote && <>
        <label>Base URL<input type="url" maxLength={1024} readOnly={kind === 'open_ai'}
          value={kind === 'open_ai' ? 'https://api.openai.com/v1' : baseUrl} placeholder="http://127.0.0.1:11434/v1"
          onChange={e => endpoint({ ...settings, baseUrl: e.target.value })}/></label>
        <label>API Key<input type="password" value={apiKey} spellCheck={false} autoComplete="off"
          placeholder={stored ? 'Используется ключ Windows' : 'Только на время сеанса'} maxLength={2048}
          onChange={e => { setKey(e.target.value); status(''); }}/>
        </label>
        <div className="coach-actions">
          <button className="secondary" disabled={!apiKey.trim()} onClick={() => run('save')}>Сохранить в Windows</button>
          {stored && <button className="secondary" onClick={() => run('delete')}>Удалить ключ Windows</button>}
        </div>
        <label>Модель<input list="models" maxLength={128} value={model} placeholder="Введите название или выберите из списка"
          onChange={e => { change({ ...settings, model: e.target.value }); status(''); }}/>
          <datalist id="models">{models.map(m => <option key={m} value={m}/>)}</datalist></label>
        <div className="coach-actions"><button disabled={!model.trim()} onClick={() => run('probe')}>Проверить генерацию</button>
          <button className="secondary" onClick={() => run('list')}>Получить модели</button></div>
        <small>Тест отправляет «Test» с просьбой ответить OK. После успешного ответа проверяется поток. Возможна плата за два запроса.</small>
        <p role="status">{busy ? 'Выполняется…' : message}</p>
      </>}
    </fieldset>
  </section>;
}
