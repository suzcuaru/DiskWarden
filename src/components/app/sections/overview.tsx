"use client";

import { t, plural, numberLocale } from "@/lib/i18n";

import { useEffect, useState } from "react";
import { AlertTriangle, Database, HardDrive, Signal } from "lucide-react";
import { cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { Badge, DataTable, Th, DiskIcon, ProgressBar, EmptyState, HealthBadge, PageHeader, Segmented, Sparkline, StatTile, TemperatureBadge, diskAlertLevel, alertOutline, usageLevel, lifeLevel, toneText, toneFill } from "../ui-kit";
import { CustomTooltip } from "../custom-tooltip";
import { driveTypeLabel } from "./disk/life";
import { Button } from "@/components/ui/button";
import type { DiskDTO, StateDTO } from "@/lib/types";

interface OverviewProps {
  state: StateDTO;
  /** Клик по карточке диска — открыть вкладку диска */
  onOpenDisk: (diskId: string) => void;
}

type ViewMode = "cards" | "list" | "table";
const VIEW_KEY = "dw-overview-view";

function loadView(): ViewMode {
  try {
    const v = localStorage.getItem(VIEW_KEY);
    if (v === "cards" || v === "compact") return "cards"; // прежний компакт заменён полными карточками
    if (v === "list" || v === "table") return v;
  } catch {
    /* localStorage недоступен — не беда */
  }
  return "cards";
}

/** Обводка при наведении: цвет — по уровню тревоги (проблемная строка при наведении не «зеленеет»). */
const cardHover = (alert: ReturnType<typeof diskAlertLevel>) =>
  `transition-all hover:ring-2 ${alert === "critical" ? "hover:ring-destructive/40" : alert === "warning" ? "hover:ring-warning/40" : "hover:ring-success/30"}`;

/** Цвет иконки диска по уровню тревоги (норма — обычный зелёный, без переопределения). */
const iconTone = (alert: ReturnType<typeof diskAlertLevel>) =>
  alert === "critical" ? "text-destructive" : alert === "warning" ? "text-warning" : undefined;

/**
 * Обзор: сводка и диски в одном из трёх профилей отображения —
 * кратко (компактные карточки), список (строки) или таблица. Выбор запоминается.
 */
export function OverviewSection({ state, onOpenDisk }: OverviewProps) {
  const stats = state.stats;
  // сводка предупреждений: сколько дисков с проблемами и есть ли критичные
  const alertLevels = state.disks.map(diskAlertLevel);
  const alerts = alertLevels.filter(Boolean).length;
  const hasCritical = alertLevels.includes("critical");
  const [view, setView] = useState<ViewMode>("cards");
  useEffect(() => setView(loadView()), []);
  const changeView = (v: ViewMode) => {
    setView(v);
    try {
      localStorage.setItem(VIEW_KEY, v);
    } catch {
      /* приватный режим — просто не запоминаем */
    }
  };

  const local = state.disks.filter((d) => d.kind === "local");
  const network = state.disks.filter((d) => d.kind === "network");
  const portable = state.disks.filter((d) => d.kind === "portable");
  // внутри группы: системный диск первым, дальше по занятости
  const byUsage = (a: DiskDTO, b: DiskDTO) => (a.isSystem === b.isSystem ? b.usagePercent - a.usagePercent : a.isSystem ? -1 : 1);
  const localSorted = [...local].sort(byUsage);
  const networkSorted = [...network].sort(byUsage);

  return (
    <div className="space-y-5" data-testid="section-overview">
      <PageHeader
        id="overview-header"
        title={t("Обзор")}
        description={t("Состояние всех дисков: занятость, температура и остаток ресурса.")}
        actions={
          <Segmented<ViewMode>
            id="overview-viewmode"
            ariaLabel={t("Профиль отображения")}
            value={view}
            onChange={changeView}
            options={[
              { value: "cards", label: t("Карточки") },
              { value: "list", label: t("Список") },
              { value: "table", label: t("Таблица") },
            ]}
          />
        }
      />

      {/* сводка */}
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4" id="overview-stats">
        <StatTile
          id="stat-disks"
          testId="stat-disks"
          label={t("Диски")}
          value={String(stats.disks)}
          sub={`${stats.localDisks} ${plural(stats.localDisks, "локальный", "локальных", "локальных")} · ${stats.networkDisks} ${plural(stats.networkDisks, "сетевой", "сетевых", "сетевых")}`}
          icon={<HardDrive className="h-3.5 w-3.5 text-success" />}
        />
        <StatTile
          id="stat-total"
          testId="stat-total"
          label={t("Общий объём")}
          value={fmtBytes(stats.totalBytes, 0)}
          sub={stats.networkDisks > 0 ? t("включая сетевые тома") : t("локальные тома")}
          icon={<Database className="h-3.5 w-3.5 text-teal-500" />}
        />
        <StatTile
          id="stat-free"
          testId="stat-free"
          label={t("Свободно")}
          value={fmtBytes(stats.freeBytes, 1)}
          sub={t("{v1}% от общего", { v1: (((stats.freeBytes / Math.max(1, stats.totalBytes)) * 100).toFixed(1)) })}
          icon={<Signal className="h-3.5 w-3.5 text-success" />}
          barPercent={(stats.freeBytes / Math.max(1, stats.totalBytes)) * 100}
          tone="emerald"
        />
        {/* предупреждения вместо «активных правил»: сколько дисков с проблемами */}
        <StatTile
          id="stat-alerts"
          testId="stat-alerts"
          label={t("Предупреждения")}
          value={String(alerts)}
          sub={alerts === 0 ? t("всё в норме") : plural(alerts, "диск требует внимания", "диска требуют внимания", "дисков требуют внимания")}
          icon={<AlertTriangle className={cn("h-3.5 w-3.5", alerts === 0 ? "text-success" : hasCritical ? "text-destructive" : "text-warning")} />}
          tone={alerts === 0 ? "default" : hasCritical ? "red" : "amber"}
        />
      </div>

      {state.disks.length === 0 ? (
        <EmptyState
          id="overview-empty"
          icon={<HardDrive className="h-5 w-5" />}
          title={t("Диски не найдены")}
          description={t("Движок пока не увидел ни одного тома. Подключите диск или сетевой ресурс (SMB/NFS) — он появится здесь автоматически.")}
        />
      ) : (
        <>
          {localSorted.length > 0 && (
            <DiskGroup id="disk-group-local" title={t("Локальные диски")} disks={localSorted} view={view} onOpenDisk={onOpenDisk} />
          )}
          {networkSorted.length > 0 && (
            <DiskGroup id="disk-group-network" title={t("Сетевые диски")} disks={networkSorted} view={view} onOpenDisk={onOpenDisk} />
          )}
          {portable.length > 0 && (
            <DiskGroup id="disk-group-portable" title={t("Устройства и флешки")} disks={portable} view={view} onOpenDisk={onOpenDisk} />
          )}
        </>
      )}
    </div>
  );
}

/** Группа дисков: локальные или сетевые. */
function DiskGroup({ id, title, disks, view, onOpenDisk }: { id: string; title: string; disks: DiskDTO[]; view: ViewMode; onOpenDisk: (diskId: string) => void }) {
  return (
    <section id={id} className="space-y-2.5">
      <div className="flex items-center justify-between gap-2">
        <h2 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
          {title}  · {disks.length}
        </h2>
      </div>
      {view === "table" ? (
        <DiskTable disks={disks} onOpenDisk={onOpenDisk} />
      ) : (
        <div className={cn("grid gap-3", view === "cards" ? "grid-cols-1 md:grid-cols-2 xl:grid-cols-3" : "grid-cols-1")}>
          {disks.map((d) =>
            view === "cards" ? (
              <CardView key={d.id} disk={d} onOpen={() => onOpenDisk(d.id)} />
            ) : (
              <ListRow key={d.id} disk={d} onOpen={() => onOpenDisk(d.id)} />
            ),
          )}
        </div>
      )}
    </section>
  );
}

/** Карточки: компактная карточка диска (−20% высоты), ховер — обводкой. */
function CardView({ disk, onOpen }: { disk: DiskDTO; onOpen: () => void }) {
  const delta = disk.sparkline.length >= 2 ? disk.sparkline[disk.sparkline.length - 1].used - disk.sparkline[0].used : 0;
  const alert = diskAlertLevel(disk);
  const usageTone = toneText[usageLevel(disk.usagePercent)];
  const usageFill = toneFill[usageLevel(disk.usagePercent)];
  const life = disk.driveLife;
  const lifePct = life?.lifeLeftPercent ?? null;
  const lifeTone = lifePct === null ? "" : toneText[lifeLevel(lifePct)];
  return (
    <div
      id={`disk-card-${disk.code}`}
      data-testid={`disk-card-${disk.code}`}
      data-health={disk.health}
      className={cn("group cursor-pointer rounded-xl border border-border bg-card p-3 shadow-card", cardHover(alert), alertOutline(alert))}
      onClick={onOpen}
    >
      <div className="space-y-2">
        {/* шапка: иконка + имя + бейджи, «Открыть» — справа */}
        <div className="flex items-center gap-2">
          <DiskIcon kind={disk.kind} className={cn("h-5 w-5 shrink-0", iconTone(alert))} />
          <CustomTooltip id={`ov-name-${disk.code}`} className="min-w-0" content={<span className="break-all font-semibold">{disk.name}</span>}>
            <div className="min-w-0 truncate text-sm font-semibold">{disk.name}</div>
          </CustomTooltip>
          <button
            type="button"
            id={`btn-disk-open-${disk.code}`}
            onClick={(e) => {
              e.stopPropagation();
              onOpen();
            }}
            className="ml-auto inline-flex shrink-0 items-center rounded-lg border border-border bg-muted/40 px-2 py-0.5 text-[11px] font-medium text-muted-foreground transition-colors hover:border-success/40 hover:bg-success/10 hover:text-success"
            aria-label={t("Открыть вкладку диска {v1}", { v1: (disk.name) })}
          >
            {t("Открыть")}
          </button>
        </div>

        {/* бейджи и модель: тип подключения, «Системный», тип носителя, серийный номер */}
        <div className="flex min-w-0 items-center gap-2 text-[10px] text-muted-foreground">
          <Badge variant={disk.kind === "network" ? "teal" : disk.kind === "portable" ? "accent" : "neutral"} testId={`kind-badge-${disk.kind}`}>
            {disk.kind === "network" ? t("Сеть · {v1}", { v1: (disk.protocol ?? "SMB") }) : disk.kind === "portable" ? t("Устройство · MTP") : t("Локальный")}
          </Badge>
          {disk.isSystem && <span className="shrink-0 whitespace-nowrap font-medium">{t("Системный")}</span>}
          <span className="shrink-0 whitespace-nowrap">{driveTypeLabel(disk.driveType)}</span>
          {/* модель приоритетнее: серийный номер — вторая строка тултипа и разряд модели в 11px */}
          <CustomTooltip
            id={`ov-model-${disk.code}`}
            className="min-w-0 flex-1"
            content={
              <span className="break-all">
                {disk.model || "—"}
                {disk.serialNumber && <><br />{t("Серийный номер")}: {disk.serialNumber}</>}
              </span>
            }
          >
            <span className="min-w-0 truncate font-mono">{disk.model || "—"}</span>
          </CustomTooltip>
        </div>

        {/* занятость: процент, бар, занято/свободно справа */}
        <div className="flex items-center gap-3">
          <div className={cn("shrink-0 text-2xl font-bold leading-none tabular-nums", usageTone)}>
            {disk.kind === "portable" ? "—" : disk.usagePercent.toFixed(0)}
            <span className="ml-0.5 text-sm font-semibold text-muted-foreground"> %</span>
          </div>
          <ProgressBar className="min-w-0 flex-1" value={disk.kind === "portable" ? 0 : disk.usagePercent} fillClassName={usageFill} ariaLabel={t("Занято {v1}%", { v1: (disk.usagePercent.toFixed(1)) })} />
          <div className="shrink-0 text-right text-[10px] leading-tight text-muted-foreground tabular-nums">
            <div>{t("занято")} {fmtBytes(disk.usedBytes, 1)} {t("из")} {fmtBytes(disk.totalBytes, 0)}</div>
            <div className="font-medium text-foreground/80">{t("свободно")} {fmtBytes(disk.freeBytes, 1)}</div>
          </div>
        </div>

        {/* мета: температура · ресурс · здоровье · дельта за сутки */}
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px]">
          {disk.temperatureC !== null ? (
            <TemperatureBadge tempC={disk.temperatureC} />
          ) : (
            <span
              className="text-muted-foreground"
              title={disk.kind === "network" ? t("Температура сетевого носителя через SMB/NFS недоступна") : t("Драйвер не отдаёт температуру этого носителя")}
            >
              —
            </span>
          )}
          {lifePct !== null && (
            <span
              className="inline-flex items-center gap-1.5 tabular-nums"
              title={t("Остаток ресурса носителя{v1}", { v1: life?.powerOnHours != null ? ` · ${t("наработка {v1} ч", { v1: life.powerOnHours.toLocaleString(numberLocale) })}` : "" })}
            >
              {t("ресурс")}
              <ProgressBar className="w-20" size="h-1" value={lifePct} fillClassName={toneFill[lifeLevel(lifePct)]} ariaLabel={t("Остаток ресурса")} />
              <span className={cn("font-semibold", lifeTone)}>{lifePct} %</span>
            </span>
          )}
          <HealthBadge health={disk.health} />
          {disk.kind === "network" && (
            <span className="inline-flex items-center gap-1 tabular-nums">
              <Signal className="h-3 w-3" />
              {disk.latencyMs.toFixed(1)} {t("мс")}
            </span>
          )}
          <span className={cn("ml-auto shrink-0 font-medium tabular-nums", delta > 0 ? "text-warning" : "text-success")}>
            {delta >= 0 ? "+" : "−"}
            {fmtBytes(Math.abs(delta))} {t("/24ч")}
          </span>
        </div>

        {/* график занятости на всю ширину карточки */}
        {disk.sparkline.length >= 2 && <Sparkline points={disk.sparkline} width={280} height={22} className="max-w-none text-muted-foreground" />}
      </div>
    </div>
  );
}

