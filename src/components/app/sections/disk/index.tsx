"use client";

// Вкладка конкретного диска: открывается по клику на карточку в обзоре.
// Шапка с кольцом и фактами → прогноз → ресурс → графики → правила диска;
// полные сведения и таблица SMART — в выезжающей справа панели «Сведения».

import { t } from "@/lib/i18n";
import { capFirst } from "@/lib/utils";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft, Brush, Info, PieChart, Plus, Signal, Thermometer, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { fmtBytes } from "@/lib/format";
import { fetchJson, fetchJsonOk } from "@/lib/client-api";
import { InfoHint } from "../../custom-tooltip";
import { ErrorState, LoadingRows, OsIcon, PageHeader, Panel, RingGaugeCenter, BarSep, alertOutline, detectOs, diskAlertLevel } from "../../ui-kit";
import { ACTIVITY_POLL_MS, ActivityMiniChart, Range, trimActivityWindow } from "./charts";
import { Fact } from "./bits";
import { DiskHistoryTab, HealthForecast } from "./history";
import { DriveLifeBlock, driveTypeLabel } from "./life";
import { SmartTableBlock, SmartUnavailableBox } from "./smart";
import { DiskRulesBlock } from "./rules-block";
import { SpaceAnalyzerDialog } from "../space-analyzer";
import type { ActivityPoint, DiskDetailsDTO, StateDTO, TempPoint } from "@/lib/types";
interface DiskSectionProps {
  state: StateDTO;
  diskId: string;
  onBack: () => void;
  onOpenCleanup: (diskId: string) => void;
  onCreateRule: (diskId: string) => void;
  refresh: () => Promise<void>;
  /** счётчик сохранений правил из модалки: перезагрузить блок правил диска */
  rulesReload?: number;
}

/**
 * Вкладка конкретного диска: открывается по клику на карточку в обзоре.
 * Обзор — базовый экран; «Сведения» открывают боковую панель справа.
 */
