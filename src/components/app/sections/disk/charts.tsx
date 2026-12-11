"use client";

// Графики вкладки диска: история занятости/температуры/ресурса/секторов,
// живая скорость чтения-записи и плитки метрик SMART.

import { t, numberLocale } from "@/lib/i18n";

import { useId } from "react";
import { cn } from "@/lib/utils";
import { TEMP_CRIT, TEMP_WARN } from "@/lib/levels";
import { Area, AreaChart, CartesianGrid, ComposedChart, Line, LineChart, ReferenceLine, ResponsiveContainer, Tooltip as RTooltip, XAxis, YAxis } from "recharts";
import type { ActivityPoint, HistoryPoint } from "@/lib/types";

export type Range = "day" | "week" | "month";
// ─────────────── Графики температуры и ресурса (история) ───────────────

export function TempHistoryChart({ points, range, height = 220 }: { points: HistoryPoint[]; range: Range; height?: number }) {
  const gradId = useId().replace(/[:]/g, "");
  const data = points.map((p) => ({ t: p.t, c: p.tempC ?? null }));
  const max = Math.max(45, ...data.filter((p) => p.c != null).map((p) => p.c as number)) + 5;
  const fmtX = (t: number) =>
    range === "day"
      ? new Date(t).toLocaleTimeString(numberLocale, { hour: "2-digit", minute: "2-digit" })
      : new Date(t).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" });
  return (
    <div className="w-full" data-testid="temp-history-chart" style={{ height }}>
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        <AreaChart data={data} margin={{ top: 8, right: 8, bottom: 0, left: 4 }}>
          <defs>
            <linearGradient id={`temp-${gradId}`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--warning)" stopOpacity={0.35} />
              <stop offset="100%" stopColor="var(--warning)" stopOpacity={0.02} />
            </linearGradient>
          </defs>
          <CartesianGrid strokeDasharray="3 3" stroke="currentColor" className="text-border" vertical={false} />
          <XAxis dataKey="t" type="number" scale="time" domain={["dataMin", "dataMax"]} tickFormatter={fmtX} tick={{ fontSize: 11, fill: "currentColor" }} className="text-muted-foreground" tickLine={false} axisLine={false} minTickGap={40} />
          {/* снизу не ноль, а чуть ниже минимума данных: иначе линия температуры лежит на дне */}
          <YAxis
            domain={[(min: number) => Math.max(0, Math.floor((min - 5) / 5) * 5), max]}
            tickFormatter={(c: number) => `${c}°`}
            tick={{ fontSize: 11, fill: "currentColor" }}
            className="text-muted-foreground"
            tickLine={false}
            axisLine={false}
            width={40}
          />
          {/* пороги нормы: 45 °C — верх нормы, 56 °C — перегрев */}
          <ReferenceLine y={TEMP_WARN} stroke="var(--warning)" strokeDasharray="4 4" strokeOpacity={0.5} />
          <ReferenceLine y={TEMP_CRIT} stroke="var(--destructive)" strokeDasharray="4 4" strokeOpacity={0.5} />
          <RTooltip
            cursor={{ stroke: "var(--warning)", strokeOpacity: 0.3 }}
            content={({ active, payload }) => {
              if (!active || !payload?.length) return null;
              const p = payload[0].payload as { t: number; c: number | null };
              if (p.c == null) return null;
              return (
                <div className="rounded-lg border border-border bg-popover px-3 py-2 text-xs shadow-xl">
                  <div className="font-medium">{fmtX(p.t)}  · {new Date(p.t).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" })}</div>
                  <div className="mt-1 text-muted-foreground">{t("Температура:")}{" "}<span className="font-semibold text-warning">{p.c} °C</span></div>
                </div>
              );
            }}
          />
          <Area type="monotone" dataKey="c" stroke="var(--warning)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" fill={`url(#temp-${gradId})`} dot={false} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4, fill: "var(--warning)" }} />
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}
export function LifeHistoryChart({ points, range, height = 200 }: { points: HistoryPoint[]; range: Range; height?: number }) {
  const data = points.map((p) => ({ t: p.t, l: p.lifeP ?? null }));
  const fmtX = (t: number) =>
    range === "day"
      ? new Date(t).toLocaleTimeString(numberLocale, { hour: "2-digit", minute: "2-digit" })
      : new Date(t).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" });
  return (
    <div className="w-full" data-testid="life-history-chart" style={{ height }}>
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        <AreaChart data={data} margin={{ top: 8, right: 8, bottom: 0, left: 4 }}>
          <defs>
            <linearGradient id="life-hist" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--success)" stopOpacity={0.3} />
              <stop offset="100%" stopColor="var(--success)" stopOpacity={0.02} />
            </linearGradient>
          </defs>
          <CartesianGrid strokeDasharray="3 3" stroke="currentColor" className="text-border" vertical={false} />
          <XAxis dataKey="t" type="number" scale="time" domain={["dataMin", "dataMax"]} tickFormatter={fmtX} tick={{ fontSize: 11, fill: "currentColor" }} className="text-muted-foreground" tickLine={false} axisLine={false} minTickGap={40} />
          <YAxis
            domain={[0, 100]}
            tickFormatter={(v: number) => `${v} %`}
            tick={{ fontSize: 11, fill: "currentColor" }}
            className="text-muted-foreground"
            tickLine={false}
            axisLine={false}
            width={44}
          />
          <RTooltip
            cursor={{ stroke: "var(--success)", strokeOpacity: 0.3 }}
            content={({ active, payload }) => {
              if (!active || !payload?.length) return null;
              const p = payload[0].payload as { t: number; l: number | null };
              if (p.l == null) return null;
              return (
                <div className="rounded-lg border border-border bg-popover px-3 py-2 text-xs shadow-xl">
                  <div className="font-medium">{fmtX(p.t)}  · {new Date(p.t).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" })}</div>
                  <div className="mt-1 text-muted-foreground">{t("Остаток ресурса:")}{" "}<span className="font-semibold text-success">{p.l} %</span></div>
                </div>
              );
            }}
          />
          <Area type="monotone" dataKey="l" stroke="var(--success)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" fill="url(#life-hist)" dot={false} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4, fill: "var(--success)" }} />
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}
// ───────────── Здоровье и расход ресурса (история) ───────────────

