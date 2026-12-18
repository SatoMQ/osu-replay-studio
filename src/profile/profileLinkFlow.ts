export type LinkExample = { id: string; map_title: string; played_at_ms: number };
export type LinkPreview = { profile_name: string | null; count: number; snapshot: string | null; examples: LinkExample[] };
type Review = { name: string; count: number; snapshot: string; examples: LinkExample[] };
export type LinkView =
  | { kind: 'idle' }
  | { kind: 'reading' | 'empty'; name: string }
  | ({ kind: 'review' | 'saving' } & Review)
  | { kind: 'error'; name: string; message: string }
  | { kind: 'done'; name: string; count: number };
type NativeLink = {
  preview: () => Promise<LinkPreview>;
  confirm: (snapshot: string) => Promise<{ linked: number }>;
};
const asMessage = (reason: unknown) => reason instanceof Error ? reason.message : String(reason);
const validCount = (n: number) => Number.isSafeInteger(n) && n >= 0;

// The preview is read-only. Its native token is single-use in the UI and never regenerated here.
export function createProfileLinkFlow(native: NativeLink) {
  let view: LinkView = { kind: 'idle' };
  let epoch = 0;
  const listeners = new Set<() => void>();
  function put(next: LinkView) { view = next; listeners.forEach(fn => fn()); }
  function cancel() {
    if (view.kind === 'saving') return;
    epoch++;
    put({ kind: 'idle' });
  }
  async function preview(name: string) {
    if (!name || view.kind === 'saving' || (view.kind === 'reading' && view.name === name)) return;
    const run = ++epoch;
    put({ kind: 'reading', name });
    try {
      const offer = await native.preview();
      if (run !== epoch) return;
      if (offer.profile_name !== name) throw new Error('Сохранённое имя профиля изменилось. Обнови профиль и повтори поиск.');
      if (!validCount(offer.count) || !Array.isArray(offer.examples)) throw new Error('Не удалось проверить результат поиска.');
      if (offer.count === 0 && offer.snapshot === null) { put({ kind: 'empty', name }); return; }
      if (!offer.count || typeof offer.snapshot !== 'string' || !offer.snapshot ||
          !offer.examples.length || offer.examples.length > Math.min(offer.count, 5))
        throw new Error('Не удалось проверить список реплеев. Повтори поиск.');
      put({ kind: 'review', name, count: offer.count, snapshot: offer.snapshot, examples: offer.examples });
    } catch (reason) { if (run === epoch) put({ kind: 'error', name, message: asMessage(reason) }); }
  }
  async function confirm(name: string) {
    if (view.kind !== 'review' || view.name !== name) return false;
    const recorded = view;
    put({ ...recorded, kind: 'saving' });
    try {
      const { linked } = await native.confirm(recorded.snapshot);
      if (!validCount(linked)) throw new Error('Не удалось проверить итог привязки. Открой библиотеку перед повторным поиском.');
      put({ kind: 'done', name, count: linked });
      return true;
    } catch (reason) {
      // A stale offer cannot be replayed. A new review and a new explicit click are required.
      put({ kind: 'error', name, message: asMessage(reason) });
      return false;
    }
  }
  return {
    getSnapshot: () => view,
    subscribe(fn: () => void) { listeners.add(fn); return () => { listeners.delete(fn); }; },
    preview, confirm, cancel,
  };
}