export function DiskSection({ state, diskId, onBack, onOpenCleanup, onCreateRule, refresh, rulesReload }: DiskSectionProps) {
  const [range, setRange] = useState<Range>("day");
  const [details, setDetails] = useState<DiskDetailsDTO | null>(null);
  const [notFound, setNotFound] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [histLoading, setHistLoading] = useState(true);
  // боковая панель «Сведения» (полная информация и SMART)
  const [detailsOpen, setDetailsOpen] = useState(false);
  // «Анализ места»: модалка вместо отдельного окна
  const [spaceOpen, setSpaceOpen] = useState(false);

  const disk = useMemo(() => state.disks.find((d) => d.id === diskId) ?? null, [state.disks, diskId]);

  /** «Анализ места» — модалка SpaceAnalyzerDialog поверх вкладки диска */
  const openSpace = useCallback(() => {
    setSpaceOpen(true);
  }, []);

  /** «Очистка» — отдельное окно Windows (как «Анализ места»): повторное нажатие
      просто выводит окно на передний план, в веб-режиме открываем страницу вкладкой. */
  const openCleanupWindow = useCallback(() => {
    const code = disk?.code ?? "";
    void fetchJsonOk("/api/app/cleanup", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ diskCode: code }),
    }).then((r) => {
      if (r === null) window.open(`/cleanup.html?disk=${encodeURIComponent(code)}`, "_blank", "noopener,noreferrer");
    });
  }, [disk?.code]);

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
    const load = async () => {
      if (inFlight || document.hidden) return;
      inFlight = true;
      try {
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
        // температура пишется тем же сэмплером, что и нагрузка (плотные точки за сутки)
        const tq = lastTempT ? `?since=${lastTempT}` : "";
        const tp = await fetchJson<{ points: TempPoint[] }>(`/api/disks/${diskId}/temps${tq}`);
        if (cancelled || !tp?.points?.length) return;
        const tf = tp.points.filter((p) => p.t > lastTempT);
        if (!tf.length) return;
        lastTempT = tf[tf.length - 1].t;
        setTemps((prev) => [...prev, ...tf].slice(-1500));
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

  // полные сведения диска — грузятся один раз на диск (и по «Повторить»);
  // смена диапазона истории вкладку не перезагружает
  useEffect(() => {
    let cancelled = false;
    setDetails(null);
    setNotFound(false);
    fetchJsonOk<DiskDetailsDTO>(`/api/disks/${diskId}`).then((d) => {
      if (!cancelled) {
        if (d && d.id) setDetails(d);
        else setNotFound(true);
      }
    });
    return () => {
      cancelled = true;
    };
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
        if (!cancelled) setHistLoading(false);
        return;
      }
      const full = fullReload.current;
      fullReload.current = false;
      setDetails((prev) => (prev === null || full ? d : { ...prev, history: d.history }));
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

  // скрытый (запомненный, но не подключённый) диск: действия недоступны, оставляем только «Сведения»
  const offline = disk.connected === false;
  const smartSection = details === null ? null : details.kind === "portable" ? (
    <SmartUnavailableBox
      id="disk-tab-smart-mtp"
      tone="success"
      icon={<Thermometer className="h-4 w-4 text-success" />}
      title={t("SMART недоступен для MTP-устройства")}
      hintId="hint-smart-mtp-tab"
      hint={t("Телефон подключён по MTP: он не предоставляет ни SMART, ни команды анализа места. Данные читаются через оболочку Windows в сессии пользователя.")}
      body={details.target}
    />
  ) : details.smartSupported ? (
    <SmartTableBlock smart={details.smart} />
  ) : details.virtualDisk ? (
    <SmartUnavailableBox
      id="disk-tab-smart-virtual"
      tone="teal"
      icon={<Thermometer className="h-4 w-4 text-teal-500" />}
      title={t("SMART недоступен: виртуальный диск")}
      hintId="hint-smart-virtual-tab"
      hint={t("Гипервизор (Hyper-V, VMware, KVM, VirtualBox) не пробрасывает гостевой системе SMART физического накопителя хоста.")}
      body={<>{t("Виртуальный диск не отдаёт таблицу SMART. Для контроля физического накопителя установите DiskWarden на сам хост гипервизора.")}</>}
    />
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
  ) : details.smartUnavailableReason === "removable" ? (
    <SmartUnavailableBox
      id="disk-tab-smart-removable"
      tone="teal"
      icon={<Thermometer className="h-4 w-4 text-teal-500" />}
      title={t("SMART недоступен для съёмного носителя")}
      hintId="hint-smart-removable-tab"
      hint={t("Флешки, карты памяти и внешние USB-накопители обычно не передают SMART через USB-мост.")}
      body={<>{t("Драйвер не отдаёт SMART для съёмного носителя — следите за свободным местом и делайте резервные копии.")}</>}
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
  );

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
                <Button id="btn-disk-cleanup" variant="bare" size="sm" disabled={offline} onClick={openCleanupWindow} className="gap-1.5" aria-label={t("Очистить мусор")}>
                  <Brush className="h-3.5 w-3.5" />
                  <span className="hidden md:inline">{t("Очистить мусор")}</span></Button>
                <Button id="btn-disk-create-rule" variant="bare" size="sm" disabled={offline} onClick={() => onCreateRule(disk.id)} className="gap-1.5" aria-label={t("Создать правило")}>
                  <Plus className="h-3.5 w-3.5" />
                  <span className="hidden md:inline">{t("Создать правило")}</span></Button>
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
            {details.kind !== "network" && details.kind !== "portable" && <HealthForecast details={details} />}
            {details.driveLife && <DriveLifeBlock life={details.driveLife} driveType={details.driveType} temperatureC={details.temperatureC} />}

            {/* графики и история — перенесены из «Истории» в обзор */}
            <DiskHistoryTab details={details} disk={disk} activity={activity} temps={temps} range={range} setRange={setRange} loading={histLoading} pollActivitySec={pollActivitySec} />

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
                <Panel title={t("Подробная информация")} bodyClassName="space-y-3">
                  <div className="grid grid-cols-1 gap-x-5 gap-y-2.5 sm:grid-cols-2">
                    <Fact label={t("Путь")} mono wrap value={details.target} className="sm:col-span-2" />
                    <Fact label={t("Модель")} mono copy value={details.model || "—"} />
                    <Fact label={t("Тип носителя")} value={driveTypeLabel(details.driveType)} />
                    <Fact label={t("Файловая система")} mono value={details.fileSystem || "—"} />
                    <Fact label={t("Серийный номер")} mono wrap copy value={(details.serialNumber ?? disk.serialNumber) || "—"} />
                    {details.kind === "network" && (
                      <Fact label={t("Протокол")} mono value={`${details.protocol ?? disk.protocol ?? "SMB"}${disk.latencyMs > 0 ? ` · ${disk.latencyMs.toFixed(1)} ${t("мс")}` : ""}`} />
                    )}
                    <Fact label={t("Всего")} mono value={fmtBytes(details.totalBytes, 1)} />
                    <Fact label={t("Занято")} mono value={`${fmtBytes(details.usedBytes, 1)} (${details.usagePercent.toFixed(1)} %)`} />
                    <Fact label={t("Свободно")} mono value={fmtBytes(details.freeBytes, 1)} />
                    {details.temperatureC !== null && <Fact label={t("Температура")} mono value={`${details.temperatureC} °C`} />}
                    {details.driveLife?.lifeLeftPercent != null && <Fact label={t("Остаток ресурса")} mono value={`${details.driveLife.lifeLeftPercent} %`} />}
                  </div>
                </Panel>
              )}
              {smartSection}
            </div>
          </aside>
        </div>,
        document.body,
      )}

      {/* «Анализ места» — модалка поверх вкладки диска (отдельное окно больше не открывается) */}
      {disk && (
        <SpaceAnalyzerDialog disk={disk} open={spaceOpen} onOpenChange={setSpaceOpen} onChanged={refresh} />
      )}
    </div>
  );
}
