import { Channel, invoke } from '@tauri-apps/api/core';
import { memo, useEffect, useMemo, useRef, useState } from 'react';
import { circleLabels, mapTime, measurement, patternLabels, reasonLabels, type CircleStatus, type Pattern, type PatternType } from './analysis';
import { coachProvider, coachMarkdown, localCoachSettings, maxQuestionBytes, segmentScope, validQuestion, validRange, type CoachProviderSettings, type CoachScope as Scope } from './coachSession';
import './coach.css';
import { EvidenceView, type Review, type ReviewActions } from './EvidenceView';
import type { VisualContext } from './visualEvidence';
import { patternOptions, practiceLoop } from './analysisSelection';
import { focusScope, invalidatesPreview, type DraftFocus } from './coachSession';

export type { CoachProviderSettings } from './coachSession';

type Evidence = {
  id: string;
  kind: keyof typeof provenance;
  metric: keyof typeof metrics;
  start_ms: number; end_ms: number;
  object_index: number | null;
  pattern: string | null;
  association?: CircleStatus;
  reason?: string;
  source_frame_index?: number;
  metrics: Record<string, number | null>;
};
type Context = VisualContext & {
  contract_version: number; analytics_version: number; status: string; scope: Scope;
  start_ms: number; end_ms: number; entries: Evidence[]; limitations: string[]; omitted_entries: number; omitted_by_metric?: Record<string, number>;
  selected_object_kind: string | null;
};
type Card = {
  kind: 'observation' | 'reconstruction' | 'heuristic' | 'hypothesis' | 'practice';
  title: string; text: string; confidence: 'low' | 'medium' | 'high'; evidence_ids: string[];
};
type EvidenceReference = { id: string; start_ms: number; end_ms: number; object_index: number | null };
type Report = { cards: Card[]; context: Context; evidence_refs?: EvidenceReference[] };
type Comparable = { timing_count: number; reconstructed_count: number; circle_count: number; mean_offset_ms: number };
type Preview = {
  id: number; destination: string; local: boolean;
  payload: { evidence: Context; question: string; history: unknown[]; comparable_replays: Comparable[] | null };
};
type Turn = { id: number; question: string; markdown: string; report: Report; provider: string; local: boolean; comparable_replays: Comparable[] | null;
  navigation_valid?: boolean; visual_answer_v1?: Omit<Review,'context'> & {version:1; fingerprint:string; replay:string|null} };
type Thread = { id: number; title: string; player: string };
type Credential = { available: boolean; stored: boolean };
type Stage = { kind: 'waiting' | 'receiving' } | { kind: 'text'; text: string };
type Request = { scope: Scope; question: string; replace?: number };

type EvidenceActions = {
  reviewActions?: ReviewActions; onInspect?: (item: Review) => void;
  durationMs: number; onSeek: (ms: number) => void; onSelect: (index: number) => void;
  onLoop: (startMs: number, endMs: number) => void;
};
type Props = EvidenceActions & {
  draftFocus?: DraftFocus;
  clearFocus?: () => void;
  onSending?: (sending: boolean) => void;
  loopStart: number; loopEnd: number;
  currentMs?: number; getCurrentMs?: () => number;
  selectedIndex?: number | null;
  patterns?: readonly Pattern[];
  replayKey?: string;
  apiKey?: string;
  providerSettings?: CoachProviderSettings;
  onReport?: (title: string) => void;
};

const categories = {
  observation: 'Наблюдение', reconstruction: 'Реконструкция',
  heuristic: 'Эвристика', hypothesis: 'Гипотеза', practice: 'Упражнение',
};
const confidence = { low: 'низкая', medium: 'средняя', high: 'высокая' };
const provenance = { observed: 'Наблюдение', reconstructed: 'Реконструкция', heuristic: 'Эвристика', unresolved: 'Не установлено',
  successful_ur_events: 'Попадания с замером тайминга', successful_hit_positions: 'Попадания с позицией курсора', associated_taps: 'Сопоставленные нажатия' };
