import { memo, useEffect, useRef } from 'react';
import { init, use, type EChartsType } from 'echarts/core';
import { CustomChart, LineChart, ScatterChart } from 'echarts/charts';
import { GridComponent, MarkLineComponent, TooltipComponent } from 'echarts/components';
import { CanvasRenderer } from 'echarts/renderers';
import type { EChartsOption } from 'echarts';

use([CustomChart, LineChart, ScatterChart, GridComponent, MarkLineComponent, TooltipComponent, CanvasRenderer]);

const temporalX = { xAxisIndex: 0 };
const grid = { gridIndex: 0 };

function moveCursor(chart: EChartsType, line: HTMLSpanElement, ms: number) {
  const x = chart.convertToPixel(temporalX, ms);
  const inside = typeof x === 'number' && Number.isFinite(x) && x >= 0 && x <= chart.getWidth();
  line.hidden = !inside;
  if (inside) line.style.transform = `translateX(${x}px)`;
}

type ChartProps = {
  label: string;
  option: EChartsOption;
  className?: string;
  timeMs?: number;
  onPoint?: (dataIndex: number) => void;
  onSeek?: (ms: number) => void;
};

// Playback only moves a DOM overlay; feeding the entire option back to ECharts
// on every frame would reprocess the replay's static data.
export const Chart = memo(function Chart({ label, option, className = '', timeMs, onPoint, onSeek }: ChartProps) {
  const host = useRef<HTMLDivElement>(null);
  const cursor = useRef<HTMLSpanElement>(null);
  const instance = useRef<EChartsType | null>(null);
  const handlers = useRef({ onPoint, onSeek });
  const lastTime = useRef(timeMs);

  useEffect(() => { handlers.current = { onPoint, onSeek }; }, [onPoint, onSeek]);
  useEffect(() => {
    const element = host.current;
    if (!element) return;
    const chart = init(element, undefined, { renderer: 'canvas' });
    instance.current = chart;
    const updateCursor = () => {
      if (cursor.current && lastTime.current !== undefined) moveCursor(chart, cursor.current, lastTime.current);
    };
    const observer = new ResizeObserver(() => { chart.resize(); updateCursor(); });
    observer.observe(element);
    chart.on('click', 'series', ({ dataIndex }) => {
      if (typeof dataIndex === 'number') handlers.current.onPoint?.(dataIndex);
    });
    chart.getZr().on('click', (event) => {
      if (event.target && handlers.current.onPoint) return;
      const pixel = [event.offsetX, event.offsetY];
      if (!handlers.current.onSeek || !chart.containPixel(grid, pixel)) return;
      const location = chart.convertFromPixel(grid, pixel);
      if (Array.isArray(location) && Number.isFinite(location[0])) handlers.current.onSeek(location[0]);
    });
    return () => { observer.disconnect(); chart.dispose(); instance.current = null; };
  }, []);
  useEffect(() => { instance.current?.setOption(option, { notMerge: true }); }, [option]);
  useEffect(() => {
    lastTime.current = timeMs;
    if (instance.current && cursor.current && timeMs !== undefined) moveCursor(instance.current, cursor.current, timeMs);
  }, [timeMs, option]);

  return <div className={`chart-shell ${className}`} role="img" aria-label={label}>
    <div className="chart" ref={host} aria-hidden="true" />
    {timeMs !== undefined && <span ref={cursor} hidden className="chart-cursor" aria-hidden="true" />}
  </div>;
});
