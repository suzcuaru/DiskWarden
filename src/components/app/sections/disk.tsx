"use client";

import { t, plural, numberLocale, lazy } from "@/lib/i18n";

import { useCallback, useEffect, useId, useMemo, useState } from "react";
import { Activity, AlertTriangle, ArrowLeft, Brush, Clock, Database, HardDrive, PieChart, Play, Plus, Signal, Thermometer } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { ruleRunToast } from "@/lib/toasts";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { fmtBytes, fmtIn } from "@/lib/format";
import { fetchJson } from "@/lib/client-api";
import { HistoryChart } from "../history-chart";
import { Segmented } from "../custom-select";
import { InfoHint } from "../custom-tooltip";
import { DataTable, Th, EmptyState, ErrorState, HealthBadge, HeroTile, LoadingRows, Panel, ProgressBar, RingGaugeCenter, Spinner, StatTile, TemperatureBadge, TRIGGER_META, diskAlertLevel, alertOutline, tempLevelTone, lifeLevel, toneText, toneFill } from "../ui-kit";
import { SpaceAnalyzerDialog } from "./space-analyzer";
import { Area, AreaChart, CartesianGrid, ComposedChart, Line, LineChart, ReferenceLine, ResponsiveContainer, Tooltip as RTooltip, XAxis, YAxis } from "recharts";
import { TEMP_CRIT, TEMP_WARN } from "@/lib/levels";
import type { ActivityPoint, CleanupRuleDTO, DiskDTO, DiskDetailsDTO, DriveLifeDTO, HistoryPoint, StateDTO } from "@/lib/types";

interface DiskSectionProps {
  state: StateDTO;
  diskId: string;
  onBack: () => void;
  onOpenCleanup: (diskId: string) => void;
  onCreateRule: (diskId: string) => void;
  refresh: () => Promise<void>;
}

type Range = "day" | "week" | "month";
type DiskTab = "overview" | "history";

/**
 * Вкладка конкретного диска: открывается по клику на карточку в обзоре.
 * Ресурс носителя → история занятости → сведения → SMART → правила диска.
 */
