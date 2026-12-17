"use client";

// Подкладка «История» вкладки диска: все графики изменений по записям истории.

import { t, numberLocale } from "@/lib/i18n";

import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Activity, AlertTriangle, Database, Signal, Thermometer } from "lucide-react";
import { capFirst, cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { HistoryChart } from "../../history-chart";
import { Segmented } from "../../custom-select";
import { EmptyState, Panel, Spinner } from "../../ui-kit";
import { ActivityChart, AttrTile, fmtRate, HealthHistoryChart, Range, SectorHistoryChart, signedDelta, signedNum, TempHistoryChart } from "./charts";
import { MonthHeatmapGrid, type MonthCell } from "../heatmap";
import { lifeLevel, usageLevel, type Tone } from "@/lib/levels";
import { SmartUnavailableBox } from "./smart";
import type { ActivityPoint, DiskDetailsDTO, DiskDTO, HistoryPoint, TempPoint } from "@/lib/types";
// ─────────────── График истории ───────────────

/** Месячная карта по точкам истории: одна ячейка = день, тон — по уровню показателя,
    яркость — интенсивность. Выравнивание по понедельнику, как в карте событий журнала. */
function buildMonthMap(
  history: HistoryPoint[],
  valueOf: (p: HistoryPoint) => number | null,
  labelOf: (dayMs: number, v: number) => string,
  toneOf: (v: number) => Tone,
  /** худший день: для занятости — максимум, для ресурса — минимум */
  worst: "max" | "min",
  intensityOf: (v: number) => number,
): { cells: (MonthCell | null)[]; weeks: number; monthLabels: (string | null)[] } {
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const start0 = today.getTime() - 29 * 86400000;
  const perDay = new Map<number, { v: number }>();
  for (const p of history) {
    if (p.t < start0) continue;
    const d = new Date(p.t);
    const day = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
    const v = valueOf(p);
    if (v == null || !Number.isFinite(v)) continue;
    const cur = perDay.get(day);
    if (!cur) perDay.set(day, { v });
    else if (worst === "max" ? v > cur.v : v < cur.v) cur.v = v;
  }
  const dow = (new Date(start0).getDay() + 6) % 7;
  const gridStart = start0 - dow * 86400000;
  const weeks = Math.ceil((30 + dow) / 7);
  const cells: (MonthCell | null)[] = [];
  const monthLabels: (string | null)[] = Array.from({ length: weeks }, () => null);
  let lastMonth = -1;
  for (let i = 0; i < weeks * 7; i++) {
    const dayMs = gridStart + i * 86400000;
    const d = new Date(dayMs);
    if (dayMs >= start0 && d.getMonth() !== lastMonth) {
      monthLabels[Math.floor(i / 7)] = d.toLocaleDateString(numberLocale, { month: "short" });
      lastMonth = d.getMonth();
    }
    if (dayMs < start0 || dayMs > today.getTime()) { cells.push(null); continue; }
    const b = perDay.get(dayMs);
    if (!b) { cells.push(null); continue; }
    cells.push({ day: d.toLocaleDateString(numberLocale), label: labelOf(dayMs, b.v), tone: toneOf(b.v), intensity: intensityOf(b.v) });
  }
  return { cells, weeks, monthLabels };
}

export function DiskHistoryBlock({ details, range, setRange, loading }: { details: DiskDetailsDTO; range: Range; setRange: (r: Range) => void; loading: boolean }) {
  const [mode, setMode] = useState<"graph" | "map">("graph");
  const delta24 = useMemo(() => {
    if (details.sparkline.length < 2) return null;
    return details.sparkline[details.sparkline.length - 1].used - details.sparkline[0].used;
  }, [details]);
  // карта: худшая занятость за каждый из последних 30 дней
  const usageMap = useMemo(
    () =>
      buildMonthMap(
        details.history,
        (p) => (details.totalBytes > 0 ? (p.used / details.totalBytes) * 100 : null),
        (dayMs, v) => `${new Date(dayMs).toLocaleDateString(numberLocale)} — ${t("занято")} ${Math.round(v)} %`,
        usageLevel,
        "max",
        (v) => v / 100,
      ),
    [details.history, details.totalBytes],
  );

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
            onChange={setMode}
            options={[
              { value: "graph", label: t("График") },
              { value: "map", label: t("Карта") },
            ]}
          />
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
      }
      bodyClassName="space-y-3"
    >
      {loading ? (
        <div className="flex h-[260px] items-center justify-center" data-testid="history-loading">
          <Spinner className="text-muted-foreground" />
        </div>
      ) : mode === "map" ? (
        <MonthHeatmapGrid id="history-usage-map" cells={usageMap.cells} weeks={usageMap.weeks} monthLabels={usageMap.monthLabels} />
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
        <HistoryChart points={details.history} range={range} />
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
          head: t("По SMART: осталось ~{v1}%, ресурс закончится ~{v2} (через {v3})", { v1: left, v2: when, v3: dur }),
          detail: t("Средний износ по SMART: {v1}% за {v2} ч = {v3}%/день", { v1: used.toFixed(1), v2: hours.toLocaleString(numberLocale), v3: rate.toFixed(3) }) + tbw,
          note: [t("Оценка по среднему темпу износа за всю работу; текущая нагрузка может отличаться"), hot].filter(Boolean).join(" · "),
          base,
        };
      }
      return {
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
        head: defects > 0
          ? t("SMART: {v1} дефектных секторов — диск пора заменить", { v1: defects.toLocaleString(numberLocale) })
          : t("Ориентировочный срок HDD: ещё ~{v1} лет", { v1: yearsLeft.toFixed(1).replace(".", ",") }),
        detail: t("Наработка {v1} ч из ориентировочных {v2} ч; дефектов {v3}", { v1: hours.toLocaleString(numberLocale), v2: designHours.toLocaleString(numberLocale), v3: defects.toLocaleString(numberLocale) }),
        note: [t("Оценка по наработке и SMART — не точный прогноз"), hot].filter(Boolean).join(" · "),
        base,
      };
    }
    return {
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
      <div className="space-y-1 text-sm">
        <div className="font-medium text-foreground">{f.head}</div>
        <div className="text-xs text-muted-foreground">{f.detail}</div>
        {f.base && <div className="text-[11px] text-muted-foreground/70">{f.base}</div>}
        {f.note && <div className="text-xs text-warning">{f.note}</div>}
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

export function DiskHistoryTab({ details, disk, activity, temps, range, setRange, loading, pollActivitySec }: {
  details: DiskDetailsDTO;
  disk: DiskDTO;
  activity: ActivityPoint[];
  temps: TempPoint[];
  range: Range;
  setRange: (r: Range) => void;
  loading: boolean;
  pollActivitySec: number;
}) {
  const hasTemp = details.history.some((p) => p.tempC != null) || !!temps.length;
  const hasLife = details.history.some((p) => p.lifeP != null);
  // SMART-серии по записям истории (копятся с 2.6.0 — у старых точек null)
  const series = (k: "powerOnH" | "realloc" | "pending" | "uncorrect" | "tbw") =>
    details.history.filter((p) => p[k] != null).map((p) => ({ t: p.t, v: p[k] as number }));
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
      <DiskHistoryBlock details={details} range={range} setRange={setRange} loading={loading} />

      {/* ключевые счётчики SMART с мини-графиками */}
      {hasMetrics && (
        <Panel
          id="disk-tab-smart-metrics"
          title={t("Метрики SMART")}
          hintId="hint-smart-metrics"
          hint={t("Ключевые счётчики SMART на момент каждой записи истории. Данные копятся с этой версии DiskWarden.")}
          icon={<Database className="h-4 w-4 text-info" />}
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
                <span aria-hidden className="h-1.5 w-1.5 rounded-full bg-info" />
                {t("чтение")} <b className="font-semibold text-foreground tabular-nums">{fmtRate(activity.at(-1)?.r ?? 0)}</b>
              </span>
              <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                <span aria-hidden className="h-1.5 w-1.5 rounded-full bg-success" />
                {t("запись")} <b className="font-semibold text-foreground tabular-nums">{fmtRate(activity.at(-1)?.w ?? 0)}</b>
              </span>
              <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                <span aria-hidden className="w-4 border-t-2 border-dashed border-warning" />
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

      {/* температура по записям истории */}
      <Panel
        id="disk-tab-temp-history"
        title={t("Температура")}
        hintId="hint-temp-history"
        hint={t("Температура носителя из SMART на момент каждой записи истории. Данные копятся с этой версии DiskWarden.")}
        icon={<Thermometer className="h-4 w-4 text-warning" />}
      >
        {hasTemp ? (
          <LazyChart id="disk-tab-temp-chart" height={220}>
            <TempHistoryChart points={details.history} range={range} temps={temps} />
          </LazyChart>
        ) : (
          <EmptyState
            id="temp-history-empty"
            icon={<Thermometer className="h-5 w-5" />}
            title={t("Данные ещё копятся")}
            description={t("Температура записывается в историю с этой версии программы — график появится, когда наберутся точки.")}
            className="py-6"
          />
        )}
      </Panel>

      {/* здоровье: месячная карта — тон по уровню ресурса за день */}
      {hasLife && (
        <>
          <Panel
            id="disk-tab-health-history"
            title={t("Здоровье и износ")}
            hintId="hint-health-history"
            hint={t("Цвет ячейки — уровень остатка ресурса за день: зелёный — норма, жёлтый — внимание, красный — ресурс на исходе. Яркость — насколько ресурс израсходован.")}
            icon={<Activity className="h-4 w-4 text-success" />}
          >
            {(() => {
              const map = buildMonthMap(
                details.history,
                (p) => (p.lifeP != null ? p.lifeP : null),
                (dayMs, v) => `${new Date(dayMs).toLocaleDateString(numberLocale)} — ${t("ресурс")} ${Math.round(v)} %`,
                lifeLevel,
                "min",
                (v) => (100 - v) / 100,
              );
              return <MonthHeatmapGrid id="history-health-map" cells={map.cells} weeks={map.weeks} monthLabels={map.monthLabels} />;
            })()}
          </Panel>
        </>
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
              <span className="inline-flex items-center gap-1.5"><span aria-hidden className="h-1.5 w-1.5 rounded-full bg-destructive" />{t("Переназначенные")}</span>
              <span className="inline-flex items-center gap-1.5"><span aria-hidden className="w-4 border-t-2 border-dashed border-warning" />{t("Нестабильные")}</span>
              <span className="inline-flex items-center gap-1.5"><span aria-hidden className="h-1.5 w-1.5 rounded-full bg-info" />{t("Неисправимые")}</span>
            </span>
          }
        >
          <LazyChart id="disk-tab-sector-chart" height={180}>
            <SectorHistoryChart points={details.history} range={range} />
          </LazyChart>
        </Panel>
      )}
    </div>
  );
}
