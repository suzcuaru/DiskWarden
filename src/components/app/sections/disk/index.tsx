"use client";

// Вкладка конкретного диска: открывается по клику на карточку в обзоре.
// Шапка с кольцом и фактами → прогноз → ресурс → графики → правила диска;
// полные сведения и таблица SMART — в выезжающей справа панели «Сведения».

import { t } from "@/lib/i18n";
import { capFirst } from "@/lib/utils";
import { categorize, type CatAgg } from "@/lib/space-ext";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft, Brush, Info, PieChart, Settings2, Trash2, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { fmtBytes } from "@/lib/format";
import { fetchJson, fetchJsonOk } from "@/lib/client-api";
import { toast } from "@/hooks/use-toast";
import { CustomTooltip, InfoHint } from "../../custom-tooltip";
import { ErrorState, LoadingRows, OsIcon, PageHeader, Panel, RingGaugeCenter, BarSep, alertOutline, detectOs, diskAlertLevel } from "../../ui-kit";
import { ACTIVITY_POLL_MS, ActivityMiniChart, Range, trimActivityWindow } from "./charts";
import { Fact } from "./bits";
import { DiskHistoryTab, HealthForecast } from "./history";
import { DriveLifeBlock, driveTypeLabel } from "./life";
import { SmartTableBlock } from "./smart";
import { DiskRulesBlock } from "./rules-block";
import { SpaceAnalyzerDialog } from "../space-analyzer";
import { JunkModal } from "../cleanup/junk-modal";
import type { ActivityPoint, DiskDetailsDTO, StateDTO, TempPoint } from "@/lib/types";

interface DiskSectionProps {
  state: StateDTO;
  diskId: string;
  onBack: () => void;
  refresh: () => Promise<void>;
  /** счётчик сохранений правил из модалки: перезагрузить блок правил диска */
  rulesReload?: number;
}

/**
 * Вкладка конкретного диска: открывается по клику на карточку в обзоре.
 * Обзор — базовый экран; «Сведения» открывают боковую панель справа.
 */
// Кэш подробностей диска: вкладка открывается мгновенно из кэша (@880)
const detailsCache = new Map<string, import("@/lib/types").DiskDetailsDTO>();

