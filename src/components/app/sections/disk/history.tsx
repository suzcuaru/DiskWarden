"use client";

// Подкладка «История» вкладки диска: все графики изменений по записям истории.

import { t, numberLocale } from "@/lib/i18n";
import { fetchJsonOk } from "@/lib/client-api";

import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { Activity, AlertTriangle, Database, Signal, Thermometer } from "lucide-react";
import { capFirst, cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { HistoryChart } from "../../history-chart";
import { Segmented } from "../../custom-select";
import { Badge, EmptyState, Panel, Spinner } from "../../ui-kit";
import { ActivityChart, AttrTile, fmtRate, Range, RANGE_MS, SectorHistoryChart, signedDelta, signedNum, TempHistoryChart } from "./charts";
import { YearHeatmapGrid, type MonthCell } from "../heatmap";
import { tempLevelTone, usageLevel, TEMP_WARN, TEMP_CRIT, type Tone } from "@/lib/levels";
import { SmartUnavailableBox } from "./smart";
import type { ActivityPoint, DiskDetailsDTO, DiskDTO, HistoryPoint, TempPoint } from "@/lib/types";
// ─────────────── График истории ───────────────

/** Годовая карта (7×53) по точкам истории: колонки — недели года, строки — дни недели.
    Будущие дни года показываются пустыми ячейками с обводкой; тон — уровень занятости. */
/** Месячная карта температур (последние 30 дней, сетка 5×7 Пн–Вс). */

function buildYearMap(
  history: HistoryPoint[],
  totalBytes: number,
  year: number,
): { cells: (MonthCell | null)[]; weeks: number; monthLabels: (string | null)[] } {
  const nowMs = Date.now();
  const start = new Date(year, 0, 1);
  start.setHours(0, 0, 0, 0);
  const end = new Date(year, 11, 31);
  end.setHours(0, 0, 0, 0);

  interface DayAgg { t: number; used: number | null; tMin: number | null; tMax: number | null; lifeP: number | null }
  const perDay = new Map<number, DayAgg>();
  for (const p of history) {
    const d = new Date(p.t);
    const day = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
    if (day < start.getTime() || day > end.getTime()) continue;
    const agg = perDay.get(day);
    if (!agg) {
      perDay.set(day, { t: p.t, used: p.used, tMin: p.tempC ?? null, tMax: p.tempC ?? null, lifeP: p.lifeP ?? null });
    } else {
      if (p.t >= agg.t) {
        agg.t = p.t;
        agg.used = p.used;
        agg.lifeP = p.lifeP ?? agg.lifeP;
      }
      if (p.tempC != null) {
        agg.tMin = agg.tMin === null ? p.tempC : Math.min(agg.tMin, p.tempC);
        agg.tMax = agg.tMax === null ? p.tempC : Math.max(agg.tMax, p.tempC);
      }
    }
  }

  // Интенсивность ячейки — по ИЗМЕНЕНИЮ занятого места за день (просьба пользователя):
  // чем больше занято/освобождено за сутки, тем ярче ячейка; нормируем на максимум за год.
  const deltaByDay = new Map<number, number>();
  let maxAbsDelta = 0;
  for (const [dayMs, agg] of perDay) {
    if (agg.used == null) continue;
    const prev = perDay.get(dayMs - 86400000);
    if (prev?.used == null) continue;
    const abs = Math.abs(agg.used - prev.used);
    deltaByDay.set(dayMs, abs);
    if (abs > maxAbsDelta) maxAbsDelta = abs;
  }

  const dow0 = (start.getDay() + 6) % 7;
  const daysInYear = Math.round((end.getTime() - start.getTime()) / 86400000) + 1;
  const weeks = Math.ceil((daysInYear + dow0) / 7);
  const cells: (MonthCell | null)[] = [];
  const monthLabels: (string | null)[] = Array.from({ length: weeks }, () => null);
  let lastMonth = -1;
  for (let i = 0; i < weeks * 7; i++) {
    const dayMs = start.getTime() + (i - dow0) * 86400000;
    const d = new Date(dayMs);
    if (dayMs < start.getTime() || dayMs > end.getTime()) { cells.push(null); continue; }
    if (d.getMonth() !== lastMonth) {
      monthLabels[Math.floor(i / 7)] = d.toLocaleDateString(numberLocale, { month: "short" });
      lastMonth = d.getMonth();
    }
    const agg = perDay.get(dayMs);
    const future = dayMs > nowMs;
    const dateStr = d.toLocaleDateString(numberLocale, { day: "2-digit", month: "long", year: "numeric" });
    if (!agg || agg.used === null) {
      cells.push({
        day: d.toLocaleDateString(numberLocale),
        label: `${dateStr}\n${future ? t("данные появятся позже") : t("нет данных")}`,
        tone: "empty",
        dayNum: d.getDate(),
      });
      continue;
    }
    const pct = totalBytes > 0 ? (agg.used / totalBytes) * 100 : 0;
    const prev = perDay.get(dayMs - 86400000);
    const delta = prev?.used != null ? agg.used - prev.used : null;
    const lines = [
      dateStr,
      `${t("Свободно")}: ${fmtBytes(totalBytes - agg.used, 1)} / ${fmtBytes(totalBytes, 0)}`,
    ];
    if (delta !== null) lines.push(`${t("За день")}: ${delta >= 0 ? "+" : "−"}${fmtBytes(Math.abs(delta), 1)}`);
    // Температуру и ресурс не показываем (просьба пользователя) — только место и изменение за день
    cells.push({
      day: d.toLocaleDateString(numberLocale),
      label: lines.join("\n"),
      tone: usageLevel(pct),
      intensity: maxAbsDelta > 0 ? (deltaByDay.get(dayMs) ?? 0) / maxAbsDelta : 0,
      dayNum: d.getDate(),
    });
  }
  return { cells, weeks, monthLabels };
}

/** Годовая карта температур (7×53): тон — уровень максимальной температуры за день
    (tempLevelTone: <45 норма, 45–55 внимание, ≥56 перегрев), интенсивность — насколько
    день был горячим; данные — записи истории (p.tempC). */
function buildTempYearMap(
  history: HistoryPoint[],
  year: number = new Date().getFullYear(),
): { cells: (MonthCell | null)[]; weeks: number; monthLabels: (string | null)[] } {
  const nowMs = Date.now();
  const start = new Date(year, 0, 1);
  start.setHours(0, 0, 0, 0);
  const end = new Date(year, 11, 31);
  end.setHours(0, 0, 0, 0);

  const perDay = new Map<number, { tMin: number; tMax: number }>();
  for (const p of history) {
    if (p.tempC == null) continue;
    const d = new Date(p.t);
    const day = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
    if (day < start.getTime() || day > end.getTime()) continue;
    const agg = perDay.get(day);
    if (!agg) perDay.set(day, { tMin: p.tempC, tMax: p.tempC });
    else {
      agg.tMin = Math.min(agg.tMin, p.tempC);
      agg.tMax = Math.max(agg.tMax, p.tempC);
    }
  }

  const dow0 = (start.getDay() + 6) % 7;
  const daysInYear = Math.round((end.getTime() - start.getTime()) / 86400000) + 1;
  const weeks = Math.ceil((daysInYear + dow0) / 7);
  const cells: (MonthCell | null)[] = [];
  const monthLabels: (string | null)[] = Array.from({ length: weeks }, () => null);
  let lastMonth = -1;
  for (let i = 0; i < weeks * 7; i++) {
    const dayMs = start.getTime() + (i - dow0) * 86400000;
    const d = new Date(dayMs);
    if (dayMs < start.getTime() || dayMs > end.getTime()) { cells.push(null); continue; }
    if (d.getMonth() !== lastMonth) {
      monthLabels[Math.floor(i / 7)] = d.toLocaleDateString(numberLocale, { month: "short" });
      lastMonth = d.getMonth();
    }
    const agg = perDay.get(dayMs);
    const dateStr = d.toLocaleDateString(numberLocale, { day: "2-digit", month: "long", year: "numeric" });
    if (!agg) {
      cells.push({
        day: d.toLocaleDateString(numberLocale),
        label: `${dateStr}\n${dayMs > nowMs ? t("данные появятся позже") : t("нет данных температуры")}`,
        tone: "empty",
        dayNum: d.getDate(),
      });
      continue;
    }
    cells.push({
      day: d.toLocaleDateString(numberLocale),
      label: `${dateStr}\n${t("Мин")}: ${agg.tMin} °C · ${t("Макс")}: ${agg.tMax} °C`,
      tone: tempLevelTone(agg.tMax),
      intensity: Math.min(1, Math.max(0, (agg.tMax - TEMP_WARN + 5) / (TEMP_CRIT - TEMP_WARN + 15))),
      dayNum: d.getDate(),
    });
  }
  return { cells, weeks, monthLabels };
}

export function DiskHistoryBlock({ details, range, setRange, loading, yearHistory, year, yearOptions, onYearChange }: {
  details: DiskDetailsDTO;
  range: Range;
  setRange: (r: Range) => void;
  loading: boolean;
  yearHistory: HistoryPoint[];
  year: number;
  yearOptions: number[];
  onYearChange: (y: number) => void;
}) {
  const [mode, setMode] = useState<"graph" | "map">("graph");
  // годовые суточные агрегаты: приходят отдельным запросом (сырых точек за год
  // обычно нет — база сворачивает их в суточные) — карта года живёт на них
  const yearPoints = yearHistory;
  const delta24 = useMemo(() => {
    if (details.sparkline.length < 2) return null;
    return details.sparkline[details.sparkline.length - 1].used - details.sparkline[0].used;
  }, [details]);
  // карта: занятость за каждый день текущего года (сетка 7×53, будущие дни — пустые)
  const usageMap = useMemo(
    () => buildYearMap(yearPoints, details.totalBytes, year),
    [yearPoints, details.totalBytes, year],
  );
  // смена «График ↔ Карта»: плавный cross-fade через View Transitions API (Chromium/WebView2),
  // при выключенных анимациях или без поддержки — мгновенная смена без побочных эффектов
  const switchMode = (next: "graph" | "map") => {
    if (next === mode) return;
    const off =
      typeof document !== "undefined" &&
      (document.documentElement.classList.contains("dw-no-anim") || window.matchMedia("(prefers-reduced-motion: reduce)").matches);
    const doc = document as Document & { startViewTransition?: (cb: () => void) => unknown };
    if (!off && typeof doc.startViewTransition === "function") {
      doc.startViewTransition(() => {
        flushSync(() => setMode(next));
      });
    } else {
      setMode(next);
    }
  };

  return (
    <Panel
      id="disk-tab-history"
      title={t("История занятого места")}
      hintId="hint-history-range-tab"
      hint={t("Каждые несколько минут движок записывает точку занятости. Сетевые диски опрашиваются по SMB/NFS.")}
      actions={
        <div className="flex items-center gap-1.5">
          <Segmented<"graph" | "map">
            id="history-mode-tab"
            ariaLabel={t("Режим отображения")}
            value={mode}
            onChange={switchMode}
            options={[
              { value: "graph", label: t("График") },
              { value: "map", label: t("Карта") },
            ]}
          />
          <div
            id="history-range-wrap"
            aria-hidden={mode === "map"}
            className={cn(
              "overflow-hidden transition-[max-width,opacity,transform] duration-200 ease-out motion-reduce:transition-none",
              mode === "map" ? "pointer-events-none max-w-0 -translate-x-2 opacity-0" : "max-w-[16rem] translate-x-0 opacity-100",
            )}
          >
            <div className="min-w-max">
              <Segmented<Range>
                id="history-range-tab"
                ariaLabel={t("Период истории")}
                value={range}
                onChange={setRange}
                options={[
                  { value: "day", label: t("24 часа") },
                  { value: "week", label: t("7 дней") },
                  { value: "month", label: t("30 дней") },
                ]}
              />
            </div>
          </div>
          {mode === "map" && yearOptions.length > 1 && (
            <Segmented<string>
              id="history-year-tab"
              ariaLabel={t("Год карты")}
              value={String(year)}
              onChange={(v) => onYearChange(Number(v))}
              options={yearOptions.map((y) => ({ value: String(y), label: String(y) }))}
            />
          )}
        </div>
      }
      bodyClassName="space-y-3"
    >
      {loading && details.history.length === 0 ? (
        <div className="flex h-[260px] items-center justify-center" data-testid="history-loading">
          <Spinner className="text-muted-foreground" />
        </div>
      ) : mode === "map" ? (
        // negative margins компенсируют внутренние отступы панели (p-4 sm:p-5),
        // px-3 даёт небольшие отступы по краям; ячейки квадратные, высота панели
        // подстраивается под карту — без пустых зон
        <div key="map" className="dw-history-swap -mx-4 px-3 sm:-mx-5">
          <div className="w-full">
            <YearHeatmapGrid id="history-usage-map" cells={usageMap.cells} weeks={usageMap.weeks} monthLabels={usageMap.monthLabels} />
          </div>
        </div>
      ) : details.history.length < 2 ? (
        // одной точки мало: линия не строится, честнее сказать об этом, чем показывать пустые оси
        <EmptyState
          id="history-empty"
          icon={<Database className="h-5 w-5" />}
          title={t("Данные ещё копятся")}
          description={t("Записи появляются каждые несколько минут — график построится после второй точки.")}
          className="py-10"
        />
      ) : (
        <div key="graph" className="dw-history-swap"><HistoryChart points={details.history} range={range} /></div>
      )}
      <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground" id="disk-tab-history-delta">
        <span>{t("Изменение за 24 ч:")}</span>
        <span className={cn("font-semibold tabular-nums", (delta24 ?? 0) > 0 ? "text-warning" : "text-success")}>
          {(delta24 ?? 0) >= 0 ? "+" : "−"}
          {fmtBytes(Math.abs(delta24 ?? 0))}
        </span>
        <span className="text-muted-foreground/60">{t("· точек:")} {details.history.length}</span>
      </div>
    </Panel>
  );
}

// ─────────────── Подкладка «История»: графики изменений ───────────────

/**
 * Все графики истории одного диска: занятость (с диапазоном), температура,
 * ресурс носителя (SMART) и текущая нагрузка (если диск локальный).
 */
// ─────────────── Прогноз ресурса по текущим атрибутам SMART ───────────────

/** Оценка срока службы по SMART диска, а не по истории опросов. */
export function HealthForecast({ details }: { details: DiskDetailsDTO }) {
  const f = useMemo(() => {
    const life = details.driveLife;
    const hours = life?.powerOnHours ?? null;
    const wear = life?.wearPercent ?? (life?.lifeLeftPercent != null ? 100 - life.lifeLeftPercent : null);
    const left = life?.lifeLeftPercent ?? (wear != null ? 100 - wear : null);
    const temp = details.temperatureC;
    const hot = temp != null && temp >= (details.driveType === "hdd" ? 40 : 45)
      ? t("Температура {v1} °C ускоряет износ — прогноз оптимистичен", { v1: temp })
      : null;
    const base = [
      life?.sparePercent != null ? t("резерв {v1}%", { v1: life.sparePercent }) : "",
      hours != null ? t("наработка {v1} ч", { v1: hours.toLocaleString(numberLocale) }) : "",
      temp != null ? `${t("температура")} ${temp} °C` : "",
    ].filter(Boolean).join(" · ");

    if (left != null && hours && hours > 0) {
      const used = 100 - left;
      const rate = used / (hours / 24); // средний износ за весь срок работы, %/день
      if (rate > 0.0005) {
        const daysLeft = Math.max(0, left / rate);
        const when = new Date(Date.now() + daysLeft * 86_400_000).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit", year: "numeric" });
        const dur = daysLeft >= 90 ? t("{v1} мес.", { v1: Math.round(daysLeft / 30) }) : t("{v1} дн.", { v1: Math.round(daysLeft) });
        const tbw = life?.tbwBytes != null && life.ratedTbwBytes != null
          ? ` · ${t("записано {v1} из {v2}", { v1: fmtBytes(life.tbwBytes, 1), v2: fmtBytes(life.ratedTbwBytes, 1) })}`
          : "";
        return {
          left, when, dur,
          tone: (left < 10 ? "danger" : left < 25 ? "warning" : "success") as "danger" | "warning" | "success",
          head: t("По SMART: осталось ~{v1}%, ресурс закончится ~{v2} (через {v3})", { v1: left, v2: when, v3: dur }),
          detail: t("Средний износ по SMART: {v1}% за {v2} ч = {v3}%/день", { v1: used.toFixed(1), v2: hours.toLocaleString(numberLocale), v3: rate.toFixed(3) }) + tbw,
          note: [t("Оценка по среднему темпу износа за всю работу; текущая нагрузка может отличаться"), hot].filter(Boolean).join(" · "),
          base,
        };
      }
      return {
        left, when: null, dur: null,
        tone: (left < 10 ? "danger" : left < 25 ? "warning" : "success") as "danger" | "warning" | "success",
        head: t("По SMART износ не наблюдается"),
        detail: t("Осталось {v1}% ресурса", { v1: left }),
        note: hot,
        base,
      };
    }

    // HDD: SMART не отдаёт «остаток ресурса» — оцениваем по наработке и состоянию
    const defects = details.smart
      .filter((a) => [5, 197, 198].includes(a.attrId))
      .reduce((sum, a) => sum + (parseInt(a.raw.replace(/[^\d]/g, ""), 10) || 0), 0);
    const designHours = 43_800; // ~5 лет непрерывной работы — ориентир, не норма производителя
    if (hours && hours > 0) {
      const degraded = defects > 0 || details.smart.some((a) => a.status === "critical");
      const yearsLeft = (Math.max(0, designHours - hours) / 8760) * (degraded ? 0.6 : 1);
      return {
        left: null, when: null, dur: null,
        tone: (defects > 0 ? "danger" : null) as "danger" | null,
        head: defects > 0
          ? t("SMART: {v1} дефектных секторов — диск пора заменить", { v1: defects.toLocaleString(numberLocale) })
          : t("Ориентировочный срок HDD: ещё ~{v1} лет", { v1: yearsLeft.toFixed(1).replace(".", ",") }),
        detail: t("Наработка {v1} ч из ориентировочных {v2} ч; дефектов {v3}", { v1: hours.toLocaleString(numberLocale), v2: designHours.toLocaleString(numberLocale), v3: defects.toLocaleString(numberLocale) }),
        note: [t("Оценка по наработке и SMART — не точный прогноз"), hot].filter(Boolean).join(" · "),
        base,
      };
    }
    return {
      left: null, when: null, dur: null, tone: null,
      head: t("SMART не сообщает ресурс этого диска"),
      detail: t("Дефектов (05/C5/C6) не обнаружено; срок службы спрогнозировать нельзя"),
      note: hot,
      base,
    };
  }, [details]);

  return (
    <Panel
      id="disk-tab-health-forecast"
      title={t("Прогноз ресурса")}
      hintId="hint-health-forecast"
      hint={t("Оценка по текущим атрибутам SMART: износ, остаток ресурса, наработка, температура и дефектные секторы. Приблизительная.")}
      icon={<Activity className="h-4 w-4 text-warning" />}
    >
      <div className="space-y-1.5 text-sm" data-testid="health-forecast-body">
          {f.when != null ? (
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              <span className="font-bold text-foreground">{t("ресурс закончится ~{v1}", { v1: f.when })}</span>
              <Badge variant={f.tone ?? "neutral"}>
                {t("через {v1}", { v1: f.dur ?? "" })}
              </Badge>
            </div>
          ) : (
            <div className="font-medium text-foreground">{f.head}</div>
          )}
          <div className="text-xs text-muted-foreground">{f.detail}</div>
          {f.base && (
            <div className="flex flex-wrap gap-1.5">
              {f.base.split(" · ").map((chip) => (
                <span key={chip} className="rounded-md bg-muted/40 px-1.5 py-0.5 text-[10px] text-muted-foreground">
                  {chip}
                </span>
              ))}
            </div>
          )}
          {f.note && (
            <div className="flex items-center gap-1.5 text-xs text-warning">
              <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
              <span>{f.note}</span>
            </div>
          )}
      </div>
    </Panel>
  );
}

/** Ленивое монтирование нижних графиков: IntersectionObserver + плейсхолдер.
    Тяжёлые recharts-панели внизу вкладки строятся только когда до них долистали —
    первое открытие вкладки остаётся лёгким даже на слабых машинах. */
function useInView(rootMargin = "300px") {
  const ref = useRef<HTMLDivElement | null>(null);
  const [inView, setInView] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (!el || inView) return;
    const io = new IntersectionObserver(
      (entries) => { for (const e of entries) if (e.isIntersecting) { setInView(true); io.disconnect(); } },
      { rootMargin },
    );
    io.observe(el);
    return () => io.disconnect();
  }, [inView, rootMargin]);
  return { ref, inView };
}

