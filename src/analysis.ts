import type { Point } from './playback';

export type Frame = Point & { time_ms: number; keys: number };
export type HitObject = Point & { time_ms: number; kind: string; end_time_ms: number | null; combo_number: number; path: Point[]; spans: number };
export type InputEvent = { frame_index: number; time_ms: number; key: 'K1' | 'K2' | 'M1' | 'M2'; edge: 'press' | 'release' };
export type TimingStats = { count: number; mean_ms: number | null; ur_ms: number | null };
export type HistogramBin = { start_ms: number; end_ms: number; count: number };
export type FingerStats = { key: 'K1' | 'K2'; press_count: number; hold_count: number; mean_hold_ms: number | null; timing: TimingStats };
export type LocalStats = TimingStats & { start_ms: number; end_ms: number; circle_count: number; accuracy: number | null };
export type Tap = Point & {
  frame_index: number; time_ms: number; offset_map_ms: number; offset_ms: number;
  dx_radii: number; dy_radii: number; distance_radii: number; action: 'left' | 'right' | 'both';
};
export type CircleStatus = 'reconstructed' | 'ambiguous' | 'unmatched' | 'unassessed';
export type Crossing = { from_frame: number; to_frame: number; from_ms: number; to_ms: number };
export type Circle = {
  object_index: number; time_ms: number; status: CircleStatus; reason: string | null;
  center: Point | null; radius: number | null; window_map_ms: number | null;
  in_window_count: number | null; outside_radius_count: number | null; candidate_count: number | null;
  candidates: Tap[]; candidates_truncated: boolean; tap: Tap | null; judgement: null;
  entry: Crossing | null; exit: Crossing | null;
};
export type PatternType = 'double' | 'triple' | 'burst' | 'stream' | 'jump' | 'slider' | 'mixed' | 'unknown';
export type Pattern = {
  pattern_type: PatternType; start_index: number; end_index: number;
  start_time_ms: number; end_time_ms: number; object_count: number;
};
export type AnalysisReport = {
  gameplay: import('./Gameplay').Report | null;
  gameplay_error: string | null;
  contract_version: number; status: 'partial' | 'observations_only';
  provenance: {
    client: 'lazer' | 'stable'; client_version: number; map_format: number; clock_rate: number;
    reconstruction: string | null; interpolated: false;
    pattern_model: string | null; pattern_thresholds: Record<string, number> | null;
  };
  limitations: string[];
  coverage: {
    frame_count: number; first_frame_ms: number | null; last_frame_ms: number | null; circle_count: number;
    reconstructed: number; ambiguous: number; unmatched: number; unassessed: number;
  };
  timing: TimingStats & { histogram: HistogramBin[] };
  accuracy: number | null;
  fingers: FingerStats[];
  local: LocalStats[];
  circles: Circle[];
  patterns: Pattern[];
};

export type ReplayMap = {
  projection_fingerprint: string;
  contract_version: number; player: string; map_title: string; beatmap_hash: string; mods: number;
  clock_rate: number; circle_size: number; approach_rate: number; audio_filename: string;
  frames: Frame[]; objects: HitObject[]; input_events: InputEvent[]; duration_ms: number; analytics: AnalysisReport;
};

export const NO_DATA = 'Нет данных';
const numeric = new Intl.NumberFormat('ru-RU', { maximumFractionDigits: 2 });
const signedNumeric = new Intl.NumberFormat('ru-RU', { maximumFractionDigits: 2, signDisplay: 'exceptZero' });

export function measurement(value: number | null | undefined, unit = '', signed = false): string {
  return value == null ? NO_DATA : `${(signed ? signedNumeric : numeric).format(value)}${unit && ` ${unit}`}`;
}

export function mapTime(ms: number | null | undefined): string {
  if (ms == null) return NO_DATA;
  const abs = Math.round(Math.abs(ms));
  const seconds = Math.floor(abs / 1000);
  return `${ms < 0 ? '−' : ''}${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}.${String(abs % 1000).padStart(3, '0')}`;
}

export function mapSecondsForSeek(mapMs: number, durationSeconds: number): number | null {
  return Number.isFinite(mapMs) ? Math.min(durationSeconds, Math.max(0, mapMs / 1000)) : null;
}

// A bounded slice of sorted observations, retaining every duplicate on either boundary.
export function timeSlice<T extends { time_ms: number }>(items: readonly T[], startMs: number, endMs: number) {
  function boundary(ms: number, upper: boolean) {
    let low = 0, high = items.length;
    while (low < high) {
      const middle = Math.floor((low + high) / 2);
      const time = items[middle].time_ms;
      if (time < ms || (upper && time === ms)) low = middle + 1;
      else high = middle;
    }
    return low;
  }
  const first = boundary(startMs, false);
  return { first, items: items.slice(first, boundary(endMs, true)) };
}

export function heatPoints(circles: readonly Circle[]) {
  return circles.flatMap(({ object_index, tap }) => tap === null ? [] : [{
    objectIndex: object_index, x: tap.dx_radii, y: tap.dy_radii, timeMs: tap.time_ms,
  }]);
}

export const circleLabels: Record<CircleStatus, string> = {
  reconstructed: 'Тап реконструирован', ambiguous: 'Неоднозначно',
  unmatched: 'Нет кандидата', unassessed: 'Не оценивалось',
};

export const reasonLabels: Record<string, string> = {
  unsupported_object: 'Тип объекта не поддерживается моделью',
  incomplete_input: 'Недостаточное покрытие исходными кадрами',
  no_action_in_window: 'В пределах окна нет записанного действия',
  outside_radius: 'Действия в окне, но за пределами радиуса',
  multiple_actions: 'Несколько возможных действий',
  same_timestamp: 'Порядок событий нельзя восстановить по меткам кадров',
  window_boundary: 'Метка кадра близка к границе окна',
  competing_receptor: 'Действие могло относиться к другой голове',
  prior_early_attempt: 'Возможная предшествующая ранняя попытка',
  previous_head_not_started: 'Предыдущая голова могла блокировать действие',
  possible_earlier_force_miss: 'Возможное более раннее завершение предыдущей головы',
  modded_lazer_observations_only: 'Для модов сопоставление нажатий с кругами недоступно',
  stable_rules_unvalidated: 'Правила stable для этого анализа не подтверждены',
  old_map_format: 'Версия формата карты не поддерживается моделью',
  invalid_settings: 'Настройки за пределами поддерживаемой модели',
  invalid_objects: 'Объекты не пригодны для реконструкции',
  invalid_frames: 'Кадры не пригодны для реконструкции',
  work_limit: 'Достигнут лимит вычислений',
};

export const patternLabels: Record<PatternType, string> = {
  double: 'Дабл', triple: 'Трипл', burst: 'Бёрст', stream: 'Стрим', jump: 'Джамп', slider: 'Слайдер', mixed: 'Смешанный', unknown: 'UNKNOWN',
};
