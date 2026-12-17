"use client";

// Вкладка конкретного диска: открывается по клику на карточку в обзоре.
// Ресурс носителя → история занятости → сведения → SMART → правила диска.

import { t } from "@/lib/i18n";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowLeft, Brush, PieChart, Plus, Signal, Thermometer } from "lucide-react";
import { Button } from "@/components/ui/button";
import { fmtBytes } from "@/lib/format";
import { fetchJson, fetchJsonOk } from "@/lib/client-api";
import { Segmented } from "../../custom-select";
import { InfoHint } from "../../custom-tooltip";
import { ErrorState, HealthBadge, LoadingRows, OsIcon, PageHeader, Panel, RingGaugeCenter, TemperatureBadge, BarSep, alertOutline, detectOs, diskAlertLevel } from "../../ui-kit";
import { ACTIVITY_POLL_MS, ActivityMiniChart, Range, trimActivityWindow } from "./charts";
import { Fact } from "./bits";
import { DiskHistoryTab } from "./history";
import { DriveLifeBlock, driveTypeLabel } from "./life";
import { HealthForecast } from "./history";
import { SmartTableBlock, SmartUnavailableBox } from "./smart";
import { DiskRulesBlock } from "./rules-block";
import type { ActivityPoint, DiskDetailsDTO, StateDTO, TempPoint } from "@/lib/types";
interface DiskSectionProps {
  state: StateDTO;
  diskId: string;
  onBack: () => void;
  onOpenCleanup: (diskId: string) => void;
  onCreateRule: (diskId: string) => void;
  refresh: () => Promise<void>;
}
type DiskTab = "overview" | "history";

/**
 * Вкладка конкретного диска: открывается по клику на карточку в обзоре.
 * Ресурс носителя → история занятости → сведения → SMART → правила диска.
 */
