"use client";

// Компактная карта «день × час». Одна и та же сетка используется для температуры
// SMART и для событий журнала — без тяжёлых графиков и без новых запросов к API.

import { cn } from "@/lib/utils";
import type { Tone } from "@/lib/levels";

export type HeatTone = Tone | "info";

export interface HeatCell {
  day: number;
  hour: number;
  /** Текст подсказки при наведении. */
  label: string;
  tone: HeatTone | "muted";
  /** 0..1 — прозрачность закрашенной ячейки (интенсивность). */
  intensity?: number;
}

const CELL_BG: Record<HeatTone | "muted", string> = {
  success: "bg-success",
  warning: "bg-warning",
  danger: "bg-destructive",
  info: "bg-info",
  muted: "bg-muted",
};

/** Карта активности по часам: 24 столбца, строки — дни (сверху старые). */
export function HourHeatmapGrid({ cells, days, id }: { cells: HeatCell[]; days: number; id: string }) {
  return (
    <div className="space-y-2" id={id}>
      <div className="app-scroll overflow-x-auto">
        <div className="inline-grid gap-[3px]" style={{ gridTemplateColumns: "repeat(24, 10px)" }}>
          {cells.map((c, i) => (
            <span
              // eslint-disable-next-line react/no-array-index-key
              key={`${c.day}-${c.hour}-${i}`}
              title={c.label}
              aria-label={c.label}
              className={cn(
                "block h-2.5 w-2.5 rounded-[2px] border border-border/40",
                CELL_BG[c.tone],
                c.tone === "muted" && "opacity-50",
              )}
              style={c.tone === "muted" ? undefined : { opacity: 0.5 + Math.min(1, Math.max(0, c.intensity ?? 0.5)) * 0.5 }}
            />
          ))}
        </div>
      </div>
      <div className="flex items-center justify-between gap-2 text-[10px] text-muted-foreground">
        <span>{days} {days === 1 ? "д" : days < 5 ? "дня" : "дней"}</span>
        <span className="flex gap-1.5 tabular-nums">
          {[0, 6, 12, 18].map((h) => <span key={h} className="w-6 text-center">{String(h).padStart(2, "0")}</span>)}
        </span>
      </div>
    </div>
  );
}