/** Список: компактная строка-сетка; пустую зону заполняют тип носителя и S/N. */
function ListRow({ disk, onOpen }: { disk: DiskDTO; onOpen: () => void }) {
  const alert = diskAlertLevel(disk);
  const usageTone = toneText[usageLevel(disk.usagePercent)];
  const usageFill = toneFill[usageLevel(disk.usagePercent)];
  const life = disk.driveLife;
  const lifePct = life?.lifeLeftPercent ?? null;
  const lifeTone = lifePct === null ? "" : toneText[lifeLevel(lifePct)];
  return (
    <div
      id={`disk-card-${disk.code}`}
      data-testid={`disk-card-${disk.code}`}
      data-health={disk.health}
      className={cn(
        "group cursor-pointer rounded-xl border border-border bg-card px-3.5 py-2 shadow-card",
        cardHover(alert),
        alertOutline(alert),
        // сетка: иконка | имя/модель | бар занятости | % | температура | ресурс | Здоров | тип + S/N | Открыть
        "flex flex-col gap-y-2 sm:grid sm:items-center sm:gap-x-3",
        "sm:grid-cols-[1.25rem_minmax(9rem,13rem)_minmax(9rem,13rem)_3.25rem_2.75rem_8.5rem_3.5rem_minmax(6rem,1fr)_auto]",
      )}
      onClick={onOpen}
    >
      <DiskIcon kind={disk.kind} className={cn("h-4 w-4 shrink-0", iconTone(alert))} />

      {/* имя + «Системный», под ними модель */}
      <div className="min-w-0">
        <div className="flex items-center gap-1.5">
          <CustomTooltip id={`ov-lname-${disk.code}`} className="min-w-0" content={<span className="break-all font-semibold">{disk.name}</span>}>
            <span className="min-w-0 truncate text-sm font-semibold">{disk.name}</span>
          </CustomTooltip>
          {disk.isSystem && <span className="shrink-0 whitespace-nowrap text-[10px] font-medium text-muted-foreground">{t("Системный")}</span>}
        </div>
        <CustomTooltip id={`ov-lmodel-${disk.code}`} className="min-w-0" content={<span className="break-all">{disk.model}</span>}>
          <div className="min-w-0 truncate text-[10px] text-muted-foreground">{disk.model}</div>
        </CustomTooltip>
      </div>

      {/* занятость: бар, под ним одна строка «занято X из Y · свободно Z» */}
      <div className="min-w-0">
        <ProgressBar value={disk.usagePercent} fillClassName={usageFill} ariaLabel={t("Занято {v1}%", { v1: (disk.usagePercent.toFixed(1)) })} />
        <div className="mt-0.5 truncate text-[10px] leading-tight text-muted-foreground tabular-nums">
          {t("Занято")} {fmtBytes(disk.usedBytes, 1)} {t("из")} {fmtBytes(disk.totalBytes, 0)} · {t("своб.")} {fmtBytes(disk.freeBytes, 1)}
        </div>
      </div>

      {/* крупный процент: цифры в фиксированной коробке, % частью числа */}
      <div className={cn("flex shrink-0 items-center justify-end", usageTone)}>
        <span className="w-8 text-right text-xl font-bold leading-none tabular-nums">{disk.usagePercent.toFixed(0)}</span>
        <span className="ml-0.5 text-sm font-bold leading-none tabular-nums">%</span>
      </div>

      {/* температура; нет данных — прочерк вместо пунктирного кружка */}
      <div className="shrink-0">
        {disk.temperatureC !== null ? (
          <TemperatureBadge tempC={disk.temperatureC} />
        ) : (
          <span
            className="text-xs text-muted-foreground"
            title={disk.kind === "network" ? t("Температура сетевого носителя через SMB/NFS недоступна") : t("Драйвер не отдаёт температуру этого носителя")}
          >
            —
          </span>
        )}
      </div>

      {/* ресурс: подпись + мини-бар + проценты в одну строку */}
      {lifePct !== null ? (
        <div
          className="flex shrink-0 items-center gap-1.5"
          title={t("Остаток ресурса носителя{v1}", { v1: life?.powerOnHours != null ? ` · ${t("наработка {v1} ч", { v1: life.powerOnHours.toLocaleString(numberLocale) })}` : "" })}
        >
          <span className="whitespace-nowrap text-[11px] text-muted-foreground">{t("Ресурс")}</span>
          <ProgressBar className="w-14" size="h-1" value={lifePct} fillClassName={toneFill[lifeLevel(lifePct)]} ariaLabel={t("Остаток ресурса")} />
          <span className={cn("whitespace-nowrap text-[11px] font-semibold tabular-nums", lifeTone)}>{lifePct} %</span>
        </div>
      ) : (
        <span className="hidden sm:block" />
      )}

      <span className="shrink-0 whitespace-nowrap" data-testid={`health-chip-${disk.code}`}>
        <HealthBadge health={disk.health} />
      </span>

      {/* пустую зону заполняет информация: тип носителя и серийный номер */}
      <div className="hidden min-w-0 sm:flex sm:flex-col">
        <span className="truncate text-[10px] text-muted-foreground">{driveTypeLabel(disk.driveType)}</span>
        {disk.serialNumber && (
          <CustomTooltip id={`ov-lsn-${disk.code}`} className="min-w-0" content={<span className="break-all">{t("Серийный номер")}: {disk.serialNumber}</span>}>
            <span className="truncate font-mono text-[10px] text-muted-foreground/70">S/N {disk.serialNumber}</span>
          </CustomTooltip>
        )}
      </div>

      <Button
        type="button"
        id={`btn-disk-open-${disk.code}`}
        onClick={(e) => {
          e.stopPropagation();
          onOpen();
        }}
        variant="outline"
        size="sm"
        className="shrink-0 rounded-lg px-2 text-xs font-medium text-muted-foreground hover:border-success/40 hover:bg-success/10 hover:text-success sm:ml-auto"
        aria-label={t("Открыть вкладку диска {v1}", { v1: (disk.name) })}
      >
        {t("Открыть")}
      </Button>
    </div>
  );
}

