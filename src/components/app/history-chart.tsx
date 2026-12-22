"use client";
// История занятого места: одна ось (ГБ/ТБ с круглыми делениями), время — ровно
// выбранный период (окно неподвижно, как у графика «Текущая нагрузка»), линия
// доведена до обоих краёв. Ось времени скрыта — период и так выбран кнопкой.
// Ось, сетка и подсказка общие с графиками вкладки диска (sections/disk/charts).
import { t, numberLocale } from "@/lib/i18n";
import { useId } from "react";
import { Area, AreaChart, ReferenceDot, ResponsiveContainer, Tooltip as RTooltip, XAxis, YAxis } from "recharts";
import { AXIS_CLASS, AXIS_TICK, byteAxis, Grid, stamp, tipContent, useRangeDraw } from "./sections/disk/charts";
import type { HistoryPoint } from "@/lib/types";

type Range = "hour" | "day" | "week" | "month";
const RANGE_MS: Record<Range, number> = { hour: 3_600_000, day: 86_400_000, week: 7 * 86_400_000, month: 30 * 86_400_000 };
const GIB = 1024 ** 3;

export function HistoryChart({ points, range, height = 260 }: { points: HistoryPoint[]; range: Range; height?: number }) {
  const gradId = useId().replace(/[^a-zA-Z0-9]/g, "");
  // смена периода: новая линия прорисовывается слева направо (useRangeDraw),
  // recharts-морфинг путей выключен — живые обновления данных не анимируются
  const wrapRef = useRangeDraw(range);
  // окно времени: ровно выбранный период — левый край «сейчас − период», правый «сейчас»;
  // линия продлевается до обоих краёв окна, как у графика активности
  const now = Date.now();
  const from = now - RANGE_MS[range];
  const visible = points.filter((p) => p.t >= from);
  const [lo, hi] = visible.length
    ? [Math.min(...visible.map((p) => p.used)), Math.max(...visible.map((p) => p.used))]
    : [0, 1024 ** 3];
  const axis = byteAxis(lo, hi);
  const last = visible[visible.length - 1];
  const data = (() => {
    const rows = visible.map((p) => ({ t: p.t, used: p.used, tempC: p.tempC ?? null }));
    if (!rows.length) return rows;
    if (rows[0].t > from) rows.unshift({ t: from, used: rows[0].used, tempC: null });
    rows.push({ t: now, used: rows[rows.length - 1].used, tempC: rows[rows.length - 1].tempC });
    return rows;
  })();
  const fmtBytes = (b: number) => (b >= GIB ? axis.fmt(b) : `${Math.round(b / 1024 ** 2).toLocaleString(numberLocale)} ${t("МБ")}`);
  const Tip = tipContent<(typeof data)[number]>((p) => stamp(p.t), (p) => [
    { color: "var(--chart-1)", label: t("Занято:"), value: fmtBytes(p.used) },
    ...(p.tempC != null ? [{ color: "var(--warning)", label: t("Температура:"), value: `${p.tempC} °C` }] : []),
  ]);
  return (
    <div className="w-full" data-testid="history-chart" style={{ height }} ref={wrapRef}>
      {/* debounce + стабильный гуттер скролла контейнера предотвращают «дёрганье» вкладки при перерисовке */}
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        {/* без key=range: график НЕ перемонтируется (нет мерцания), данные меняются
            мгновенно, переход периода — прорисовка новой линии (useRangeDraw) */}
        <AreaChart data={data} margin={{ top: 12, right: 16, bottom: 0, left: 4 }}>
          <defs>
            <linearGradient id={`hist-${gradId}`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--chart-1)" stopOpacity={0.42} />
              <stop offset="100%" stopColor="var(--chart-1)" stopOpacity={0.03} />
            </linearGradient>
          </defs>
          <Grid />
          <XAxis dataKey="t" type="number" scale="time" domain={[from, now]} allowDataOverflow hide />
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
