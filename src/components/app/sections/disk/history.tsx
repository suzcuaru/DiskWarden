"use client";

// Подкладка «История» вкладки диска: все графики изменений по записям истории.

import { t, numberLocale } from "@/lib/i18n";

import { useMemo } from "react";
import { Activity, AlertTriangle, Database, HardDrive, Signal, Thermometer } from "lucide-react";
import { capFirst, cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { HistoryChart } from "../../history-chart";
import { Segmented } from "../../custom-select";
import { EmptyState, Panel, Spinner } from "../../ui-kit";
import { ActivityChart, AttrTile, fmtRate, HealthHistoryChart, LifeHistoryChart, Range, SectorHistoryChart, signedDelta, signedNum, TempHistoryChart } from "./charts";
import { SmartUnavailableBox } from "./smart";
import type { ActivityPoint, DiskDetailsDTO, DiskDTO, HistoryPoint } from "@/lib/types";
// ─────────────── График истории ───────────────

export function DiskHistoryBlock({ details, range, setRange, loading }: { details: DiskDetailsDTO; range: Range; setRange: (r: Range) => void; loading: boolean }) {
  const delta24 = useMemo(() => {
    if (details.sparkline.length < 2) return null;
    return details.sparkline[details.sparkline.length - 1].used - details.sparkline[0].used;
  }, [details]);

  return (
    <Panel
      id="disk-tab-history"
      title={t("История занятого места")}
      hintId="hint-history-range-tab"
      hint={t("Каждые несколько минут движок записывает точку занятости. Сетевые диски опрашиваются по SMB/NFS.")}
      actions={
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
      }
      bodyClassName="space-y-3"
    >
      {loading ? (
        <div className="flex h-[260px] items-center justify-center" data-testid="history-loading">
          <Spinner className="text-muted-foreground" />
        </div>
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

export function DiskHistoryTab({ details, disk, activity, range, setRange, loading, pollActivitySec }: {
  details: DiskDetailsDTO;
  disk: DiskDTO;
  activity: ActivityPoint[];
  range: Range;
  setRange: (r: Range) => void;
  loading: boolean;
  pollActivitySec: number;
}) {
  const hasTemp = details.history.some((p) => p.tempC != null);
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
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 xl:grid-cols-5" id="disk-tab-smart-tiles">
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
          <>
            <TempHistoryChart points={details.history} range={range} />
          </>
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

      {/* остаток ресурса (SMART) по записям истории */}
      {hasLife && (
        <Panel
          id="disk-tab-life-history"
          title={t("Ресурс носителя")}
          hintId="hint-life-history"
          hint={t("Остаток ресурса носителя (SMART) на момент каждой записи истории.")}
          icon={<HardDrive className="h-4 w-4 text-success" />}
        >
          <LifeHistoryChart points={details.history} range={range} />
        </Panel>
      )}

      {/* здоровье — сплошная, износ — пунктир; прогноз по накопленным замерам */}
      {hasLife && (
        <>
          <Panel
            id="disk-tab-health-history"
            title={t("Здоровье и износ")}
            hintId="hint-health-history"
            hint={t("Сплошная линия — остаток ресурса, пунктир — накопленный износ (100 минус остаток).")}
            icon={<Activity className="h-4 w-4 text-success" />}
            actions={
              <span className="flex items-center gap-3 text-[11px] text-muted-foreground">
                <span className="inline-flex items-center gap-1.5"><span className="h-0.5 w-4 bg-success" />{t("здоровье")}</span>
                <span className="inline-flex items-center gap-1.5"><span className="border-t-2 border-dashed border-warning" />{t("износ")}</span>
              </span>
            }
          >
            <HealthHistoryChart points={details.history} range={range} />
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
          <SectorHistoryChart points={details.history} range={range} />
        </Panel>
      )}
    </div>
  );
}
