/** Public profile data is display-only. Do not import this module into Coach. */
export type PublicProfileRef =
  | { kind: 'username'; value: string }
  | { kind: 'userId'; value: string };

export function parsePublicProfileRef(kind: PublicProfileRef['kind'], input: string): PublicProfileRef | null {
  const value = input.trim();
  if (kind === 'userId') {
    if (!/^[0-9]{1,19}$/.test(value)) return null;
    const id = BigInt(value);
    return id > 0n && id <= 9_223_372_036_854_775_807n ? { kind, value: id.toString() } : null;
  }
  return value.length >= 2 && value.length <= 32 && /^[\p{L}\p{N}\p{M} _\[\]-]+$/u.test(value)
    && /[\p{L}\p{N}]/u.test(value) ? { kind, value } : null;
}

type PublicStats = {
  globalRank: number | null;
  countryRank: number | null;
  pp: number | null;
  /** Fraction [0,1], as used by the API v2 statistics object. */
  accuracy: number | null;
  playCount: number | null;
  playTimeSeconds: number | null;
};

export type ProfilePlay = {
  id: string;
  map: string;
  grade: string | null;
  accuracy: number | null;
  pp: number | null;
  playedAt: string | null;
};

export type PublicProfileSnapshot = PublicStats & {
  /** A fixture never has a real osu! user ID. */
  userId: string | null;
  username: string;
  countryCode: string | null;
  rankHistory: (number | null)[];
  best: ProfilePlay[];
  recent: ProfilePlay[];
};

type FixtureResult = { kind: 'fixture'; profile: PublicProfileSnapshot };
type DisabledResult = { kind: 'network-disabled' };
export type PublicProfileResult = FixtureResult | DisabledResult;

type ProfileRequest = { kind: 'preview' } | { kind: 'public-profile'; ref: PublicProfileRef };
export interface OsuProfileAdapter {
  read(request: ProfileRequest): PublicProfileResult;
}

const fixture: PublicProfileSnapshot = {
  userId: null,
  username: 'Demo Player',
  countryCode: null,
  globalRank: 24817,
  countryRank: 914,
  pp: 5879.56,
  accuracy: 0.9748,
  playCount: 12340,
  playTimeSeconds: 432721,
  rankHistory: [39125, 38971, 39402, 37264, 37534, 36721, 36322, 38012, 35415, 34982, 33760, null,
    34124, 33519, 31567, 32001, 30378, 30122, 28420, 28651, 26418, 26209, 27810, 24817],
  best: [
    { id: 'preview-best-1', map: 'Signal Bloom [Apex]', grade: 'S', accuracy: 0.9912, pp: 264.16, playedAt: '2026-03-17T14:00:00Z' },
    { id: 'preview-best-2', map: 'Low Orbit [Zenith]', grade: 'A', accuracy: 0.9783, pp: 238.81, playedAt: '2026-02-14T20:41:00Z' },
  ],
  recent: [
    { id: 'preview-recent-1', map: 'Signal Bloom [Apex]', grade: 'S', accuracy: 0.9912, pp: 264.16, playedAt: '2026-03-17T14:00:00Z' },
    { id: 'preview-recent-2', map: 'Quiet Meridian [Pulse]', grade: 'B', accuracy: 0.931, pp: null, playedAt: '2026-03-17T13:56:00Z' },
  ],
};

/** No live provider, URLs, token exchange, or credentials in this build. Public
 * lookups must fail closed instead of silently substituting fixture statistics. */
export const osuProfileAdapter: OsuProfileAdapter = {
  read(request) {
    return request.kind === 'preview' ? { kind: 'fixture', profile: structuredClone(fixture) } : { kind: 'network-disabled' };
  },
};

type Preferences = {
  publicRef: PublicProfileRef | null;
  preview: boolean;
  offline: boolean;
  /** Fixture-only cache key. It is never associated with a public selector. */
  previewSnapshotAt: number | null;
};
type ProfileStorage = Pick<Storage, 'getItem' | 'setItem'>;
const key = 'osu-display-profile-v1';
export const defaultProfilePreferences: Preferences = { publicRef: null, preview: false, offline: false, previewSnapshotAt: null };
const PREVIEW_TTL_MS = 15 * 60 * 1000;

export function loadProfilePreferences(storage: ProfileStorage): Preferences {
  try {
    const input = JSON.parse(storage.getItem(key) ?? 'null');
    if (!input || typeof input !== 'object') return { ...defaultProfilePreferences };
    const ref = input.publicRef;
    return {
      publicRef: ref && (ref.kind === 'username' || ref.kind === 'userId') && typeof ref.value === 'string'
        ? parsePublicProfileRef(ref.kind, ref.value) : null,
      preview: input.preview === true,
      offline: input.offline === true,
      previewSnapshotAt: Number.isSafeInteger(input.previewSnapshotAt) && input.previewSnapshotAt > 0 ? input.previewSnapshotAt : null,
    };
  } catch {
    return { ...defaultProfilePreferences };
  }
}

export function saveProfilePreferences(storage: ProfileStorage, prefs: Preferences) {
  const { publicRef, preview, offline, previewSnapshotAt } = prefs;
  storage.setItem(key, JSON.stringify({ publicRef, preview, offline, previewSnapshotAt }));
}

export type PreviewState =
  | { kind: 'empty' }
  | { kind: 'offline-no-cache' }
  | { kind: 'mock'; freshness: 'cached' | 'stale' | 'offline'; capturedAt: number; profile: PublicProfileSnapshot };

/** Fixture data is immutable and versioned with the month-independent cache key.
 * Persist a timestamp/presence marker, not duplicate it in WebView storage. */
export function readPreview(prefs: Preferences, now: number): PreviewState {
  if (!prefs.preview || prefs.previewSnapshotAt === null) {
    return prefs.preview && prefs.offline ? { kind: 'offline-no-cache' } : { kind: 'empty' };
  }
  const snapshot = osuProfileAdapter.read({ kind: 'preview' });
  if (snapshot.kind !== 'fixture') return { kind: 'empty' };
  return {
    kind: 'mock', profile: snapshot.profile,
    capturedAt: prefs.previewSnapshotAt,
    freshness: prefs.offline ? 'offline' : now - prefs.previewSnapshotAt >= PREVIEW_TTL_MS ? 'stale' : 'cached',
  };
}

export function refreshPreview(prefs: Preferences, now: number): Preferences {
  return prefs.preview && !prefs.offline ? { ...prefs, previewSnapshotAt: now } : prefs;
}

/** Missing ranks remain gaps; rank #1 is the top edge of the chart. */
export function rankHistoryPaths(ranks: PublicProfileSnapshot['rankHistory']) {
  const known = ranks.filter((rank): rank is number => rank !== null && Number.isFinite(rank) && rank >= 1);
  if (!known.length) return { paths: [], points: [], best: null, worst: null };
  const best = Math.min(...known), worst = Math.max(...known);
  const runs: string[][] = [];
  const points: { x: number; y: number }[] = [];
  let run: string[] | null = null;
  ranks.forEach((rank, index) => {
    if (rank === null || !Number.isFinite(rank) || rank < 1) { run = null; return; }
    if (run === null) { run = []; runs.push(run); }
    const x = ranks.length > 1 ? 5 + 310 * index / (ranks.length - 1) : 160;
    const y = best === worst ? 46 : 5 + 82 * (rank - best) / (worst - best);
    run.push(`${x.toFixed(2)},${y.toFixed(2)}`);
    points.push({ x, y });
  });
  return { paths: runs.map((points) => points.join(' ')), points, best, worst };
}
