"use client";
// Графики вкладки диска: история занятости/температуры/ресурса/секторов,
// живая скорость чтения-записи и плитки метрик SMART.
import { t, numberLocale } from "@/lib/i18n";
import { useEffect, useId, useRef } from "react";
import { cn } from "@/lib/utils";
import { TEMP_CRIT, TEMP_WARN } from "@/lib/levels";
import { Area, AreaChart, CartesianGrid, ComposedChart, Line, LineChart, ReferenceArea, ReferenceDot, ReferenceLine, ResponsiveContainer, Tooltip as RTooltip, XAxis, YAxis } from "recharts";
import type { ActivityPoint, HistoryPoint } from "@/lib/types";

export type Range = "hour" | "day" | "week" | "month";
/** Живое окно графиков активности: 5 минут. Ось привязана к последнему замеру
    службы и сдвигается только когда приходят новые точки — между опросами
    ни один график не перерисовывается (экономия батареи на слабых системах). */
export const ACTIVITY_WINDOW_MS = 5 * 60_000;
export const ACTIVITY_POLL_MS = 1000;
/** Единые периоды графиков диска: 24 часа / 7 дней / 30 дней. */
export const RANGE_MS: Record<Range, number> = { hour: 3_600_000, day: 86_400_000, week: 7 * 86_400_000, month: 30 * 86_400_000 };

/**
 * и смена фильтра/появление живого графика: новая линия прорисовывается
 * слева направо, заливка плавно проявляется (400 мс).
 * Recharts-морфинг путей убран (пользователь дважды просил его убрать) —
 * мгновенная подмена данных + аккуратная прорисовка; живые обновления данных
 * не анимируются, только смена фильтра или первое появление графика.
 * Уважает prefers-reduced-motion.
 */
export function useRangeDraw(trigger: unknown, animateInitial = false) {
  const ref = useRef<HTMLDivElement>(null);
  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false;
      // при первом рендере анимируем только по явному запросу (живые графики
      // активности) и только когда данные уже есть
      if (!(animateInitial && trigger)) return;
    }
    if (!trigger) return;
    const root = ref.current;
    if (!root || typeof root.animate !== "function") return;
    if (typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    if (typeof document !== "undefined" && document.documentElement.classList.contains("dw-no-anim")) return;
    // ждём, пока Recharts отрисует пути (ResponsiveContainer меряет размер
    // через ResizeObserver — на первом кадре SVG может быть ещё пуст)
    let tries = 0;
    let raf = 0;
    const run = () => {
      const paths = root.querySelectorAll<SVGPathElement>(".recharts-area-curve, .recharts-line-curve");
      if (!paths.length && tries++ < 60) {
        raf = requestAnimationFrame(run);
        return;
      }
      paths.forEach((p) => {
        if (typeof p.getTotalLength !== "function") return;
        const len = p.getTotalLength();
        if (!len) return;
        const anim = p.animate(
          [
            { strokeDasharray: `${len}`, strokeDashoffset: `${len}` },
            { strokeDasharray: `${len}`, strokeDashoffset: "0" },
          ],
          { duration: 400, easing: "cubic-bezier(0.22, 0.61, 0.36, 1)" },
        );
        const clear = () => {
          p.style.strokeDasharray = "";
          p.style.strokeDashoffset = "";
        };
        anim.onfinish = clear;
        anim.oncancel = clear;
      });
      root.querySelectorAll<SVGGraphicsElement>(".recharts-area-area").forEach((p) => {
        p.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 360, easing: "ease-out" });
      });
    };
    raf = requestAnimationFrame(run);
    return () => cancelAnimationFrame(raf);
  }, [trigger, animateInitial]);
  return ref;
}

// ─────────────── Общие элементы графиков ───────────────

type TimedValue = { t: number; v: number };
export type TipRow = { color: string; label: string; value: string };

/** подписи осей всех графиков — одного размера и цвета */
export const AXIS_TICK = { fontSize: 11, fill: "currentColor" } as const;
export const AXIS_CLASS = "text-muted-foreground";

/** сетка: только горизонтальные пунктиры — вертикальные линии на живой оси мельтешат */
export function Grid() {
  return <CartesianGrid strokeDasharray="3 3" stroke="currentColor" className="text-border" vertical={false} />;
}

/** Формат подписи оси времени: для суток — часы:минуты, для длинных рядов — число.месяц. */
export function useXFormat(range: Range): (ms: number) => string {
  return (ms: number) => {
    const d = new Date(ms);
    return range === "day" || range === "hour"
      ? d.toLocaleTimeString(numberLocale, { hour: "2-digit", minute: "2-digit" })
      : d.toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" });
  };
}

/** Отметка времени в подсказке: дата · время. */
export function stamp(ms: number): string {
  const d = new Date(ms);
  return `${d.toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" })} · ${d.toLocaleTimeString(numberLocale, { hour: "2-digit", minute: "2-digit" })}`;
}