export function DiskSection({ state, diskId, onBack, onOpenCleanup, onCreateRule, refresh }: DiskSectionProps) {
  /** диалог «Анализ места» (WinDirStat-подобное дерево) */
  const [spaceOpen, setSpaceOpen] = useState(false);
  const [range, setRange] = useState<Range>("day");
  const [details, setDetails] = useState<DiskDetailsDTO | null>(null);
  const [notFound, setNotFound] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [histLoading, setHistLoading] = useState(true);
  // подкладка внутри вкладки диска: обзор / история графиков
  const [tab, setTab] = useState<DiskTab>("overview");

  const disk = useMemo(() => state.disks.find((d) => d.id === diskId) ?? null, [state.disks, diskId]);

  // у нового диска история не показываем сразу — начинаем с обзора
  useEffect(() => {
    setTab("overview");
  }, [diskId]);

  // живая скорость чтения/записи (период сэмпла — настройка pollActivitySec)
  const [activity, setActivity] = useState<ActivityPoint[]>([]);
  const pollActivitySec = state.settings.pollActivitySec || 10;

  useEffect(() => {
    if (!disk || disk.kind === "network") return;
    let cancelled = false;
    const load = async () => {
      try {
        const d = await fetchJson<{ points: ActivityPoint[] }>(`/api/disks/${diskId}/activity`);
        if (!cancelled && d) setActivity(d.points ?? []);
      } catch {
        /* сэмплер мог ещё не подготовить данные */
      }
    };
    void load();
    const iv = setInterval(load, pollActivitySec * 1000);
    return () => {
      cancelled = true;
      clearInterval(iv);
    };
  }, [disk, diskId, pollActivitySec]);
  const delta24 = useMemo(() => {
    if (!details || details.sparkline.length < 2) return null;
    return details.sparkline[details.sparkline.length - 1].used - details.sparkline[0].used;
  }, [details]);

  // полные сведения диска — грузятся один раз на диск (и по «Повторить»);
  // смена диапазона истории вкладку не перезагружает
  useEffect(() => {
    let cancelled = false;
    setDetails(null);
    setNotFound(false);
    fetch(`/api/disks/${diskId}`)
      .then((r) => (r.ok ? r.json() : Promise.reject(new Error("not found"))))
      .then((d: DiskDetailsDTO) => {
        if (!cancelled && d && d.id) setDetails(d);
      })
      .catch(() => {
        if (!cancelled) setNotFound(true);
      });
    return () => {
      cancelled = true;
    };
  }, [diskId, attempt]);

  // история — единственное, что зависит от диапазона: обновляется только график
  useEffect(() => {
    let cancelled = false;
    setHistLoading(true);
    fetch(`/api/disks/${diskId}?range=${range}`)
      .then((r) => (r.ok ? r.json() : Promise.reject(new Error("no history"))))
      .then((d: DiskDetailsDTO) => {
        if (cancelled || !d || !d.id) return;
        setDetails((prev) => (prev === null ? d : { ...prev, history: d.history }));
        setHistLoading(false);
      })
      .catch(() => {
        if (!cancelled) setHistLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [diskId, range, attempt]);

  if (!disk) {
    return (
      <div className="space-y-4" data-testid="section-disk">
        <div className="rounded-xl border border-border bg-card p-8 text-center text-sm text-muted-foreground">
          {t("Диск не найден. Возможно, он был удалён из конфигурации.")}{" "}{" "}<div className="mt-4">
            <Button id="btn-disk-back-404" variant="outline" size="sm" onClick={onBack}>
              <ArrowLeft className="h-3.5 w-3.5" />
              {t("К обзору")}</Button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-5" data-testid="section-disk">
      {/* шапка вкладки */}
      <Panel
        id={`disk-tab-card-${disk.code}`}
        testId="disk-tab-header"
        className={alertOutline(diskAlertLevel(disk))}
        bodyClassName="p-4 sm:p-5"
      >
        {/* кольцо центрируется по вертикали относительно строки — его центр
            совпадает с центром шапки-панели (раньше было прижато к верху) */}
        <div className="flex flex-col items-center gap-5 sm:flex-row sm:items-center">
          <RingGaugeCenter percent={disk.usagePercent} total={fmtBytes(disk.totalBytes, 0)} used={fmtBytes(disk.usedBytes, 1)} size={128} />

          <div className="min-w-0 flex-1 space-y-2 text-center sm:text-left">
            <div className="flex flex-wrap items-center justify-center gap-1.5 sm:justify-start">
              <h2 className="text-lg font-bold" id="disk-tab-title">{disk.name}</h2>
              {disk.isSystem && <span className="whitespace-nowrap text-sm font-medium text-muted-foreground">{t("Системный")}</span>}
              <HealthBadge health={disk.health} />
              {disk.temperatureC !== null && <TemperatureBadge tempC={disk.temperatureC} />}
            </div>
            {/* факты сеткой — занимают всю ширину панели вместо одной усечённой строки */}
            <div className="grid grid-cols-2 gap-x-6 gap-y-1.5 pt-1 text-left sm:grid-cols-3 xl:grid-cols-3" id="disk-tab-facts">
              <Fact label={t("Путь")} mono value={disk.target} title={disk.target} />
              <Fact label={t("Модель")} mono value={disk.model || "—"} title={disk.model} />
              <Fact label={t("Файловая система")} mono value={disk.fileSystem || "—"} />
              <Fact label={t("Тип носителя")} value={driveTypeLabel(disk.driveType)} />
              {disk.kind === "network" && (
                <Fact label={t("Протокол")} mono value={`${details?.protocol ?? disk.protocol ?? "SMB"}${disk.latencyMs > 0 ? ` · ${disk.latencyMs.toFixed(1)} ${t("мс")}` : ""}`} />
              )}
              {/* серийник занимает остаток строки целиком — длинные NVMe-номера не обрезаются */}
              <Fact label={t("Серийный номер")} mono wrap className="col-span-2 xl:col-span-2" value={(disk.serialNumber ?? details?.serialNumber) || "—"} title={disk.serialNumber ?? details?.serialNumber ?? undefined} />
            </div>

            <div className="flex flex-wrap items-center justify-center gap-2 pt-1 sm:justify-start">
              <Button id="btn-disk-cleanup" size="sm" onClick={() => onOpenCleanup(disk.id)} className="gap-1.5">
                <Brush className="h-3.5 w-3.5" />
                {t("Очистить мусор")}</Button>
              <Button id="btn-disk-create-rule" size="sm" onClick={() => onCreateRule(disk.id)} className="gap-1.5" title={t("Создать правило очистки для этого диска")}>
                <Plus className="h-3.5 w-3.5" />
                {t("Создать правило")}</Button>
              <Button id="btn-disk-space" size="sm" onClick={() => setSpaceOpen(true)} className="gap-1.5" title={t("Анализ места: дерево папок с размерами, выделение и удаление")}>
                <PieChart className="h-3.5 w-3.5" />
                {t("Анализ места")}</Button>
            </div>
          </div>

          {/* текущая скорость чтения/записи — живой график справа в шапке */}
          {details && details.kind !== "network" && (
            <div className="w-full shrink-0 space-y-1.5 lg:w-[23rem]" id="disk-tab-activity">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-muted-foreground">
                {t("Активность (сейчас)")}
                <InfoHint id="hint-disk-activity" content={t("Скорость чтения и записи и нагрузка диска (% активного времени, как в диспетчере задач) в реальном времени; обновление раз в {v1} сек.", { v1: state.settings.pollActivitySec || 10 })} />
              </div>
              <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
                <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                  <span aria-hidden className="h-1.5 w-1.5 rounded-full bg-info" />
                  {t("чтение")} <b className="font-semibold text-foreground tabular-nums">{fmtRate(activity.at(-1)?.r ?? 0)}</b>
                </span>
                <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                  <span aria-hidden className="h-1.5 w-1.5 rounded-full bg-success" />
                  {t("запись")} <b className="font-semibold text-foreground tabular-nums">{fmtRate(activity.at(-1)?.w ?? 0)}</b>
                </span>
              </div>
              <ActivityChart points={activity} />
            </div>
          )}
        </div>
      </Panel>

      {/* подкладки: обзор / история — переключатель между шапкой и содержимым */}
      <div className="flex items-center justify-between gap-2" id="disk-subtab-bar">
        <Segmented<DiskTab>
          id="disk-subtab"
          ariaLabel={t("Раздел вкладки диска")}
          value={tab}
          onChange={setTab}
          options={[
            { value: "overview", label: t("Обзор") },
            { value: "history", label: t("История") },
          ]}
        />
      </div>

      {/* содержимое */}
      {notFound ? (
        <ErrorState
          id="disk-tab-error"
          title={t("Не удалось загрузить данные диска")}
          description={t("Сведения о диске и SMART не пришли от движка. Попробуйте обновить вкладку.")}
          onRetry={() => setAttempt((a) => a + 1)}
          retryId="btn-disk-retry"
        />
      ) : details === null ? (
        <LoadingRows rows={3} />
      ) : tab === "history" ? (
        <DiskHistoryTab details={details} disk={disk} activity={activity} range={range} setRange={setRange} loading={histLoading} pollActivitySec={pollActivitySec} />
      ) : (
        <>
          {details.driveLife && <DriveLifeBlock life={details.driveLife} driveType={details.driveType} temperatureC={details.temperatureC} />}

          {/* SMART */}
          {details.smartSupported ? (
            <SmartTableBlock smart={details.smart} />
          ) : details.kind === "network" ? (
            <SmartUnavailableBox
              id="disk-tab-smart-network"
              tone="teal"
              icon={<Signal className="h-4 w-4 text-teal-500" />}
              title={t("SMART недоступен для сетевого диска")}
              hintId="hint-smart-network-tab"
              hint={t("Протоколы SMB и NFS не передают атрибуты SMART удалённого носителя. Состояние отслеживается по доступности тома, задержке и динамике занятого места.")}
              body={<>{details.target} · {details.protocol ?? "SMB"} — {t("смотрите консоль NAS или включите SMART на самом устройстве")}</>}
            />
          ) : (
            <SmartUnavailableBox
              id="disk-tab-smart-norights"
              tone="success"
              icon={<Thermometer className="h-4 w-4 text-success" />}
              title={t("Полная таблица SMART недоступна")}
              hintId="hint-smart-local-tab"
              hint={t("Драйвер Windows не отдаёт таблицу атрибутов этого носителя текущему процессу. Больше данных даёт служба DiskWarden или запуск от имени администратора.")}
              body={<>{details.temperatureC !== null
                ? t("Температура и состояние определяются, но полный список атрибутов недоступен")
                : t("Драйвер не отдаёт по этому диску данные SMART")}
              {" — "}{t("запустите приложение от имени администратора")}</>}
            />
          )}

          <DiskRulesBlock diskId={diskId} refresh={refresh} />
        </>
      )}

      {/* анализ места: дерево папок с размерами, выделение, удаление */}
      <SpaceAnalyzerDialog disk={disk} open={spaceOpen} onOpenChange={setSpaceOpen} />
    </div>
  );
}

// ─────────────── График истории ───────────────

function DiskHistoryBlock({ details, range, setRange, loading }: { details: DiskDetailsDTO; range: Range; setRange: (r: Range) => void; loading: boolean }) {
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
        <span className="text-muted-foreground/60">{t("· точек:")}{details.history.length}</span>
      </div>
    </Panel>
  );
}

// ─────────────── Подкладка «История»: графики изменений ───────────────

/**
 * Все графики истории одного диска: занятость (с диапазоном), температура,
 * ресурс носителя (SMART) и текущая нагрузка (если диск локальный).
 */
function DiskHistoryTab({ details, disk, activity, range, setRange, loading, pollActivitySec }: {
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
            {/* все пять плиток всегда: у счётчиков секторов без данных — «—», сетка не рассыпается */}
            <AttrTile id="smart-tile-hours" label={t("Наработка")} value={sHours.length ? `${sHours.at(-1)!.v.toLocaleString(numberLocale)} ч` : "—"} points={sHours} valueColor="var(--info)" delta={signedDelta(sHours, (d) => `${signedNum(d)} ч`)} />
            <AttrTile id="smart-tile-tbw" label={t("Всего записано")} value={sTbw.length ? fmtBytes(sTbw.at(-1)!.v, 1) : "—"} points={sTbw} valueColor="var(--chart-1)" delta={signedDelta(sTbw, (d) => (d >= 0 ? `+${fmtBytes(d, 1)}` : `−${fmtBytes(-d, 1)}`))} />
            <AttrTile id="smart-tile-realloc" label={t("Переназначенные секторы")} value={sRealloc.length ? sRealloc.at(-1)!.v.toLocaleString(numberLocale) : "—"} points={sRealloc} valueColor={sRealloc.at(-1)?.v ? "var(--destructive)" : undefined} delta={signedDelta(sRealloc, signedNum, true)} />
            <AttrTile id="smart-tile-pending" label={t("Нестабильные секторы")} value={sPending.length ? sPending.at(-1)!.v.toLocaleString(numberLocale) : "—"} points={sPending} valueColor={sPending.at(-1)?.v ? "var(--warning)" : undefined} delta={signedDelta(sPending, signedNum, true)} />
            <AttrTile id="smart-tile-uncorrect" label={t("Неисправимые секторы")} value={sUncorrect.length ? sUncorrect.at(-1)!.v.toLocaleString(numberLocale) : "—"} points={sUncorrect} valueColor={sUncorrect.at(-1)?.v ? "var(--destructive)" : undefined} delta={signedDelta(sUncorrect, signedNum, true)} />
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
          <TempHistoryChart points={details.history} range={range} />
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
              <span className="inline-flex items-center gap-1.5"><span aria-hidden className="h-1.5 w-1.5 rounded-full bg-warning" />{t("Нестабильные")}</span>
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

// ─────────────── Графики температуры и ресурса (история) ───────────────

function TempHistoryChart({ points, range, height = 220 }: { points: HistoryPoint[]; range: Range; height?: number }) {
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
          <YAxis
            domain={[0, max]}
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
          <Area type="monotone" dataKey="c" stroke="var(--warning)" strokeWidth={2} fill={`url(#temp-${gradId})`} dot={false} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4, fill: "var(--warning)" }} />
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}

function LifeHistoryChart({ points, range, height = 200 }: { points: HistoryPoint[]; range: Range; height?: number }) {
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
          <Area type="monotone" dataKey="l" stroke="var(--success)" strokeWidth={2} fill="url(#life-hist)" dot={false} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4, fill: "var(--success)" }} />
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}

// ─────────────── Секторы SMART и плитки метрик (история) ───────────────

/** Многослойный ступенчатый график счётчиков 05/197/198 по записям истории. */
function SectorHistoryChart({ points, range, height = 180 }: { points: HistoryPoint[]; range: Range; height?: number }) {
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
          <Line type="stepAfter" dataKey="r" stroke="var(--destructive)" strokeWidth={2} dot={{ r: 2, fill: "var(--destructive)" }} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4 }} />
          <Line type="stepAfter" dataKey="s" stroke="var(--warning)" strokeWidth={2} dot={{ r: 2, fill: "var(--warning)" }} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4 }} />
          <Line type="stepAfter" dataKey="u" stroke="var(--info)" strokeWidth={2} dot={{ r: 2, fill: "var(--info)" }} connectNulls animationDuration={450} animationEasing="ease-out" activeDot={{ r: 4 }} />
        </LineChart>
      </ResponsiveContainer>
    </div>
  );
}