const limitationLabels: Record<string, string> = {
  timestamps_map_ms_offsets_real_ms: 'Метки времени указаны по карте, отклонения — в реальных миллисекундах.',
  sampled_frames_stacked_targets_no_input_assignment: 'Позиции взяты из кадров с учётом стаков. Цель нажатия неизвестна.',
  recorded_mismatch: 'Реконструкция расходится с записью.', score_mismatch: 'Отличается счёт.',
  accuracy_mismatch: 'Отличается точность.', grades_mismatch: 'Отличается число оценок.', combo_mismatch: 'Отличается комбо.',
  position_successful_hits_only: 'Расстояния измерены только для попаданий с известной позицией.',
  pattern_outcomes_overlap: 'Разные типы паттернов могут включать общие объекты.',
  section_examples_ranked: 'Участки отобраны по вопросу и результатам игры.',
  compact_sections: 'В кратких сводках оставлены ключевые показатели и метрики вопроса.',
  ...reasonLabels,
  scope_selects_circle_start_not_tap_time: 'Область выбирается по времени начала объектов.',
  example_entries_are_a_bounded_sample_not_population: 'Приведена выборка примеров.',
  reconstruction_coverage_is_not_accuracy: 'Доля сопоставленных нажатий не измеряет игровую точность.',
  timing_windows_half_open_except_scope_end: 'Правая граница включена только в последнем окне.',
  key_bits_are_not_physical_fingers_and_can_coincide: 'Биты ввода могут совпадать и не определяют палец.',
  pattern_counts_only_cover_wholly_contained_classified_sequences: 'Учитываются только целиком попавшие в область паттерны.',
  recorded_input_bits_not_physical_keys: 'Биты записи не идентифицируют физическую кнопку.',
  game_judgements_unavailable: 'Игровые оценки и точность osu! недоступны.',
  slider_and_spinner_judgements_unavailable: 'Оценки слайдеров и спиннеров недоступны.',
  partial_circle_association: 'Модель принимает лишь часть связей с кругами.',
  integer_replay_time_and_drawable_dispatch: 'Точность ограничена метками записи и неизвестным порядком игровых событий.',
  no_candidate_is_not_a_miss: 'Отсутствие кандидата не означает промах.',
  timing_uses_accepted_subset_only: 'Статистика тайминга использует только принятые связи.',
  crossings_bracketed_by_nearby_recorded_frames: 'Вход и выход определяются интервалами между исходными кадрами.',
  patterns_heuristic_unstacked_circle_runs: 'Паттерны определяются предварительной эвристикой.',
  pattern_context_unavailable: 'Разметка паттернов недоступна.',
  candidate_details_truncated: 'Часть списков кандидатов сокращена.',
};
const metrics = {
  circle_tap_association: 'Сопоставление кругов и нажатий', miss_observation: 'Кадры около мисса',
  lazer: 'osu!lazer', lazer_classic: 'osu!lazer Classic для stable',
  coverage: 'Покрытие', timing: 'Тайминг', position: 'Позиция тапа',
  input: 'Записанный ввод', finger_timing: 'Эвристика тайминга ввода',
  pattern: 'Паттерн карты', pattern_counts: 'Размеченные паттерны карты', circle: 'Объект',
  section: 'Сводка участка', pattern_outcome: 'Результат паттернов', event: 'Игровое событие',
};
const scopeLabels = {
  pattern_map: 'Паттерн · поиск по всей карте',
  map: 'Вся карта', segment: 'Участок', moment: 'Текущий момент', object: 'Выбранный объект', pattern: 'Паттерн',
};
const metricLabels: Record<string, string> = {
  judged_roots: 'Объектов с оценкой', associated_circles: 'Кругов с нажатиями', successful_roots: 'Попаданий', eligible_hits: 'Попаданий без спиннеров',
  examined_misses: 'Миссов с замерами', unexamined_misses: 'Без замеров', ambiguous_misses: 'Неоднозначные замеры',
  sampled_outside_only: 'Все замеры вне круга', no_rise_unheld: 'Без нового нажатия и удержания на входе',
  sample_count: 'Кадров в окне', half_window_map_ms: 'Половина окна по карте', max_gap_real_ms: 'Наибольший интервал кадров',
  closest_radii: 'Ближайшая позиция', closest_real_ms: 'Время ближайшего замера от метки',
  first_inside_real_ms: 'Первый кадр внутри от метки', last_inside_real_ms: 'Последний кадр внутри от метки',
  rises: 'Новых нажатий', press_real_ms: 'Нажатие относительно метки', press_radii: 'Расстояние при нажатии',
  held_at_open: 'Удержание в начале окна', competing: 'Возможна другая цель', incomplete: 'Неполные кадры', boundary: 'Пограничный замер',
  early_inside: 'Нажатий внутри до окна', late_inside: 'Нажатий внутри после окна',
  measured_count: 'С оценкой', section_count: 'Участков', pattern_count: 'Паттернов', partial_count: 'Из них частичных',
  aim_count: 'Попаданий с позицией', first_miss_ms: 'Первый мисс', last_miss_ms: 'Последний мисс',
  slider_parts: 'Элементов слайдеров', slider_part_misses: 'Потеряно элементов слайдеров',
  score: 'Счёт lazer', max_combo: 'Макс. комбо', accuracy_fraction: 'Точность',
  recorded_mismatch: 'Есть расхождения с записью', great: '300', ok: '100', meh: '50', miss: 'Промахи',
  count: 'Размер выборки', circle_count: 'Кругов в диапазоне',
  reconstructed_count: 'Реконструировано', ambiguous_count: 'Неоднозначно',
  unmatched_count: 'Без кандидата', unassessed_count: 'Не оценивалось',
  reconstruction_fraction: 'Покрытие реконструкции',
  mean_ms: 'Среднее отклонение', offset_ms: 'Отклонение тапа',
  ur_ms: 'UR', mean_distance_radii: 'Среднее расстояние до центра',
  distance_radii: 'Расстояние до центра', candidate_count: 'Число кандидатов',
  early_count: 'Тапы раньше', late_count: 'Тапы позже', same_time_count: 'Тапы в метку',
  press_count: 'Нажатия', object_count: 'Объектов',
  ...patternLabels,
};
function metricValue(name: string, value: number | null) {
  if (name === 'recorded_mismatch') return value ? 'Да' : 'Нет';
  if (name === 'accuracy_fraction' || name === 'reconstruction_fraction') return measurement(value === null ? value : value * 100, '%');
  if (name.endsWith('_radii')) return measurement(value, 'R');
  if (name.endsWith('_ms')) return measurement(value, 'мс');
  return measurement(value);
}
function cancel(id: number) {
  void invoke('coach_chat_cancel', { id }).catch(() => undefined);
}
function Range({ startMs, endMs }: { startMs: number; endMs: number }) {
  return <>{mapTime(startMs)}{endMs > startMs ? `–${mapTime(endMs)}` : ''}</>;
}
function EvidenceDetails({ evidence, durationMs, onSeek, onSelect, onLoop, reviewActions }: EvidenceActions & { evidence: Evidence }) {
  const navigable = validRange(evidence.start_ms, evidence.end_ms, durationMs);
  const objectIndex = evidence.object_index;
  const bit = evidence.id.endsWith('-left') ? ' · левое действие' : evidence.id.endsWith('-right') ? ' · правое действие' : evidence.id.endsWith('-k1') ? ' · K1' : evidence.id.endsWith('-k2') ? ' · K2' : '';
  return <section className="coach-evidence">
    <strong>{metrics[evidence.metric]} · {provenance[evidence.kind]}{bit}</strong>
    {navigable && <div className="coach-actions">
      <button className="time-link" type="button" onClick={() => onSeek(evidence.start_ms)}>
        <Range startMs={evidence.start_ms} endMs={evidence.end_ms} />
      </button>
      {objectIndex !== null && Number.isSafeInteger(objectIndex) && objectIndex >= 0 &&
        <button className="time-link" type="button" onClick={() => onSelect(objectIndex)}>
          Объект #{objectIndex + 1}
        </button>}
      {evidence.end_ms > evidence.start_ms &&
        <button className="secondary" type="button" disabled={!practiceLoop(evidence.start_ms, evidence.end_ms, reviewActions?.audioSeconds ?? null)} onClick={() => onLoop(evidence.start_ms, evidence.end_ms)}>Повтор участка</button>}
    </div>}
    <dl className="facts">
      {evidence.pattern && <><dt>Паттерн карты</dt><dd>{patternLabels[evidence.pattern as PatternType] ?? evidence.pattern}</dd></>}
      {evidence.association && <><dt>Сопоставление</dt><dd>{circleLabels[evidence.association]}</dd></>}
      {evidence.reason && <><dt>Причина ограничения</dt><dd>{reasonLabels[evidence.reason] ?? 'Причину нельзя уточнить'}</dd></>}
      {evidence.source_frame_index != null && <><dt>Исходный кадр тапа</dt><dd>{evidence.source_frame_index}</dd></>}
      {Object.entries(evidence.metrics).map(([name, value]) => <div className="fact-row" key={name}>
        <dt>{metricLabels[name] ?? name}</dt><dd>{metricValue(name, value)}</dd>
      </div>)}
    </dl>
  </section>;
}

