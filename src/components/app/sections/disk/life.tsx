"use client";

// Ресурс носителя: главный показатель, плитки наработки/TBW/циклов, полосы остатка.

import { t, plural, numberLocale } from "@/lib/i18n";

import { HardDrive, Thermometer } from "lucide-react";
import { cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { HeroTile, Panel, ProgressBar, StatTile, lifeLevel, tempLevelTone, toneFill, toneText } from "../../ui-kit";
import type { DriveLifeDTO } from "@/lib/types";
// ─────────────── Ресурс носителя (главный блок вкладки) ───────────────

export function DriveLifeBlock({ life, driveType, temperatureC }: { life: DriveLifeDTO; driveType: string; temperatureC: number | null }) {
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

export function LifeBar({ id, label, percent, inverted }: { id: string; label: string; percent: number; inverted?: boolean }) {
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
/** «2,1 года» / «5,0 лет» — для наработки в часах. */
export function fmtYears(hours: number): string {
  const years = hours / 24 / 365;
  const word = plural(Math.floor(years), "год", "года", "лет");
  return `${years.toFixed(1).replace(".", ",")} ${word}`;
}

export function driveTypeLabel(kind: string): string {
  switch (kind) {
    case "nvme": return "NVMe SSD";
    case "ssd": return "SATA SSD";
    case "hdd": return "HDD";
    case "removable": return t("Съёмный носитель (USB)");
    case "share": return t("Сетевой том");
    case "mtp": return t("Телефон / MTP-устройство");
    default: return kind;
  }
}
