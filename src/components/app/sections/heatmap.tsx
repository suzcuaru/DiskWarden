"use client";

// Компактные карты-хитмапы: месячный календарь (журнал) и сетка на весь год (диск).
// Без тяжёлых графиков и без новых запросов к API; подсказка — кастомная, стабильная.

import { memo, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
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

const CELL_BORDER: Record<HeatTone | "muted" | "empty", string> = {
  success: "border-success/45",
  warning: "border-warning/50",
  danger: "border-destructive/50",
  info: "border-info/45",
  muted: "border-border/60 bg-muted/25",
  empty: "border-border/70 bg-transparent",
};

// ─────────────── Общая подсказка: позиция по ячейке, не по курсору (без дрожания) ───────────────

const TIP_MARGIN = 8;

interface HeatTip {
  x: number;
  y: number;
  text: string;
}

/** Подсказка показывается НАД КУРСОРОМ (позиция фиксируется при входе в ячейку,
    поэтому многострочный текст не «дрожит» и не перекрывает соседние ячейки).
    Если над курсором мало места до верха окна — не залезаем за край и показываем под курсором.
    Рендерится в document.body через портал: position:fixed внутри панели с transform/
    backdrop-blur (ящик «Сведения» и т.п.) координаты искажает — подсказка уезжала «в небеса».
    Щели между ячейками подсказку НЕ гасят (карта перестаёт дёргаться), гасят уход с
    контейнера и любая прокрутка (сетка уехала — позиция устарела). */
function useHeatTip() {
  const [tip, setTip] = useState<(HeatTip & { below?: boolean }) | null>(null);
  const lastKey = useRef<string | null>(null);
  const onOver = (e: React.MouseEvent) => {
    const el = (e.target as HTMLElement).closest("[data-tip]") as HTMLElement | null;
    if (!el) return;
    const r = el.getBoundingClientRect();
    const key = `${Math.round(r.left)}:${Math.round(r.top)}:${Math.round(r.width)}`;
    if (lastKey.current === key) return;
    lastKey.current = key;
    const tipW = 288;
    const left = Math.min(window.innerWidth - TIP_MARGIN - tipW / 2, Math.max(TIP_MARGIN + tipW / 2, e.clientX));
    // над курсором меньше ~140px — показываем под курсором, а не за верхним краем окна
    const below = e.clientY < 140;
    const y = below ? e.clientY + 16 : e.clientY - 14;
    const text = el.getAttribute("data-tip") || "";
    if (!text) {
      // пустой data-tip (ячейка без данных) гасит подсказку
      lastKey.current = null;
      setTip(null);
      return;
    }
    setTip({ x: left, y, below, text });
  };
  const clear = () => {
    lastKey.current = null;
    setTip(null);
  };
  useEffect(() => {
    if (!tip) return;
    const onScroll = () => clear();
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("wheel", onScroll, { passive: true });
    return () => {
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("wheel", onScroll);
    };
  }, [tip]);
  const tipNode = tip
    ? createPortal(
        (() => {
          // первая строка — заголовок («среда, 16.12.2026»), остальные — пары «ключ: значение»
          const lines = tip.text.split("\n");
          const head = lines[0] ?? "";
          const rows = lines.slice(1);
          return (
            <div
              role="tooltip"
              className="pointer-events-none fixed z-50 w-max max-w-[min(18rem,calc(100vw-1rem))] rounded-lg border border-border bg-popover px-3 py-2 text-xs text-popover-foreground shadow-lg"
              style={{ left: tip.x, top: tip.y, transform: tip.below ? "translate(-50%, 0)" : "translate(-50%, -100%)" }}
            >
              {head && (
                <div className="mb-1.5 border-b border-border/60 pb-1.5 text-[11px] font-semibold leading-tight">{head}</div>
              )}
              {rows.length > 0 && (
                <div className="space-y-1">
                  {rows.map((line) => {
                    const idx = line.indexOf(":");
                    if (idx === -1) {
                      return <div key={line} className="whitespace-nowrap text-muted-foreground">{line}</div>;
                    }
                    return (
                      <div key={line} className="flex items-baseline justify-between gap-5 whitespace-nowrap">
                        <span className="text-muted-foreground">{line.slice(0, idx + 1)}</span>
                        <span className="font-medium tabular-nums">{line.slice(idx + 1).trim()}</span>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          );
        })(),
        document.body,
      )
    : null;
  return { tip, onOver, clear, tipNode };
}

// ─────────────── Месячная карта «дни недели × недели месяца» (календарь, журнал) ───────────────

export interface MonthCell {
  /** Метка дня «dd.mm». */
  day: string;
  /** Текст подсказки при наведении (может быть многострочным, \n). */
  label: string;
  tone: HeatTone | "muted" | "empty";
  /** 0..1 — прозрачность закрашенной ячейки (интенсивность). */
  intensity?: number;
  /** Число месяца для подписи внутри ячейки. */
  dayNum?: number;
  /** Количество событий за день (для журнала). */
  count?: number;
}

/** Календарь на месяц: 7 колонок (Пн…Вс), строки — недели. Ячейки тянутся на всю ширину
    карточки, чтобы месяц читался сразу и не сжимался в полосу 100 px.
    cells — построчно по неделям (i = week * 7 + weekday). */
function MonthHeatmapGridBase({ cells, weeks, monthLabels, id }: { cells: (MonthCell | null)[]; weeks: number; monthLabels?: (string | null)[]; id: string }) {
  const wd = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"].map((w) => t(w));
  const months = Array.from(new Set((monthLabels ?? []).filter((m): m is string => Boolean(m))));
  const { onOver, clear, tipNode } = useHeatTip();
  const total = weeks * 7;
  return (
    <div className="relative w-full space-y-1.5" id={id} onMouseOver={onOver} onMouseLeave={clear}>
      {months.length > 0 && (
        <div className="flex justify-end gap-1 text-[10px] leading-3 text-muted-foreground">
          <span>{months.join(" — ")}</span>
        </div>
      )}
      <div className="grid grid-cols-7 gap-1.5">
        {wd.map((w) => (
          <span key={w} className="pb-0.5 text-center text-[10px] font-medium leading-3 text-muted-foreground">{w}</span>
        ))}
      </div>
      <div className="grid grid-cols-7 gap-1.5">
        {Array.from({ length: total }, (_, i) => {
          const cell = cells[i] ?? null;
          if (!cell) return <span key={`e-${i}`} className="min-h-16 rounded-md sm:min-h-20" aria-hidden="true" />;
          const empty = cell.tone === "empty";
          const muted = cell.tone === "muted";
          const fill = !empty && !muted;
          return (
            <span
              key={`c-${i}`}
              aria-label={cell.label}
              data-tip={empty ? "" : cell.label}
              className={cn(
                "relative flex min-h-16 cursor-default select-none flex-col justify-between overflow-hidden rounded-md border px-1.5 py-1 transition-shadow hover:ring-1 hover:ring-foreground/30 sm:min-h-20",
                CELL_BORDER[cell.tone as keyof typeof CELL_BORDER],
              )}
            >
              {fill && (
                <span
                  className={cn("pointer-events-none absolute inset-0", CELL_BG[cell.tone as HeatTone])}
                  style={{ opacity: 0.12 + Math.min(1, Math.max(0, cell.intensity ?? 0.5)) * 0.36 }}
                />
              )}
              <span className="relative z-10 flex items-start justify-between gap-1 text-[10px] leading-none">
                <span className={cn("font-medium tabular-nums", empty || muted ? "text-muted-foreground" : "text-foreground")}>
                  {cell.dayNum ?? ""}
                </span>
                {cell.count != null && cell.count > 0 && (
                  <span className="rounded-sm bg-background/75 px-1 py-0.5 text-[9px] font-medium leading-none tabular-nums text-foreground">
                    {cell.count}
                  </span>
                )}
              </span>
            </span>
          );
        })}
      </div>
      {tipNode}
    </div>
  );
}

// ─────────────── Годовая карта «дни недели × 53 недели» (GitHub-стиль, диск) ───────────────

/** Сетка 7×53: строки — дни недели, колонки — недели года; будущие дни года — пустые
    ячейки с обводкой. cells — по колонкам (i = week * 7 + weekday).
    Ячейки квадратные и тянутся на всю ширину панели (auto-cols-fr + aspect-square),
    при узком контейнере сетка сама делится на два полугодия (bands не задан),
    bands={1|2} — принудительно. */
function YearHeatmapGridBase({ cells, weeks, monthLabels, monthTips, id, bands, onCellClick, activeDay }: { cells: (MonthCell | null)[]; weeks: number; monthLabels: (string | null)[]; monthTips?: (string | null)[]; id: string; bands?: 1 | 2; onCellClick?: (day: string) => void; activeDay?: string | null }) {
  const { onOver, clear, tipNode } = useHeatTip();
  const wrapRef = useRef<HTMLDivElement | null>(null);
  const [narrow, setNarrow] = useState(false);
  useEffect(() => {
    const el = wrapRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver((entries) => {
      setNarrow((entries[0]?.contentRect.width ?? 0) < 560);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const bandCount = bands ? Math.max(1, Math.min(2, bands)) : narrow ? 2 : 1;
  const perBand = Math.ceil(weeks / bandCount);
  return (
    <div ref={wrapRef} className="relative w-full space-y-1" id={id} onMouseOver={onOver} onMouseLeave={clear}>
      {Array.from({ length: bandCount }, (_, band) => {
        const startWeek = band * perBand;
        const bandWeeks = Math.min(perBand, weeks - startWeek);
        return (
          <div key={`band-${band}`} className={cn(band > 0 && "mt-2.5")}>
            {/* метки месяцев: каждая — ровно над своей колонкой-неделей (та же сетка, что у ячеек) */}
            <div className="grid flex-1 grid-flow-col auto-cols-fr gap-[3px]">
              {monthLabels.slice(startWeek, startWeek + bandWeeks).map((m, i) => (
                // eslint-disable-next-line react/no-array-index-key
                <span key={`m-${band}-${i}`} className="relative h-3">
                  {m ? (
                    <span
                      className="absolute left-0 top-0 whitespace-nowrap text-[9px] leading-3 text-muted-foreground"
                      data-tip={monthTips?.[startWeek + i] ?? undefined}
                      style={monthTips?.[startWeek + i] ? { cursor: "default", textDecoration: "underline dotted", textUnderlineOffset: "2px" } : undefined}
                    >
                      {m}
                    </span>
                  ) : null}
                </span>
              ))}
            </div>
            <div className="grid flex-1 grid-flow-col grid-rows-7 auto-cols-fr gap-[3px]">
              {Array.from({ length: bandWeeks * 7 }, (_, k) => {
                const i = (startWeek + k / 7 | 0) * 7 + (k % 7);
                const cell = cells[i] ?? null;
                if (!cell) return <span key={`y-e-${band}-${i}`} className="aspect-square" aria-hidden="true" />;
                const empty = cell.tone === "empty";
                const muted = cell.tone === "muted";
                const filled = !empty && !muted;
                return (
                  <span
                    key={`y-c-${band}-${i}`}
                    aria-label={cell.label}
                    data-tip={empty ? "" : cell.label}
                    onClick={filled && onCellClick ? () => onCellClick(cell.day) : undefined}
                    className={cn(
                      "block aspect-square cursor-default rounded-[3px] border transition-shadow hover:ring-1 hover:ring-foreground/30",
                      empty ? CELL_BORDER.empty : CELL_BORDER[cell.tone as Exclude<typeof cell.tone, "empty">],
                      muted && "opacity-50",
                      filled && onCellClick && "cursor-pointer",
                      activeDay && cell.day === activeDay && "ring-2 ring-foreground/60 brightness-125",
                    )}
                  >
                    {filled && (
                      <span
                        className={cn("pointer-events-none block h-full w-full rounded-[2px]", CELL_BG[cell.tone as HeatTone])}
                        style={{ opacity: 0.45 + Math.min(1, Math.max(0, cell.intensity ?? 0.5)) * 0.55 }}
                      />
                    )}
                  </span>
                );
              })}
            </div>
          </div>
        );
      })}
      {tipNode}
    </div>
  );
}

// memo: тяжёлый рендер (365 ячеек с тултипами) не повторяется без изменения props
export const MonthHeatmapGrid = memo(MonthHeatmapGridBase);
export const YearHeatmapGrid = memo(YearHeatmapGridBase);
