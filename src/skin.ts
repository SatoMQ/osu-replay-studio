import { invoke } from '@tauri-apps/api/core';
import { ImageSource, Rectangle, Texture } from 'pixi.js';
import { assetCandidates, hasReadableInk, inkBounds } from './skinPresentation';

export type SkinRenderOptions = {
  cursorScale: number;
  trail: boolean;
  backgroundDim: number;
  overlays: boolean;
};

export const defaultSkinRenderOptions: SkinRenderOptions = {
  cursorScale: 1, trail: true, backgroundDim: 0.25, overlays: true,
};

export type SkinInfo = {
  id: string; name: string; author: string; version: string;
  assetCount: number; skippedAssets: number;
};
type Asset = { index: number; width: number; height: number };
type SkinSettings = {
  layeredHitSounds?: boolean | null;
  comboPrefix: string; scorePrefix: string; comboOverlap: number; scoreOverlap: number;
  hitCirclePrefix: string; hitCircleOverlap: number; comboColours: number[];
  animationFps: number | null; hitCircleOverlayAboveNumber: boolean;
  cursorCentre: boolean; cursorRotate: boolean; cursorTrailRotate: boolean;
  sliderBallFlip: boolean; allowSliderBallTint: boolean;
  sliderTrackOverride: number | null; sliderBorder: number | null;
};
type SkinManifest = { info: SkinInfo; settings: SkinSettings; assets: Record<string, Asset> };

export function readSkin(id: string) {
  return invoke<SkinManifest>('load_skin', { id });
}

async function readBitmap(id: string, asset: Asset): Promise<ImageBitmap> {
  const blob = new Blob([await invoke<ArrayBuffer>('read_skin_asset', { id, index: asset.index })], { type: 'image/png' });
  const image = await createImageBitmap(blob);
  if (image.width !== asset.width || image.height !== asset.height) {
    image.close();
    throw new Error('Размер текстуры не соответствует манифесту.');
  }
  return image;
}

type LoadedImage = { bitmap: ImageBitmap; texture: Texture };
type AnimationRule = { name: string; animated?: boolean; alternate?: string };

const rules: AnimationRule[] = [
  ...['hit0','hit50','hit100','hit300'].map(name => ({ name, animated: true })),
  { name: 'hitcircle' }, { name: 'hitcircleoverlay', animated: true }, { name: 'approachcircle' },
  { name: 'cursor' }, { name: 'cursormiddle' }, { name: 'cursortrail' },
  { name: 'sliderstartcircle' }, { name: 'sliderstartcircleoverlay', animated: true },
  { name: 'sliderendcircle' }, { name: 'sliderendcircleoverlay', animated: true },
  { name: 'sliderb', animated: true, alternate: 'sliderb' }, { name: 'sliderfollowcircle', animated: true },
  { name: 'reversearrow' }, { name: 'sliderscorepoint' }, { name: 'followpoint', animated: true },
  { name: 'spinner-circle' }, { name: 'spinner-approachcircle' }, { name: 'spinner-background' },
  { name: 'spinner-bottom' }, { name: 'spinner-top' }, { name: 'spinner-middle' },
  { name: 'spinner-middle2' }, { name: 'spinner-glow' },
];

export type SkinTextures = {
  settings: SkinSettings;
  texture: (name: string, elapsedMs?: number) => Texture | undefined;
  destroy: () => void;
};

export async function loadSkinTextures(id: string, signal: AbortSignal): Promise<SkinTextures> {
  const { assets, settings } = await readSkin(id);
  const loaded = new Map<number, LoadedImage>();
  const frames = new Map<string, Texture[]>();
  const trimmedFonts = new Map<Texture, Texture>();
  const destroy = () => {
    for (const texture of trimmedFonts.values()) texture.destroy(false);
    trimmedFonts.clear();
    for (const { bitmap, texture } of loaded.values()) {
      texture.destroy(true);
      bitmap.close();
    }
    loaded.clear();
    frames.clear();
  };
  const resolve = async (names: string[]) => {
    for (const name of names) {
      for (const { asset, resolution } of assetCandidates(assets, name)) {
        signal.throwIfAborted();
        const cached = loaded.get(asset.index);
        if (cached) return cached.texture;
        let bitmap: ImageBitmap | undefined;
        try {
          bitmap = await readBitmap(id, asset);
          signal.throwIfAborted();
          const source = new ImageSource({ resource: bitmap, resolution, scaleMode: 'linear' });
          const texture = new Texture({ source });
          loaded.set(asset.index, { bitmap, texture });
          return texture;
        } catch {
          bitmap?.close();
          signal.throwIfAborted();
        }
      }
    }
    return undefined;
  };
  const trimFont = (texture: Texture): Texture | undefined => {
    const existing = trimmedFonts.get(texture);
    if (existing) return existing;
    const image = [...loaded.values()].find(entry => entry.texture === texture)?.bitmap;
    if (!image) return texture;
    const canvas = document.createElement('canvas');
    canvas.width = image.width;
    canvas.height = image.height;
    const context = canvas.getContext('2d', { willReadFrequently: true });
    if (!context) return texture;
    context.drawImage(image, 0, 0);
    const pixels = context.getImageData(0, 0, image.width, image.height).data;
    if (!hasReadableInk(pixels)) return undefined;
    const bounds = inkBounds(pixels, image.width, image.height);
    if (!bounds) return undefined;
    const resolution = texture.source.resolution || 1;
    const frame = new Rectangle(
      bounds.x / resolution,
      bounds.y / resolution,
      bounds.width / resolution,
      bounds.height / resolution,
    );
    const trimmed = new Texture({ source: texture.source, frame });
    trimmedFonts.set(texture, trimmed);
    return trimmed;
  };
  try {
    for (const rule of rules) {
      const sequence: Texture[] = [];
      if (rule.animated) {
        for (let frame = 0; frame < 48; frame++) {
          const names = [`${rule.name}-${frame}`];
          if (rule.alternate) names.unshift(`${rule.alternate}${frame}`);
          const texture = await resolve(names);
          if (!texture) break;
          sequence.push(texture);
        }
      }
      if (!sequence.length) {
        const texture = await resolve([rule.name]);
        if (texture) sequence.push(texture);
      }
      frames.set(rule.name, sequence);
    }
    for (const font of ['score', 'combo'] as const) {
      const prefix = (font === 'score' ? settings.scorePrefix : settings.comboPrefix) || 'score';
      for (const glyph of [...'0123456789x', 'dot', 'comma', 'percent']) {
        const texture = await resolve([prefix + '-' + glyph, 'score-' + glyph]);
        if (texture) {
          const trimmed = trimFont(texture);
          if (trimmed) frames.set(font + '-' + glyph, [trimmed]);
        }
      }
    }
    for (let digit = 0; digit < 10; digit++) {
      const texture = await resolve([`${settings.hitCirclePrefix}-${digit}`, `default-${digit}`]);
      if (texture) frames.set(`digit-${digit}`, [texture]);
    }
    signal.throwIfAborted();
    if (!loaded.size) throw new Error('В скине нет доступных текстур.');
  } catch (error) {
    destroy();
    throw error;
  }
  return {
    settings, destroy,
    texture(name, elapsedMs = 0) {
      const sequence = frames.get(name);
      if (!sequence?.length) return undefined;
      const fps = name === 'sliderb' || name.endsWith('circleoverlay') ? 60 : settings.animationFps ?? sequence.length;
      const frame = Math.floor(Math.max(0, elapsedMs) * fps / 1000);
      return sequence[/^hit\d/.test(name) ? Math.min(frame, sequence.length - 1) : frame % sequence.length];
    },
  };
}
