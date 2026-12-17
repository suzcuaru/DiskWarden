"use client";
// История занятого места: одна ось (ГБ/ТБ с круглыми делениями), время — от первой
// точки периода до «сейчас», маркер последнего замера. Ось, сетка и подсказка —
// общие с графиками вкладки диска (sections/disk/charts), чтобы всё выглядело одинаково.
import { t, numberLocale } from "@/lib/i18n";
import { useId } from "react";
import { Area, AreaChart, ReferenceDot, ResponsiveContainer, Tooltip as RTooltip, XAxis, YAxis } from "recharts";
import { AXIS_CLASS, AXIS_TICK, byteAxis, Grid, stamp, tipContent, useXFormat } from "./sections/disk/charts";
import type { HistoryPoint } from "@/lib/types";

type Range = "day" | "week" | "month";
const RANGE_MS: Record<Range, number> = { day: 86_400_000, week: 7 * 86_400_000, month: 30 * 86_400_000 };
const GIB = 1024 ** 3;

export function HistoryChart({ points, range, height = 260 }: { points: HistoryPoint[]; range: Range; height?: number }) {
  const gradId = useId().replace(/[^a-zA-Z0-9]/g, "");
  // окно времени: от первой точки периода до «сейчас» — правый край неподвижен,
  // новые точки дорисовываются справа, а не растягивают весь график
  const now = Date.now();
  const visible = points.filter((p) => p.t >= now - RANGE_MS[range]);
  const start = visible.length ? Math.max(visible[0].t, now - RANGE_MS[range]) : now - RANGE_MS[range];
  const [lo, hi] = visible.length
    ? [Math.min(...visible.map((p) => p.used)), Math.max(...visible.map((p) => p.used))]
    : [0, 1024 ** 3];
  const axis = byteAxis(lo, hi);
  const last = visible[visible.length - 1];
  const data = visible.map((p) => ({ t: p.t, used: p.used, tempC: p.tempC ?? null }));
  const fmtBytes = (b: number) => (b >= GIB ? axis.fmt(b) : `${Math.round(b / 1024 ** 2).toLocaleString(numberLocale)} ${t("МБ")}`);
  const Tip = tipContent<(typeof data)[number]>((p) => stamp(p.t), (p) => [
    { color: "var(--chart-1)", label: t("Занято:"), value: fmtBytes(p.used) },
    ...(p.tempC != null ? [{ color: "var(--warning)", label: t("Температура:"), value: `${p.tempC} °C` }] : []),
  ]);
  return (
    <div className="w-full" data-testid="history-chart" style={{ height }}>
      {/* debounce + стабильный гуттер скролла контейнера предотвращают «дёрганье» вкладки при перерисовке */}
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        <AreaChart data={data} margin={{ top: 12, right: 16, bottom: 0, left: 4 }}>
          <defs>
            <linearGradient id={`hist-${gradId}`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--chart-1)" stopOpacity={0.42} />
              <stop offset="100%" stopColor="var(--chart-1)" stopOpacity={0.03} />
            </linearGradient>
          </defs>
          <Grid />
          <XAxis
            dataKey="t"
            type="number"
            scale="time"
            domain={[start, now]}
            tickFormatter={useXFormat(range)}
            tick={AXIS_TICK}
            className={AXIS_CLASS}
            tickLine={false}
            axisLine={false}
            minTickGap={48}
          />
          <YAxis
            domain={[axis.lo, axis.hi]}
            ticks={axis.ticks}
            tickFormatter={axis.fmt}
            tick={AXIS_TICK}
            className={AXIS_CLASS}
            tickLine={false}
            axisLine={false}
            width={64}
          />
          <RTooltip cursor={{ stroke: "var(--chart-1)", strokeOpacity: 0.3 }} content={<Tip />} />
          <Area
            type="monotone"
            dataKey="used"
            stroke="var(--chart-1)"
            strokeWidth={2}
            fill={`url(#hist-${gradId})`}
            dot={false}
            activeDot={{ r: 4, fill: "var(--chart-1)", stroke: "var(--background)", strokeWidth: 2 }}
            isAnimationActive={false}
          />
          {/* последний замер — точкой: видно, где заканчивается ряд */}
          {last && <ReferenceDot x={last.t} y={last.used} r={4} fill="var(--chart-1)" stroke="var(--background)" strokeWidth={2} isFront />}
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}
