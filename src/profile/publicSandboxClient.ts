/** Public-profile presentation port. Only the native module may touch the credential vault or cache. */
export const scenarios = ['ok','unauthorized_once','unauthorized','forbidden','not_found','rate_limited','server_error','network_error'] as const;
export type Scenario = typeof scenarios[number];
export type Fault = { kind: string; retry_after_ms: number | null };
export type PublicScore = { id: string | number; title: string; difficulty: string; grade: string; mods: string[];
  accuracy: number; pp: number | null; played_at_ms: number };
export type PublicPlayer = { id: number; username: string; avatar_key: string; country_code: string;
  pp: number | null; accuracy: number | null; global_rank: number | null; country_rank: number | null;
  rank_history: (number | null)[]; rank_history_end_ms: number | null; best: PublicScore[]; recent: PublicScore[] };
export type Lookup = { status: 'fresh_cache'|'refreshed'|'stale_cache'|'error'; profile: PublicPlayer | null;
  updated_at_ms: number | null; error: Fault | null };
export type Envelope = { source: 'synthetic'; connected: boolean; selected_id: number | null; scenario: Scenario; lookup: Lookup | null };
type Action = 'status'|'connect'|'lookup'|'refresh'|'disconnect'|'mock_scenario';
type View = { data: Envelope | null; busy: Action | null; message: string; retryAt: number };
export type Invoke = (method: string, args?: Record<string, unknown>) => Promise<Envelope>;
const codes: Record<string,string> = {
  invalid_input:'Проверь написание имени.',
  invalid_credentials:'Тестовые учётные данные отклонены.',
  unauthorized:'401: тестовый источник не принял токен.',
  forbidden:'403: доступ к тестовым данным закрыт.',
  not_found:'404: игрок не найден в тестовом каталоге.',
  rate_limited:'429: тестовый источник просит подождать.',
  server:'Тестовый источник вернул ошибку сервера (5xx).',
  network:'Тестовый транспорт недоступен. Запросов в интернет не было.',
  invalid_response:'Ответ тестового источника не прошёл проверку.',
  storage:'Не удалось прочитать или сохранить локальные данные.',
};
export const describeFault = (kind: string) => codes[kind] ?? 'Не удалось получить данные тестового источника.';
export const nick = (s: string) => s.trim();
export function percent(n: number | null) {
  return n === null || !Number.isFinite(n) || n < 0 || n > 100 ? '—' :
    new Intl.NumberFormat('ru-RU', {minimumFractionDigits:2,maximumFractionDigits:2}).format(n) + ' %';
}
export const asDate = (n: number | null): Date | null => n !== null && Number.isSafeInteger(n) && Number.isFinite(new Date(n).getTime()) ? new Date(n) : null;

/** Gate displayed state on the native source label. Do not retain a stale visible player after a failed new lookup. */
function valid(v: Envelope): boolean {
  if (!v || typeof v !== 'object' || v.source !== 'synthetic' || typeof v.connected !== 'boolean' || !scenarios.includes(v.scenario)) return false;
  if (v.selected_id !== null && (!Number.isSafeInteger(v.selected_id) || v.selected_id < 1)) return false;
  if (v.lookup === null) return true;
  const r = v.lookup;
  if (!r || !['fresh_cache','refreshed','stale_cache','error'].includes(r.status)) return false;
  if (!v.connected && r.profile != null) return false;
  if (r.status === 'error') return r.profile === null && !!r.error && typeof r.error.kind === 'string';
  const p = r.profile;
  return !!p && Number.isSafeInteger(p.id) && p.id > 0 && p.id === v.selected_id &&
    typeof p.username === 'string' && Array.isArray(p.rank_history) && Array.isArray(p.best) && Array.isArray(p.recent) &&
    asDate(r.updated_at_ms) !== null;
}
export function publicSandboxController(invoke: Invoke, now: () => number = Date.now) {
  let view: View = { data:null,busy:null,message:'',retryAt:0 };
  const subs = new Set<() => void>();
  const set = (next: View) => { view = next; subs.forEach(f => f()); };
  async function run(action: Action, arg?: string) {
    if (view.busy || (action === 'status' && view.data)) return;
    if (action !== 'status' && action !== 'connect' && !view.data?.connected) return;
    if (action === 'mock_scenario' && !scenarios.includes(arg as Scenario)) return;
    if (action === 'lookup' && (!arg || !nick(arg) || nick(arg).length > 32)) return;
    if (action === 'refresh' && (!view.data?.selected_id || view.retryAt > now())) return;
    const args = action === 'lookup' ? {username:nick(arg!)} : action === 'mock_scenario' ? {scenario:arg} : undefined;
    set({...view,busy:action,message:''});
    try {
      const data = await invoke('public_profile_' + action,args);
      if (!valid(data)) throw new Error('Invalid public profile response');
      const delay = data.lookup?.error?.kind === 'rate_limited' ? data.lookup.error.retry_after_ms : null;
      const retryAt = delay != null && Number.isFinite(delay) && delay > 0 ? now() + delay : 0;
      set({data,busy:null,message:'',retryAt});
    } catch {
      // Do not display raw IPC exceptions/body; never label a previously selected profile as a new search result.
      const current = view.data;
      set({ data: action === 'status' ? null : current && (action === 'lookup' || action === 'refresh')
        ? {...current,lookup:null} : current, busy:null,retryAt:0,
        message: 'Не удалось завершить операцию. Проверь состояние тестового клиента.' });
    }
  }
  return { get: () => view, subscribe(f:()=>void) { subs.add(f); return () => { subs.delete(f); }; }, run,
    async recheck() { if (view.busy) return; set({ ...view,data:null }); await run('status'); } };
}

/** Daily rank samples have a UTC observation date independent of cache retrieval. */
export function rankDateTicks(endMs: number | null, days: number) {
  if (days < 1) return [];
  const end = asDate(endMs);
  const endDay = end ? Date.UTC(end.getUTCFullYear(),end.getUTCMonth(),end.getUTCDate()) : null;
  const format = new Intl.DateTimeFormat('ru-RU',{day:'numeric', month:'short', timeZone:'UTC'});
  const indices = days === 1 ? [0] : days < 5 ? [0,days-1] : [0,Math.floor((days-1)/2),days-1];
  return indices.map(i => ({ x: days === 1 ? 50 : i/(days-1)*100,
    label: endDay === null ? 'День ' + (i+1) : format.format(new Date(endDay-(days-1-i)*86400000)) }));
}
