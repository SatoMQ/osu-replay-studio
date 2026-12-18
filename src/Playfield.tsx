import { useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import { grades, lowerBound } from './gameEvents';
import { Application, Container, Graphics, ImageSource, Sprite, Text, Texture } from 'pixi.js';
// CSP-safe Pixi synchronizers; do not enable unsafe-eval in the WebView policy.
import 'pixi.js/unsafe-eval';
import { approachTime, circleRadius, cursorAt, frameIndexAt, renderClockDifferenceMs, sliderPosition, type Point } from './playback';
import { timeSlice, type Circle, type HitObject, type ReplayMap } from './analysis';
import { comboTint, cursorTrailPoints, hudLayout, nextReverseEndpoint, playfieldResolution, SkinSlot } from './skinPresentation';
import { defaultSkinRenderOptions, loadSkinTextures, type SkinRenderOptions, type SkinTextures } from './skin';
import { drawSliderStroke, sliderBounds } from './sliderRender';

const WIDTH = 640;
const HEIGHT = 480;
const DEFAULT_COMBOS = [0xffc15a, 0x7aff4f, 0x38afff, 0xff4b85];

class VisualPool {
  private sprites: Sprite[] = [];
  private labels: Text[] = [];
  private usedSprites = 0;
  private usedLabels = 0;

  constructor(private readonly layer: Container) {}

  sprite(texture: Texture | undefined, point: Point, scale: number, {
    alpha = 1, tint = 0xffffff, rotation = 0, anchor = 0.5, mirror = false,
  } = {}): boolean {
    if (!texture) return false;
    const index = this.usedSprites++;
    const node = this.sprites[index] ?? (this.sprites[index] = new Sprite());
    node.texture = texture;
    node.anchor.set(anchor);
    node.position.set(point.x, point.y);
    node.scale.set(mirror ? -scale : scale, scale);
    node.tint = tint;
    node.rotation = rotation;
    node.alpha = alpha;
    this.layer.addChild(node);
    return true;
  }

  label(text: string, point: Point, size: number, alpha = 1, color = 0xffffff) {
    const index = this.usedLabels++;
    const node = this.labels[index] ?? (this.labels[index] = new Text({ style: { fill: 0xffffff, fontWeight: 'bold' } }));
    node.text = text;
    node.tint = color;
    node.style.fontSize = size;
    node.anchor.set(0.5);
    node.position.set(point.x, point.y);
    node.alpha = alpha;
    this.layer.addChild(node);
  }

  reset() {
    this.layer.removeChildren();
    for (let i = 0; i < this.usedSprites; i++) this.sprites[i].texture = Texture.EMPTY;
    this.usedSprites = this.usedLabels = 0;
  }

  destroy() {
    this.reset();
    for (const sprite of this.sprites) sprite.destroy();
    for (const label of this.labels) label.destroy();
    this.sprites = [];
    this.labels = [];
  }
}

type Scene = {
  app: Application; geometry: Graphics; overlay: Graphics; effect: Graphics;
  dimmer: Graphics; bodies: VisualPool; surfaces: Map<HitObject, ReturnType<typeof sliderSurface>>;
  objects: VisualPool; cursor: VisualPool; hudLayer: VisualPool; world: Container;
};

function sliderSurface(path: readonly Point[], radius: number) {
  const { left, top, width, height, density, center } = sliderBounds(path, radius);
  const mask = (diameter: number) => {
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext('2d');
    if (!context) throw new Error('Canvas 2D недоступен');
    context.scale(density, density);
    context.translate(-left, -top);
    drawSliderStroke(context, path, diameter, '#fff');
    return new Texture({source: new ImageSource({resource: canvas, scaleMode: 'linear'})});
  };
  const border = mask(2 * radius), track = mask(2 * radius - 3);
  return { center, radius, border, track, scale: 1 / density, destroy() {
    border.destroy(true);
    track.destroy(true);
  } };
}

function numbers(pool: VisualPool, skin: SkinTextures | null, object: HitObject, radius: number, alpha: number) {
  const number = String(object.combo_number);
  const textures = Array.from(number, (digit) => skin?.texture(`digit-${digit}`));
  if (!skin || !textures.every((texture): texture is Texture => Boolean(texture))) {
    pool.label(number, object, radius, alpha);
    return;
  }
  const scale = radius / 64;
  const overlap = skin.settings.hitCircleOverlap;
  const offsets = [0];
  let right = textures[0].width;
  for (let i = 1; i < textures.length; i++) {
    offsets.push(offsets[i - 1] + Math.max(1, textures[i - 1].width - overlap));
    right = Math.max(right, offsets[i] + textures[i].width);
  }
  textures.forEach((texture, i) => pool.sprite(texture, {
    x: object.x + (offsets[i] + (texture.width - right) / 2) * scale, y: object.y,
  }, scale, { alpha }));
}

type Hud = { combo: number; score: number; accuracy: number };

function hudText(pool: VisualPool, skin: SkinTextures | null, font: 'combo' | 'score', value: string, x: number, width: number) {
  const glyph = (char: string) => skin?.texture(font + '-' + (
    char === '%' ? 'percent' : char === '.' ? 'dot' : char
  )) ?? (char === '.' ? skin?.texture(font + '-comma') : undefined);
  const overlap = (font === 'score' ? skin?.settings.scoreOverlap : skin?.settings.comboOverlap) ?? 0;
  const layout = hudLayout(value, char => {
    const texture = glyph(char);
    return texture ? { width: texture.width, height: texture.height } : undefined;
  }, overlap, width);
  layout.forEach(item => {
    const point = { x: x + item.x, y: -25 + item.y };
    if (item.fallback || !pool.sprite(glyph(item.char), point, item.scale)) {
      pool.label(item.char, point, item.fontSize * .86, 1);
    }
  });
}

function followPoint(
  pool: VisualPool, skin: SkinTextures | null, object: HitObject, previous: HitObject | undefined,
  ms: number, preempt: number, scale: number,
) {
  if (!skin || !previous || previous.kind === 'spinner' || object.kind === 'spinner' || object.combo_number === 1 ||
    object.time_ms - (previous.end_time_ms ?? previous.time_ms) < 70 || ms >= object.time_ms) return;
  const start = previous.kind === 'slider' && previous.spans % 2 ? previous.path.at(-1) ?? previous : previous;
  const distance = Math.hypot(object.x - start.x, object.y - start.y);
  const count = Math.min(20, Math.floor(distance / 32));
  const rotation = Math.atan2(object.y - start.y, object.x - start.x);
  for (let step = 1; step < count; step++) {
    const weight = step / count;
    const since = ms - Math.max(previous.time_ms, object.time_ms - preempt * (1 - weight / 2));
    if (since < 0) continue;
    pool.sprite(skin.texture('followpoint', since), {
      x: start.x + (object.x - start.x) * weight, y: start.y + (object.y - start.y) * weight,
    }, scale, { alpha: Math.min(1, since / 160), rotation });
  }
}

export function Playfield({ demoEvents, hud, data, time, audio, selectedObject, circle, skinId, options }: {
  demoEvents?: import('./gameEvents').GameEvent[];
  hud?: Hud;
  data: Pick<ReplayMap,'objects'|'frames'|'circle_size'|'approach_rate'> & Partial<Pick<ReplayMap,'analytics'>>; time: number; audio: RefObject<HTMLAudioElement | null>;
  selectedObject?: HitObject; circle?: Circle; skinId?: string | null; options?: Partial<SkinRenderOptions>;
}) {
  const host = useRef<HTMLDivElement>(null);
  const scene = useRef<Scene | null>(null);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState('');
  const [skinError, setSkinError] = useState('');
  const activeSkin = useMemo(() => new SkinSlot<SkinTextures>(), []);
  const [skinRevision, setSkinRevision] = useState(0);
  const [skinLoading, setSkinLoading] = useState(false);
  const events = useMemo(() => [...(demoEvents ?? data.analytics?.gameplay?.reconstructed.playback ?? [])].sort((a,b) => a.time-b.time), [data, demoEvents]);
  // Keep the lazer 80% fit unless stacking, CS or a slider path needs extra room.
  const fit = useMemo(() => {
    const margin = circleRadius(data.circle_size) + 3;
    let ratio = 1;
    const include = (p: Point) => {
      ratio = Math.min(ratio, 320 / (Math.abs(p.x-256)+margin), 219 / (Math.abs(p.y-192)+margin));
    };
    for (const object of data.objects) {
      include(object);
      for (const p of object.path) include(p);
    }
    return ratio;
  }, [data.objects, data.circle_size]);
  const objectMeta = useMemo(() => {
    let combo = -1;
    let maxEnd = -Infinity;
    return data.objects.map((object) => {
      if (object.combo_number === 1) combo++;
      maxEnd = Math.max(maxEnd, object.end_time_ms ?? object.time_ms);
      return { combo: Math.max(0, combo), maxEnd };
    });
  }, [data.objects]);

  useEffect(() => {
    let disposed = false;
    const app = new Application();
    let observer: ResizeObserver | undefined;
    let densityQuery: MediaQueryList | undefined;
    const resize = () => {
      const resolution = playfieldResolution(host.current?.clientWidth ?? 0, window.devicePixelRatio, WIDTH);
      if (resolution === undefined || resolution === app.renderer.resolution) return;
      app.renderer.resize(WIDTH, HEIGHT, resolution);
      app.render();
    };
    const trackDensity = () => {
      densityQuery?.removeEventListener('change', trackDensity);
      densityQuery = matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
      densityQuery.addEventListener('change', trackDensity);
      resize();
    };
    void (async () => {
      try {
        await app.init({
          width: WIDTH, height: HEIGHT, background: '#050506',
          resolution: Math.min(3, window.devicePixelRatio || 1), antialias: true, autoStart: false,
        });
        const element = host.current;
        if (disposed || !element) { app.destroy(true); return; }
        element.appendChild(app.canvas);
        const geometry = new Graphics();
        const objectLayer = new Container();
        const effect = new Graphics();
        const cursorLayer = new Container();
        const overlay = new Graphics();
        const world = new Container();
        world.pivot.set(256, 192);
        world.position.set(320, 256);
        const dimmer = new Graphics(), tracks = new Container();
        world.addChild(dimmer, tracks, geometry, objectLayer, effect, cursorLayer, overlay);
        const hudContainer = new Container();
        hudContainer.position.set(64, 44);
        app.stage.addChild(world, hudContainer);
        scene.current = { app, world, dimmer, bodies: new VisualPool(tracks), surfaces: new Map(), hudLayer: new VisualPool(hudContainer), geometry, effect, overlay, objects: new VisualPool(objectLayer), cursor: new VisualPool(cursorLayer) };
        observer = new ResizeObserver(resize);
        observer.observe(element);
        trackDensity();
        setReady(true);
      } catch (reason) {
        if (!disposed) setError(`Не удалось запустить PixiJS. Проверьте поддержку WebGL/WebGPU. ${reason instanceof Error ? reason.message : ''}`);
      }
    })();
    return () => {
      disposed = true;
      observer?.disconnect();
      densityQuery?.removeEventListener('change', trackDensity);
      const current = scene.current;
      if (current?.app === app) {
        current.objects.destroy();
        current.bodies.destroy();
        for (const surface of current.surfaces.values()) surface.destroy();
        current.cursor.destroy();
        current.hudLayer.destroy();
        scene.current = null;
        app.destroy(true, { children: true });
      }
    };
  }, []);

  useEffect(() => () => {
    activeSkin.replace(null, () => {
      scene.current?.objects.reset();
      scene.current?.cursor.reset();
      scene.current?.hudLayer.reset();
    });
  }, [activeSkin]);

  useEffect(() => {
    const replace = (next: SkinTextures | null) => {
      activeSkin.replace(next, () => {
        scene.current?.objects.reset();
        scene.current?.cursor.reset();
      scene.current?.hudLayer.reset();
      });
      setSkinRevision((revision) => revision + 1);
    };
    setSkinError('');
    setSkinLoading(Boolean(skinId));
    if (!skinId) { replace(null); return; }
    const request = new AbortController();
    void loadSkinTextures(skinId, request.signal).then((textures) => {
      if (request.signal.aborted) { textures.destroy(); return; }
      replace(textures);
      setSkinLoading(false);
    }).catch(() => {
      if (request.signal.aborted) return;
      replace(null);
      setSkinLoading(false);
      setSkinError('Скин недоступен. Используется стандартный рендер.');
    });
    return () => request.abort();
  }, [activeSkin, skinId]);

  const cursorScale = Math.min(3, Math.max(0.25, options?.cursorScale ?? defaultSkinRenderOptions.cursorScale));
  const trail = options?.trail ?? defaultSkinRenderOptions.trail;
  const dim = Math.min(1, Math.max(0, options?.backgroundDim ?? defaultSkinRenderOptions.backgroundDim));
  const overlays = options?.overlays ?? defaultSkinRenderOptions.overlays;

  useEffect(() => {
    const current = scene.current;
    if (!current) return;
    const skin = activeSkin.current;
    const { app, geometry, effect, overlay, objects, cursor: cursorLayer } = current;
    current.world.scale.set(fit);
    current.hudLayer.reset();
    geometry.clear();
    current.dimmer.clear().rect(256 - 320/fit, 192 - 256/fit, WIDTH/fit, HEIGHT/fit).fill({ color: 0x000000, alpha: dim });
    current.bodies.reset();
    const visible = new Set<HitObject>();
    effect.clear();
    overlay.clear();
    objects.reset();
    cursorLayer.reset();
    const ms = time * 1000;
    const difference = audio.current && audio.current.readyState > 0 ? renderClockDifferenceMs(audio.current.currentTime, time) : null;
    if (host.current) host.current.dataset.audioRenderDifferenceMs = difference === null ? 'unknown' : difference.toFixed(3);
    const radius = circleRadius(data.circle_size);
    const scale = radius / 64;
    const preempt = Math.max(1, approachTime(data.approach_rate));
    const comboColours = skin?.settings.comboColours.length ? skin.settings.comboColours : DEFAULT_COMBOS;
    // Prefix maxima preserve earlier long sliders/spinners while bounding the ordinary backwards scan.
    const last = frameIndexAt(data.objects, ms + preempt);
    for (let index = last; index >= 0; index--) {
      const { combo, maxEnd } = objectMeta[index];
      if (maxEnd < ms - 150) break;
      const object = data.objects[index];
      const end = object.end_time_ms ?? object.time_ms;
      if (end < ms - 150) continue;
      const age = ms - (object.time_ms - preempt);
      const alpha = Math.min(1, Math.max(0, age / Math.min(220, preempt)), Math.max(0, 1 - (ms - end) / 150));
      const tint = comboTint(combo, comboColours);
      const image = (name: string, point = object as Point, ratio = scale, colour = 0xffffff, rotation = 0) =>
        objects.sprite(skin?.texture(name, age), point, ratio, { alpha, tint: colour, rotation });
      followPoint(objects, skin, object, data.objects[index - 1], ms, preempt, scale);
      if (object.kind === 'spinner') {
        const center = { x: 256, y: 192 };
        const spinnerLayers = ['spinner-background', 'spinner-circle', 'spinner-bottom', 'spinner-glow', 'spinner-top', 'spinner-middle2', 'spinner-middle'];
        let hasSpinner = false;
        for (const name of spinnerLayers) {
          const texture = skin?.texture(name, age);
          if (!texture) continue;
          hasSpinner = objects.sprite(texture, center, Math.min(1, 320 / Math.max(texture.width, texture.height)), { alpha }) || hasSpinner;
        }
        if (!hasSpinner) geometry.circle(center.x, center.y, 145).stroke({ width: 4, color: 0xb7aaff, alpha });
        if (ms < end && skin) {
          const progress = Math.max(0.1, Math.min(1, (end - ms) / Math.max(1, end - object.time_ms)));
          image('spinner-approachcircle', center, progress * 0.85);
        }
        continue;
      }
      const slider = object.kind === 'slider' && object.path.length > 1;
      if (slider) {
        const tail = object.path[object.path.length - 1];
        visible.add(object);
        let surface = current.surfaces.get(object);
        if (!surface || surface.radius !== radius) {
          surface?.destroy();
          surface = sliderSurface(object.path, radius);
          current.surfaces.set(object, surface);
        }
        current.bodies.sprite(surface.border, surface.center, surface.scale, { alpha: alpha * 0.9, tint: skin?.settings.sliderBorder ?? 0xb7aaff });
        current.bodies.sprite(surface.track, surface.center, surface.scale, { alpha: alpha * 0.85, tint: skin?.settings.sliderTrackOverride ?? (skin ? tint : 0x5d528b) });
        if (!(image('sliderendcircle', tail, scale, tint) || image('hitcircle', tail, scale, tint))) {
          geometry.circle(tail.x, tail.y, radius).stroke({ width: 2, color: 0xb7aaff, alpha });
        }
        if (!image('sliderendcircleoverlay', tail)) image('hitcircleoverlay', tail);
      }
      const headDrawn = (slider && image('sliderstartcircle', object, scale, tint)) || image('hitcircle', object, scale, tint);
      if (!headDrawn) geometry.circle(object.x, object.y, radius).fill({ color: skin ? tint : 0x5d528b, alpha: alpha * 0.85 }).stroke({ width: 3, color: 0xb7aaff, alpha });
      const drawHeadOverlay = () => {
        if (!(slider && image('sliderstartcircleoverlay'))) image('hitcircleoverlay');
      };
      if (!skin?.settings.hitCircleOverlayAboveNumber) drawHeadOverlay();
      numbers(objects, skin, object, radius, alpha);
      if (skin?.settings.hitCircleOverlayAboveNumber) drawHeadOverlay();
      if (slider) {
        const reverse = nextReverseEndpoint(object.spans, object.time_ms, end, ms);
        if (reverse) {
          const points = object.path;
          const tail = reverse === 'tail';
          const origin = tail ? points[points.length - 1] : points[0];
          const target = tail ? points[points.length - 2] : points[1];
          if (!image('reversearrow', origin, scale, 0xffffff, Math.atan2(target.y - origin.y, target.x - origin.x))) {
            objects.label('↶', origin, radius, alpha);
          }
        }
      }
      if (ms < object.time_ms) {
        const approach = 1 + 3 * (object.time_ms - ms) / preempt;
        if (!image('approachcircle', object, scale * approach, tint)) {
          geometry.circle(object.x, object.y, radius * approach).stroke({ width: 2, color: 0xffffff, alpha: alpha * 0.75 });
        }
      }
      if (slider && ms >= object.time_ms && ms <= end) {
        const ball = sliderPosition(object.path, object.time_ms, end, object.spans, ms);
        if (!ball) continue;
        // The ball follows map geometry. A follow texture is not shown as a held/confirmed result.
        const span = Math.min(object.spans - 1, Math.floor((ms - object.time_ms) * object.spans / Math.max(1, end - object.time_ms)));
        const texture = skin?.texture('sliderb', ms - object.time_ms);
        if (!objects.sprite(texture, ball, scale, {
          alpha, tint: skin?.settings.allowSliderBallTint ? tint : 0xffffff,
          mirror: Boolean(skin?.settings.sliderBallFlip && span % 2),
        })) effect.circle(ball.x, ball.y, radius * 0.65).fill({ color: 0xffffff, alpha });
      }
    }
    for (const [object, surface] of current.surfaces) {
      if (!visible.has(object)) {
        current.surfaces.delete(object);
        surface.destroy();
      }
    }
    const cursor = cursorAt(data.frames, ms);
    if (trail) {
      const { items: path } = timeSlice(data.frames, ms - 1000, ms);
      if (overlays && path.length > 1) {
        effect.moveTo(path[0].x, path[0].y);
        for (let i = 1; i < path.length; i++) effect.lineTo(path[i].x, path[i].y);
        effect.stroke({ width: 2, color: 0x829bff, alpha: 0.8 });
      }
      const trailTexture = skin?.texture('cursortrail');
      if (trailTexture) {
        const { items: dots } = timeSlice(data.frames, ms - 180, ms);
        for (const frame of cursorTrailPoints(dots, ms)) {
          cursorLayer.sprite(trailTexture, frame, 0.6 * cursorScale, {
            alpha: 1 - (ms - frame.time_ms) / 180,
            rotation: skin?.settings.cursorTrailRotate ? frame.time_ms / 500 : 0,
          });
        }
      }
    }
    if (cursor) {
      if (!cursorLayer.sprite(skin?.texture('cursor'), cursor, 0.6 * cursorScale, {
        anchor: skin?.settings.cursorCentre ? 0.5 : 0, rotation: skin?.settings.cursorRotate ? ms / 500 : 0,
      })) effect.circle(cursor.x, cursor.y, 10 * cursorScale).fill(0x67e4d1).circle(cursor.x, cursor.y, 15 * cursorScale).stroke({ width: 2, color: 0xc3fff5 });
      cursorLayer.sprite(skin?.texture('cursormiddle'), cursor, 0.6 * cursorScale);
    }
    if (selectedObject && overlays) {
      const center = circle?.center ?? selectedObject;
      overlay.circle(center.x, center.y, circle?.radius ?? 5).stroke({ width: 2, color: 0xf2ce88 });
      const tap = circle?.tap;
      if (tap) overlay.circle(tap.x, tap.y, 4).fill(0xf2ce88).stroke({ width: 1, color: 0x17171f });
    }
    for (let i = lowerBound(events, ms - 420); i < events.length && events[i].time <= ms; i++) {
      const e = events[i], grade = grades[e.result];
      if (!grade) continue;
      const age = (ms - e.time) / 420;
      const point = { x: e.x ?? 256, y: (e.y ?? 192) - 16 * age };
      const texture = skin?.texture(e.result === 'Miss' ? 'hit0' : 'hit' + grade[0], age * 420);
      if (cursorLayer.sprite(texture, point, scale, { alpha: 1-age*age })) continue;
      cursorLayer.label(grade[0], { ...point, y: point.y + 2 }, 23, 1-age*age, 0x091127);
      cursorLayer.label(grade[0], point, 22, 1-age*age, grade[1]);
    }
    if (hud) {
      hudText(current.hudLayer, skin, 'combo', hud.combo + 'x', 10, 126);
      hudText(current.hudLayer, skin, 'score', String(hud.score).padStart(8, '0'), 308, 192);
      hudText(current.hudLayer, skin, 'score', (hud.accuracy*100).toFixed(2) + '%', 492, 148);
    }
    app.render();
  }, [fit, hud, activeSkin, audio, events, objectMeta, data, time, ready, selectedObject, circle, skinRevision, cursorScale, trail, dim, overlays]);

  return <div className="playfield" ref={host} role="img" data-score={hud?.score} data-skin-status={skinError ? 'fallback' : skinLoading ? 'loading' : skinId && activeSkin.current ? 'loaded' : 'default'} aria-label="Приблизительное игровое поле и записанная позиция курсора">
    {error && <p role="status">{error}</p>}{skinError && <p role="status">{skinError}</p>}
  </div>;
}