function AnswerMarkdown({ children }: { children: string }) {
  return <div className="coach-markdown">
    {coachMarkdown(children).map((block, index) => {
      const content = block.inline.map((part, i) => part.bold ? <strong key={i}>{part.text}</strong> : part.text);
      return block.heading ? <h4 key={index}>{content}</h4> : <p key={index}>{content}</p>;
    })}
  </div>;
}

function Exchange({ turn, actions, expanded }: { turn: Turn; actions: EvidenceActions; expanded: boolean }) {
  if (turn.navigation_valid === false) return <article className="coach-turn">
    <p className="coach-question">{typeof turn.question === 'string' ? turn.question : 'Сохранённый вопрос'}</p>
    <details className="coach-exchange" open={expanded || undefined}>
      <summary>Архивный ответ</summary>
      <div className="coach-report">
        <p className="hint">Данные ответа не проверены. Для перехода к событиям задайте вопрос заново.</p>
        {typeof turn.markdown === 'string' && <AnswerMarkdown>{turn.markdown}</AnswerMarkdown>}
      </div>
    </details>
  </article>;
  const { report, provider, local } = turn;
  const answer = turn.visual_answer_v1;
  const choices = answer ?? (local && turn.navigation_valid === undefined ? report.context.catalog : undefined);
  const split = local && choices?.visuals.includes('timing') ? turn.markdown.indexOf('\n\n') : -1;
  const evidence = new Map(report.context.entries.map((item) => [item.id, item]));
  const coverage = evidence.get('coverage');
  const gameplay = evidence.get('gameplay');
  const scope = report.context.scope;
  const object = scope.kind === 'object' ? ` · #${scope.object_index + 1}` : '';
  return <article className="coach-turn">
    <p className="coach-question">{turn.question}</p>
    <details className="coach-exchange" open={expanded || undefined}>
    <summary><strong>{scopeLabels[scope.kind]}{object}</strong><span><Range startMs={report.context.start_ms} endMs={report.context.end_ms} /></span></summary>
    <div className="coach-report">
      <p className="coach-origin">{provider} · Данные разбора: {report.context.entries.length}</p>
      {!local && <p className="hint">Непроверенная интерпретация модели. Сверяйте утверждения с измерениями и ограничениями ниже.</p>}
      <AnswerMarkdown>{split>0 ? turn.markdown.slice(0,split) : turn.markdown}</AnswerMarkdown>
      {choices && actions.reviewActions && <EvidenceView review={{ context:report.context, visuals:choices.visuals, retests:choices.retests }} actions={{ ...actions.reviewActions, inspect:actions.onInspect }}/>}
      {split>0 && <AnswerMarkdown>{turn.markdown.slice(split+2)}</AnswerMarkdown>}
      {!!report.evidence_refs?.length && <details><summary>Ссылки в ответе · {report.evidence_refs.length}</summary>
        {report.evidence_refs.map((reference) => {
          const item = evidence.get(reference.id);
          return item ? <EvidenceDetails key={reference.id} evidence={item} {...actions} /> : null;
        })}
      </details>}
      {report.context.omitted_entries > 0 && <details><summary>За пределами контекста · {report.context.omitted_entries}</summary>
        {Object.entries(report.context.omitted_by_metric ?? {}).map(([metric, count]) => <p key={metric}>{metrics[metric as Evidence['metric']] ?? metric} · {count}</p>)}
      </details>}
      {!!turn.comparable_replays?.length && <details>
        <summary>Предыдущие сопоставимые попытки · {turn.comparable_replays.length}</summary>
        <ol className="coach-comparable">
          {turn.comparable_replays.map((row, i) => <li key={i}>
            {measurement(row.mean_offset_ms, 'мс')} · выборка {row.timing_count} · сопоставлено кругов {row.reconstructed_count}/{row.circle_count}
          </li>)}
        </ol>
      </details>}
      {!!gameplay?.metrics.recorded_mismatch && <p className="hint">Реконструкция расходится с записью. См. ограничения ниже.</p>}
      {gameplay && <details><summary>Игровые события · {metrics[gameplay.metric]}</summary>
        <EvidenceDetails evidence={gameplay} {...actions} />
      </details>}
      {!gameplay && coverage && <p>Покрытие: {metricValue('reconstruction_fraction', coverage.metrics.reconstruction_fraction ?? null)} · кругов: {measurement(coverage.metrics.circle_count)}. Это не игровая точность.</p>}
      {!!report.context.limitations.length && <details><summary>Ограничения реконструкции · {report.context.limitations.length}</summary>
        <ul>{report.context.limitations.map((limitation, index) => <li key={index}>{limitationLabels[limitation] ?? 'Описание ограничения недоступно.'}</li>)}</ul>
      </details>}
      {!gameplay && report.context.selected_object_kind && report.context.selected_object_kind !== 'circle' && <p>Реконструкция для выбранного типа объекта недоступна.</p>}
      {!gameplay && report.cards.length === 0 && <p>Недостаточно данных для поддерживаемых выводов. Отсутствие сопоставления не означает промах.</p>}
      {!!report.cards.length && <details open={!choices || undefined}><summary>Дополнительные наблюдения · {report.cards.length}</summary>{report.cards.map((card, index) => {
        const linked = card.evidence_ids.flatMap((id) => {
          const item = evidence.get(id);
          return item ? [item] : [];
        });
        return <article className="coach-card" key={index}>
          <div className="coach-actions"><p className="eyebrow">{categories[card.kind]} · уверенность: {confidence[card.confidence]}</p>
            {linked[0] && validRange(linked[0].start_ms, linked[0].end_ms, actions.durationMs) &&
              <button className="time-link" type="button" onClick={() => actions.onSeek(linked[0].start_ms)}><Range startMs={linked[0].start_ms} endMs={linked[0].end_ms} /></button>}
          </div>
          <h4>{card.title}</h4>
          <p>{card.text}</p>
          <details><summary>Связанные свидетельства</summary>
            {linked.map((item) => <EvidenceDetails key={item.id} evidence={item} {...actions} />)}
          </details>
        </article>;
      })}</details>}
      <details><summary>Все данные области · {report.context.entries.length}</summary>
        {report.context.entries.map((item) => <EvidenceDetails key={item.id} evidence={item} {...actions} />)}
      </details>
    </div>
    </details>
  </article>;
}