/** Здоровье диска (сплошная) + расход ресурса (пунктир) на одной шкале 0..100 %. */
export function HealthHistoryChart({ points, range, height = 210 }: { points: HistoryPoint[]; range: Range; height?: number }) {
  const data = points.map((p) => ({
    t: p.t,
    l: p.lifeP ?? null,
    wear: p.lifeP != null ? 100 - p.lifeP : null,
    tempC: p.tempC ?? null,
  }));
  const fmtX = (t: number) =>
    range === "day"
      ? new Date(t).toLocaleTimeString(numberLocale, { hour: "2-digit", minute: "2-digit" })
      : new Date(t).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" });
  return (
    <div data-testid="health-history-chart" className="w-full" style={{ height }}>
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        <ComposedChart data={data} margin={{ top: 8, right: 8, bottom: 0, left: 4 }}>
          <CartesianGrid strokeDasharray="3 3" stroke="currentColor" className="text-border" vertical={false} />
          <XAxis dataKey="t" type="number" scale="time" domain={["dataMin", "dataMax"]} tickFormatter={fmtX} tick={{ fontSize: 11, fill: "currentColor" }} className="text-muted-foreground" tickLine={false} axisLine={false} minTickGap={40} />
          <YAxis domain={[0, 100]} tickFormatter={(v: number) => `${v} %`} tick={{ fontSize: 11, fill: "currentColor" }} className="text-muted-foreground" tickLine={false} axisLine={false} width={44} />
          <RTooltip
            content={({ active, payload }) => {
              if (!active || !payload?.length) return null;
              const p = payload[0].payload as { t: number; l: number | null; wear: number | null; tempC: number | null };
              return (
                <div className="rounded-lg border border-border bg-popover px-3 py-2 text-xs shadow-xl">
                  <div className="font-medium">{fmtX(p.t)}</div>
                  <div className="mt-1 text-muted-foreground">{t("здоровье")}{" "}<span className="font-semibold text-success tabular-nums">{p.l ?? "—"} %</span></div>
                  <div className="text-muted-foreground">{t("износ")}{" "}<span className="font-semibold text-warning tabular-nums">{p.wear ?? "—"} %</span></div>
                  {p.tempC != null && <div className="text-muted-foreground">{t("температура")}{" "}<b className="font-semibold text-foreground tabular-nums">{p.tempC} °C</b></div>}
                </div>
              );
            }}
          />
          <Area type="monotone" dataKey="l" stroke="var(--success)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" fill="var(--success)" fillOpacity={0.08} dot={false} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4, fill: "var(--success)" }} />
          <Line type="monotone" dataKey="wear" stroke="var(--warning)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" strokeDasharray="5 4" dot={false} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4 }} />
        </ComposedChart>
      </ResponsiveContainer>
    </div>
  );
}

