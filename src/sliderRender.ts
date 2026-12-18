import type { Point } from './playback';

export function sliderBounds(path: readonly Point[], radius: number) {
  let left = Infinity, right = -Infinity, top = Infinity, bottom = -Infinity;
  for (const p of path) {
    left = Math.min(left, p.x);
    right = Math.max(right, p.x);
    top = Math.min(top, p.y);
    bottom = Math.max(bottom, p.y);
  }
  const padding = Math.ceil(radius) + 2;
  left = Math.floor(left) - padding;
  top = Math.floor(top) - padding;
  const w = Math.ceil(right) + padding - left, h = Math.ceil(bottom) + padding - top;
  const density = Math.min(2, 1024 / Math.max(w, h));
  const width = Math.ceil(w * density), height = Math.ceil(h * density);
  return { left, top, width, height, density, center: {x: left + width / (2*density), y: top + height / (2*density)} };
}

export function drawSliderStroke(
  context: Pick<CanvasRenderingContext2D, 'beginPath' | 'moveTo' | 'lineTo' | 'stroke' | 'lineCap' | 'lineJoin' | 'lineWidth' | 'strokeStyle' | 'globalAlpha'>,
  path: readonly Point[],
  width: number,
  color: string,
) {
  if (path.length < 2 || !Number.isFinite(width) || width <= 0) return;
  context.beginPath();
  context.moveTo(path[0].x, path[0].y);
  for (let i = 1; i < path.length; i++) context.lineTo(path[i].x, path[i].y);
  context.lineCap = 'round';
  context.lineJoin = 'round';
  context.lineWidth = width;
  context.strokeStyle = color;
  // Canvas composes one path before the sprite alpha is applied by Pixi. This
  // avoids per-segment translucent triangle overlap at acute slider joins.
  context.globalAlpha = 1;
  context.stroke();
}
