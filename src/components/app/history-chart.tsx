"use client";

import { t, numberLocale } from "@/lib/i18n";

import { useId } from "react";
import { Area, AreaChart, CartesianGrid, Line, ResponsiveContainer, Tooltip as RTooltip, XAxis, YAxis } from "recharts";
import type { HistoryPoint } from "@/lib/types";

export function HistoryChart({ points, range, height = 260 }: { points: HistoryPoint[]; range: "day" | "week" | "month"; height?: number }) {
  const gradId = useId().replace(/[:]/g, "");

  const hasTemp = points.some((p) => p.tempC != null);
  const data = points.map((p) => ({
    t: p.t,
    v: p.used / 1024 ** 3,
    c: p.tempC ?? null,
  }));

  const fmtX = (t: number) =>
    range === "day"
      ? new Date(t).toLocaleTimeString(numberLocale, { hour: "2-digit", minute: "2-digit" })
      : new Date(t).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" });

  const fmtY = (gb: number) => {
    if (gb >= 1024) {
      const tb = gb / 1024;
      return t("{v1} ТБ", { v1: (tb.toFixed(tb >= 100 ? 1 : 2)) });
    }
    return gb >= 10 ? t("{v1} ГБ", { v1: (Math.round(gb)) }) : t("{v1} ГБ", { v1: (gb.toFixed(1)) });
  };

  return (
    <div className="w-full" data-testid="history-chart" style={{ height }}>
      {/* debounce + стабильный гуттер скролла контейнера предотвращают «дёрганье» вкладки при перерисовке */}
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        <AreaChart data={data} margin={{ top: 8, right: hasTemp ? 8 : 8, bottom: 0, left: 4 }}>
          <defs>
            <linearGradient id={`hist-${gradId}`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--chart-1)" stopOpacity={0.4} />
              <stop offset="100%" stopColor="var(--chart-1)" stopOpacity={0.02} />
            </linearGradient>
          </defs>
          <CartesianGrid strokeDasharray="3 3" stroke="currentColor" className="text-border" vertical={false} />
          <XAxis
            dataKey="t"
            type="number"
            scale="time"
            domain={["dataMin", "dataMax"]}
            tickFormatter={fmtX}
            tick={{ fontSize: 11, fill: "currentColor" }}
            className="text-muted-foreground"
            tickLine={false}
            axisLine={false}
            minTickGap={40}
          />
          <YAxis
            yAxisId="gb"
            tickFormatter={fmtY}
            tick={{ fontSize: 11, fill: "currentColor" }}
            className="text-muted-foreground"
            tickLine={false}
            axisLine={false}
            width={56}
            domain={["auto", "auto"]}
          />
          {hasTemp && (
            <YAxis
              yAxisId="temp"
              orientation="right"
              tickFormatter={(c: number) => `${c}°`}
              tick={{ fontSize: 11, fill: "currentColor" }}
              className="text-muted-foreground"
              tickLine={false}
              axisLine={false}
              width={34}
              domain={[0, 90]}
            />
          )}
          <RTooltip
            cursor={{ stroke: "var(--chart-1)", strokeOpacity: 0.3 }}
            content={({ active, payload }) => {
              if (!active || !payload?.length) return null;
              const p = payload[0].payload as { t: number; v: number; c: number | null };
              return (
                <div className="rounded-lg border border-border bg-popover px-3 py-2 text-xs shadow-xl">
                  <div className="font-medium">{fmtX(p.t)}  · {new Date(p.t).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" })}</div>
                  <div className="mt-1 text-muted-foreground">{t("Занято:")}{" "}<span className="font-semibold text-foreground">{fmtY(p.v)}</span></div>
                  {p.c != null && (
                    <div className="text-muted-foreground">{t("Температура:")}{" "}<span className="font-semibold text-warning">{p.c} °C</span></div>
                  )}
                </div>
              );
            }}
          />
          <Area yAxisId="gb" type="monotone" dataKey="v" stroke="var(--chart-1)" strokeWidth={2} fill={`url(#hist-${gradId})`} dot={false} activeDot={{ r: 4, fill: "var(--chart-1)" }} isAnimationActive={false} />
          {hasTemp && (
            <Line yAxisId="temp" type="monotone" dataKey="c" stroke="var(--warning)" strokeWidth={1.6} dot={false} connectNulls isAnimationActive={false} />
          )}
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}