// ─────────────── Секторы SMART и плитки метрик (история) ───────────────

/** Многослойный ступенчатый график счётчиков 05/197/198 по записям истории. */
export function SectorHistoryChart({ points, range, height = 180 }: { points: HistoryPoint[]; range: Range; height?: number }) {
  const data = points.map((p) => ({ t: p.t, r: p.realloc ?? null, s: p.pending ?? null, u: p.uncorrect ?? null }));
  const fmtX = (t: number) =>
    range === "day"
      ? new Date(t).toLocaleTimeString(numberLocale, { hour: "2-digit", minute: "2-digit" })
      : new Date(t).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" });
  return (
    <div className="w-full" data-testid="sector-history-chart" style={{ height }}>
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        <LineChart data={data} margin={{ top: 8, right: 8, bottom: 0, left: 4 }}>
          <CartesianGrid strokeDasharray="3 3" stroke="currentColor" className="text-border" vertical={false} />
          <XAxis dataKey="t" type="number" scale="time" domain={["dataMin", "dataMax"]} tickFormatter={fmtX} tick={{ fontSize: 11, fill: "currentColor" }} className="text-muted-foreground" tickLine={false} axisLine={false} minTickGap={40} />
          <YAxis domain={["auto", "auto"]} allowDecimals={false} tick={{ fontSize: 11, fill: "currentColor" }} className="text-muted-foreground" tickLine={false} axisLine={false} width={36} />
          <RTooltip
            cursor={{ stroke: "var(--muted-foreground)", strokeOpacity: 0.3 }}
            content={({ active, payload }) => {
              if (!active || !payload?.length) return null;
              const d = payload[0].payload as { t: number; r: number | null; s: number | null; u: number | null };
              return (
                <div className="rounded-lg border border-border bg-popover px-3 py-2 text-xs shadow-xl">
                  <div className="font-medium">{fmtX(d.t)}  · {new Date(d.t).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" })}</div>
                  <div className="mt-1 text-muted-foreground">{t("Переназначенные:")}{" "}<span className="font-semibold text-destructive tabular-nums">{d.r ?? "—"}</span></div>
                  <div className="text-muted-foreground">{t("Нестабильные:")}{" "}<span className="font-semibold text-warning tabular-nums">{d.s ?? "—"}</span></div>
                  <div className="text-muted-foreground">{t("Неисправимые:")}{" "}<span className="font-semibold text-info tabular-nums">{d.u ?? "—"}</span></div>
                </div>
              );
            }}
          />
          <Line type="monotone" dataKey="r" stroke="var(--destructive)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" dot={false} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4 }} />
          <Line type="monotone" dataKey="s" stroke="var(--warning)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" dot={false} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4 }} />
          <Line type="monotone" dataKey="u" stroke="var(--info)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" dot={false} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4 }} />
        </LineChart>
      </ResponsiveContainer>
    </div>
  );
}

