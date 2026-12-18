import type { Frame } from './analysis';

export type Sample = { names: string[]; isLayered?: boolean; suffix?: string | null; universal?: string; useBeatmapSamples?: boolean; volume: number };
export type GameEvent = {
  loops?: { start: number; end: number; samples: Sample[] }[];
  time: number; objectIndex: number; result: string; x: number | null; y: number | null;
  combo: number; classicScore?: number; score: number; accuracy: number; samples: Sample[];
};

export const grades: Record<string, [string, number]> = {
  Great: ['300', 0x78edff], Ok: ['100', 0x89ff90], Meh: ['50', 0xffdb79], Miss: ['MISS', 0xff668a],
};

export function lowerBound(events: Pick<GameEvent, 'time'>[], ms: number) {
  let lo = 0, hi = events.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (events[mid].time < ms) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

export function actions(frames: Frame[], clock: number, duration = Infinity) {
  return [5, 10].map(mask => {
    let count = 0;
    let start: number | undefined, held = 0, holds = 0;
    for (let i = 1; i < frames.length; ++i) {
      const current = frames[i];
      if (current.time_ms < 0 || current.time_ms > duration) continue;
      if (!!(frames[i-1].keys & mask) === !!(current.keys & mask)) continue;
      if (current.keys & mask) {
        start = current.time_ms;
        count++;
      } else if (start !== undefined) {
        held += current.time_ms - start;
        holds++;
        start = undefined;
      }
    }
    return { count, mean: holds ? held / holds / clock : null };
  });
}

export function candidates(names: string[]) {
  return names.flatMap(raw => {
    const name = raw.toLowerCase().replaceAll('\\', '/').replace(/^gameplay\//, '');
    return /\.(wav|ogg|mp3)$/.test(name) ? [name] : ['wav','mp3','ogg'].map(ext => name + '.' + ext);
  });
}

// LegacyBeatmapSkin honours custom banks, LegacySkin ignores numbered banks.
export function sampleFiles(sample: Sample, map: boolean) {
  if (map && sample.useBeatmapSamples === false) return [];
  const names = sample.names.flatMap(name => [name, name.replaceAll('\\', '/').split('/').pop()!])
    .filter(name => !sample.suffix || name.endsWith(sample.suffix) === map);
  if (sample.universal) names.push(sample.universal);
  return [...new Set(candidates(names))];
}

// A present empty file overrides fallback, just like a decoded silent recording.
export function emptyAudio(bytes: ArrayBuffer) {
  if (!bytes.byteLength) return true;
  const view = new DataView(bytes);
  if (bytes.byteLength < 12 || view.getUint32(0) !== 0x52494646 || view.getUint32(8) !== 0x57415645) return false;
  for (let i = 12; i + 8 <= bytes.byteLength;) {
    const size = view.getUint32(i + 4, true);
    if (view.getUint32(i) === 0x64617461) return size === 0;
    i += 8 + size + size % 2;
  }
  return false;
}

export function resolveSample<T>(sample: Sample, map: Map<string,T | null>, skin: Map<string,T | null>,
  ignoreMap: boolean, layered: boolean) {
  for (const source of [map, skin]) {
    if (source === map && ignoreMap) continue;
    if (source === skin && sample.isLayered && !layered) return { buffer: null, label: 'LayeredHitSounds=0' };
    for (const file of sampleFiles(sample, source === map)) {
      const buffer = source.get(file);
      if (buffer !== undefined) return { buffer, label: (source === map ? 'Карта · ' : 'Скин · ') + file };
    }
  }
  // An absent custom effect or continuous sound must not introduce a new beep.
  if (!sample.names.some(n => /^(gameplay\/)?((normal|soft|drum)-)?(hit(normal|finish|whistle|clap)|slidertick)$/i.test(n))) {
    return { buffer: null, label: 'Нет семпла' };
  }
  return { buffer: undefined, label: 'Встроенный тон' };
}

export type SoundEvent = Pick<GameEvent,'time'|'objectIndex'|'samples'> & { end?: number };

export function soundEvents(events: GameEvent[]): SoundEvent[] {
  const sounds: SoundEvent[] = [];
  for (const e of events) {
    if (e.samples.length) sounds.push({time:e.time, objectIndex:e.objectIndex, samples:e.samples});
    for (const loop of e.loops ?? []) {
      if (loop.end > loop.start && loop.samples.length) {
        sounds.push({time:loop.start, end:loop.end, objectIndex:e.objectIndex, samples:loop.samples});
      }
    }
  }
  return sounds.sort((a,b) => a.time-b.time);
}