const Session = memo(function CoachSession(props: Props) {
  const { durationMs, loopStart, loopEnd, selectedIndex, patterns, replayKey, onReport, providerSettings, currentMs, getCurrentMs } = props;
  const [scopeKind, setScopeKind] = useState<Scope['kind']>('map');
  const [start, setStart] = useState('');
  const [end, setEnd] = useState('');
  const [patternId, setPatternId] = useState('');
  const [wide, setWide] = useState(false);
  const settings = providerSettings ?? localCoachSettings;
  const apiKey = props.apiKey ?? '';
  const [credential, setCredential] = useState<Credential>();
  const useStored = !!credential?.stored && !apiKey;
  const [consent, setConsent] = useState(false);
  const [contextLimit, setContextLimit] = useState(12_000);
  const [includeComparable, setIncludeComparable] = useState(false);
  const [question, setQuestion] = useState('');
  const [pending, setPending] = useState<'prepare' | 'send' | 'load' | null>(null);
  useEffect(() => {
    props.onSending?.(pending === 'send');
    return () => props.onSending?.(false);
  }, [pending, props.onSending]);
  const [stage, setStage] = useState<Stage>();
  const [streamText, setStreamText] = useState('');
  const [preview, setPreview] = useState<Preview | null>(null);
  const [threads, setThreads] = useState<Thread[]>([]);
  const [thread, setThread] = useState<number>();
  const [turns, setTurns] = useState<Turn[]>([]);
  const [deleteConfirm, setDeleteConfirm] = useState(false);
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');
  const generation = useRef(0);
  const nativeRequest = useRef<number | null>(null);
  const lastRequest = useRef<Request | null>(null);
  const mounted = useRef(false);
  const historyEnd = useRef<HTMLDivElement>(null);
  const supportedPatterns = useMemo(() => patternOptions(patterns ?? [], patternId), [patterns, patternId]);
  const local = settings.kind === 'local' || settings.kind === 'mock';
  const config = useMemo(() => coachProvider(settings), [settings]);
  const { kind, model, baseUrl } = settings;
  const providerReady = local || (!!model.trim() && (kind === 'open_ai' || !!baseUrl.trim()));
  const canSend = providerReady && (kind !== 'open_ai' || !!apiKey.trim() || useStored);
  const questionSize = new TextEncoder().encode(question.trim()).length;

  useEffect(() => {
    mounted.current = true;
    if (replayKey) void invoke<Thread[]>('coach_chat_list').then((rows) => { if (mounted.current) setThreads(rows); })
      .catch(() => { if (mounted.current) setError('Не удалось загрузить сохранённые диалоги.'); });
    return () => {
      mounted.current = false;
      generation.current++;
      if (nativeRequest.current !== null) cancel(nativeRequest.current);
      nativeRequest.current = null;
    };
  }, [replayKey]);

  useEffect(() => {
    let alive = true;
    setCredential(undefined);
    setPreview(null);
    setConsent(false);
    if (!local && providerReady) {
      void invoke<Credential>('coach_chat_key_status', { config }).then((result) => { if (alive) setCredential(result); })
        .catch(() => { if (alive) setCredential(undefined); });
    }
    return () => { alive = false; };
  }, [config, local, providerReady]);

  const refreshThreads = async (version: number) => {
    if (!replayKey) return;
    try {
      const result = await invoke<Thread[]>('coach_chat_list');
      if (version === generation.current) setThreads(result);
    } catch { if (version === generation.current) setError('Не удалось обновить список диалогов.'); }
  };

  const discard = () => {
    generation.current++;
    if (nativeRequest.current !== null) cancel(nativeRequest.current);
    nativeRequest.current = null;
    setPreview(null); setConsent(false); setPending(null); setStage(undefined); setStreamText(''); setError(''); setStatus('');
  };

  function resetThread() {
    props.clearFocus?.();
    discard(); setThread(undefined); setTurns([]); setQuestion(''); setDeleteConfirm(false); lastRequest.current = null;
  }
  useEffect(() => {
    if (!props.draftFocus || pending === 'send') return;
    discard();
    setScopeKind(props.draftFocus.index == null ? 'moment' : 'object');
    requestAnimationFrame(() => document.getElementById('coach-question')?.focus());
  }, [props.draftFocus]);
  useEffect(() => {
    if (invalidatesPreview(scopeKind, !!props.draftFocus, pending, !!preview)) discard();
  }, [selectedIndex]);

  const switchThread = async (id: number) => {
    props.clearFocus?.();
    discard(); lastRequest.current = null; setDeleteConfirm(false);
    const version = generation.current;
    setPending('load');
    try {
      const items = await invoke<Turn[]>('coach_chat_turns', { id });
      if (version !== generation.current) return;
      setThread(id); setTurns(items); setQuestion('');
    } catch (reason) {
      if (version === generation.current) setError(typeof reason === 'string' ? reason : 'Не удалось открыть диалог.');
    } finally { if (version === generation.current) setPending(null); }
  };

  const removeThread = async () => {
    if (!thread) return;
    discard();
    const version = generation.current;
    setPending('load');
    try {
      await invoke('coach_chat_delete', { id: thread });
      if (version !== generation.current) return;
      resetThread();
      await refreshThreads(generation.current);
    } catch (reason) {
      if (version === generation.current) setError(typeof reason === 'string' ? reason : 'Не удалось удалить диалог.');
    } finally { if (version === generation.current) setPending(null); }
  };

  const send = async (item: Preview, version: number, confirmed: boolean) => {
    const progress = new Channel<Stage>();
    progress.onmessage = (step) => { if (version === generation.current) { if (step.kind === 'text') setStreamText(text => text + step.text); else setStage(step); } };
    setConsent(false); setStatus(''); setError(''); setPending('send'); setStage({ kind: 'waiting' }); setStreamText('');
    try {
      const result = await invoke<{ thread: number | null; turn: Turn }>('coach_chat_run', {
        id: item.id, apiKey: item.local ? '' : apiKey, useStored: !item.local && useStored,
        consent: !item.local && confirmed, progress,
      });
      if (version !== generation.current) return;
      setThread(result.thread ?? undefined);
      setTurns((existing) => {
        const replace = existing.some(t => t.id === result.turn.id);
        return replace ? existing.map(t => t.id === result.turn.id ? result.turn : t) : [...existing, result.turn].slice(-30);
      });
      setQuestion('');
      props.clearFocus?.();
      lastRequest.current = null;
      if (result.turn.report.cards[0]) onReport?.(result.turn.report.cards[0].title);
      void refreshThreads(version);
      requestAnimationFrame(() => {
        const articles = historyEnd.current?.parentElement?.querySelectorAll('.coach-turn');
        if (articles && version === generation.current) {
          const latest=articles[articles.length-1];
          (latest?.querySelector('.note-scroll') ?? latest)?.scrollIntoView({block:latest?.querySelector('.note-scroll')?'center':'start'});
        }
      });
    } catch (reason) {
      if (version === generation.current) setError(typeof reason === 'string' ? reason : 'Провайдер или проверка ответа недоступны.');
    } finally {
      if (version === generation.current) {
        setPending(null); setPreview(null); setStage(undefined); setStreamText(''); nativeRequest.current = null;
      }
    }
  };

  const makeScope = (): Scope | null => {
    switch (scopeKind) {
      case 'map': return { kind: 'map' };
      case 'segment': return segmentScope(start, end, durationMs);
      case 'moment':
      case 'object': return focusScope(scopeKind, props.draftFocus, selectedIndex, getCurrentMs?.() ?? currentMs, durationMs);
      case 'pattern': {
        const pattern = supportedPatterns.find((item) => `${item.start_index}:${item.end_index}` === patternId);
        return pattern ? { kind: wide ? 'pattern_map' : 'pattern', first_index: pattern.start_index, last_index: pattern.end_index } : null;
      }
      case 'pattern_map': return null;
    }
  };
  const prepare = async (request: Request | null) => {
    discard();
    if (!request) { setError('Сначала выберите область для анализа.'); return; }
    if (!validQuestion(request.question)) { setError('Напишите непустой вопрос в пределах указанного объёма.'); return; }
    if (!providerReady) { setError('Укажите модель и, при необходимости, базовый URL провайдера.'); return; }
    lastRequest.current = request;
    const version = generation.current;
    setPending('prepare');
    try {
      const prepared = await invoke<Preview>('coach_chat_prepare', {
        request: { ...request, thread, config, contextLimit, includeComparable: includeComparable && request.scope.kind === 'map' },
      });
      if (version !== generation.current) { cancel(prepared.id); return; }
      nativeRequest.current = prepared.id;
      if (prepared.local) await send(prepared, version, false);
      else setPreview(prepared);
    } catch (reason) {
      if (version === generation.current) setError(typeof reason === 'string' ? reason : 'Не удалось подготовить локальный контекст.');
    } finally {
      if (version === generation.current) setPending(null);
    }
  };
  const editDraft = (fn: () => void) => { discard(); fn(); };
  const latest = turns.at(-1);
  const pendingText = pending === 'load' ? 'Загрузка диалога…'
    : pending === 'prepare' ? 'Подготовка контекста…'
    : stage?.kind === 'receiving' ? 'Получение ответа…' : 'Подготовка ответа…';

  return <section className="coach-workspace" aria-label="Диалог AI Coach">
    <div className="coach-toolbar">
      <span className="coach-origin">{local ? kind === 'mock' ? 'Mock · без сети' : 'Без сети' : 'Интерпретация модели'}</span>
      <button className="secondary" type="button" onClick={resetThread}>Новый диалог</button>
    </div>
    {replayKey ? <div className="coach-toolbar">
      <label className="coach-thread">Диалог <select value={thread ?? ''} disabled={pending !== null} onChange={(event) => {
        const id = Number(event.currentTarget.value); if (id > 0) void switchThread(id); else resetThread();
      }}>
        <option value="">Черновик</option>
        {threads.map((item) => <option value={item.id} key={item.id}>{item.title} · {item.player}</option>)}
      </select></label>
      {thread !== undefined && <button className="secondary" type="button" onClick={() => setDeleteConfirm(true)} disabled={pending !== null}>Удалить</button>}
      {deleteConfirm && <div className="coach-actions">
        <span>Удалить этот диалог?</span>
        <button type="button" disabled={pending !== null} onClick={() => void removeThread()}>Подтвердить</button>
        <button className="secondary" type="button" onClick={() => setDeleteConfirm(false)}>Отмена</button>
      </div>}
    </div> : <p className="hint">Реплей не сохранён в библиотеке: диалог временный.</p>}
    {!turns.length && <p className="coach-empty">Задайте вопрос о тайминге, вводе или выбранном участке. Тренер не подменяет игровые оценки: несопоставленные объекты остаются неизвестными.</p>}
    {!!turns.length && <div className="coach-history" aria-label="История диалога">
      {turns.map((turn, index) => <Exchange key={turn.id} turn={turn} actions={{...props, reviewActions:props.reviewActions && {...props.reviewActions,search:pending ? undefined : (first,last) => {
        editDraft(() => {props.clearFocus?.();setScopeKind('pattern');setPatternId(`${first}:${last}`);setWide(true);setQuestion(turn.question)});
        document.getElementById('coach-question')?.focus();
      }}}} expanded={index === turns.length - 1} />)}
      {latest && latest.navigation_valid !== false && thread !== undefined && <div><button className="secondary" type="button" disabled={pending !== null} onClick={() => void prepare({
        question: latest.question, scope: latest.report.context.scope, replace: latest.id,
      })}>Перегенерировать последний ответ</button></div>}
      <div ref={historyEnd} />
    </div>}
    {pending === 'send' && streamText && <article className="coach-card" aria-live="polite">
      <p className="hint">{kind === 'mock' ? 'Mock · поток ответа' : 'Непроверенная интерпретация модели · ответ формируется'}</p>
      <AnswerMarkdown>{streamText}</AnswerMarkdown>
    </article>}
    <fieldset disabled={pending !== null} className="coach-fields">
      <legend>Область анализа</legend>
      <label>Контекст <select value={scopeKind} onChange={(event) => editDraft(() => {props.clearFocus?.();setWide(false);setScopeKind(event.currentTarget.value as Scope['kind'])})}>
        <option value="map">Вся карта</option>
        <option value="moment" disabled={!getCurrentMs && currentMs === undefined}>Текущий момент (±5 с)</option>
        <option value="object" disabled={selectedIndex == null && props.draftFocus?.index == null}>Выбранный объект</option>
        <option value="segment">Участок времени</option>
        <option value="pattern" disabled={!supportedPatterns.length}>Паттерн карты</option>
      </select></label>
      {scopeKind === 'segment' && <>
        <div className="coach-time-fields">
          <label>Начало, с <input type="number" step="any" min={0} max={durationMs / 1000} value={start} onChange={(event) => editDraft(() => setStart(event.currentTarget.value))} /></label>
          <label>Конец, с <input type="number" step="any" min={0} max={durationMs / 1000} value={end} onChange={(event) => editDraft(() => setEnd(event.currentTarget.value))} /></label>
        </div>
        <button type="button" className="secondary" disabled={loopEnd <= loopStart} onClick={() => editDraft(() => { setStart(String(loopStart)); setEnd(String(loopEnd)); })}>Взять границы повтора</button>
      </>}
      {props.draftFocus ? <p>Закреплено для вопроса · {props.draftFocus.index == null ? mapTime(props.draftFocus.ms) : `#${props.draftFocus.index + 1}`} <button type="button" className="time-link" onClick={() => editDraft(() => props.clearFocus?.())}>Открепить</button></p>
        : scopeKind === 'object' && <p>{selectedIndex == null ? 'Щёлкните объект в инспекторе.' : `Выбран объект #${selectedIndex + 1}`}</p>}
      {scopeKind === 'pattern' && <label>Паттерн <select value={patternId} onChange={(event) => editDraft(() => setPatternId(event.currentTarget.value))}>
        <option value="">Выбрать</option>
        {supportedPatterns.map((pattern) => {
          const id = `${pattern.start_index}:${pattern.end_index}`;
          return <option key={id} value={id}>{patternLabels[pattern.pattern_type]} · {mapTime(pattern.start_time_ms)}</option>;
        })}
      </select></label>}
      {scopeKind === 'pattern' && <label className="coach-check"><input type="checkbox" checked={wide} onChange={e=>editDraft(()=>setWide(e.currentTarget.checked))}/> Искать аналог по всей карте, сохранив выбранный паттерн</label>}
      {scopeKind === 'map' && replayKey && <label className="coach-check"><input type="checkbox" checked={includeComparable}
        onChange={(event) => editDraft(() => setIncludeComparable(event.currentTarget.checked))} /> Включить сопоставимые попытки локального профиля</label>}
    </fieldset>
    {!canSend && <p role="status">Укажите модель и ключ в Settings → AI Provider.</p>}
    <form className="coach-compose" onSubmit={(event) => {
      event.preventDefault();
      const scope = makeScope();
      void prepare(scope ? { scope, question: question.trim() || 'Что видно в выбранной области?' } : null);
    }}>
      <label htmlFor="coach-question">Вопрос к тренеру</label>
      <textarea id="coach-question" rows={3} value={question} maxLength={maxQuestionBytes} disabled={pending !== null}
        placeholder="Например, я нажимаю слишком рано или поздно?"
        onChange={(event) => editDraft(() => setQuestion(event.currentTarget.value))} />
      <div className="coach-toolbar">
        <span className="coach-origin">{questionSize} / {maxQuestionBytes} байт</span>
        <button type="submit" disabled={pending !== null || questionSize > maxQuestionBytes}>{local ? question.trim() ? 'Спросить' : 'Локальный разбор' : 'Подготовить контекст'}</button>
      </div>
    </form>
    <details className="coach-provider" open={preview ? true : undefined}>
      <summary>Объём контекста</summary>
      <fieldset disabled={pending !== null} className="coach-fields">
        <label>Лимит свидетельств <select value={contextLimit} onChange={(event) => editDraft(() => setContextLimit(Number(event.currentTarget.value)))}>
          <option value={4_000}>4 КБ</option><option value={8_000}>8 КБ</option><option value={12_000}>12 КБ</option><option value={16_000}>16 КБ</option>
        </select></label>
      </fieldset>
    </details>
    {preview && !preview.local && <section className="coach-card coach-preview">
      <h3>Данные для отправки</h3>
      <p>Получатель: {preview.destination}. Отправятся вопрос, ограниченная история и показанные локальные измерения. Данные аккаунта и исходные кадры не отправляются.</p>
      <details><summary>Точный контекст (JSON)</summary><pre className="coach-json">{JSON.stringify(preview.payload, null, 2)}</pre></details>
      <label className="coach-check"><input type="checkbox" checked={consent} disabled={pending !== null}
        onChange={(event) => setConsent(event.currentTarget.checked)} /> Разрешаю отправить показанные данные выбранному провайдеру.</label>
      <button type="button" disabled={!consent || !canSend || pending !== null} onClick={() => void send(preview, generation.current, true)}>Отправить</button>
    </section>}
    {error && <p className="error" role="alert">{error}</p>}
    {status && <p className="hint" role="status">{status}</p>}
    {pending && <p className="hint" role="status">{pendingText}</p>}
    <div className="coach-actions">
      {(pending && pending !== 'load' || preview) && <button type="button" className="secondary"
        onClick={() => { discard(); setStatus('Запрос отменён. Уже переданные данные нельзя отозвать.'); }}>Отмена</button>}
      {!pending && !preview && lastRequest.current && (error || status) && <button type="button" className="secondary"
        onClick={() => void prepare(lastRequest.current)}>Повторить запрос</button>}
    </div>
  </section>;
});

export default memo(function Coach(props: Props) {
  return <Session key={props.replayKey ?? 'active-replay'} {...props} />;
});