/** Число со знаком для дельт: «+3», «0», «−2». */
export function signedNum(n: number): string {
  return `${n > 0 ? "+" : ""}${n.toLocaleString(numberLocale)}`;
}

/** Изменение серии за видимый период: «+12 ч» / «без изменений»; null при <2 точек. */
export function signedDelta(arr: { v: number }[], fmt: (d: number) => string, badOnGrow = false): { text: string; bad: boolean } | null {
  if (arr.length < 2) return null;
  const d = arr.at(-1)!.v - arr[0].v;
  if (d === 0) return { text: t("без изменений"), bad: false };
  return { text: fmt(d), bad: badOnGrow && d > 0 };
}

/** Плитка метрики SMART: значение (+дельта за период) и мини-спарклайн серии. */
export function AttrTile({ id, label, value, points, valueColor, delta }: { id: string; label: string; value: string; points: { t: number; v: number }[]; valueColor?: string; delta?: { text: string; bad: boolean } | null }) {
  return (
    <div id={id} className="min-w-0 rounded-xl border border-border bg-card/50 p-3" title={`${label}: ${value}`} data-testid={`${id}`}>
      <div className="truncate text-[10px] uppercase tracking-wide text-muted-foreground/70">{label}</div>
      <div className="mt-0.5 truncate text-base font-bold tabular-nums" style={valueColor ? { color: valueColor } : undefined}>{value}</div>
      {delta && (
        <div className={cn("mt-0.5 truncate text-[10px] tabular-nums", delta.bad ? "font-medium text-destructive" : "text-muted-foreground/70")} title={delta.text}>
          {delta.text}
        </div>
      )}
      <div className="mt-1 h-9 w-full" data-testid={`${id}-spark`}>
        {points.length >= 2 ? (
          <ResponsiveContainer width="100%" height="100%" debounce={200}>
            <LineChart data={points} margin={{ top: 4, right: 2, bottom: 0, left: 2 }}>
              <XAxis dataKey="t" type="number" scale="time" domain={["dataMin", "dataMax"]} hide />
              <YAxis domain={["auto", "auto"]} hide />
              <Line type="monotone" dataKey="v" stroke={valueColor ?? "var(--muted-foreground)"} strokeWidth={1.5} strokeLinecap="round" strokeLinejoin="round" dot={false} animationDuration={450} animationEasing="ease-out" activeDot={{ r: 3, fill: valueColor ?? "var(--foreground)" }} />
            </LineChart>
          </ResponsiveContainer>
        ) : (
          // одна точка или пусто: пунктирная база с цветной отметкой вместо пустого холста
          <div className="flex h-full items-end gap-2 border-b border-dashed border-muted-foreground/25 pb-1.5">
            <span className="h-1.5 w-1.5 rounded-full" style={{ background: valueColor ?? "var(--muted-foreground)" }} />
            <span className="text-[10px] leading-none text-muted-foreground/50">{t("мало данных")}</span>
          </div>
        )}
      </div>
    </div>
  );
}
// ─────────────── Живой график скорости чтения/записи ───────────────

export function fmtRate(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "0 " + t("КБ/с");
  if (bps < 1024 * 1024) return `${(bps / 1024).toFixed(0)} ${t("КБ/с")}`;
  if (bps < 1024 * 1024 * 1024) return `${(bps / 1024 / 1024).toFixed(1)} ${t("МБ/с")}`;
  return `${(bps / 1024 / 1024 / 1024).toFixed(2)} ${t("ГБ/с")}`;
}