function DiskTable({ disks, onOpenDisk }: { disks: DiskDTO[]; onOpenDisk: (diskId: string) => void }) {
  return (
    <DataTable
      testId="overview-table"
      minWidth="min-w-[44rem]"
      head={
        <tr>
          <Th>{t("Диск")}</Th>
          <Th className="hidden sm:table-cell">{t("Модель")}</Th>
          <Th className="w-56">{t("Занято")}</Th>
          <Th className="text-right">{t("Свободно")}</Th>
          <Th className="text-right">{t("Температура")}</Th>
          <Th className="text-right">{t("Ресурс")}</Th>
          <Th className="text-center">{t("Состояние")}</Th>
          <Th />
        </tr>
      }
      rows={
        <>
          {disks.map((d) => {
            const usageTone = toneText[usageLevel(d.usagePercent)];
            const usageFill = toneFill[usageLevel(d.usagePercent)];
            const lifePct = d.driveLife?.lifeLeftPercent ?? null;
            return (
              <tr
                key={d.id}
                id={`disk-card-${d.code}`}
                data-testid={`disk-card-${d.code}`}
                data-health={d.health}
                className="cursor-pointer border-t border-border transition-colors hover:bg-accent/40"
                onClick={() => onOpenDisk(d.id)}
              >
                <td className="px-3 py-2">
                  <span className="flex items-center gap-2">
                    <DiskIcon kind={d.kind} className={iconTone(diskAlertLevel(d))} />
                    <CustomTooltip id={`ov-tname-${d.code}`} className="min-w-0" content={<span className="break-all font-semibold">{d.name}</span>}>
                      <span className="min-w-0 truncate font-medium">{d.name}</span>
                    </CustomTooltip>
                    {d.isSystem && <span className="shrink-0 whitespace-nowrap text-sm font-medium text-muted-foreground">{t("Системный")}</span>}
                  </span>
                </td>
                <td className="hidden px-3 py-2 sm:table-cell">
                  <CustomTooltip id={`ov-tmodel-${d.code}`} className="max-w-48 min-w-0" content={<span className="break-all">{d.model}</span>}>
                    <span className="block w-full truncate text-xs text-muted-foreground">{d.model}</span>
                  </CustomTooltip>
                </td>
                <td className="px-3 py-2">
                  <ProgressBar value={d.usagePercent} fillClassName={usageFill} ariaLabel={t("Занято {v1}%", { v1: (d.usagePercent.toFixed(1)) })} />
                  <div className="mt-1 flex justify-between text-[11px] text-muted-foreground tabular-nums">
                    <span>{fmtBytes(d.usedBytes, 1)}</span>
                    <span className={cn("font-semibold", usageTone)}>{d.usagePercent.toFixed(0)} %</span>
                  </div>
                </td>
                <td className="px-3 py-2 text-right font-mono text-xs tabular-nums">{fmtBytes(d.freeBytes, 1)}</td>
                <td className="px-3 py-2 text-right tabular-nums">{d.temperatureC !== null ? <TemperatureBadge tempC={d.temperatureC} /> : <span className="text-muted-foreground">—</span>}</td>
                <td className="px-3 py-2 text-right tabular-nums">{lifePct !== null ? <span className={cn("font-semibold", toneText[lifeLevel(lifePct)])}>{lifePct} %</span> : <span className="text-muted-foreground">—</span>}</td>
                <td className="px-3 py-2 text-center"><HealthBadge health={d.health} /></td>
                <td className="px-3 py-2 text-right">
                  <button
                    type="button"
                    id={`btn-disk-open-${d.code}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      onOpenDisk(d.id);
                    }}
                    className="inline-flex items-center gap-1 rounded-lg border border-border bg-muted/40 px-2.5 py-1 text-[11px] font-medium text-muted-foreground transition-colors hover:border-success/40 hover:bg-success/10 hover:text-success"
                    aria-label={t("Открыть вкладку диска {v1}", { v1: (d.name) })}
                  >
                    {t("Открыть")}
                  </button>
                </td>
              </tr>
            );
          })}
        </>
      }
    />
  );
}
