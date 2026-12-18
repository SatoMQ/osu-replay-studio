export type CoachScope =
  | { kind: 'map' }
  | { kind: 'segment'; start_ms: number; end_ms: number }
  | { kind: 'moment'; time_ms: number }
  | { kind: 'object'; object_index: number }
  | { kind: 'pattern_map'; first_index: number; last_index: number }
  | { kind: 'pattern'; first_index: number; last_index: number };

export type CoachProviderSettings = { kind: 'local' | 'mock' | 'open_ai' | 'compatible'; model: string; baseUrl: string };
export const localCoachSettings: CoachProviderSettings = { kind: 'local', model: '', baseUrl: '' };

export type DraftFocus = { index: number | null; ms: number };

export function invalidatesPreview(kind: CoachScope['kind'], pinned: boolean,
  pending: 'prepare' | 'send' | 'load' | null, preview: boolean) {
  return !pinned && (kind === 'moment' || kind === 'object') &&
    (pending === 'prepare' || (pending === null && preview));
}

export function focusScope(kind: 'object' | 'moment', pinned: DraftFocus | undefined,
  selected: number | null | undefined, currentMs: number | undefined, durationMs: number): CoachScope | null {
  if (kind === 'object') {
    const index = pinned ? pinned.index : selected;
    return index == null ? null : { kind, object_index: index };
  }
  const ms = pinned?.ms ?? currentMs;
  return ms !== undefined && validRange(ms, ms, durationMs) ? { kind, time_ms: ms } : null;
}

export function segmentScope(start: string, end: string, durationMs: number): CoachScope | null {
  const startMs = Number(start) * 1000;
  const endMs = Number(end) * 1000;
  if (!start.trim() || !end.trim() || !validRange(startMs, endMs, durationMs) || endMs === startMs) return null;
  return { kind: 'segment', start_ms: startMs, end_ms: endMs };
}

export function validRange(start: number, end: number, durationMs: number) {
  return Number.isFinite(start) && Number.isFinite(end) && Number.isFinite(durationMs)
    && start >= 0 && end >= start && end <= durationMs;
}

export function coachProvider(settings: CoachProviderSettings) {
  if (settings.kind === 'local' || settings.kind === 'mock') return { kind: settings.kind } as const;
  const model = settings.model.trim();
  if (settings.kind === 'open_ai') return { kind: 'open_ai', model } as const;
  return { kind: 'compatible', base_url: settings.baseUrl.trim(), model } as const;
}

export function coachProviderLabel(settings: CoachProviderSettings) {
  if (settings.kind === 'local') return 'Локальные измерения · без сети';
  if (settings.kind === 'mock') return 'Mock · без сети';
  return settings.kind === 'open_ai' ? 'api.openai.com' : settings.baseUrl.trim() || 'адрес не указан';
}


export const maxQuestionBytes = 2_000;

export function validQuestion(text: string): boolean {
  const clean = text.trim();
  // Match the native boundary: reject control characters except the whitespace
  // needed for a multiline question before preparing or sending a request.
  return clean.length > 0 && new TextEncoder().encode(clean).length <= maxQuestionBytes
    && !/[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F]/u.test(clean);
}

// Only the native text template subset is interpreted. There is intentionally
// no HTML, inline link/image, raw provider markup, or executable content.
export function coachMarkdown(markdown: string) {
  return markdown.split(/\n{2,}/).filter(Boolean).map(block => ({
    heading: block.startsWith('## '),
    inline: (block.startsWith('## ') ? block.slice(3) : block).split(/(\*\*[^*]+\*\*)/).filter(Boolean).map(part => ({
      bold: part.startsWith('**') && part.endsWith('**') && part.length > 4,
      text: part.startsWith('**') && part.endsWith('**') && part.length > 4 ? part.slice(2, -2) : part,
    })),
  }));
}