export function ActivityChart({ points, height = 116 }: { points: ActivityPoint[]; height?: number }) {
  const gradId = useId().replace(/[^a-zA-Z0-9]/g, "");
  const data = points.map((p) => ({
    t: p.t,
    r: p.r / 1024 ** 2,
    w: p.w / 1024 ** 2,
    u: p.u,
  }));
  const fmtX = (t: number) => new Date(t).toLocaleTimeString(numberLocale, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  return (
    <div className="w-full" data-testid="activity-chart" style={{ height }}>
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        {/* чтение — синее, запись — зелёная, с мягкой заливкой под линией;
            пунктир — нагрузка диска в % (правая ось 0–100).
            именно ComposedChart: Area внутри LineChart recharts молча игнорирует */}
        <ComposedChart data={data} margin={{ top: 6, right: 2, bottom: 0, left: 4 }}>
          <defs>
            <linearGradient id={`act-r-${gradId}`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--info)" stopOpacity={0.28} />
              <stop offset="100%" stopColor="var(--info)" stopOpacity={0.02} />
            </linearGradient>
            <linearGradient id={`act-w-${gradId}`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--success)" stopOpacity={0.28} />
              <stop offset="100%" stopColor="var(--success)" stopOpacity={0.02} />
            </linearGradient>
          </defs>
          <CartesianGrid strokeDasharray="3 3" stroke="currentColor" className="text-border" vertical={false} />
          <XAxis
            dataKey="t"
            type="number"
            scale="time"
            domain={[() => Date.now() - 3_600_000, () => Date.now()]}
            tickFormatter={fmtX}
            tick={{ fontSize: 10, fill: "currentColor" }}
            className="text-muted-foreground"
            tickLine={false}
            axisLine={false}
            minTickGap={36}
          />
          <YAxis yAxisId="speed" domain={[0, "auto"]} hide />
          <YAxis
            yAxisId="usage"
            orientation="right"
            domain={[0, 100]}
            width={34}
            ticks={[0, 50, 100]}
            tick={{ fontSize: 10, fill: "currentColor" }}
            tickFormatter={(v: number) => `${v}%`}
            tickLine={false}
            axisLine={false}
            className="text-muted-foreground/70"
          />
          <RTooltip
            content={({ active, payload }) => {
              if (!active || !payload?.length) return null;
              const p = payload[0].payload as { t: number; r: number; w: number; u?: number };
              return (
                <div className="rounded-lg border border-border bg-popover px-3 py-2 text-xs shadow-xl">
                  <div className="font-medium">{fmtX(p.t)}</div>
                  <div className="mt-1 text-muted-foreground">{t("чтение")}{" "}<span className="font-semibold text-foreground">{p.r.toFixed(2)} {t("МБ/с")}</span></div>
                  <div className="text-muted-foreground">{t("запись")}{" "}<span className="font-semibold text-foreground">{p.w.toFixed(2)} {t("МБ/с")}</span></div>
                  {p.u != null && (
                    <div className="text-muted-foreground">{t("нагрузка")}{" "}<span className="font-semibold text-foreground">{Math.round(p.u)}%</span></div>
                  )}
                </div>
              );
            }}
          />
          {/* морф-анимация ~450мс: новое обновление данных перетекает плавно, а не прыгает */}
          <Area yAxisId="speed" type="monotone" dataKey="w" stroke="var(--success)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" fill={`url(#act-w-${gradId})`} dot={false} connectNulls animationDuration={450} animationEasing="ease-out" />
          <Area yAxisId="speed" type="monotone" dataKey="r" stroke="var(--info)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" fill={`url(#act-r-${gradId})`} dot={false} connectNulls animationDuration={450} animationEasing="ease-out" />
          {/* нагрузка — жёлтый пунктир, как штрих в легенде */}
          <Line yAxisId="usage" type="monotone" dataKey="u" stroke="var(--warning)" strokeWidth={1.5} strokeLinecap="round" strokeDasharray="5 4" dot={false} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4, fill: "var(--warning)" }} />
        </ComposedChart>
      </ResponsiveContainer>
    </div>
  );
}
