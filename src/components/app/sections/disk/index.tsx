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
import { ErrorState, HealthBadge, LoadingRows, OsIcon, PageHeader, Panel, RingGaugeCenter, TemperatureBadge, alertOutline, detectOs, diskAlertLevel } from "../../ui-kit";
import { SpaceAnalyzerDialog } from "../space-analyzer";
import { ActivityChart, fmtRate, Range } from "./charts";
import { Fact } from "./bits";
import { DiskHistoryTab } from "./history";
import { DriveLifeBlock, driveTypeLabel } from "./life";
import { HealthForecast } from "./history";
import { SmartTableBlock, SmartUnavailableBox } from "./smart";
import { DiskRulesBlock } from "./rules-block";
import type { ActivityPoint, DiskDetailsDTO, StateDTO } from "@/lib/types";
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
    if (!disk || disk.kind === "network" || disk.kind === "portable") return;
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
                <Button id="btn-disk-cleanup" size="sm" onClick={() => onOpenCleanup(disk.id)} className="gap-1.5">
                  <Brush className="h-3.5 w-3.5" />
                  {t("Очистить мусор")}</Button>
                <Button id="btn-disk-create-rule" size="sm" onClick={() => onCreateRule(disk.id)} className="gap-1.5" title={t("Создать правило очистки для этого диска")}>
                  <Plus className="h-3.5 w-3.5" />
                  {t("Создать правило")}</Button>
                <Button id="btn-disk-space" size="sm" onClick={() => setSpaceOpen(true)} className="gap-1.5" title={t("Анализ места: дерево папок с размерами, выделение и удаление")}>
                  <PieChart className="h-3.5 w-3.5" />
                  {t("Анализ места")}</Button>
              </>
            )}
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
        bodyClassName="p-4 sm:p-5"
      >
        {/* кольцо центрируется по вертикали относительно строки — его центр
            совпадает с центром шапки-панели (раньше было прижато к верху) */}
        <div className="flex flex-col items-center gap-4 sm:flex-row sm:flex-wrap sm:items-center sm:gap-5">
          <RingGaugeCenter percent={disk.usagePercent} total={fmtBytes(disk.totalBytes, 0)} used={fmtBytes(disk.usedBytes, 1)} size={128} />

          <div className="min-w-0 flex-1 basis-full space-y-2.5 text-center sm:text-left sm:basis-[18rem]">
            <div className="flex flex-wrap items-center justify-center gap-1.5 sm:justify-start">
              {/* значок ОС перед названием */}
              {disk.isSystem && (
                <span className="inline-flex shrink-0 items-center text-muted-foreground" title={t("Системный")}>
                  <OsIcon os={detectOs()} className="h-5 w-5" />
                </span>
              )}
              <h2 className="min-w-0 max-w-full truncate text-lg font-bold" id="disk-tab-title">{disk.name}</h2>
              <HealthBadge health={disk.health} />
              {disk.temperatureC !== null && <TemperatureBadge tempC={disk.temperatureC} />}
            </div>
            {/* факты сеткой; на узких экранах прячем некритичное, чтобы панель не рвалась */}
            <div className="grid grid-cols-1 gap-x-5 gap-y-1.5 pt-1 text-left sm:grid-cols-2 lg:grid-cols-3" id="disk-tab-facts">
              <Fact label={t("Путь")} mono value={disk.target} title={disk.target} />
              <Fact label={t("Модель")} mono value={disk.model || "—"} title={disk.model} />
              <Fact label={t("Файловая система")} mono value={disk.fileSystem || "—"} className="hidden sm:block" />
              <Fact label={t("Тип носителя")} value={driveTypeLabel(disk.driveType)} />
              {disk.kind === "network" && (
                <Fact label={t("Протокол")} mono value={`${details?.protocol ?? disk.protocol ?? "SMB"}${disk.latencyMs > 0 ? ` · ${disk.latencyMs.toFixed(1)} ${t("мс")}` : ""}`} />
              )}
              {/* серийник занимает остаток строки целиком — длинные NVMe-номера не обрезаются */}
              <Fact label={t("Серийный номер")} mono wrap className="hidden sm:block lg:col-span-2" value={(disk.serialNumber ?? details?.serialNumber) || "—"} title={disk.serialNumber ?? details?.serialNumber ?? undefined} />
            </div>
          </div>

          {/* текущая скорость чтения/записи — живой график справа в шапке */}
          {details && details.kind !== "network" && details.kind !== "portable" && (
            <div className="min-w-0 w-full space-y-1.5 lg:w-[22rem] lg:shrink-0" id="disk-tab-activity">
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
                <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                  <span aria-hidden className="h-1.5 w-1.5 rounded-full bg-warning" />
                  {t("нагрузка")} <b className="font-semibold text-foreground tabular-nums">{Math.round(activity.at(-1)?.u ?? 0)}%</b>
                </span>
              </div>
              <ActivityChart points={activity} />
            </div>
          )}
        </div>
      </Panel>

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

      {/* анализ места: дерево папок с размерами, выделение, удаление */}
      <SpaceAnalyzerDialog disk={disk} open={spaceOpen} onOpenChange={setSpaceOpen} onChanged={reloadDetails} />
    </div>
  );
}
