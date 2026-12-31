"use client";

import { t, plural, numberLocale } from "@/lib/i18n";

import { useEffect, useMemo, useState } from "react";
import { EyeOff, AlertTriangle, Database, HardDrive, History, Signal } from "lucide-react";
import { cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { CustomTooltip } from "../custom-tooltip";
import { CopyableText } from "../copyable-text";
import { Button } from "@/components/ui/button";
import { Badge, DataTable, Th, DiskIcon, OsIcon, detectOs, ProgressBar, EmptyState, HealthBadge, PageHeader, Segmented, Sparkline, StatTile, TemperatureBadge, diskAlertLevel, alertOutline, usageLevel, lifeLevel, toneText, toneFill } from "../ui-kit";
import { driveTypeLabel } from "./disk/life";
import type { DiskDTO, StateDTO } from "@/lib/types";

interface OverviewProps {
  state: StateDTO;
  /** Клик по карточке диска — открыть вкладку диска */
  onOpenDisk: (diskId: string) => void;
}

type ViewMode = "cards" | "table";
const VIEW_KEY = "dw-overview-view";

function loadView(): ViewMode {
  try {
    const v = localStorage.getItem(VIEW_KEY);
    if (v === "cards" || v === "compact" || v === "list") return "cards"; // компакт и список заменены карточками
    if (v === "table") return "table";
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

/** Все поддерживаемые типы устройств: локальный, внешний USB, флешка, сетевой, виртуальный, MTP. */
export type DiskClass = "local" | "usb" | "flash" | "network" | "virtual" | "mtp";

/// Имя сервера (или IP) из UNC-пути \\server\share — показываем у сетевых дисков.
function netServer(target?: string | null): string {
  const m = (target ?? "").match(/^\\\\([^\\\\]+)/);
  return m ? m[1] : "";
}

/** Классификация диска по данным DTO (внешний USB от флешки отличает наличие SMART). */
export function diskClass(d: DiskDTO): DiskClass {
  if (d.virtualDisk) return "virtual";
  if (d.kind === "network") return "network";
  if (d.kind === "portable") {
    if ((d.smartUnavailableReason ?? "") === "mtp") return "mtp";
    return d.smartSupported ? "usb" : "flash";
  }
  return "local";
}

/** Дата последнего подключения запомненного диска. */
export function fmtLastSeen(ts?: number | null): string {
  if (!ts) return "—";
  try {
    return new Intl.DateTimeFormat(numberLocale, { day: "2-digit", month: "2-digit", year: "numeric", hour: "2-digit", minute: "2-digit" }).format(new Date(ts));
  } catch {
    return new Date(ts).toLocaleString();
  }
}

/**
 * Обзор: сводка и диски в одном из трёх профилей отображения —
 * кратко (компактные карточки), список (строки) или таблица. Выбор запоминается.
 */
export function OverviewSection({ state, onOpenDisk }: OverviewProps) {
  const stats = state.stats;
  // линейный график общего объёма: занятость всех дисков, суммированная по моментам опроса
  const totalSpark = useMemo(() => {
    const byT = new Map<number, number>();
    for (const d of state.disks.filter((x) => x.connected !== false)) for (const p of d.sparkline) byT.set(p.t, (byT.get(p.t) ?? 0) + p.used);
    return [...byT.entries()].sort((a, b) => a[0] - b[0]).map(([t, used]) => ({ t, used }));
  }, [state.disks]);
  // сводка предупреждений: сколько дисков с проблемами и есть ли критичные
  const [view, setView] = useState<ViewMode>("cards");
  const [showRemembered, setShowRemembered] = useState(false);
  useEffect(() => setView(loadView()), []);
  const connected = state.disks.filter((d) => d.connected !== false);
  const alertLevels = connected.map(diskAlertLevel);
  const alerts = alertLevels.filter(Boolean).length;
  const hasCritical = alertLevels.includes("critical");
  const remembered = state.disks.filter((d) => d.connected === false);
  const visible = showRemembered ? [...connected, ...remembered] : connected;
  // KPI: количество по каждому поддерживаемому типу устройств
  const classCounts = useMemo(() => {
    const c: Record<DiskClass, number> = { local: 0, usb: 0, flash: 0, network: 0, virtual: 0, mtp: 0 };
    for (const d of visible) c[diskClass(d)] += 1;
    return c;
  }, [visible]);
  const changeView = (v: ViewMode) => {
    setView(v);
    try {
      localStorage.setItem(VIEW_KEY, v);
    } catch {
      /* приватный режим — просто не запоминаем */
    }
  };

  const local = visible.filter((d) => d.kind === "local");
  const network = visible.filter((d) => d.kind === "network");
  const portable = visible.filter((d) => d.kind === "portable");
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
          <div className="flex flex-wrap items-center gap-2">
            <Segmented<ViewMode>
              id="overview-viewmode"
              ariaLabel={t("Профиль отображения")}
              value={view}
              onChange={changeView}
              options={[
                { value: "cards", label: t("Карточки") },
                { value: "table", label: t("Таблица") },
              ]}
            />
            <Button
              id="btn-overview-remembered"
              size="sm"
              variant={showRemembered ? "default" : "outline"}
              className={cn("gap-1.5 text-xs", !showRemembered && "text-muted-foreground")}
              aria-pressed={showRemembered}
              onClick={() => setShowRemembered((v) => !v)}
            >
              <EyeOff className="h-3.5 w-3.5" />
              {t("Скрытые")} · {remembered.length}
            </Button>
          </div>
        }
      />

      {/* сводка */}
      {/* на широком окне — один ряд из четырёх плиток, на узком — 2×2 */}
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4" id="overview-stats">
        <StatTile
          id="stat-disks"
          testId="stat-disks"
          label={t("Диски")}
          value={String(stats.disks)}
          sub={[
            `${t("Лок.")} ${classCounts.local}`,
            `${t("USB")} ${classCounts.usb}`,
            `${t("Флеш")} ${classCounts.flash}`,
            `${t("Сет.")} ${classCounts.network}`,
            `${t("Вирт.")} ${classCounts.virtual}`,
            `MTP ${classCounts.mtp}`,
          ].join(" · ")}
          icon={<HardDrive className="h-3.5 w-3.5 text-success" />}
        />
        <StatTile
          id="stat-total"
          testId="stat-total"
          label={t("Общий объём")}
          value={fmtBytes(stats.totalBytes, 0)}
          sub={stats.networkDisks > 0 ? t("включая сетевые тома") : t("локальные тома")}
          icon={<Database className="h-3.5 w-3.5 text-teal-500" />}
          sparkline={totalSpark}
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

      {connected.length === 0 && !showRemembered ? (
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
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
          {disks.map((d) => (
            <CardView key={d.id} disk={d} onOpen={() => onOpenDisk(d.id)} />
          ))}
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
  const life = disk.driveLife;
  const lifePct = life?.lifeLeftPercent ?? null;
  const lifeTone = lifePct === null ? "" : toneText[lifeLevel(lifePct)];
  return (
    <div
      id={`disk-card-${disk.code}`}
      data-testid={`disk-card-${disk.code}`}
      data-health={disk.health}
      data-connected={disk.connected !== false ? "true" : "false"}
      className={cn("group cursor-pointer rounded-xl border border-border bg-card p-3 shadow-card", cardHover(alert), alertOutline(alert), disk.connected === false && "border-dashed opacity-80")}
      onClick={onOpen}
    >
      <div className="space-y-2">
        {/* шапка: иконка + имя + бейджи, «Открыть» — справа */}
        <div className="flex items-center gap-2">
          <DiskIcon kind={disk.kind} driveType={disk.driveType} virtual={disk.virtualDisk} className={cn("h-5 w-5 shrink-0", iconTone(alert))} />
          <span className="min-w-0 truncate text-sm font-semibold">
            {disk.name}
          </span>
          {/* système-диск: значок ОС сразу после названия */}
          {disk.isSystem && (
            <span className="inline-flex shrink-0 items-center text-muted-foreground">
              <OsIcon os={detectOs()} className="h-4 w-4" />
            </span>
          )}
        </div>

        {/* бейджи и модель: тип подключения, тип носителя, серийный номер */}
        <div className="flex min-w-0 items-center gap-2 text-[10px] text-muted-foreground">
          <Badge variant={disk.kind === "network" ? "teal" : disk.kind === "portable" ? "accent" : disk.virtualDisk ? "accent" : "neutral"} testId={`kind-badge-${diskClass(disk)}`}>
            {disk.kind === "network"
              ? t("Сеть · {v1}", { v1: (disk.protocol ?? "SMB") })
              : disk.kind === "portable"
                ? diskClass(disk) === "mtp" ? t("Устройство · MTP") : diskClass(disk) === "usb" ? t("Внешний USB") : t("Флешка")
                : disk.virtualDisk ? t("Виртуальный") : t("Локальный")}
          </Badge>
          {disk.connected === false && <Badge variant="neutral">{t("Отключён")}</Badge>}
          {disk.kind === "network" && disk.accessLimited && (
            <CustomTooltip content={<span className="block max-w-72 text-[11px]">{t("Нет учётной записи — добавьте её в Настройки → Сеть и доступ → Доступ к сетевым дискам.")}</span>}>
              <Badge variant="warning">{t("Просмотр")}</Badge>
            </CustomTooltip>
          )}
          {disk.kind === "network" && netServer(disk.target) && (
            <span className="shrink-0 whitespace-nowrap font-mono">{netServer(disk.target)}</span>
          )}
          <span className="shrink-0 whitespace-nowrap">{driveTypeLabel(disk.driveType)}</span>
          {/* модель приоритетнее: серийный номер — вторая строка тултипа и разряд модели в 11px */}
          <CopyableText text={disk.model || ""} className="min-w-0 truncate font-mono">
            {disk.model || "—"}
          </CopyableText>
        </div>

        {/* занятость: всё в одну строку — крупный процент, детали и бар */}
        <div className="flex items-center gap-3">
          {disk.connected === false ? (
            <div className="flex min-w-0 items-center gap-1.5 text-[11px] text-muted-foreground">
              <History className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">{t("Последний раз подключён")}: <span className="tabular-nums text-foreground/80">{fmtLastSeen(disk.lastSeenAt)}</span></span>
            </div>
          ) : (
          <div className="flex min-w-0 items-baseline gap-2">
            <div className={cn("shrink-0 text-2xl font-bold leading-none tabular-nums", usageTone)}>
              {disk.kind === "portable" ? "—" : disk.usagePercent.toFixed(0)}
              <span className="ml-0.5 text-sm font-semibold text-muted-foreground"> %</span>
            </div>
            <div className="min-w-0 truncate text-[11px] text-muted-foreground tabular-nums">
              {fmtBytes(disk.usedBytes, 1)} / {fmtBytes(disk.totalBytes, 0)} · {t("свободно")} {fmtBytes(disk.freeBytes, 1)}
            </div>
          </div>
          )}
        </div>

        {/* мета: температура · ресурс · здоровье · дельта за сутки.
            SMART/температура/ресурс физически есть только у локальных и части USB —
            у сети/виртуальных/MTP/флешек ячейка не рисуется вовсе */}
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px]">
          {disk.temperatureC !== null && <TemperatureBadge tempC={disk.temperatureC} />}
          {lifePct !== null && (
            <span
              className="inline-flex items-center gap-1.5 tabular-nums"
             
            >
              <ProgressBar className="w-20" size="h-1.5" value={lifePct} fillClassName={toneFill[lifeLevel(lifePct)]} ariaLabel={t("Остаток ресурса")} />
              <span className={cn("font-semibold", lifeTone)}>{lifePct} %</span>
            </span>
          )}
          {disk.kind === "network" && (
            <span className="inline-flex items-center gap-1 tabular-nums">
              <Signal className="h-3 w-3" />
              {disk.latencyMs.toFixed(1)} {t("мс")}
            </span>
          )}
          {disk.connected !== false && (
            <span className={cn("ml-auto shrink-0 font-medium tabular-nums", delta > 0 ? "text-warning" : "text-success")}>
              {delta >= 0 ? "+" : "−"}
              {fmtBytes(Math.abs(delta))} {t("/24ч")}
            </span>
          )}
        </div>

        {/* график занятости на всю ширину карточки */}
        {disk.sparkline.length >= 2 && <Sparkline points={disk.sparkline} width={280} height={22} className="max-w-none text-muted-foreground" />}
      </div>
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
          <Th className="w-32">{t("Занято")}</Th>
          <Th className="text-right">{t("Свободно")}</Th>
          <Th className="text-right">{t("Температура")}</Th>
          <Th className="text-right">{t("Ресурс")}</Th>
          <Th className="text-center">{t("Состояние")}</Th>
        </tr>
      }
      rows={
        <>
          {disks.map((d) => {
            const usageTone = toneText[usageLevel(d.usagePercent)];
            const lifePct = d.driveLife?.lifeLeftPercent ?? null;
            return (
              <tr
                key={d.id}
                id={`disk-card-${d.code}`}
                data-testid={`disk-card-${d.code}`}
                data-health={d.health}
                data-connected={d.connected !== false ? "true" : "false"}
                className="cursor-pointer border-t border-border transition-colors hover:bg-accent/40"
                onClick={() => onOpenDisk(d.id)}
              >
                <td className="px-3 py-2">
                  <span className="flex items-center gap-2">
                    <DiskIcon kind={d.kind} driveType={d.driveType} virtual={d.virtualDisk} className={iconTone(diskAlertLevel(d))} />
                    <span className="min-w-0 truncate font-medium">
                      {d.name}
                    </span>
                    {d.kind === "network" && netServer(d.target) && (
                      <span className="shrink-0 truncate font-mono text-[10px] text-muted-foreground">
                        {netServer(d.target)}
                      </span>
                    )}
                    {d.isSystem && (
                      <span className="inline-flex shrink-0 items-center text-muted-foreground">
                        <OsIcon os={detectOs()} className="h-4 w-4" />
                      </span>
                    )}
                    {d.connected === false && <Badge variant="neutral">{t("Отключён")}</Badge>}
                    {d.kind === "network" && d.accessLimited && (
                      <CustomTooltip content={<span className="block max-w-72 text-[11px]">{t("Нет учётной записи — добавьте её в Настройки → Сеть и доступ → Доступ к сетевым дискам.")}</span>}>
                        <Badge variant="warning">{t("Просмотр")}</Badge>
                      </CustomTooltip>
                    )}
                  </span>
                  {d.connected === false && (
                    <span className="mt-0.5 block truncate text-[10px] text-muted-foreground tabular-nums">
                      {t("Последний раз подключён")}: {fmtLastSeen(d.lastSeenAt)}
                    </span>
                  )}
                </td>
                <td className="hidden px-3 py-2 sm:table-cell">
                  <CopyableText text={d.model} className="w-full truncate text-xs text-muted-foreground">
                    {d.model}
                  </CopyableText>
                </td>
                {/* в таблице места мало: только числа — процент сверху, гигабайты снизу */}
                <td className="px-3 py-2">
                  <div className={cn("text-sm font-bold leading-none tabular-nums", usageTone)}>{d.usagePercent.toFixed(0)} %</div>
                </td>
                <td className="px-3 py-2 text-right font-mono text-xs tabular-nums">{fmtBytes(d.freeBytes, 1)}</td>
                <td className="px-3 py-2 text-right tabular-nums">{d.temperatureC !== null ? <TemperatureBadge tempC={d.temperatureC} /> : null}</td>
                <td className="px-3 py-2 text-right tabular-nums">{lifePct !== null ? <span className={cn("font-semibold", toneText[lifeLevel(lifePct)])}>{lifePct} %</span> : null}</td>
                <td className="px-3 py-2 text-center">
                  {/* причина в одну строку: длинные «Ошибки носителя…» обрезаются с … */}
                  <div className="mx-auto max-w-[11rem]">
                    {d.connected === false ? <span className="text-muted-foreground">—</span> : <span className="block truncate"><HealthBadge health={d.health} cause={d.healthCause} /></span>}
                  </div>
                </td>
              </tr>
            );
          })}
        </>
      }
    />
  );
}