export function DiskSection({ state, diskId, onBack, onOpenCleanup, onCreateRule, refresh }: DiskSectionProps) {
  const [range, setRange] = useState<Range>("day");
  const [details, setDetails] = useState<DiskDetailsDTO | null>(null);
  const [notFound, setNotFound] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [histLoading, setHistLoading] = useState(true);
  // подкладка внутри вкладки диска: обзор / история графиков
  const [tab, setTab] = useState<DiskTab>("overview");

  const disk = useMemo(() => state.disks.find((d) => d.id === diskId) ?? null, [state.disks, diskId]);

  /** «Анализ места» — отдельное окно Windows в одном экземпляре: повторное нажатие
      просто выводит уже открытое окно на передний план. */
  const openSpace = useCallback(() => {
    const code = disk?.code ?? "";
    void fetchJsonOk("/api/app/space", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ diskCode: code }),
    }).then((r) => {
      // нет GUI (headless/веб-режим): отдельного окна не будет — открываем страницу во вкладке
      if (r === null) window.open(`/space.html?disk=${encodeURIComponent(code)}`, "_blank", "noopener,noreferrer");
    });
  }, [disk?.code]);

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

  // у нового диска история не показываем сразу — начинаем с обзора
  useEffect(() => {
    setTab("overview");
  }, [diskId]);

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

  return (
    <div className="space-y-5" data-testid="section-disk">
      {/* подкладки «Обзор | История» — в верхней панели окна; кнопки действий диска
          перенесены сюда, слева от переключателя (по просьбе пользователя) */}
      <PageHeader
        id="disk-header"
        title={t("Вкладка диска")}
        description=""
        actions={
          <>
            {disk.kind !== "portable" && (
              <>
                <Button id="btn-disk-cleanup" variant="bare" size="sm" onClick={openCleanupWindow} className="gap-1.5">
                  <Brush className="h-3.5 w-3.5" />
                  {t("Очистить мусор")}</Button>
                <Button id="btn-disk-create-rule" variant="bare" size="sm" onClick={() => onCreateRule(disk.id)} className="gap-1.5">
                  <Plus className="h-3.5 w-3.5" />
                  {t("Создать правило")}</Button>
                <Button id="btn-disk-space" variant="bare" size="sm" onClick={openSpace} className="gap-1.5">
                  <PieChart className="h-3.5 w-3.5" />
                  {t("Анализ места")}</Button>
              </>
            )}
            <BarSep />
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
          </>
        }
      />

      {/* шапка вкладки */}
      <Panel
        id={`disk-tab-card-${disk.code}`}
        testId="disk-tab-header"
        className={alertOutline(diskAlertLevel(disk))}
        bodyClassName="p-3 sm:p-4"
      >
        {/* кольцо центрируется по вертикали относительно строки — его центр
            совпадает с центром шапки-панели (раньше было прижато к верху) */}
        <div className="flex flex-col items-center gap-3 sm:flex-row sm:items-center sm:gap-4">
          <RingGaugeCenter percent={disk.usagePercent} total={fmtBytes(disk.totalBytes, 0)} used={fmtBytes(disk.usedBytes, 1)} size={112} />

          <div className="min-w-0 flex-1 basis-full space-y-2.5 text-center sm:text-left sm:basis-[18rem]">
            <div className="flex flex-wrap items-center justify-center gap-1.5 sm:justify-start">
              {/* значок ОС перед названием */}
              {disk.isSystem && (
                <span className="inline-flex shrink-0 items-center text-muted-foreground">
                  <OsIcon os={detectOs()} className="h-5 w-5" />
                </span>
              )}
              <h2 className="min-w-0 max-w-full truncate text-lg font-bold" id="disk-tab-title">{disk.name}</h2>
              {disk.temperatureC !== null && <TemperatureBadge tempC={disk.temperatureC} />}
              <HealthBadge health={disk.health} cause={disk.healthCause} />
            </div>
            {/* факты сеткой; на узких экранах прячем некритичное, чтобы панель не рвалась */}
            <div className="grid grid-cols-1 gap-x-5 gap-y-1.5 pt-1 text-left sm:grid-cols-2 lg:grid-cols-3" id="disk-tab-facts">
              <Fact label={t("Путь")} mono value={disk.target} />
              <Fact label={t("Модель")} mono value={disk.model || "—"} />
              <Fact label={t("Файловая система")} mono value={disk.fileSystem || "—"} className="hidden sm:block" />
              <Fact label={t("Тип носителя")} value={driveTypeLabel(disk.driveType)} />
              {disk.kind === "network" && (
                <Fact label={t("Протокол")} mono value={`${details?.protocol ?? disk.protocol ?? "SMB"}${disk.latencyMs > 0 ? ` · ${disk.latencyMs.toFixed(1)} ${t("мс")}` : ""}`} />
              )}
              {/* серийник занимает остаток строки целиком — длинные NVMe-номера не обрезаются */}
              <Fact label={t("Серийный номер")} mono wrap className="hidden sm:block lg:col-span-2" value={(disk.serialNumber ?? details?.serialNumber) || "—"} />
            </div>
          </div>

          {/* текущая активность — один совмещённый мини-график справа: нагрузка
              сплошной линией, чтение и запись пунктиром; подробный график с осью
              времени и карточками — на вкладке «История» */}
          {details && details.kind !== "network" && details.kind !== "portable" && (
            <div className="min-w-0 w-full shrink-0 space-y-1.5 sm:w-auto sm:min-w-[19rem] sm:flex-1 sm:basis-56 lg:max-w-md" id="disk-tab-activity">
              <div className="flex items-center gap-x-2.5 whitespace-nowrap text-[11px] text-muted-foreground">
                <span className="inline-flex min-w-0 items-center gap-1.5 truncate font-semibold">
                  {t("Активность (сейчас)")}
                  <InfoHint id="hint-disk-activity" content={t("Скорость чтения и записи и нагрузка диска (% активного времени, как в диспетчере задач) в реальном времени; обновление раз в {v1} сек.", { v1: pollActivitySec })} />
                </span>
                <span className="inline-flex shrink-0 items-center gap-1.5"><span aria-hidden className="h-1.5 w-1.5 rounded-full bg-warning" />{t("нагрузка")}</span>
                <span className="inline-flex shrink-0 items-center gap-1.5"><span aria-hidden className="h-1.5 w-1.5 rounded-full bg-info" />{t("чтение")}</span>
                <span className="inline-flex shrink-0 items-center gap-1.5"><span aria-hidden className="h-1.5 w-1.5 rounded-full bg-success" />{t("запись")}</span>
              </div>
              <ActivityMiniChart points={activity} height={96} />
            </div>
          )}
        </div>
      </Panel>

      {/* содержимое — короткий фейд при смене под-вкладки (compositor-only) */}
      <div key={tab} className="space-y-5">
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
        <DiskHistoryTab details={details} disk={disk} activity={activity} temps={temps} range={range} setRange={setRange} loading={histLoading} pollActivitySec={pollActivitySec} />
      ) : (
        <>
          {/* прогноз по SMART — перед блоком ресурса и температурой */}
          {details.kind !== "network" && details.kind !== "portable" && <HealthForecast details={details} />}
          {details.driveLife && <DriveLifeBlock life={details.driveLife} driveType={details.driveType} temperatureC={details.temperatureC} />}

          {/* SMART */}
          {details.kind === "portable" ? (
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
      </div>

    </div>
  );
}
