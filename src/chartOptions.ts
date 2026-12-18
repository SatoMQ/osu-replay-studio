import type { EChartsOption } from 'echarts';
import type { CustomSeriesOption } from 'echarts/charts';
import type { HistogramBin, LocalStats, Pattern, PatternType } from './analysis';

// Canvas chart colors mirror Graphite's Geist dark surface, grid and secondary text.
const background = '#0a0a0a';
const gridColor = '#2e2e2e';
const muted = '#a1a1a1';
const accent = '#829bff';
const highlight = '#f2ce88';
const diagonalAxis = { axisLine: { lineStyle: { color: gridColor } }, axisLabel: { color: muted }, splitLine: { lineStyle: { color: gridColor } }, nameTextStyle: { color: muted } };
const axis = { type: 'value' as const, ...diagonalAxis };
const common = {
  animation: false,
  backgroundColor: background,
  grid: { top: 28, left: 58, right: 24, bottom: 44 },
  textStyle: { color: muted, fontFamily: 'Onest, Segoe UI, sans-serif' },
} satisfies EChartsOption;
const zeroLine = {
  silent: true, symbol: 'none', label: { show: false },
  lineStyle: { color: highlight, type: 'dashed' as const }, data: [{ xAxis: 0 }],
};
const gridRenderItem: NonNullable<CustomSeriesOption['renderItem']> = (_, api) => {
  const edge = api.coord([api.value(0), 0]);
  const top = api.coord([api.value(1), api.value(2)]);
  return { type: 'rect', shape: { x: edge[0] + 0.5, y: top[1], width: Math.max(0, top[0] - edge[0] - 1), height: edge[1] - top[1] }, style: { fill: accent } };
};

export function histogramOption(bins: readonly HistogramBin[]): EChartsOption {
  const bound = bins.reduce((max, bin) => Math.max(max, Math.abs(bin.start_ms), Math.abs(bin.end_ms)), 1);
  return {
    ...common,
    xAxis: { ...axis, min: -bound, max: bound, name: 'мс', nameLocation: 'center', nameGap: 27 },
    yAxis: { ...axis, min: 0, minInterval: 1, name: 'Тапы' },
    series: [
      { type: 'custom', renderItem: gridRenderItem, data: bins.map(({ start_ms, end_ms, count }) => [start_ms, end_ms, count]), encode: { x: [0, 1], y: 2 } },
      { type: 'line', silent: true, data: [], markLine: zeroLine },
    ],
  };
}

type HeatPoint = { x: number; y: number; objectIndex: number };
export function heatmapOption(points: readonly HeatPoint[], selectedIndex: number | null): EChartsOption {
  const outline = Array.from({ length: 65 }, (_, i) => {
    const angle = i * Math.PI / 32;
    return [Math.cos(angle), Math.sin(angle)];
  });
  const selected = points.find((point) => point.objectIndex === selectedIndex);
  const bound = points.reduce((max, point) => Math.max(max, Math.abs(point.x), Math.abs(point.y)), 1.15);
  return {
    ...common, grid: { top: 36, left: 36, right: 36, bottom: 36 },
    xAxis: { ...axis, min: -bound, max: bound, name: 'ΔX (R)', nameLocation: 'center', nameGap: 22 },
    yAxis: { ...axis, min: -bound, max: bound, inverse: true, name: 'ΔY (R)' },
    series: [
      { type: 'scatter', data: points.map(({ x, y }) => [x, y]), symbolSize: 13, itemStyle: { color: accent, opacity: .31 }, emphasis: { itemStyle: { opacity: 1 } } },
      { type: 'line', silent: true, showSymbol: false, data: outline, lineStyle: { color: muted, type: 'dashed', width: 1 } },
      { type: 'scatter', silent: true, data: selected ? [[selected.x, selected.y]] : [], symbol: 'diamond', symbolSize: 10, itemStyle: { color: highlight } },
    ],
  };
}

export function localOption(local: readonly LocalStats[], mapDurationMs: number): EChartsOption {
  return {
    ...common,
    xAxis: { ...timeAxis(mapDurationMs), min: local.reduce((min, row) => Math.min(min, row.start_ms), 0) },
    yAxis: { ...axis, min: 0, name: 'UR' },
    series: [{
      type: 'line', connectNulls: false, smooth: false, lineStyle: { opacity: 0 },
      symbol: 'circle', symbolSize: 9, itemStyle: { color: accent },
      data: local.map(({ start_ms, ur_ms }) => [start_ms, ur_ms]),
    }],
  };
}

const patternStyles: Record<PatternType, { label: string; color: string }> = {
  double: { label: 'Дабл', color: '#79d9cc' },
  triple: { label: 'Трипл', color: '#80bafb' },
  burst: { label: 'Бёрст', color: '#e9bd7a' },
  stream: { label: 'Стрим', color: accent },
  jump: { label: 'Джамп', color: '#e8a9cf' },
  slider: { label: 'Слайдер', color: '#80cc89' },
  mixed: { label: 'Переход', color: '#b3a5ff' },
  unknown: { label: 'UNKNOWN', color: '#a7a7b3' },
};
const lanes = Object.keys(patternStyles) as PatternType[];

function timeAxis(duration: number) {
  return { ...axis, min: 0, max: Math.max(1, duration), name: 'Время карты, с', nameLocation: 'center' as const, nameGap: 26, axisLabel: { color: muted, formatter: (ms: number) => String(ms / 1000) } };
}

// Draw exact segment endpoints in map time. A zero-length segment has a dot,
// not a fictitious interval; adjacent segments can share the boundary.
const patternRenderItem: NonNullable<CustomSeriesOption['renderItem']> = (_, api) => {
  const lane = Number(api.value(2));
  const [x, y] = api.coord([api.value(0), lane]);
  const [right] = api.coord([api.value(1), lane]);
  const fill = Number(api.value(3)) ? '#ff627d' : patternStyles[lanes[lane]].color;
  return right === x
    ? { type: 'circle', shape: { cx: x, cy: y, r: 4 }, style: { fill } }
    : { type: 'rect', shape: { x, y: y - 5, width: right - x, height: 10 }, style: { fill } };
};

export function patternOption(patterns: readonly (Pattern & {misses?: number})[], duration: number): EChartsOption {
  return {
    ...common, grid: { ...common.grid, left: 84 },
    xAxis: timeAxis(duration),
    yAxis: { ...diagonalAxis, type: 'category', data: lanes.map((lane) => patternStyles[lane].label), axisLabel: { color: muted, interval: 0 } },
    series: [{
      type: 'custom', renderItem: patternRenderItem, encode: { x: [0, 1], y: 2 },
      data: patterns.map(({ start_time_ms, end_time_ms, pattern_type, misses }) => [start_time_ms, end_time_ms, lanes.indexOf(pattern_type), misses ?? 0]),
    }],
  };
}