function LazyChart({ id, height, children }: { id: string; height: number; children: ReactNode }) {
  const { ref, inView } = useInView();
  return (
    <div ref={ref} id={id}>
      {inView ? children : (
        <div className="animate-pulse rounded-lg bg-muted/30" style={{ height }} data-testid={`${id}-placeholder`} />
      )}
    </div>
  );
}

export function DiskHistoryTab({ details, disk, activity, temps, range, setRange, loading, pollActivitySec, keepPreviousYear }: {
  details: DiskDetailsDTO;
  disk: DiskDTO;
  activity: ActivityPoint[];
  temps: TempPoint[];
  range: Range;
  setRange: (r: Range) => void;
  loading: boolean;
  pollActivitySec: number;
  keepPreviousYear: boolean;
}) {
  // панель температуры — только при РЕАЛЬНЫХ числовых данных: флешки, сеть,
  // виртуальные диски и MTP температуру не передают; если данные появятся — покажем
  const hasTemp =
    details.history.some((p) => typeof p.tempC === "number") ||
    temps.some((p) => typeof p.v === "number");
  // режим панели температуры: график или годовая карта (как у занятости)
  // год истории для карт: грузим суточные агрегаты отдельным запросом,
  // отдельно для текущего и (если включено) прошлого календарного года
  const currentYear = new Date().getFullYear();
  const [yearCache, setYearCache] = useState<Record<number, HistoryPoint[]>>({});
  const [mapYear, setMapYear] = useState(currentYear);
  useEffect(() => {
    let alive = true;
    setMapYear(currentYear);
    setYearCache({});
    const years = keepPreviousYear ? [currentYear, currentYear - 1] : [currentYear];
    void Promise.all(
      years.map(async (y) => {
        try {
          const d = await fetchJsonOk<HistoryPoint[] | { history?: HistoryPoint[] }>(`/api/disks/${disk.id}?range=year&year=${y}`);
          const arr = Array.isArray(d) ? d : Array.isArray((d as { history?: HistoryPoint[] })?.history) ? (d as { history: HistoryPoint[] }).history : [];
          return [y, arr] as const;
        } catch {
          return [y, [] as HistoryPoint[]] as const;
        }
      }),
    ).then((entries) => {
      if (alive) setYearCache(Object.fromEntries(entries) as Record<number, HistoryPoint[]>);
    });
    return () => {
      alive = false;
    };
  }, [disk.id, currentYear, keepPreviousYear]);
  useEffect(() => {
    if (!keepPreviousYear) setMapYear(currentYear);
  }, [keepPreviousYear, currentYear]);
  const yearOptions = useMemo(() => {
    const opts: number[] = [];
    if (keepPreviousYear && (yearCache[currentYear - 1]?.length ?? 0) > 0) opts.push(currentYear - 1);
    opts.push(currentYear);
    return opts;
  }, [yearCache, currentYear, keepPreviousYear]);
  const selectedYearHistory = useMemo(() => {
    const cached = yearCache[mapYear];
    if (cached && cached.length) return cached;
    if (mapYear === currentYear) return details.history;
    return [];
  }, [yearCache, mapYear, currentYear, details.history]);
  // период метрик SMART: дельты и спарклайны считаются по окну 7 или 30 дней (по умолчанию месяц)
  const [smRange, setSmRange] = useState<"week" | "month">("month");
  const smCut = Date.now() - RANGE_MS[smRange];
  // SMART-серии по записям истории (копятся с 2.6.0 — у старых точек null)
  const series = (k: "powerOnH" | "realloc" | "pending" | "uncorrect" | "tbw") =>
    details.history.filter((p) => p[k] != null && p.t >= smCut).map((p) => ({ t: p.t, v: p[k] as number }));
  const sHours = series("powerOnH");
  const sTbw = series("tbw");
  const sRealloc = series("realloc");
  const sPending = series("pending");
  const sUncorrect = series("uncorrect");
  const hasSectors = sRealloc.length > 0 || sPending.length > 0 || sUncorrect.length > 0;
  const hasMetrics = sHours.length > 0 || sTbw.length > 0 || hasSectors;


  return (
    <div className="space-y-5" id="disk-tab-history-area" data-testid="disk-tab-history">
      {/* занятое место — с переключателем диапазона */}
      <DiskHistoryBlock details={details} range={range} setRange={setRange} loading={loading} yearHistory={selectedYearHistory} year={mapYear} yearOptions={yearOptions} onYearChange={setMapYear} />

      {/* ключевые счётчики SMART с мини-графиками */}
      {hasMetrics && (
        <Panel
          id="disk-tab-smart-metrics"
          title={t("Метрики SMART")}
          hintId="hint-smart-metrics"
          hint={t("Ключевые счётчики SMART на момент каждой записи истории. Данные копятся с этой версии DiskWarden.")}
          icon={<Database className="h-4 w-4 text-info" />}
          actions={
            <Segmented<"week" | "month">
              id="smart-metrics-range-tab"
              ariaLabel={t("Период метрик")}
              value={smRange}
              onChange={setSmRange}
              options={[
                { value: "week", label: t("7 дней") },
                { value: "month", label: t("30 дней") },
              ]}
            />
          }
        >
          <div className="flex flex-wrap gap-3" id="disk-tab-smart-tiles">
            {/* плитки без данных не показываем — пустая панель только шумит */}
            <AttrTile id="smart-tile-hours" label={t("Наработка")} value={sHours.length ? `${sHours.at(-1)!.v.toLocaleString(numberLocale)} ч` : "—"} points={sHours} valueColor="var(--info)" delta={signedDelta(sHours, (d) => `${signedNum(d)} ч`)} />
            <AttrTile id="smart-tile-tbw" label={t("Всего записано")} value={sTbw.length ? fmtBytes(sTbw.at(-1)!.v, 1) : "—"} points={sTbw} valueColor="var(--chart-1)" delta={signedDelta(sTbw, (d) => (d >= 0 ? `+${fmtBytes(d, 1)}` : `−${fmtBytes(-d, 1)}`))} />
            {sRealloc.length > 0 && <AttrTile id="smart-tile-realloc" label={t("Переназначенные секторы")} value={sRealloc.at(-1)!.v.toLocaleString(numberLocale)} points={sRealloc} valueColor={sRealloc.at(-1)!.v ? "var(--destructive)" : undefined} delta={signedDelta(sRealloc, signedNum, true)} />}
            {sPending.length > 0 && <AttrTile id="smart-tile-pending" label={t("Нестабильные секторы")} value={sPending.at(-1)!.v.toLocaleString(numberLocale)} points={sPending} valueColor={sPending.at(-1)!.v ? "var(--warning)" : undefined} delta={signedDelta(sPending, signedNum, true)} />}
            {sUncorrect.length > 0 && <AttrTile id="smart-tile-uncorrect" label={t("Неисправимые секторы")} value={sUncorrect.at(-1)!.v.toLocaleString(numberLocale)} points={sUncorrect} valueColor={sUncorrect.at(-1)!.v ? "var(--destructive)" : undefined} delta={signedDelta(sUncorrect, signedNum, true)} />}
          </div>
        </Panel>
      )}

      {/* текущая скорость чтения/записи — только для локальных дисков */}
      {details.kind !== "network" ? (
        <Panel
          id="disk-tab-activity-history"
          title={t("Текущая нагрузка")}
          hintId="hint-activity-history"
          hint={t("Скорость чтения и записи физического диска в реальном времени; обновление раз в {v1} сек.", { v1: pollActivitySec })}
          icon={<Activity className="h-4 w-4 text-info" />}
          actions={
            <span className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
              <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                <span aria-hidden className="w-4 border-t-2 border-dashed border-info" />
                {t("чтение")} <b className="font-semibold text-foreground tabular-nums">{fmtRate(activity.at(-1)?.r ?? 0)}</b>
              </span>
              <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                <span aria-hidden className="w-4 border-t-2 border-dashed border-success" />
                {t("запись")} <b className="font-semibold text-foreground tabular-nums">{fmtRate(activity.at(-1)?.w ?? 0)}</b>
              </span>
              <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                <span aria-hidden className="w-4 border-t-2 border-warning" />
                {capFirst(t("нагрузка"))} <b className="font-semibold text-foreground tabular-nums">{Math.round(activity.at(-1)?.u ?? 0)}%</b>
              </span>
            </span>
          }
        >
          <ActivityChart points={activity} height={190} />
        </Panel>
      ) : (
        <SmartUnavailableBox
          id="disk-tab-activity-network"
          tone="teal"
          icon={<Signal className="h-4 w-4 text-teal-500" />}
          title={t("Текущая нагрузка недоступна")}
          hintId="hint-activity-network"
          hint={t("Скорость чтения и записи измеряется для локальных дисков через счётчики Windows.")}
          body={<>{details.target} — {t("нагрузка сетевого тома не измеряется; доступна история занятости и задержки доступа")}</>}
        />
      )}

      {/* температура по записям истории: свой переключатель периода, как у занятости.
          Панель не рисуем вовсе, пока данных температуры нет (сеть/флешки/MTP) */}
      {hasTemp && (
        <Panel
          id="disk-tab-temp-history"
          title={t("Температура")}
          hintId="hint-temp-history"
          hint={t("Температура носителя из SMART на момент каждой записи истории. Данные копятся с этой версии DiskWarden.")}
          icon={<Thermometer className="h-4 w-4 text-warning" />}
          actions={
            <div className="flex items-center gap-1.5">
              <Segmented<Range>
                id="temp-range-tab"
                ariaLabel={t("Период температуры")}
                value={range}
                onChange={setRange}
                options={[
                  { value: "day", label: t("24 часа") },
                  { value: "week", label: t("7 дней") },
                  { value: "month", label: t("30 дней") },
                ]}
              />
            </div>
          }
        >
          <LazyChart id="disk-tab-temp-chart" height={220}>
            <div><TempHistoryChart points={details.history} range={range} temps={temps} /></div>
          </LazyChart>
          {(() => {
            const fromT = Date.now() - RANGE_MS[range];
            const vals = [...details.history.filter((p) => p.t >= fromT && p.tempC != null).map((p) => p.tempC!), ...(temps ?? []).filter((p) => p.t >= fromT).map((p) => p.v)].filter((v) => v > 0);
            if (vals.length < 3) return null;
            const red = vals.filter((v) => v >= TEMP_CRIT).length;
            const yellow = vals.filter((v) => v >= TEMP_WARN && v < TEMP_CRIT).length;
            const redPct = Math.round((red / vals.length) * 100);
            const pct = (n: number) => `${Math.round((n / vals.length) * 100)} %`;
            return (
              <div className="flex flex-wrap items-center gap-x-4 gap-y-1 px-1 text-[11px] text-muted-foreground">
                <span className="inline-flex items-center gap-1.5"><span className="h-2 w-2 rounded-sm bg-success" />{t("Норма")} · {pct(vals.length - red - yellow)}</span>
                <span className="inline-flex items-center gap-1.5"><span className="h-2 w-2 rounded-sm bg-warning" />{t("Тепло")} · {pct(yellow)}</span>
                <span className={cn("inline-flex items-center gap-1.5", redPct > 20 && "font-semibold text-destructive")}><span className="h-2 w-2 rounded-sm bg-destructive" />{t("Перегрев")} · {pct(red)}</span>
              </div>
            );
          })()}
        </Panel>
      )}

      {/* секторы 05/197/198 — многослойный ступенчатый график */}
      {hasSectors && (
        <Panel
          id="disk-tab-sector-history"
          title={t("Состояние секторов")}
          hintId="hint-sector-history"
          hint={t("Счётчики SMART 05 (переназначенные), 197 (нестабильные) и 198 (неисправимые) на момент каждой записи истории. Рост значений — признак износа носителя.")}
          icon={<AlertTriangle className="h-4 w-4 text-destructive" />}
          actions={
            <span className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
              <span className="inline-flex items-center gap-1.5"><span aria-hidden className="w-4 border-t-2 border-destructive" />{t("Переназначенные")}</span>
              <span className="inline-flex items-center gap-1.5"><span aria-hidden className="w-4 border-t-2 border-dashed border-warning" />{t("Нестабильные")}</span>
              <span className="inline-flex items-center gap-1.5"><span aria-hidden className="w-4 border-t-2 border-info" />{t("Неисправимые")}</span>
            </span>
          }
        >
          <LazyChart id="disk-tab-sector-chart" height={180}>
            <div><SectorHistoryChart points={details.history} range={range} /></div>
          </LazyChart>
        </Panel>
      )}
    </div>
  );
}