/** Число со знаком для дельт: «+3», «0», «−2». */
function signedNum(n: number): string {
  return `${n > 0 ? "+" : ""}${n.toLocaleString(numberLocale)}`;
}

/** Изменение серии за видимый период: «+12 ч» / «без изменений»; null при <2 точек. */
function signedDelta(arr: { v: number }[], fmt: (d: number) => string, badOnGrow = false): { text: string; bad: boolean } | null {
  if (arr.length < 2) return null;
  const d = arr.at(-1)!.v - arr[0].v;
  if (d === 0) return { text: t("без изменений"), bad: false };
  return { text: fmt(d), bad: badOnGrow && d > 0 };
}

/** Плитка метрики SMART: значение (+дельта за период) и мини-спарклайн серии. */
function AttrTile({ id, label, value, points, valueColor, delta }: { id: string; label: string; value: string; points: { t: number; v: number }[]; valueColor?: string; delta?: { text: string; bad: boolean } | null }) {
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
              <Line type="monotone" dataKey="v" stroke={valueColor ?? "var(--muted-foreground)"} strokeWidth={1.5} dot={false} animationDuration={450} animationEasing="ease-out" activeDot={{ r: 3, fill: valueColor ?? "var(--foreground)" }} />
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

// ─────────────── Факт в шапке диска ───────────────

function Fact({ label, value, mono, title, wrap, className }: { label: string; value: string; mono?: boolean; title?: string; wrap?: boolean; className?: string }) {
  return (
    <div className={cn("min-w-0", className)}>
      <div className="text-[10px] uppercase tracking-wide text-muted-foreground/70">{label}</div>
      <div className={cn("text-xs text-foreground/90", wrap ? "break-all" : "truncate", mono && "font-mono tabular-nums")} title={title ?? value}>{value}</div>
    </div>
  );
}

// ─────────────── Ресурс носителя (главный блок вкладки) ───────────────

function DriveLifeBlock({ life, driveType, temperatureC }: { life: DriveLifeDTO; driveType: string; temperatureC: number | null }) {
  const poh = life.powerOnHours;
  const tbw = life.tbwBytes;
  const rated = life.ratedTbwBytes;
  const tbwPct = tbw !== null && rated !== null && rated > 0 ? (tbw / rated) * 100 : null;
  const lifeLeft = life.lifeLeftPercent;
  const hasLifeMetrics = life.lifeLeftPercent !== null || life.sparePercent !== null || life.wearPercent !== null;

  // главный показатель: остаток ресурса; если носитель его не отдаёт (HDD) — наработка
  const heroHours = poh !== null;
  const heroTone = lifeLeft !== null ? lifeLevel(lifeLeft) : null;
  const tempTone = temperatureC !== null ? tempLevelTone(temperatureC) : null;

  return (
    <Panel
      id="drive-life-block"
      testId="drive-life"
      title={t("Ресурс носителя")}
      hintId="hint-drive-life"
      hint={t("Показатели надёжности носителя из его SMART: остаток ресурса, резервная ёмкость, объём записи, наработка, циклы включения и аварийные отключения.")}
      icon={<HardDrive className="h-4 w-4 text-success" />}
      subtitle={driveTypeLabel(driveType)}
      actions={temperatureC !== null ? (
        <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
          <Thermometer className={cn("h-3.5 w-3.5", toneText[tempTone!])} />
          {t("Температура:")}{" "}<span className={cn("font-semibold tabular-nums", toneText[tempTone!])}>{temperatureC}  °C </span>
        </span>
      ) : (
        <span className="text-xs text-muted-foreground">{t("Температура недоступна")}</span>
      )}
      bodyClassName="space-y-4"
    >
      <div className="grid grid-cols-1 gap-3 lg:grid-cols-[minmax(0,13rem)_minmax(0,1fr)]" id="drive-life-hero">
        {/* главный показатель */}
        <HeroTile
          label={hasLifeMetrics ? t("Остаток ресурса") : t("Наработка")}
          tone={heroTone === "success" ? "emerald" : heroTone === "warning" ? "amber" : heroTone === "danger" ? "red" : "default"}
          value={hasLifeMetrics
            ? (lifeLeft !== null ? <>{lifeLeft}<span className="ml-0.5 text-lg text-muted-foreground"> % </span></> : "—")
            : <>{heroHours ? poh!.toLocaleString(numberLocale) : "—"}<span className="ml-1 text-lg font-semibold text-muted-foreground">{t("ч")}</span></>}
          sub={hasLifeMetrics
            ? (life.wearPercent !== null ? t("износ ячеек: {v1} %", { v1: (life.wearPercent) }) : undefined)
            : (heroHours ? t("≈ {v1} непрерывной работы", { v1: (fmtYears(poh!)) }) : t("по данным SMART"))}
        />

        {/* остальные показатели крупными плитками */}
        <div className="grid grid-cols-2 gap-3 md:grid-cols-4" id="drive-life-stats">
          <StatTile
            id="stat-tbw"
            testId="life-stat-tbw"
            label={t("Всего записано")}
            value={tbw !== null ? fmtBytes(tbw, 1) : "—"}
            sub={tbwPct !== null ? t("{v1}% паспортного ресурса{v2}", { v1: (tbwPct.toFixed(1).replace(".", ",")), v2: (rated !== null ? ` (${fmtBytes(rated, 0)})` : "") }) : t("паспортный ресурс (TBW)")}
            barPercent={tbwPct ?? undefined}
          />
          {hasLifeMetrics && (
            <StatTile
              id="stat-poh"
              testId="life-stat-poh"
              label={t("Наработка")}
              value={poh !== null ? t("{v1} ч", { v1: (poh.toLocaleString(numberLocale)) }) : "—"}
              sub={poh !== null ? t("≈ {v1} непрерывной работы", { v1: (fmtYears(poh)) }) : t("по данным SMART")}
            />
          )}
          <StatTile
            id="stat-cycles"
            testId="life-stat-cycles"
            label={t("Циклы включения")}
            value={life.powerCycles !== null ? life.powerCycles.toLocaleString(numberLocale) : "—"}
            sub={t("включения питания")}
          />
          <StatTile
            id="stat-unsafe"
            testId="life-stat-unsafe"
            label={t("Аварийные отключения")}
            value={life.unsafeShutdowns !== null ? String(life.unsafeShutdowns) : "—"}
            sub={t("без корректного завершения работы")}
            tone={(life.unsafeShutdowns ?? 0) > 50 ? "amber" : "default"}
          />
        </div>
      </div>

      {/* полосы: остаток ресурса / резерв / износ */}
      {hasLifeMetrics && (
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3" id="drive-life-bars">
          {life.lifeLeftPercent !== null && <LifeBar id="life-left" label={t("Остаток ресурса")} percent={life.lifeLeftPercent} inverted />}
          {life.sparePercent !== null && <LifeBar id="spare" label={t("Резервная ёмкость")} percent={life.sparePercent} inverted />}
          {life.wearPercent !== null && <LifeBar id="wear" label={t("Износ ячеек")} percent={life.wearPercent} />}
        </div>
      )}
    </Panel>
  );
}

function LifeBar({ id, label, percent, inverted }: { id: string; label: string; percent: number; inverted?: boolean }) {
  // inverted: больше — лучше (остаток/резерв); иначе больше — хуже (износ); пороги — из levels.ts
  const good = inverted ? percent : 100 - percent;
  const tone = lifeLevel(good);
  return (
    <div className="rounded-lg border border-border bg-muted/20 p-3" id={`bar-${id}`} data-testid={`life-bar-${id}`}>
      <div className="flex items-baseline justify-between gap-2">
        <span className="text-[11px] text-muted-foreground">{label}</span>
        <span className="font-mono text-sm font-bold tabular-nums">{percent} % </span>
      </div>
      <ProgressBar className="mt-2" value={percent} fillClassName={toneFill[tone]} ariaLabel={label} />
    </div>
  );
}

// ─────────────── Правила диска ───────────────

function DiskRulesBlock({ diskId, refresh }: { diskId: string; refresh: () => Promise<void> }) {
  const [rules, setRules] = useState<CleanupRuleDTO[] | null>(null);
  const [runningId, setRunningId] = useState<string | null>(null);

  const load = useCallback(async () => {
    const data = await fetchJson<CleanupRuleDTO[]>("/api/rules");
    if (data) setRules(data.filter((r) => r.diskId === diskId));
  }, [diskId]);

  useEffect(() => {
    load();
  }, [load]);

  const run = async (r: CleanupRuleDTO) => {
    setRunningId(r.id);
    try {
      const data = await fetchJson<{ filesDeleted: number; freedBytes: number }>(`/api/rules/${r.id}/run`, { method: "POST" });
      if (data) {
        ruleRunToast(r.name, data.filesDeleted, data.freedBytes);
        await load();
        await refresh();
      }
    } finally {
      setRunningId(null);
    }
  };

  return (
    <Panel
      id="disk-tab-rules"
      title={t("Правила очистки для этого диска")}
      hintId="hint-disk-rules"
      hint={t("Правила с условием по занятости/остатку срабатывают автоматически при выходе за порог. Создать новые можно во вкладке «Правила».")}
    >
      {rules === null ? (
        <div className="flex items-center justify-center py-6">
          <Spinner className="text-muted-foreground" />
        </div>
      ) : rules.length === 0 ? (
        <EmptyState
          id="disk-rules-empty"
          icon={<Clock className="h-5 w-5" />}
          title={t("Персональных правил нет")}
          description={t("Для этого диска не создано ни одного правила. Во вкладке «Правила» можно настроить автоочистку по расписанию или порогу занятости.")}
          className="py-6"
        />
      ) : (
        <div className="space-y-2">
          {rules.map((r) => {
            const trigger = TRIGGER_META[r.triggerType] ?? TRIGGER_META.manual;
            return (
              <div key={r.id} id={`disk-rule-${r.id}`} className={cn("flex flex-wrap items-center gap-2 rounded-lg border border-border bg-muted/20 px-3 py-2", !r.enabled && "opacity-55")}>
                <span className="inline-flex items-center gap-1 text-xs font-medium">{trigger.icon}{trigger.label}</span>
                <span className="min-w-0 flex-1 truncate text-xs" title={`${r.name} · ${r.path}`}>
                  <span className="font-medium">{r.name}</span>
                  <span className="text-muted-foreground">  · {r.path}</span>
                </span>
                {r.enabled && r.nextRunAt && r.triggerType === "schedule" && (
                  <span className="hidden shrink-0 items-center gap-1 text-[11px] font-medium text-success tabular-nums sm:inline-flex">
                    <Clock className="h-3 w-3" />
                    {fmtIn(r.nextRunAt - Date.now())}
                  </span>
                )}
                <Button id={`btn-disk-rule-run-${r.id}`} size="sm" variant="outline" className="h-7 gap-1 px-2 text-[11px]" onClick={() => run(r)} disabled={!r.enabled || runningId === r.id}>
                  {runningId === r.id ? <Spinner className="h-3 w-3" /> : <Play className="h-3 w-3" />}
                  {t("Запустить")}</Button>
              </div>
            );
          })}
        </div>
      )}
    </Panel>
  );
}

// ─────────────── SMART-таблица: все атрибуты сразу, прокрутка внутри блока ───────────────

const SMART_STATUS: Record<string, { label: string; variant: "success" | "warning" | "danger" }> = lazy({
  ok: { label: () => t("Норма"), variant: "success" },
  caution: { label: () => t("Внимание"), variant: "warning" },
  critical: { label: () => t("Критично"), variant: "danger" },
});

export function SmartTableBlock({ smart }: { smart: DiskDetailsDTO["smart"] }) {
  const caution = smart.filter((s) => s.status !== "ok").length;

  return (
    <Panel
      id="smart-table-block"
      testId="smart-table"
      title={t("SMART-атрибуты")}
      hintId="hint-smart"
      hint={t("SMART-атрибуты носителя: нормированное значение (ниже порога — опасно), худшее за всю жизнь диска и сырое значение с единицей измерения.")}
      subtitle={<span className="font-mono font-normal">{smart.length} {t("атрибутов")}</span>}
      actions={caution > 0 && (
        <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-warning" id="smart-caution-hint">
          <AlertTriangle className="h-3.5 w-3.5" />
          {caution} {plural(caution, "требует внимания", "требуют внимания", "требуют внимания")}
        </span>
      )}
      bodyClassName="space-y-2"
    >
      <DataTable
        head={
          <tr>
            <Th> ID </Th>
            <Th>{t("Атрибут")}</Th>
            <Th className="text-right">{t("Значение")}</Th>
            <Th className="text-right">{t("Худшее")}</Th>
            <Th className="hidden text-right sm:table-cell">{t("Порог")}</Th>
            <Th className="hidden text-right md:table-cell">{t("Сырое значение")}</Th>
          </tr>
        }
        rows={
          <>
            {smart.map((s) => {
              const st = SMART_STATUS[s.status] ?? SMART_STATUS.ok;
              // столбца «Состояние» больше нет: проблемные атрибуты подкрашиваются
              // текстом всей строки (жёлтый/красный), нормальные — без окраски
              const tone = st.variant === "success" ? "" : toneText[st.variant];
              return (
                <tr
                  key={s.attrId}
                  className={cn(
                    "border-t border-border transition-colors hover:bg-accent/40",
                    tone,
                  )}
                  id={`smart-row-${s.attrId}`}
                  data-status={s.status}
                >
                  <td className="px-3 py-2 font-mono text-xs text-muted-foreground">{String(s.attrId).padStart(2, "0")}</td>
                  <td className="px-3 py-2">{s.name}</td>
                  <td className="px-2 py-2 text-right font-mono text-xs tabular-nums">{s.value}</td>
                  <td className={cn("px-2 py-2 text-right font-mono text-xs tabular-nums", !tone && "text-muted-foreground")}>{s.worst}</td>
                  <td className={cn("hidden px-2 py-2 text-right font-mono text-xs tabular-nums sm:table-cell", !tone && "text-muted-foreground")}>{s.threshold}</td>
                  <td className={cn("hidden px-3 py-2 text-right font-mono text-xs tabular-nums md:table-cell", !tone && "text-muted-foreground")}>{s.raw}</td>
                </tr>
              );
            })}
          </>
        }
      />
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-muted-foreground" id="smart-legend">
        <span>{t("Норма")}</span>
        <span className="text-warning">{t("Требует внимания")}</span>
        <span className="text-destructive">{t("Критично")}</span>
        <span>{t("Порог 0 — атрибут не считается диагностическим")}</span>
      </div>
    </Panel>
  );
}

// ─────────────── Общая плашка «SMART недоступен» (сеть / нет прав драйвера) ───────────────

function SmartUnavailableBox({ id, tone, icon, title, hintId, hint, body }: { id: string; tone: "teal" | "success"; icon: React.ReactNode; title: string; hintId: string; hint: string; body: React.ReactNode }) {
  return (
    <div className={cn("rounded-xl border border-dashed border-border bg-muted/30 p-4", tone === "teal" && "border-teal-500/25")} id={id}>
      <div className="flex items-start gap-3">
        <div className={cn("flex h-9 w-9 shrink-0 items-center justify-center rounded-lg", tone === "teal" ? "bg-teal-500/10" : "bg-success/10")}>
          {icon}
        </div>
        <div className="min-w-0 space-y-1">
          <div className="flex items-center gap-2 text-sm font-medium">
            {title}{" "}{" "}<InfoHint id={hintId} content={hint} />
          </div>
          <p className="text-xs leading-relaxed text-muted-foreground">{body}</p>
        </div>
      </div>
    </div>
  );
}

/** «2,1 года» / «5,0 лет» — для наработки в часах. */
function fmtYears(hours: number): string {
  const years = hours / 24 / 365;
  const word = plural(Math.floor(years), "год", "года", "лет");
  return `${years.toFixed(1).replace(".", ",")} ${word}`;
}

function driveTypeLabel(kind: string): string {
  switch (kind) {
    case "nvme": return "NVMe SSD";
    case "ssd": return "SATA SSD";
    case "hdd": return "HDD";
    case "removable": return t("Съёмный носитель (USB)");
    case "share": return t("Сетевой том");
    default: return kind;
  }
}

// ─────────────── Живой график скорости чтения/записи ───────────────

function fmtRate(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "0 " + t("КБ/с");
  if (bps < 1024 * 1024) return `${(bps / 1024).toFixed(0)} ${t("КБ/с")}`;
  if (bps < 1024 * 1024 * 1024) return `${(bps / 1024 / 1024).toFixed(1)} ${t("МБ/с")}`;
  return `${(bps / 1024 / 1024 / 1024).toFixed(2)} ${t("ГБ/с")}`;
}

function ActivityChart({ points, height = 116 }: { points: ActivityPoint[]; height?: number }) {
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
            domain={["dataMin", "dataMax"]}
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
          <Area yAxisId="speed" type="monotone" dataKey="w" stroke="var(--success)" strokeWidth={1.8} fill={`url(#act-w-${gradId})`} dot={false} connectNulls animationDuration={450} animationEasing="ease-out" />
          <Area yAxisId="speed" type="monotone" dataKey="r" stroke="var(--info)" strokeWidth={1.8} fill={`url(#act-r-${gradId})`} dot={false} connectNulls animationDuration={450} animationEasing="ease-out" />
          <Line yAxisId="usage" type="monotone" dataKey="u" stroke="var(--muted-foreground)" strokeWidth={1.5} strokeDasharray="5 4" dot={false} connectNulls animationDuration={450} animationEasing="ease-out" />
        </ComposedChart>
      </ResponsiveContainer>
    </div>
  );
}
