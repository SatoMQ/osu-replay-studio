import { useEffect, useRef, type RefObject } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { emptyAudio, resolveSample, sampleFiles, soundEvents, type Sample, lowerBound, type GameEvent } from './gameEvents';
import { readSkin } from './skin';

function resources(ctx: AudioContext, samples: Sample[], hash: string, skinId: string | null, ignoreMap = false) {
  const names = ignoreMap ? [] : [...new Set(samples.flatMap(s => sampleFiles(s, true)))].slice(0, 256);
  const skinNames = [...new Set(samples.flatMap(s => sampleFiles(s, false)))];
  const map = new Map<string, AudioBuffer | null>(), skin = new Map<string, AudioBuffer | null>();
  let layered = true;
  const decode = (bytes: ArrayBuffer) => emptyAudio(bytes) ? null : ctx.decodeAudioData(bytes);
  const loadMap = async () => {
    const bytes = await invoke<ArrayBuffer>('map_samples', { hash, names });
    const view = new DataView(bytes);
    for (let i = 0; i < bytes.byteLength && ctx.state !== 'closed';) {
      const name = names[view.getUint32(i,true)], length = view.getUint32(i+4,true);
      i += 8;
      try { map.set(name, await decode(bytes.slice(i, i+length))); } catch { /* try skin */ }
      i += length;
    }
  };
  const loadSkin = async () => {
    if (!skinId) return;
    const { assets, settings } = await readSkin(skinId);
    layered = settings.layeredHitSounds !== false;
    for (const name of skinNames) {
      if (!assets[name] || ctx.state === 'closed') continue;
      try {
        const bytes = await invoke<ArrayBuffer>('read_skin_sample', { id: skinId, index: assets[name].index });
        skin.set(name, await decode(bytes));
      } catch { /* use builtin */ }
    }
  };
  const ready = Promise.allSettled([...(hash && names.length ? [loadMap()] : []), loadSkin()]);
  const resolve = (sample: Sample) => resolveSample(sample, map, skin, ignoreMap, layered);
  return { ready, resolve };
}

export async function previewSound(id: string, bank: string, ctx: AudioContext, volume: number) {
  const sample = { names: [bank + '-hitnormal', 'hitnormal'], volume: 100 };
  const lookup = resources(ctx, [sample], '', id);
  await lookup.ready;
  const {buffer, label} = lookup.resolve(sample);
  if (ctx.state === 'closed') return '';
  if (buffer === null) return label;
  const gain = ctx.createGain();
  gain.gain.value = volume;
  gain.connect(ctx.destination);
  const node = buffer ? new AudioBufferSourceNode(ctx, {buffer}) : new OscillatorNode(ctx, {frequency:540});
  if (!buffer) {
    gain.gain.value *= .35;
    gain.gain.exponentialRampToValueAtTime(.0001, ctx.currentTime + .09);
  }
  node.connect(gain);
  node.start();
  node.stop(ctx.currentTime + (buffer ? Math.min(buffer.duration, 5) : .1));
  return label;
}

export function useHitsounds(ref: RefObject<HTMLAudioElement | null>, events: GameEvent[], hash: string,
  skin: string | null, volume: number, ignoreMap: boolean, loopEnd: number) {
  const output = useRef<GainNode | null>(null);
  const level = useRef(volume);
  useEffect(() => {
    level.current = volume;
    if (output.current) output.current.gain.value = volume;
  }, [volume]);
  const end = useRef(loopEnd);
  end.current = loopEnd;
  useEffect(() => {
    const audio = ref.current;
    if (!audio || !events.length) return;
    const ctx = new AudioContext({ latencyHint: 'interactive' });
    const gain = output.current = ctx.createGain();
    gain.gain.value = level.current;
    gain.connect(ctx.destination);
    const sounds = soundEvents(events);
    const lookup = resources(ctx, sounds.flatMap(e => e.samples), hash, skin, ignoreMap);
    const active = new Set<AudioScheduledSourceNode>();
    let resumeAt = 0, index = 0, timer = 0, generation = 0;
    const stop = () => {
      generation++;
      clearInterval(timer);
      timer = 0;
      for (const node of active) node.stop();
      active.clear();
    };
    const schedule = () => {
      if (audio.paused || audio.seeking || ctx.state !== 'running') return;
      const now = audio.currentTime * 1000, rate = audio.playbackRate;
      const until = Math.min(end.current * 1000, now + 65 * rate);
      while (index < sounds.length && sounds[index].time < until) {
        const event = sounds[index++];
        if (event.end !== undefined ? event.end <= now : event.time < Math.max(resumeAt, now - 60 * rate)) continue;
        const when = ctx.currentTime + Math.max(0, (event.time - now) / (1000 * rate) - ctx.baseLatency);
        for (const sample of event.samples) {
          const {buffer, label} = lookup.resolve(sample);
          audio.dataset.lastSample = label;
          if (audio.hasAttribute('data-trace-samples')) {
            audio.dispatchEvent(new CustomEvent('sample-trace', {detail: {
              index: index - 1, object: event.objectIndex, time: event.time, end: event.end,
              name: sample.names[0], label, silent: buffer === null, volume: sample.volume,
            }}));
          }
          if (buffer === null || sample.volume <= 0 || (event.end !== undefined && !buffer)) continue;
          const amp = ctx.createGain();
          amp.connect(gain);
          const level = Math.min(1, Math.max(0, sample.volume / 100));
          amp.gain.setValueAtTime(level, when);
          let node: AudioScheduledSourceNode;
          if (buffer) {
            const src = ctx.createBufferSource();
            src.buffer = buffer;
            src.loop = event.end !== undefined;
            node = src;
          } else {
            const tone = ctx.createOscillator();
            const name = sample.names.join();
            tone.frequency.value = /whistle/.test(name) ? 1480 : /clap/.test(name) ? 760 : /finish/.test(name) ? 330 : 540;
            amp.gain.setValueAtTime(level * .35, when);
            amp.gain.exponentialRampToValueAtTime(.0001, when + .09);
            node = tone;
          }
          node.connect(amp);
          active.add(node);
          node.onended = () => { active.delete(node); amp.disconnect(); };
          node.start(when);
          const duration = event.end !== undefined
            ? (event.end - Math.max(now, event.time)) / (1000 * rate)
            : buffer ? Math.min(buffer.duration, 5) : .1;
          node.stop(when + duration);
        }
      }
    };
    const start = () => {
      stop();
      if (audio.paused || audio.seeking) return;
      const token = generation;
      const position = audio.currentTime * 1000;
      resumeAt = position;
      index = lowerBound(sounds, position);
      // Resume a tracked loop after a seek without replaying nearby one-shots.
      const spanning = sounds.findIndex(e => e.time < position && e.end !== undefined && e.end > position);
      if (spanning >= 0) index = spanning;
      void Promise.all([ctx.resume(), lookup.ready]).then(() => {
        if (token !== generation || ctx.state !== 'running' || audio.paused || audio.seeking || timer) return;
        schedule();
        timer = window.setInterval(schedule, 15);
      });
    };
    const listeners = { playing: () => { if (!timer) start(); }, ratechange: start, seeking: stop, seeked: start, pause: stop, waiting: stop, ended: stop };
    for (const [name, handler] of Object.entries(listeners)) audio.addEventListener(name, handler);
    start();
    return () => {
      for (const [name, handler] of Object.entries(listeners)) audio.removeEventListener(name, handler);
      stop();
      output.current = null;
      void ctx.close();
    };
  }, [ref, hash, skin, events, ignoreMap]);
}