/** Карточка подсказки: время замера и цветные строки серий (общая для всех графиков). */
export function ChartTip({ title, rows }: { title: string; rows: TipRow[] }) {
  if (!rows.length) return null;
  return (
    <div className="rounded-lg border border-border bg-popover px-3 py-2 text-xs shadow-xl">
      <div className="mb-1 font-medium tabular-nums">{title}</div>
      {rows.map((r) => (
        <div key={r.label} className="flex items-center justify-between gap-5 leading-5 text-muted-foreground">
          <span className="inline-flex items-center gap-1.5">
            <span aria-hidden className="h-1.5 w-1.5 shrink-0 rounded-full" style={{ backgroundColor: r.color }} />
            {r.label}
          </span>
          <span className="font-semibold tabular-nums text-foreground">{r.value}</span>
        </div>
      ))}
    </div>
  );
}

type TipProps<T> = { active?: boolean; payload?: Array<{ payload?: T }> };

/** Содержимое подсказки recharts из активной точки: заголовок и ряды серий. */
export function tipContent<T extends object>(title: (p: T) => string, rows: (p: T) => TipRow[]) {
  function Tip({ active, payload }: TipProps<T>) {
    const p = payload?.[0]?.payload;
    return active && p ? <ChartTip title={title(p)} rows={rows(p)} /> : null;
  }
  return Tip;
}

/** Круглый шаг делений (1 / 2 / 2.5 / 5 · 10ⁿ), чтобы на диапазон пришлось 3–5 интервалов. */
export function niceStep(span: number, target = 4): number {
  const raw = span / target;
  if (!(raw > 0)) return 1;
  const pow = 10 ** Math.floor(Math.log10(raw));
  for (const m of [1, 2, 2.5, 5, 10]) if (m * pow >= raw) return m * pow;
  return 10 * pow;
}

/** Шаг делений оси занятого места: 1 / 2 / 5 · 10ⁿ в выбранной единице — только
    круглые подписи («300 · 302 · 304 ГБ»), без автоматических «301,4 ГБ». */
function byteStep(raw: number): number {
  if (!(raw > 0)) return 1;
  const pow = 10 ** Math.floor(Math.log10(raw));
  for (const m of [1, 2, 5, 10]) if (m * pow >= raw) return m * pow;
  return 10 * pow;
}
const GIB = 1024 ** 3;
const TIB = 1024 ** 4;
/** Шкала занятого места: одна единица (ГБ, от терабайта — ТБ) и круглые деления.
    Деления считаются в единицах шкалы, а не в байтах: шаг ~0,2 ГБ при байтовых
    границах давал миллиарды итераций цикла — RangeError «Invalid array length»
    и мгновенное падение вкладки «История» (2.7.3). */
export function byteAxis(min: number, max: number): { lo: number; hi: number; ticks: number[]; fmt: (b: number) => string } {
  const inTb = Math.max(min, max) >= TIB;
  const unit = inTb ? TIB : GIB;
  const minU = Math.min(min, max) / unit;
  const maxU = Math.max(min, max) / unit;
  const step = byteStep(Math.max(maxU - minU, 0));
  let lo = Math.floor(minU / step) * step;
  let hi = Math.ceil(maxU / step) * step;
  // не меньше четырёх делений — иначе линия лежит на верхней или нижней кромке
  while ((hi - lo) / step < 4) {
    lo -= step;
    hi += step;
  }
  const ticks: number[] = [];
  // страховка: конечный шаг и предел числа делений — никакие данные не должны вешать рендер
  if (Number.isFinite(step) && step > 0 && Number.isFinite(lo) && Number.isFinite(hi)) {
    for (let v = lo; v <= hi + 1 && ticks.length < 40; v += step) ticks.push(v);
  }
  const digits = step >= 1 ? 0 : Math.min(2, Math.ceil(-Math.log10(step)));
  const fmt = (b: number) => `${(b / unit).toLocaleString(numberLocale, { maximumFractionDigits: digits })} ${t(inTb ? "ТБ" : "ГБ")}`;
  // наружу — обратно в байты: HistoryChart использует lo/hi/ticks как domain/ticks оси в байтах
  return { lo: lo * unit, hi: hi * unit, ticks: ticks.map((v) => v * unit), fmt };
}
// ─────────────── График температуры (история) ───────────────

