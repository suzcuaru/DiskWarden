"use client";

// Компактная карта «день × час». Одна и та же сетка используется для температуры
// SMART и для событий журнала — без тяжёлых графиков и без новых запросов к API.

import { Fragment, useState } from "react";
import { cn } from "@/lib/utils";
import { t } from "@/lib/i18n";
import type { Tone } from "@/lib/levels";

export type HeatTone = Tone | "info";

const CELL_BG: Record<HeatTone | "muted", string> = {
  success: "bg-success",
  warning: "bg-warning",
  danger: "bg-destructive",
  info: "bg-info",
  muted: "bg-muted",
};

// ─────────────── Месячная карта «дни недели × недели месяца» (как карта контрибуций GitHub) ───────────────

export interface MonthCell {
  /** Метка дня «dd.mm». */
  day: string;
  /** Текст подсказки при наведении. */
  label: string;
  tone: HeatTone | "muted";
  /** 0..1 — прозрачность закрашенной ячейки (интенсивность). */
  intensity?: number;
}

/** Кубики на месяц: 7 строк (Пн…Вс) × N колонок-недель; пустые ячейки — до начала периода.
    monthLabels[i] — метка месяца под i-й неделей (в колонке, где начался месяц) или null.
    Сетка умещается без прокрутки; подсказка — кастомная (никаких нативных title). */
export function MonthHeatmapGrid({ cells, weeks, monthLabels, id }: { cells: (MonthCell | null)[]; weeks: number; monthLabels: (string | null)[]; id: string }) {
  const wd = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"].map((w) => t(w));
  const [tip, setTip] = useState<{ x: number; y: number; text: string } | null>(null);
  const onMove = (e: React.MouseEvent) => {
    const el = (e.target as HTMLElement).closest("[data-tip]");
    if (el) setTip({ x: e.clientX, y: e.clientY, text: el.getAttribute("data-tip") || "" });
    else setTip(null);
  };
  return (
    <div className="relative space-y-2" id={id} onMouseMove={onMove} onMouseLeave={() => setTip(null)}>
      {/* метки месяцев — поверх пустого ряда, чтобы не сжиматься в узких колонках */}
      <div className="relative h-3.5">
        {monthLabels.map((m, i) => (
          m ? (
            // eslint-disable-next-line react/no-array-index-key
            <span key={`m-${i}`} className="absolute whitespace-nowrap text-[10px] leading-3 text-muted-foreground" style={{ left: `calc(27px + ${i} * 14px)` }}>{m}</span>
          ) : null
        ))}
      </div>
      <div className="inline-grid gap-[3px]" style={{ gridTemplateColumns: `24px repeat(${weeks}, 11px)` }}>
        {wd.map((w, r) => (
          <Fragment key={w}>
            <span className="pr-1 text-right text-[10px] leading-[11px] text-muted-foreground">{r % 2 === 0 ? w : ""}</span>
            {Array.from({ length: weeks }, (_, c) => {
              const cell = cells[c * 7 + r] ?? null;
              if (!cell) return <span key={`${c}-${r}`} className="h-[11px] w-[11px]" />;
              return (
                <span
                  key={`${c}-${r}`}
                  aria-label={cell.label}
                  data-tip={cell.label}
                  className={cn(
                    "block h-[11px] w-[11px] cursor-default rounded-[3px] border border-border/40 transition-shadow hover:ring-1 hover:ring-foreground/30",
                    CELL_BG[cell.tone],
                    cell.tone === "muted" && "opacity-50",
                  )}
                  style={cell.tone === "muted" ? undefined : { opacity: 0.5 + Math.min(1, Math.max(0, cell.intensity ?? 0.5)) * 0.5 }}
                />
              );
            })}
          </Fragment>
        ))}
      </div>
      {tip && (
        <div
          role="tooltip"
          className="pointer-events-none fixed z-50 -translate-x-1/2 -translate-y-[calc(100%+8px)] whitespace-nowrap rounded-md border border-border bg-popover px-2 py-1 text-xs text-popover-foreground shadow-md"
          style={{ left: tip.x, top: tip.y }}
        >
          {tip.text}
        </div>
      )}
    </div>
  );
}