export function DiskSection({ state, diskId, onBack, refresh, rulesReload }: DiskSectionProps) {
  const [range, setRange] = useState<Range>("day");
  const [details, setDetails] = useState<DiskDetailsDTO | null>(null);
  const [notFound, setNotFound] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [histLoading, setHistLoading] = useState(true);
  // боковая панель «Сведения» (полная информация и SMART)
  const [detailsOpen, setDetailsOpen] = useState(false);
  // меню «Управление» у скрытого диска: выпадающий список с удалением устройства
  const [manageOpen, setManageOpen] = useState(false);
  const [deletingHidden, setDeletingHidden] = useState(false);
  // donut «занято по типам» — из сохранённого анализа места; пусто → панель скрыта
  const [typeCats, setTypeCats] = useState<CatAgg[]>([]);
  const [typeInfo, setTypeInfo] = useState<{ total: number; scannedAt: number } | null>(null);
  const [typeLoading, setTypeLoading] = useState(false);
  // перезагрузка статистики типов после анализа/очистки или открытия панели
  const [typeRev, setTypeRev] = useState(0);
  // кэш по диску: повторное открытие drawer — мгновенно, с фоновым уточнением
  const typeCacheRef = useRef<Map<string, { cats: CatAgg[]; info: { total: number; scannedAt: number } | null }>>(new Map());
  //.prefetch сразу при открытии вкладки диска — панель типов в drawer появляется мгновенно
  useEffect(() => {
    if (!diskId) return;
    const cached = typeCacheRef.current.get(diskId);
    if (cached) {
      setTypeCats(cached.cats);
      setTypeInfo(cached.info);
      setTypeLoading(cached.cats.length === 0);
    } else {
      setTypeCats([]); setTypeInfo(null); setTypeLoading(true);
    }
    let alive = true;
    void (async () => {
      try {
        const res = await fetchJson<{ extStats?: { ext: string; bytes: number; files: number }[]; scannedAt?: number }>(`/api/space/result?diskId=${encodeURIComponent(diskId)}`, { cache: "no-store" });
        if (!alive) return;
        const cats = res ? categorize(res.extStats ?? []) : [];
        const total = res ? (res.extStats ?? []).reduce((a, e) => a + e.bytes, 0) : 0;
        const info = cats.length > 0 && res ? { total, scannedAt: res.scannedAt ?? 0 } : null;
        typeCacheRef.current.set(diskId, { cats, info });
        setTypeCats(cats); setTypeInfo(info);
      } catch {
        if (alive && !cached) { setTypeCats([]); setTypeInfo(null); }
      } finally {
        if (alive) setTypeLoading(false);
      }
    })();
    return () => { alive = false; };
  }, [diskId, typeRev, detailsOpen]);
  // «Анализ места»: модалка вместо отдельного окна
  const [spaceOpen, setSpaceOpen] = useState(false);
  // «Очистка мусора»: модалка поверх вкладки диска (скан → выбор → удаление)
  const [junkOpen, setJunkOpen] = useState(false);
  const handleChanged = useCallback(() => {
    setTypeRev((v) => v + 1);
    void refresh();
  }, [refresh]);

  const disk = useMemo(() => state.disks.find((d) => d.id === diskId) ?? null, [state.disks, diskId]);

  /** «Анализ места» — модалка SpaceAnalyzerDialog поверх вкладки диска */
  const openSpace = useCallback(() => {
    setSpaceOpen(true);
  }, []);

  /** «Очистка мусора» — модалка JunkModal поверх вкладки диска (как «Анализ места»). */
  const openJunk = useCallback(() => {
    setJunkOpen(true);
  }, []);

  // у нового диска панель сведений закрыта
  useEffect(() => {
    setDetailsOpen(false);
  }, [diskId]);

  // закрытие боковой панели по Escape
  useEffect(() => {
    if (!detailsOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setDetailsOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [detailsOpen]);

  // живая активность диска: замеры делает служба с периодом pollActivitySec,
  // клиент каждую секунду забирает только новые точки (пока вкладка видима)
  const [activity, setActivity] = useState<ActivityPoint[]>([]);
  const [temps, setTemps] = useState<TempPoint[]>([]);
  const pollActivitySec = state.settings.pollActivitySec || 5;

  useEffect(() => {
    if (!disk || disk.kind === "network" || disk.kind === "portable") return;
    let cancelled = false;
    let inFlight = false;
    let lastT = 0;
    let lastTempT = 0;
    // первый ответ заменяет ряд, остальные — дополняют (другой диск не смешивается)
    let appendable = false;
    // нагрузка и температура грузятся параллельно — быстрее первый рендер графиков
    const loadAct = async () => {
      const q = lastT ? `?since=${lastT}` : "";
      const d = await fetchJson<{ points: ActivityPoint[] }>(`/api/disks/${diskId}/activity${q}`);
      if (cancelled || !d?.points?.length) return;
      const fresh = d.points.filter((p) => p.t > lastT);
      if (!fresh.length) return;
      lastT = fresh[fresh.length - 1].t;
      setActivity((prev) => {
        const continues = appendable && prev.length > 0 && fresh[0].t > prev[prev.length - 1].t;
        return trimActivityWindow(continues ? [...prev, ...fresh] : fresh, Date.now());
      });
      appendable = true;
    };
    const loadTemp = async () => {
      // температура пишется тем же сэмплером, что и нагрузка (плотные точки за сутки)
      const tq = lastTempT ? `?since=${lastTempT}` : "";
      const tp = await fetchJson<{ points: TempPoint[] }>(`/api/disks/${diskId}/temps${tq}`);
      if (cancelled || !tp?.points?.length) return;
      const tf = tp.points.filter((p) => p.t > lastTempT);
      if (!tf.length) return;
      lastTempT = tf[tf.length - 1].t;
      setTemps((prev) => [...prev, ...tf].slice(-1500));
    };
    const load = async () => {
      if (inFlight || document.hidden) return;
      inFlight = true;
      try {
        await Promise.all([loadAct(), loadTemp()]);
      } catch {
        /* сэмплер мог ещё не подготовить данные */
      } finally {
        inFlight = false;
      }
    };
    void load();
    const iv = setInterval(() => void load(), ACTIVITY_POLL_MS);
    // после разворота или возврата в окно — сразу свежие точки, не ждём тика
    const onVisibility = () => {
      if (!document.hidden) void load();
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      cancelled = true;
      clearInterval(iv);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [disk, diskId]);

  // полные сведения диска — грузит ОДИН эффект ниже (fetch с ?range= возвращает полный DTO);
  // смена диапазона истории вкладку не перезагружает
  useEffect(() => {
    setDetails(detailsCache.get(diskId) ?? null);
    setNotFound(false);
  }, [diskId, attempt]);

  // «тихая» перезагрузка: после очистки, удаления в анализе места или сработавшего правила
  // занятость диска в общем state меняется — данные вкладки обновляются сразу, не дожидаясь опроса
  const [dataVersion, setDataVersion] = useState(0);
  const fullReload = useRef(false);
  const reloadDetails = useCallback(() => {
    fullReload.current = true;
    setDataVersion((v) => v + 1);
  }, []);
  const lastUsed = useRef<number | null>(null);
  const diskUsed = disk?.usedBytes ?? null;
  useEffect(() => {
    if (lastUsed.current === null) {
      lastUsed.current = diskUsed;
      return;
    }
    if (diskUsed !== null && lastUsed.current !== diskUsed) {
      lastUsed.current = diskUsed;
      reloadDetails();
    }
  }, [diskUsed, reloadDetails]);

  // история — единственное, что зависит от диапазона: обновляется только график;
  // при тихой перезагрузке (dataVersion) заменяются все сведения, без обнуления и мигания
  useEffect(() => {
    let cancelled = false;
    setHistLoading(true);
    fetchJsonOk<DiskDetailsDTO>(`/api/disks/${diskId}?range=${range}`).then((d) => {
      if (cancelled || !d || !d.id) {
        if (!cancelled) {
          setHistLoading(false);
          setDetails((prev) => {
            if (prev === null) setNotFound(true);
            return prev;
          });
        }
        return;
      }
      const full = fullReload.current;
      fullReload.current = false;
      setDetails((prev) => (prev === null || full ? d : { ...prev, history: d.history }));
        if (full) detailsCache.set(diskId, d);
      setHistLoading(false);
    });
    return () => {
      cancelled = true;
    };
  }, [diskId, range, attempt, dataVersion]);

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

  // удалить скрытое (запомненное) устройство из списка — как в настройках, «Скрытые и отключённые»
  const deleteHidden = useCallback(async () => {
    setDeletingHidden(true);
    try {
      await fetchJsonOk("/api/disks/remembered", {
        method: "DELETE",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ id: disk.id }),
      });
      toast({ title: t("Устройство удалено из списка") });
      await refresh();
      onBack();
    } catch (e) {
      toast({ title: t("Не удалось удалить"), description: (e as Error).message });
    } finally {
      setDeletingHidden(false);
    }
  }, [disk.id, refresh, onBack]);

  // скрытый (запомненный, но не подключённый) диск: действия недоступны, оставляем только «Сведения»
  const offline = disk.connected === false;
  // SMART/температура/ресурс показываем только там, где они реально есть
  // (локальные и внешние USB); сеть, виртуальные, флешки и MTP — без этих панелей
  const smartSection = details === null ? null : details.smartSupported ? (
    <SmartTableBlock smart={details.smart} />
  ) : null;

  return (
    <div className="space-y-5" data-testid="section-disk">
      {/* действия диска и кнопка «Сведения» (открывает выезжающую справа панель) */}
      <PageHeader
        id="disk-header"
        title={t("Вкладка диска")}
        description=""
        actions={
          <>
            {disk.kind !== "portable" && (
              <>
                <Button id="btn-disk-cleanup" variant="bare" size="sm" disabled={offline} onClick={openJunk} className="gap-1.5" aria-label={t("Очистить мусор")}>
                  <Brush className="h-3.5 w-3.5" />
                  <span className="hidden md:inline">{t("Очистить мусор")}</span></Button>
                <Button id="btn-disk-space" variant="bare" size="sm" disabled={offline} onClick={openSpace} className="gap-1.5" aria-label={t("Анализ места")}>
                  <PieChart className="h-3.5 w-3.5" />
                  <span className="hidden md:inline">{t("Анализ места")}</span></Button>
              </>
            )}
            <BarSep />
            <Button
              id="btn-disk-details"
              variant="bare"
              size="sm"
              onClick={() => setDetailsOpen(true)}
              className="gap-1.5 text-foreground hover:text-foreground"
              aria-expanded={detailsOpen}
              aria-controls="disk-details-drawer"
              aria-label={t("Сведения")}
            >
              <Info className="h-3.5 w-3.5" />
              <span className="hidden md:inline">{t("Сведения")}</span>
            </Button>
            {disk.hidden && (
              <div className="relative">
                <Button
                  id="btn-disk-manage"
                  variant="bare"
                  size="sm"
                  className="gap-1.5"
                  aria-haspopup="menu"
                  aria-expanded={manageOpen}
                  onClick={() => setManageOpen((v) => !v)}
                >
                  <Settings2 className="h-3.5 w-3.5" />
                  <span className="hidden md:inline">{t("Управление")}</span>
                </Button>
                {manageOpen && (
                  <>
                    {/* прозрачная подложка: клик вне меню закрывает его */}
                    <button type="button" aria-hidden tabIndex={-1} className="fixed inset-0 z-40 cursor-default" onClick={() => setManageOpen(false)} />
                    <div id="menu-disk-manage" role="menu" className="absolute right-0 top-full z-50 mt-1 w-56 overflow-hidden rounded-xl border border-border bg-popover p-1.5 shadow-2xl animate-in fade-in zoom-in-95 duration-150">
                      <button
                        type="button"
                        role="menuitem"
                        id="btn-hidden-disk-delete"
                        disabled={deletingHidden}
                        onClick={() => void deleteHidden()}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs text-destructive transition-colors hover:bg-destructive/10 disabled:opacity-50"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                        {t("Удалить устройство")}
                      </button>
                    </div>
                  </>
                )}
              </div>
            )}
          </>
        }
      />

      {/* шапка вкладки: кольцо, название с фактами и активность — ровные колонки одной высоты */}
      <Panel
        id={`disk-tab-card-${disk.code}`}
        testId="disk-tab-header"
        className={alertOutline(diskAlertLevel(disk))}
        bodyClassName="p-3 sm:p-4"
      >
        <div className="flex flex-col gap-3 md:flex-row md:items-stretch md:gap-4">
          <div className="flex shrink-0 items-center justify-center md:w-[148px]">
            <RingGaugeCenter percent={disk.usagePercent} total={fmtBytes(disk.totalBytes, 0)} used={fmtBytes(disk.usedBytes, 1)} size={148} />
          </div>

          <div className="flex min-w-0 flex-1 flex-col justify-center gap-2 text-center sm:text-left">
            <div className="flex items-center justify-center gap-1.5 whitespace-nowrap sm:justify-start">
              {disk.isSystem && (
                <span className="inline-flex shrink-0 items-center text-muted-foreground">
                  <OsIcon os={detectOs()} className="h-5 w-5" />
                </span>
              )}
              <h2 className="min-w-0 max-w-full truncate text-lg font-bold" id="disk-tab-title">{disk.name}</h2>
            </div>
            <div className="grid grid-cols-1 gap-y-1 rounded-md bg-muted/30 px-2.5 py-1.5 text-left" id="disk-tab-facts">
              <Fact label={t("Модель")} mono copy value={disk.model || "—"} />
              <Fact label={t("Файловая система")} mono value={disk.fileSystem || "—"} />
              {disk.kind === "network" && (
                <Fact label={t("Протокол")} mono value={`${details?.protocol ?? disk.protocol ?? "SMB"}${disk.latencyMs > 0 ? ` · ${disk.latencyMs.toFixed(1)} ${t("мс")}` : ""}`} />
              )}
              {disk.kind === "network" && (
                <Fact label={t("Учётная запись")} value={(details?.credUser ?? disk.credUser) || t("Не задана")} />
              )}
              <Fact label={t("Серийный номер")} mono wrap copy value={(disk.serialNumber ?? details?.serialNumber) || "—"} />
            </div>
          </div>

          {details && details.kind !== "network" && details.kind !== "portable" && (
            <div className="flex min-w-0 flex-col justify-between gap-2 rounded-lg border border-border/60 bg-muted/20 px-3 py-2.5 md:w-[22rem] md:shrink-0 xl:w-[27rem]" id="disk-tab-activity">
              <div className="flex flex-nowrap items-center gap-x-2 overflow-hidden whitespace-nowrap text-[11px] text-muted-foreground">
                <span className="inline-flex min-w-0 items-center gap-1.5 truncate font-semibold">
                  {t("Активность (сейчас)")}
                  <InfoHint id="hint-disk-activity" content={t("Скорость чтения и записи и нагрузка диска (% активного времени, как в диспетчере задач) в реальном времени; обновление раз в {v1} сек.", { v1: pollActivitySec })} />
                </span>
                <span className="inline-flex shrink-0 items-center gap-1.5"><span aria-hidden className="w-3.5 border-t-2 border-dashed border-info" />{capFirst(t("чтение"))}</span>
                <span className="inline-flex shrink-0 items-center gap-1.5"><span aria-hidden className="w-3.5 border-t-2 border-dashed border-success" />{capFirst(t("запись"))}</span>
                <span className="inline-flex shrink-0 items-center gap-1.5"><span aria-hidden className="w-3.5 border-t-2 border-warning" />{capFirst(t("нагрузка"))}</span>
              </div>
              <ActivityMiniChart points={activity} height={124} />
            </div>
          )}
        </div>
      </Panel>

      <div className="space-y-5">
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
        ) : (
          <>
            {/* прогноз по SMART — перед блоком ресурса и температурой */}
            {details.driveLife && <HealthForecast details={details} />}
            {details.driveLife && <DriveLifeBlock life={details.driveLife} driveType={details.driveType} temperatureC={details.temperatureC} />}

            {/* графики и история — перенесены из «Истории» в обзор */}
            <DiskHistoryTab details={details} disk={disk} activity={activity} temps={temps} range={range} setRange={setRange} loading={histLoading} pollActivitySec={pollActivitySec} keepPreviousYear={state.settings.keepPreviousYear !== false} />

            <DiskRulesBlock diskId={diskId} diskTarget={disk.target} refresh={refresh} reloadSignal={rulesReload} />
          </>
        )}
      </div>

      {/* выезжающая справа панель «Сведения»: портал в body, поверх всего окна,
          прокрутка — внутри самой панели */}
      {typeof document !== "undefined" && createPortal(
        <div className={detailsOpen ? "fixed inset-0 z-60" : "pointer-events-none fixed inset-0 z-60"} aria-hidden={!detailsOpen}>
          {/* фон без затемнения, но с размытием (просьба пользователя): интерфейс за
              панелью остаётся видимым, но размыт; клик по области закрывает панель */}
          <div
            className={`absolute inset-0 backdrop-blur-md transition-opacity duration-300 ease-out motion-reduce:transition-none ${detailsOpen ? "opacity-100" : "opacity-0"}`}
            onClick={() => setDetailsOpen(false)}
          />
          <aside
            id="disk-details-drawer"
            role="dialog"
            aria-modal="true"
            aria-label={t("Сведения")}
            data-testid="disk-details-drawer"
            data-open={detailsOpen}
            className={`absolute right-0 top-0 flex h-full w-full max-w-2xl flex-col border-l border-border bg-card shadow-2xl transition-transform duration-300 ease-[cubic-bezier(0.22,0.61,0.36,1)] motion-reduce:transition-none ${detailsOpen ? "translate-x-0" : "translate-x-full"}`}
          >
            <div className="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
              <div className="flex min-w-0 items-center gap-2">
                <Info className="h-4 w-4 shrink-0 text-primary" />
                <h3 className="truncate text-sm font-semibold">{t("Сведения")}</h3>
              </div>
              <Button id="btn-disk-details-close" variant="ghost" size="icon" className="h-7 w-7" onClick={() => setDetailsOpen(false)} aria-label={t("Закрыть")}>
                <X className="h-4 w-4" />
              </Button>
            </div>
            <div className="app-scroll min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain p-4">
              {details && (
                <Panel title={t("Подробная информация")} bodyClassName="space-y-2.5">
                  <div className="grid grid-cols-1 gap-x-5 gap-y-2.5 sm:grid-cols-2">
                    <Fact label={t("Модель")} mono copy value={details.model || "—"} />
                    <Fact label={t("Тип носителя")} value={driveTypeLabel(details.driveType)} />
                    <Fact label={t("Файловая система")} mono value={details.fileSystem || "—"} />
                    <Fact label={t("Серийный номер")} mono wrap copy value={(details.serialNumber ?? disk.serialNumber) || "—"} />
                    {details.kind === "network" && (
                      <Fact label={t("Протокол")} mono value={`${details.protocol ?? disk.protocol ?? "SMB"}${disk.latencyMs > 0 ? ` · ${disk.latencyMs.toFixed(1)} ${t("мс")}` : ""}`} />
                    )}
                    {details.kind === "network" && (
                      <Fact label={t("Учётная запись")} value={details.credUser || t("Не задана")} />
                    )}
                    <Fact label={t("Всего")} mono value={fmtBytes(details.totalBytes, 1)} />
                    <Fact label={t("Занято")} mono value={`${fmtBytes(details.usedBytes, 1)} (${details.usagePercent.toFixed(1)} %)`} />
                    <Fact label={t("Свободно")} mono value={fmtBytes(details.freeBytes, 1)} />
                    {details.temperatureC !== null && <Fact label={t("Температура")} mono value={`${details.temperatureC} °C`} />}
                    {details.driveLife?.lifeLeftPercent != null && <Fact label={t("Остаток ресурса")} mono value={`${details.driveLife.lifeLeftPercent} %`} />}
                    <Fact label={t("Путь")} mono wrap value={details.target} />
                  </div>
                </Panel>
              )}
              {details && typeLoading && typeCats.length === 0 && (
                <Panel title={t("Занято по типам файлов")} bodyClassName="space-y-3">
                  <div className="animate-pulse space-y-2">
                    <div className="h-4 w-full rounded-md bg-muted" />
                    <div className="grid min-w-0 grid-cols-1 gap-y-2 sm:grid-cols-2">
                      {[0, 1, 2, 3, 4, 5].map((i) => (
                        <div key={i} className="h-3.5 rounded bg-muted" style={{ width: (88 - i * 7) + "%" }} />
                      ))}
                    </div>
                  </div>
                </Panel>
              )}
              {details && typeCats.length > 0 && typeInfo && (() => {
                // полоса scaled to full disk capacity: свободное место остаётся пустым
                const diskTotal = details.totalBytes > 0 ? details.totalBytes : (disk?.totalBytes ?? typeInfo.total);
                const base = diskTotal > 0 ? diskTotal : 1;
                let off = 0;
                return (
                <Panel title={t("Занято по типам файлов")} bodyClassName="space-y-3">
                  <div className="relative h-4 w-full rounded-md bg-muted" data-testid="disk-type-bar">
                    {typeCats.map((c) => {
                      const pct = Math.min(100, (c.bytes / base) * 100);
                      const left = off;
                      off += pct;
                      return (
                        <CustomTooltip
                          key={c.id}
                          style={{ position: "absolute", left: `${left}%`, width: `${pct}%`, top: 0, bottom: 0 }}
                          content={
                            <span className="block space-y-0.5 text-left">
                              <span className="block whitespace-nowrap font-semibold">{t(c.label)}</span>
                              <span className="block whitespace-nowrap">{fmtBytes(c.bytes, 1)} · {pct.toLocaleString("ru-RU", { maximumFractionDigits: 1 })} %</span>
                              <span className="block whitespace-nowrap">{t("файлов")}: {c.files.toLocaleString("ru-RU")}</span>
                            </span>
                          }
                        >
                          <span
                            data-testid="disk-type-seg"
                            className="absolute inset-x-0 top-1/2 block h-4 -translate-y-1/2 rounded-[3px] transition-all duration-150 hover:z-10 hover:h-7 hover:brightness-125"
                            style={{ backgroundColor: c.color, opacity: c.id === "other" ? 0.35 : 1 }}
                          />
                        </CustomTooltip>
                      );
                    })}
                  </div>
                  <div className="grid min-w-0 grid-cols-1 gap-x-4 gap-y-1 sm:grid-cols-2">
                      {typeCats.map((c) => {
                        const pct = (c.bytes / base) * 100;
                        return (
                          <div key={c.id} className="flex min-w-0 items-center gap-2 text-xs">
                            <span className="h-2 w-2 shrink-0 rounded-full" style={{ backgroundColor: c.color }} />
                            <span className="truncate text-muted-foreground">{t(c.label)}</span>
                            <span className="ml-auto shrink-0 font-medium tabular-nums">{fmtBytes(c.bytes, 1)}</span>
                            <span className="w-11 shrink-0 text-right tabular-nums opacity-90" style={{ color: c.color }}>{pct.toLocaleString("ru-RU", { maximumFractionDigits: 1 })} %</span>
                          </div>
                        );
                      })}
                  </div>
                  <p className="flex flex-wrap items-center justify-between gap-x-3 text-[11px] text-muted-foreground">
                    <span>{t("По данным последнего анализа места")}</span>
                    {typeInfo.scannedAt > 0 && (
                      <span className="tabular-nums">{new Date(typeInfo.scannedAt > 1e12 ? typeInfo.scannedAt : typeInfo.scannedAt * 1000).toLocaleString()}</span>
                    )}
                  </p>
                </Panel>
                );
              })()}
              {smartSection}
            </div>
          </aside>
        </div>,
        document.body,
      )}

      {/* «Анализ места» — модалка поверх вкладки диска (отдельное окно больше не открывается) */}
      {disk && (
        <SpaceAnalyzerDialog disk={disk} open={spaceOpen} onOpenChange={setSpaceOpen} onChanged={handleChanged} />
      )}

      {/* «Очистка мусора» — модалка поверх вкладки диска: скан этого диска → выбор → удаление */}
      {disk && (
        <JunkModal disk={disk} open={junkOpen} onOpenChange={setJunkOpen} onChanged={handleChanged} />
      )}
    </div>
  );
}