/** Температура носителя по записям истории; пороги нормы — пунктиром, последняя точка — маркером. */
export function TempHistoryChart({ points, range, temps, height = 220 }: { points: HistoryPoint[]; range: Range; temps?: { t: number; v: number }[]; height?: number }) {
  // смена периода: новая линия прорисовывается слева направо (см. useRangeDraw)
  const wrapRef = useRangeDraw(range);
  const daily = range === "week" || range === "month";
  // окно ровно на выбранный период (как у графика активности): левый край —
  // «сейчас − период», правый — «сейчас». За сутки — исходные записи истории
  // и плотные сэмплы; за 7/30 дней — средняя температура за каждый локальный
  // день (иначе сотни точек сливаются в «кашу»).
  const now = Date.now();
  const from = now - RANGE_MS[range];
  type TempPt = { t: number; c: number | null; avg?: boolean };
  const data = (() => {
    const mm = new Map<number, number | null>();
    for (const p of points) {
      if (p.t < from) continue;
      const v = p.tempC ?? null;
      const prev = mm.get(p.t);
      if (prev == null || v != null) mm.set(p.t, v);
    }
    for (const p of temps ?? []) {
      if (p.t < from) continue;
      const prev = mm.get(p.t);
      if (prev == null) mm.set(p.t, p.v);
    }
    const m = [...mm].map(([t, c]) => ({ t, c })).sort((a, b) => a.t - b.t);
    if (!m.length) return [] as TempPt[];
    if (!daily) {
      const out: TempPt[] = [...m];
      if (out[0].t > from) out.unshift({ t: from, c: out[0].c });
      out.push({ t: now, c: out[out.length - 1].c });
      return out;
    }
    // локальные календарные сутки: сумма/количество непустых значений
    const buckets = new Map<string, { y: number; mo: number; d: number; sum: number; n: number }>();
    for (const p of m) {
      if (p.c == null) continue;
      const d = new Date(p.t);
      const key = `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`;
      let b = buckets.get(key);
      if (!b) {
        b = { y: d.getFullYear(), mo: d.getMonth(), d: d.getDate(), sum: 0, n: 0 };
        buckets.set(key, b);
      }
      b.sum += p.c;
      b.n += 1;
    }
    const out: TempPt[] = [...buckets.values()].map((b) => {
      const noon = new Date(b.y, b.mo, b.d, 12, 0, 0, 0).getTime();
      return { t: Math.min(now, Math.max(from, noon)), c: Math.round((b.sum / b.n) * 10) / 10, avg: true };
    });
    out.sort((a, b) => a.t - b.t);
    return out;
  })();
  const vals = data.flatMap((p) => (p.c == null ? [] : [p.c]));
  if (!vals.length) return null;
  // Шкала всегда показывает все три зоны (норма / тепло / перегрев): сверху
  // оставляем запас под красную зону, даже если реальные температуры низкие.
  const zoneColor = (v: number) => (v >= TEMP_CRIT ? "var(--destructive)" : v >= TEMP_WARN ? "var(--warning)" : "var(--success)");
  let lo = Math.max(0, Math.floor((Math.min(...vals) - 3) / 5) * 5);
  let hi = Math.max(Math.ceil((Math.max(...vals) + 3) / 5) * 5, Math.ceil((TEMP_CRIT + 10) / 5) * 5);
  const tickStep = hi - lo > 30 ? 10 : 5;
  lo = Math.max(0, Math.floor(lo / tickStep) * tickStep);
  hi = Math.ceil(hi / tickStep) * tickStep;
  // не меньше четырёх делений — иначе линия лежит на верхней или нижней кромке
  while ((hi - lo) / tickStep < 4) hi += tickStep;
  const ticks: number[] = [];
  for (let v = lo; v <= hi; v += tickStep) ticks.push(v);

  // Раскраска линии по зонам: разбиваем отрезки в точках пересечения порогов
  // 45 и 56 °C (линейная интерполяция) и ведём три отдельные серии — каждая
  // рисует только свои участки; на границе зон точки общие, линия не рвётся.
  // Так цвет меняется ровно на отрезке пересечения, а не у всей линии разом.
  type ZoneKey = "g" | "y" | "r";
  type RawPt = { t: number; c: number; avg?: boolean };
  type ZonePt = RawPt & { g: number | null; y: number | null; r: number | null; cut?: boolean };
  const basePts: RawPt[] = [];
  for (const p of data) if (p.c != null) basePts.push({ t: p.t, c: p.c, avg: p.avg });
  const expanded: (RawPt & { cut?: boolean })[] = [];
  for (let i = 0; i < basePts.length; i++) {
    const a = basePts[i];
    if (i === 0) expanded.push(a);
    const b = basePts[i + 1];
    if (!b) break;
    if (a.c !== b.c) {
      const cuts = [TEMP_WARN, TEMP_CRIT]
        .filter((th) => (a.c < th && b.c > th) || (a.c > th && b.c < th))
        .map((th) => ({ th, k: (th - a.c) / (b.c - a.c) }))
        .sort((x, y) => x.k - y.k);
      for (const { th, k } of cuts) expanded.push({ t: a.t + k * (b.t - a.t), c: th, avg: a.avg, cut: true });
    }
    expanded.push(b);
  }
  const series: ZonePt[] = expanded.map((p) => ({ ...p, g: null, y: null, r: null }));
  for (let i = 0; i + 1 < series.length; i++) {
    const a = series[i];
    const b = series[i + 1];
    const mid = (a.c + b.c) / 2;
    const key: ZoneKey = mid >= TEMP_CRIT ? "r" : mid >= TEMP_WARN ? "y" : "g";
    a[key] = a.c;
    b[key] = b.c;
  }
  if (series.length === 1) {
    const k: ZoneKey = series[0].c >= TEMP_CRIT ? "r" : series[0].c >= TEMP_WARN ? "y" : "g";
    series[0][k] = series[0].c;
  }

  const Tip = tipContent<ZonePt>((p) => (p.avg ? new Date(p.t).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" }) : stamp(p.t)), (p) =>
    p.c == null
      ? []
      : [
          {
            color: zoneColor(p.c),
            label: p.avg ? t("Средняя за день") : t("Температура:"),
            value: `${p.c.toLocaleString(numberLocale, { maximumFractionDigits: 1 })} °C`,
          },
        ],
  );
  const last = series[series.length - 1];
  return (
    <div className="w-full" data-testid="temp-history-chart" style={{ height }} ref={wrapRef}>
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        {/* без key={range}: график не перемонтируется; recharts-анимация выключена,
            переход периода — собственная прорисовка линии (useRangeDraw) */}
        <AreaChart data={series} margin={{ top: 10, right: 14, bottom: 0, left: 4 }}>
          <Grid />
          <XAxis dataKey="t" type="number" scale="time" domain={[from, now]} allowDataOverflow hide />
          <YAxis domain={[lo, hi]} ticks={ticks} tickFormatter={(c: number) => `${c}°`} tick={AXIS_TICK} className={AXIS_CLASS} tickLine={false} axisLine={false} width={40} />
          {/* цветные зоны: зелёная — норма (<45°), жёлтая — тёплый диапазон (45-56°), красная — перегрев (≥56°) */}
          <ReferenceArea y1={lo} y2={Math.min(TEMP_WARN, hi)} fill="var(--success)" fillOpacity={0.07} stroke="none" ifOverflow="visible" />
          {TEMP_WARN <= hi && <ReferenceArea y1={TEMP_WARN} y2={Math.min(TEMP_CRIT, hi)} fill="var(--warning)" fillOpacity={0.09} stroke="none" ifOverflow="visible" />}
          {TEMP_CRIT <= hi && <ReferenceArea y1={TEMP_CRIT} y2={hi} fill="var(--destructive)" fillOpacity={0.09} stroke="none" ifOverflow="visible" />}
          {/* пороги нормы: 45 °C — верх нормы, 56 °C — перегрев; показываем те, что попадают в шкалу */}
          {TEMP_WARN <= hi && <ReferenceLine y={TEMP_WARN} stroke="var(--warning)" strokeDasharray="4 4" strokeOpacity={0.45} />}
          {TEMP_CRIT <= hi && <ReferenceLine y={TEMP_CRIT} stroke="var(--destructive)" strokeDasharray="4 4" strokeOpacity={0.55} />}
          <RTooltip cursor={{ stroke: "var(--warning)", strokeOpacity: 0.35, strokeDasharray: "3 3" }} content={<Tip />} />
          {/* мягкая заливка под линией — каждый участок в цвет своей зоны */}
          <Area type="linear" dataKey="g" stroke="var(--success)" strokeWidth={2.25} strokeLinecap="round" strokeLinejoin="round" fill="var(--success)" fillOpacity={0.14} dot={false} connectNulls={false} isAnimationActive={false} activeDot={{ r: 4, fill: "var(--success)", stroke: "var(--background)", strokeWidth: 2 }} />
          <Area type="linear" dataKey="y" stroke="var(--warning)" strokeWidth={2.25} strokeLinecap="round" strokeLinejoin="round" fill="var(--warning)" fillOpacity={0.14} dot={false} connectNulls={false} isAnimationActive={false} activeDot={{ r: 4, fill: "var(--warning)", stroke: "var(--background)", strokeWidth: 2 }} />
          <Area type="linear" dataKey="r" stroke="var(--destructive)" strokeWidth={2.25} strokeLinecap="round" strokeLinejoin="round" fill="var(--destructive)" fillOpacity={0.14} dot={false} connectNulls={false} isAnimationActive={false} activeDot={{ r: 4, fill: "var(--destructive)", stroke: "var(--background)", strokeWidth: 2 }} />
          {daily && series.filter((p) => p.avg && !p.cut).map((p) => (
            <ReferenceDot key={`dot-${p.t}`} x={p.t} y={p.c} r={2.5} fill={zoneColor(p.c)} stroke="var(--background)" strokeWidth={1.5} />
          ))}
          {last?.c != null && <ReferenceDot x={last.t} y={last.c} r={3.5} fill={zoneColor(last.c)} stroke="var(--background)" strokeWidth={2} />}
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}

// ─────────────── Ресурс и износ (история) ───────────────

/** Остаток ресурса (сплошная, с заливкой) + накопленный износ (пунктир) на одной шкале 0..100 %. */
export function HealthHistoryChart({ points, range }: { points: HistoryPoint[]; range: Range }) {
  const fmtX = useXFormat(range);
  const data = points.map((p) => ({
    t: p.t,
    l: p.lifeP ?? null,
    wear: p.lifeP != null ? 100 - p.lifeP : null,
    tempC: p.tempC ?? null,
  }));
  const lifes = data.flatMap((p) => (p.l == null ? [] : [p.l]));
  // ровный ряд не нуждается в высоком холсте — вся информация помещается в одну строку значения
  const flat = lifes.length > 0 && Math.max(...lifes) - Math.min(...lifes) < 0.05;
  const Tip = tipContent<(typeof data)[number]>((p) => stamp(p.t), (p) => [
    { color: "var(--success)", label: t("здоровье"), value: p.l == null ? "—" : `${p.l} %` },
    { color: "var(--warning)", label: t("износ"), value: p.wear == null ? "—" : `${p.wear} %` },
    ...(p.tempC != null ? [{ color: "var(--muted-foreground)", label: t("температура"), value: `${p.tempC} °C` }] : []),
  ]);
  const last = data[data.length - 1];
  return (
    <div data-testid="health-history-chart" className="w-full" style={{ height: flat ? 132 : 210 }}>
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        <ComposedChart data={data} margin={{ top: 10, right: 14, bottom: 0, left: 4 }}>
          <Grid />
          <XAxis dataKey="t" type="number" scale="time" domain={["dataMin", "dataMax"]} tickFormatter={fmtX} tick={AXIS_TICK} className={AXIS_CLASS} tickLine={false} axisLine={false} minTickGap={72} hide />
          <YAxis domain={[0, 100]} ticks={[0, 25, 50, 75, 100]} tickFormatter={(v: number) => `${v} %`} tick={AXIS_TICK} className={AXIS_CLASS} tickLine={false} axisLine={false} width={46} />
          <RTooltip cursor={{ stroke: "var(--muted-foreground)", strokeOpacity: 0.3 }} content={<Tip />} />
          <Area type="monotone" dataKey="l" stroke="var(--success)" strokeWidth={2.25} strokeLinecap="round" strokeLinejoin="round" fill="var(--success)" fillOpacity={0.14} dot={false} connectNulls isAnimationActive animationDuration={400} animationEasing="ease-out" activeDot={{ r: 4, fill: "var(--success)", stroke: "var(--background)", strokeWidth: 2 }} />
          <Line type="monotone" dataKey="wear" stroke="var(--warning)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" strokeDasharray="5 4" dot={false} connectNulls isAnimationActive animationDuration={400} animationEasing="ease-out" activeDot={{ r: 3, fill: "var(--warning)", stroke: "var(--background)", strokeWidth: 2 }} />
          {last?.l != null && <ReferenceDot x={last.t} y={last.l} r={3.5} fill="var(--success)" stroke="var(--background)" strokeWidth={2} />}
        </ComposedChart>
      </ResponsiveContainer>
    </div>
  );
}

// ─────────────── Секторы SMART (история) ───────────────

/** Ступенчатый график счётчиков 05/197/198 по записям истории — счётчики меняются скачками. */
export function SectorHistoryChart({ points, range, height = 180 }: { points: HistoryPoint[]; range: Range; height?: number }) {
  const fmtX = useXFormat(range);
  const wrapRef = useRangeDraw(range);
  const data = points.map((p) => ({ t: p.t, r: p.realloc ?? null, s: p.pending ?? null, u: p.uncorrect ?? null }));
  const maxV = Math.max(0, ...points.flatMap((p) => [p.realloc ?? 0, p.pending ?? 0, p.uncorrect ?? 0]));
  const hi = niceCeil(Math.max(maxV, 4));
  const Tip = tipContent<(typeof data)[number]>((p) => stamp(p.t), (p) => [
    { color: "var(--destructive)", label: t("Переназначенные:"), value: p.r == null ? "—" : String(p.r) },
    { color: "var(--warning)", label: t("Нестабильные:"), value: p.s == null ? "—" : String(p.s) },
    { color: "var(--info)", label: t("Неисправимые:"), value: p.u == null ? "—" : String(p.u) },
  ]);
  return (
    <div className="w-full" data-testid="sector-history-chart" style={{ height }} ref={wrapRef}>
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        <LineChart data={data} margin={{ top: 10, right: 14, bottom: 0, left: 4 }}>
          <Grid />
          <XAxis dataKey="t" type="number" scale="time" domain={["dataMin", "dataMax"]} tickFormatter={fmtX} tick={AXIS_TICK} className={AXIS_CLASS} tickLine={false} axisLine={false} minTickGap={72} hide />
          <YAxis domain={[0, hi]} ticks={[0, hi / 2, hi]} allowDecimals={false} tick={AXIS_TICK} className={AXIS_CLASS} tickLine={false} axisLine={false} width={36} />
          <RTooltip cursor={{ stroke: "var(--muted-foreground)", strokeOpacity: 0.3 }} content={<Tip />} />
          <Line type="monotone" dataKey="r" stroke="var(--destructive)" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" dot={false} connectNulls isAnimationActive={false} activeDot={{ r: 3 }} />
          <Line type="monotone" dataKey="s" stroke="var(--warning)" strokeWidth={2} strokeDasharray="5 4" dot={false} connectNulls isAnimationActive={false} activeDot={{ r: 3 }} />
          <Line type="monotone" dataKey="u" stroke="var(--info)" strokeWidth={2} dot={false} connectNulls isAnimationActive={false} activeDot={{ r: 3 }} />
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

/** Плитка метрики SMART: значение (+дельта за период) и залитый мини-спарклайн серии. */
export function AttrTile({ id, label, value, points, valueColor, delta }: { id: string; label: string; value: string; points: TimedValue[]; valueColor?: string; delta?: { text: string; bad: boolean } | null }) {
  const color = valueColor ?? "var(--muted-foreground)";
  const first = points[0];
  const last = points[points.length - 1];
  // шкала спарклайна — по диапазону серии: счётчики меняются в узких пределах,
  // ось от нуля сделала бы линию горизонтальной
  const lo = points.length ? Math.min(...points.map((p) => p.v)) : 0;
  const hi = points.length ? Math.max(...points.map((p) => p.v)) : 1;
  return (
    <div id={id} className="min-w-0 flex-1 basis-44 rounded-xl border border-border bg-card/50 p-3" data-testid={`${id}`}>
      <div className="truncate text-[10px] uppercase tracking-wide text-muted-foreground/70">{label}</div>
      <div className="mt-0.5 truncate text-base font-bold tabular-nums" style={valueColor ? { color: valueColor } : undefined}>{value}</div>
      {delta && (
        <div className={cn("mt-0.5 truncate text-[10px] tabular-nums", delta.bad ? "font-medium text-destructive" : "text-muted-foreground/70")}>
          {delta.text}
        </div>
      )}
      <div className="mt-2" data-testid={`${id}-spark`}>
        {first && last && points.length >= 2 ? (
          <Sparkline series={points} from={first.t} to={last.t} min={hi > lo ? lo : 0} max={hi > lo ? hi : lo || 1} color={color} height={36} />
        ) : (
          // одна точка или пусто: пунктирная база с цветной отметкой вместо пустого холста
          <div className="flex h-9 items-end gap-2 border-b border-dashed border-muted-foreground/25 pb-1.5">
            <span className="h-1.5 w-1.5 rounded-full" style={{ background: color }} />
            <span className="text-[10px] leading-none text-muted-foreground/50">{t("мало данных")}</span>
          </div>
        )}
      </div>
    </div>
  );
}

// ─────────────── Живые графики активности ───────────────

export function fmtRateParts(bps: number): { value: string; unit: string } {
  if (!Number.isFinite(bps) || bps <= 0) return { value: "0", unit: t("КБ/с") };
  if (bps < 1024 * 1024) return { value: (bps / 1024).toFixed(0), unit: t("КБ/с") };
  if (bps < 1024 * 1024 * 1024) return { value: (bps / 1024 / 1024).toFixed(1), unit: t("МБ/с") };
  return { value: (bps / 1024 / 1024 / 1024).toFixed(2), unit: t("ГБ/с") };
}

export function fmtRate(bps: number): string {
  const p = fmtRateParts(bps);
  return `${p.value} ${p.unit}`;
}

/** Круглый верх шкалы (1 / 2 / 5 · 10ⁿ), не ниже заданного. */
export function niceCeil(v: number): number {
  const x = Math.max(v, 1e-9);
  const pow = 10 ** Math.floor(Math.log10(x));
  for (const m of [1, 2, 5, 10]) {
    if (m * pow >= x - pow * 1e-9) return m * pow;
  }
  return 10 * pow;
}

/** Оставить окно активности: точки за последние windowMs плюс одна точка
    прямо перед окном — линия входит из-за левого края, без разрывов. */
export function trimActivityWindow<T extends { t: number }>(points: T[], now: number, windowMs: number = ACTIVITY_WINDOW_MS): T[] {
  const cutoff = now - windowMs;
  const first = points.findIndex((p) => p.t >= cutoff);
  if (first === 0) return points;
  if (first < 0) return points.slice(-1);
  return points.slice(first - 1);
}

/** Ряд для спарклайна на окне [from; to]: точки внутри окна, слева — последняя
    точка до окна, справа — «сейчас» со значением последнего замера. Линия
    всегда сплошная и доведена до обоих краёв. */
function windowSeries(points: TimedValue[], from: number, to: number): TimedValue[] {
  const inside: TimedValue[] = [];
  let before: TimedValue | undefined;
  for (const p of points) {
    if (p.t < from) before = p;
    else if (p.t <= to) inside.push(p);
  }
  if (!inside.length && !before) return [{ t: from, v: 0 }, { t: to, v: 0 }];
  const out = before ? [before, ...inside] : inside;
  const last = out[out.length - 1];
  if (to - last.t > 1) out.push({ t: to, v: last.v });
  return out;
}

/** Залитый спарклайн: сплошная линия и мягкий градиент под ней. */
function Sparkline({ series, from, to, min = 0, max, color, height = 52 }: { series: TimedValue[]; from: number; to: number; min?: number; max: number; color: string; height?: number }) {
  const gid = useId().replace(/[^a-zA-Z0-9]/g, "");
  const span = Math.max(1, to - from);
  const range = max - min || 1;
  const x = (t: number) => ((t - from) / span) * 100;
  // небольшой отступ сверху и снизу: линия по краю не режется рамкой
  const y = (v: number) => 96 - Math.min(Math.max((v - min) / range, 0), 1) * 90;
  const line = series.map((p, i) => `${i ? "L" : "M"}${x(p.t).toFixed(2)},${y(p.v).toFixed(2)}`).join(" ");
  const area = `${line} L${x(to).toFixed(2)},100 L${x(series[0].t).toFixed(2)},100 Z`;
  return (
    <svg className="block w-full overflow-hidden" viewBox="0 0 100 100" preserveAspectRatio="none" style={{ height }} aria-hidden>
      <defs>
        <linearGradient id={`spark-${gid}`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor={color} stopOpacity={0.5} />
          <stop offset="70%" stopColor={color} stopOpacity={0.12} />
          <stop offset="100%" stopColor={color} stopOpacity={0.02} />
        </linearGradient>
      </defs>
      <path d={area} fill={`url(#spark-${gid})`} />
      <path d={line} fill="none" stroke={color} strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
    </svg>
  );
}

/** Компактный совмещённый график активности для шапки вкладки диска:
    чтение и запись — пунктирные линии (синяя и зелёная), нагрузка —
    сплошная жёлтая (правая ось 0–100 %). Перерисовывается только вместе с
    новыми замерами: ни таймеров, ни посекундных ре-рендеров. */
export function ActivityMiniChart({ points, height = 96 }: { points: ActivityPoint[]; height?: number }) {
  // первое появление графика с данными прорисовывает линии слева направо
  const wrapRef = useRangeDraw(points.length > 0, true);
  const last = points[points.length - 1];
  if (!last) return <div className="w-full" data-testid="activity-mini-chart" style={{ height }} ref={wrapRef} />;
  const now = last.t;
  const from = now - ACTIVITY_WINDOW_MS;
  const data = points.map((p) => ({ t: p.t, r: p.r / 1024 ** 2, w: p.w / 1024 ** 2, u: p.u }));
  // верх шкалы скорости — круглый: ось перестраивается редко и не дёргается на каждом пике
  const speedMax = niceCeil(Math.max(1, ...data.map((p) => Math.max(p.r, p.w))));
  const fmtX = (ms: number) => new Date(ms).toLocaleTimeString(numberLocale, { hour: "2-digit", minute: "2-digit" });
  // скорость в подсказке — в тех же единицах, что и на оси: МБ/с, а для гигабайтов — ГБ/с
  const fmtMiniRate = (v: number) =>
    v >= 1024
      ? `${(v / 1024).toLocaleString(numberLocale, { maximumFractionDigits: 2 })} ${t("ГБ/с")}`
      : `${v.toLocaleString(numberLocale, { maximumFractionDigits: 1 })} ${t("МБ/с")}`;
  // деления времени — ровно по минутам
  const ticks: number[] = [];
  for (let m = Math.ceil(from / 60_000) * 60_000; m <= now; m += 60_000) ticks.push(m);
  const Tip = tipContent<{ t: number; r: number; w: number; u: number }>((p) => stamp(p.t), (p) => [
    { color: "var(--info)", label: t("чтение"), value: fmtMiniRate(p.r) },
    { color: "var(--success)", label: t("запись"), value: fmtMiniRate(p.w) },
    { color: "var(--warning)", label: t("нагрузка"), value: `${Math.round(p.u ?? 0)} %` },
  ]);
  return (
    <div className="w-full" data-testid="activity-mini-chart" style={{ height }} ref={wrapRef}>
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        <ComposedChart data={data} margin={{ top: 6, right: 0, bottom: 0, left: 0 }}>
          <Grid />
          <XAxis
            dataKey="t"
            type="number"
            scale="time"
            domain={[from, now]}
            allowDataOverflow
            ticks={ticks.length >= 2 ? ticks : [from, now]}
            tickFormatter={fmtX}
            tick={{ ...AXIS_TICK, fontSize: 10 }}
            className={AXIS_CLASS}
            tickLine={false}
            axisLine={false}
            // без подписей внизу — время на мини-графике не пишем
            hide
          />
          {/* подписей осей нет вообще — пользователь просит не писать ни время, ни значения, ни единицы */}
          <YAxis yAxisId="speed" domain={[0, speedMax]} hide />
          <YAxis yAxisId="usage" orientation="right" domain={[0, 100]} hide />
          <RTooltip cursor={{ stroke: "var(--muted-foreground)", strokeOpacity: 0.3 }} content={<Tip />} />
          {/* единая легенда графиков активности: чтение и запись — пунктир, нагрузка — сплошная */}
          <Line yAxisId="speed" type="monotone" dataKey="r" stroke="var(--info)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" strokeDasharray="5 4" dot={false} connectNulls isAnimationActive={false} activeDot={{ r: 3 }} />
          <Line yAxisId="speed" type="monotone" dataKey="w" stroke="var(--success)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" strokeDasharray="5 4" dot={false} connectNulls isAnimationActive={false} activeDot={{ r: 3 }} />
          <Line yAxisId="usage" type="monotone" dataKey="u" stroke="var(--warning)" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" dot={false} connectNulls isAnimationActive={false} activeDot={{ r: 3 }} />
        </ComposedChart>
      </ResponsiveContainer>
    </div>
  );
}

/** Подробный живой график активности в том же языке линий: чтение и запись —
    пунктирные линии (синяя и зелёная, левая ось скорости), нагрузка —
    сплошная жёлтая (правая ось 0–100 %). Ось привязана к последнему замеру
    и сдвигается только новыми точками; деления — ровно по минутам. */
export function ActivityChart({ points, height = 180 }: { points: ActivityPoint[]; height?: number }) {
  // первое появление графика с данными прорисовывает линии слева направо
  const wrapRef = useRangeDraw(points.length > 0, true);
  const last = points[points.length - 1];
  if (!last) return <div className="w-full" data-testid="activity-chart" style={{ height }} ref={wrapRef} />;
  const now = last.t;
  const from = now - ACTIVITY_WINDOW_MS;
  const data = points.map((p) => ({ t: p.t, r: p.r / 1024 ** 2, w: p.w / 1024 ** 2, u: p.u }));
  // верх шкалы скорости — круглый: ось перестраивается редко и не дёргается на каждом пике
  const speedMax = niceCeil(Math.max(1, ...data.map((p) => Math.max(p.r, p.w))));
  const inGb = speedMax >= 1024;
  const speedUnit = inGb ? t("ГБ/с") : t("МБ/с");
  const fmtSpeed = (v: number) => `${(inGb ? v / 1024 : v).toLocaleString(numberLocale, { maximumFractionDigits: 2 })} ${speedUnit}`;
  const fmtX = (ms: number) => new Date(ms).toLocaleTimeString(numberLocale, { hour: "2-digit", minute: "2-digit" });
  // деления времени — ровно по минутам: шкала едет непрерывно, а подписи не мельтешат
  const ticks: number[] = [];
  for (let m = Math.ceil(from / 60_000) * 60_000; m <= now; m += 60_000) ticks.push(m);
  const Tip = tipContent<(typeof data)[number]>((p) => stamp(p.t), (p) => [
    { color: "var(--info)", label: t("чтение"), value: fmtSpeed(p.r) },
    { color: "var(--success)", label: t("запись"), value: fmtSpeed(p.w) },
    { color: "var(--warning)", label: t("нагрузка"), value: `${Math.round(p.u ?? 0)} %` },
  ]);
  return (
    <div className="w-full" data-testid="activity-chart" style={{ height }} ref={wrapRef}>
      <ResponsiveContainer width="100%" height="100%" debounce={200}>
        <ComposedChart data={data} margin={{ top: 10, right: 4, bottom: 0, left: 4 }}>
          <Grid />
          <XAxis
            dataKey="t"
            type="number"
            scale="time"
            domain={[from, now]}
            allowDataOverflow
            ticks={ticks}
            tickFormatter={fmtX}
            tick={AXIS_TICK}
            className={AXIS_CLASS}
            tickLine={false}
            axisLine={false}
            hide
          />
          <YAxis yAxisId="speed" domain={[0, speedMax]} ticks={[0, speedMax / 2, speedMax]} tickFormatter={fmtSpeed} tick={AXIS_TICK} className={AXIS_CLASS} tickLine={false} axisLine={false} width={66} />
          <YAxis
            yAxisId="usage"
            orientation="right"
            domain={[0, 100]}
            ticks={[0, 50, 100]}
            tickFormatter={(v: number) => `${v}%`}
            tick={AXIS_TICK}
            className={AXIS_CLASS}
            tickLine={false}
            axisLine={false}
            width={38}
          />
          <RTooltip cursor={{ stroke: "var(--muted-foreground)", strokeOpacity: 0.3 }} content={<Tip />} />
          {/* анимация recharts выключена: ось едет непрерывно; прорисовка — useRangeDraw при первом появлении */}
          <Line yAxisId="speed" type="monotone" dataKey="r" stroke="var(--info)" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" strokeDasharray="5 4" dot={false} connectNulls isAnimationActive={false} activeDot={{ r: 3 }} />
          <Line yAxisId="speed" type="monotone" dataKey="w" stroke="var(--success)" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" strokeDasharray="5 4" dot={false} connectNulls isAnimationActive={false} activeDot={{ r: 3 }} />
          <Line yAxisId="usage" type="monotone" dataKey="u" stroke="var(--warning)" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" dot={false} connectNulls isAnimationActive={false} activeDot={{ r: 3 }} />
        </ComposedChart>
      </ResponsiveContainer>
    </div>
  );
}
