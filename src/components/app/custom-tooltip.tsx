"use client";
import { t } from "@/lib/i18n";

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Info, Plus, RefreshCw, X } from "lucide-react";
import { cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";

// ─────────────── Кастомная подсказка (portal + clamp по вьюпорту) ───────────────

interface CustomTooltipProps {
  id?: string;
  content: React.ReactNode;
  children: React.ReactNode;
  className?: string;
  /** Инлайн-стили на обёртке-триггере: например, position/left/width, когда
      триггер сам является позиционированным сегментом (полоса занятости). */
  style?: React.CSSProperties;
  side?: "top" | "bottom" | "left" | "right";
  /** align="end" — прижать подсказку к правому краю триггера (не вылезает за экран у правых элементов) */
  align?: "center" | "end";
}

const TOOLTIP_W = 200;
const MARGIN = 8; // отступ от краёв окна

/**
 * Подсказка рендерится в portal поверх всего и всегда в границах вьюпорта:
 * позиция вычисляется по прямоугольнику триггера с clamp и переворотом стороны.
 * Закрывается при уходе курсора, при клике (открытие панелей/модалок) и при Esc.
 * Не открывается, пока на экране открыта модалка/оверлей ([data-overlay]).
 */
export function CustomTooltip({ id, content, children, className, style: triggerStyle, side = "top", align = "center" }: CustomTooltipProps) {
  const triggerRef = useRef<HTMLSpanElement>(null);
  const openTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const suppressRef = useRef(false);
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number; side: "top" | "bottom" | "left" | "right" } | null>(null);

  const clearTimers = () => {
    if (openTimer.current) clearTimeout(openTimer.current);
    if (closeTimer.current) clearTimeout(closeTimer.current);
    openTimer.current = null;
    closeTimer.current = null;
  };

  const computePos = (trig: HTMLElement, shownSide: "top" | "bottom" | "left" | "right") => {
    const r = trig.getBoundingClientRect();
    const vh = window.innerHeight;
    const vw = window.innerWidth;
    const hasTop = r.top - MARGIN >= TOOLTIP_W + 12;
    const hasBottom = vh - r.bottom - MARGIN >= TOOLTIP_W + 12;
    let s = shownSide;
    if (s === "top" && !hasTop && hasBottom) s = "bottom";
    if (s === "bottom" && !hasBottom && hasTop) s = "top";

    let left: number;
    if (s === "left") {
      left = r.left - TOOLTIP_W - 8;
    } else if (s === "right") {
      left = r.right + 8;
    } else if (align === "end") {
      left = r.right - TOOLTIP_W;
    } else {
      left = r.left + r.width / 2 - TOOLTIP_W / 2;
    }
    // clamp по горизонтали
    left = Math.max(MARGIN, Math.min(left, vw - TOOLTIP_W - MARGIN));

    // высота контента неизвестна до вставки — оцениваем сверху/снизу и clamp по вертикали после рендера
    let top: number;
    if (s === "top") top = r.top - 8;
    else if (s === "bottom") top = r.bottom + 8;
    else top = r.top + r.height / 2;
    return { left, top, side: s };
  };

  const show = () => {
    const trig = triggerRef.current;
    if (!trig) return;
    // не открывать поверх открытых оверлеев/модалок — но подсказки ВНУТРИ
    // самого оверлея (диалога) разрешены: их триггеры лежат в его дереве
    const overlay = document.querySelector('[data-overlay="true"]');
    if (overlay && !overlay.contains(trig)) return;
    // не открывать, если триггер разворачивает открытую панель (aria-expanded)
    const btn = trig.closest("button[aria-expanded]");
    if (btn && btn.getAttribute("aria-expanded") === "true") return;
    setPos(computePos(trig, side));
    setOpen(true);
  };

  const openSoon = () => {
    clearTimers();
    if (suppressRef.current) return;
    openTimer.current = setTimeout(show, 120);
  };

  const closeNow = () => {
    clearTimers();
    setOpen(false);
  };

  const closeSoon = () => {
    clearTimers();
    closeTimer.current = setTimeout(() => setOpen(false), 100);
  };

  // позиционирование и clamp по вертикали после вставки контента
  useLayoutEffect(() => {
    if (!open) return;
    const trig = triggerRef.current;
    const tipEl = document.getElementById(`tt-portal-${id ?? "x"}`);
    if (!trig) return;
    const r = trig.getBoundingClientRect();
    const vh = window.innerHeight;
    const vw = window.innerWidth;
    const h = tipEl?.offsetHeight ?? 64;

    setPos((p) => {
      if (!p) return p;
      let top = p.top;
      if (p.side === "top") top = r.top - h - 8;
      else if (p.side === "bottom") top = r.bottom + 8;
      else top = r.top + r.height / 2 - h / 2;
      top = Math.max(MARGIN, Math.min(top, vh - h - MARGIN));
      const left = Math.max(MARGIN, Math.min(p.left, vw - TOOLTIP_W - MARGIN));
      if (Math.abs(top - p.top) < 1 && Math.abs(left - p.left) < 1) return p;
      return { ...p, top, left };
    });
  }, [open, id]);

  // перерасчёт при скролле/ресайзе, пока открыта
  useEffect(() => {
    if (!open) return;
    const reposition = () => {
      const trig = triggerRef.current;
      if (!trig) return;
      setPos((p) => {
        const next = computePos(trig, p?.side ?? side);
        const tipEl = document.getElementById(`tt-portal-${id ?? "x"}`);
        const h = tipEl?.offsetHeight ?? 64;
        const r = trig.getBoundingClientRect();
        let top = next.top;
        if (next.side === "top") top = r.top - h - 8;
        else if (next.side === "bottom") top = r.bottom + 8;
        top = Math.max(MARGIN, Math.min(top, window.innerHeight - h - MARGIN));
        return { ...next, top };
      });
    };
    window.addEventListener("scroll", reposition, true);
    window.addEventListener("resize", reposition);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("scroll", reposition, true);
      window.removeEventListener("resize", reposition);
      window.removeEventListener("keydown", onKey);
    };
  }, [open, side, id]);

  // клик в любом месте закрывает подсказку (панели/кнопки открываются кликом)
  useEffect(() => {
    if (!open) return;
    const onDocDown = (e: MouseEvent) => {
      if (!triggerRef.current?.contains(e.target as Node)) {
        suppressRef.current = true;
        setOpen(false);
      } else {
        // клик по самому триггеру тоже закрывает
        suppressRef.current = true;
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onDocDown, true);
    return () => document.removeEventListener("mousedown", onDocDown, true);
  }, [open]);

  useEffect(() => () => clearTimers(), []);

  const style: React.CSSProperties | undefined = open && pos
    ? {
        position: "fixed",
        left: pos.left,
        top: pos.top,
        width: TOOLTIP_W,
        maxWidth: TOOLTIP_W,
      }
    : undefined;

  return (
    <span
      id={id}
      data-testid={id}
      ref={triggerRef}
      className={cn("group/tt relative inline-flex items-center outline-none", className)}
      style={triggerStyle}
      onMouseEnter={openSoon}
      onMouseLeave={() => {
        suppressRef.current = false;
        closeSoon();
      }}
      onFocus={openSoon}
      onBlur={closeNow}
    >
      {children}
      {open && pos &&
        createPortal(
          <span
            id={`tt-portal-${id ?? "x"}`}
            role="tooltip"
            style={style}
            className="pointer-events-none z-[70] block rounded-md border border-border/70 bg-popover/95 px-2 py-1 text-[11px] leading-snug text-popover-foreground shadow-lg backdrop-blur-sm animate-in fade-in duration-100"
          >
            {content}
          </span>,
          document.body
        )}
    </span>
  );
}

export function InfoHint({ id, content, className }: { id?: string; content: React.ReactNode; className?: string }) {
  return (
    <CustomTooltip id={id} content={content} className={className}>
      <Info className="h-3.5 w-3.5 cursor-help text-muted-foreground/60 transition-colors hover:text-muted-foreground" />
    </CustomTooltip>
  );
}

// ─────────────── Кастомный мультиселект (шаблоны файлов) ───────────────

interface CustomMultiSelectProps {
  id?: string;
  value: string[];
  onChange: (v: string[]) => void;
  presets?: string[];
  placeholder?: string;
  ariaLabel?: string;
  /** Пользователь вводит/видит расширения без точки и звёздочки: zip, rar; пусто = все файлы */
  plainExts?: boolean;
  emptyLabel?: string;
  /** Статистика типов файлов в выбранной папке (крупные слева) */
  folderTypes?: { ext: string; bytes: number; files: number }[];
  folderScanBusy?: boolean;
  onScanFolder?: () => void;
  scanFolderDisabled?: boolean;
}

const cleanPlainExt = (raw: string) => raw.trim().toLowerCase().replace(/^\*\.?/, "").replace(/^\.+/, "");

export function CustomMultiSelect({
  id,
  value,
  onChange,
  presets = [],
  placeholder,
  ariaLabel,
  plainExts = false,
  emptyLabel,
  folderTypes,
  folderScanBusy = false,
  onScanFolder,
  scanFolderDisabled = false,
}: CustomMultiSelectProps) {
  const [draft, setDraft] = useState("");

  const add = (raw: string) => {
    const tokens = plainExts ? raw.split(/[,;\s]+/) : [raw];
    const hasStar = plainExts && tokens.some((x) => x.trim() === "*");
    if (hasStar) {
      onChange([]);
      setDraft("");
      return;
    }
    let changed = false;
    const next = [...value];
    for (const token of tokens) {
      const t = token.trim();
      if (!t) continue;
      let norm: string;
      if (plainExts) {
        norm = cleanPlainExt(t);
        if (!norm) continue;
      } else {
        norm = t.startsWith("*.") || t === "*" ? t : `*${t.startsWith(".") ? "" : "."}${t}`;
      }
      if (!next.includes(norm)) {
        next.push(norm);
        changed = true;
      }
    }
    if (changed) onChange(next);
    setDraft("");
  };

  const remove = (v: string) => onChange(value.filter((x) => x !== v));
  const cleanPreset = (p: string) => (plainExts ? cleanPlainExt(p) : p);
  const shownPresets = Array.from(new Set(presets.map(cleanPreset))).filter((p) => p && (!plainExts || p !== "*"));
  const unselectedPresets = shownPresets.filter((p) => !value.includes(p));
  const sortedFolderTypes = folderTypes ? [...folderTypes].sort((a, b) => b.bytes - a.bytes) : [];

  return (
    <div id={id} data-testid={id} className="space-y-2" aria-label={ariaLabel}>
      <div className="flex min-h-[38px] flex-wrap items-center gap-1.5 rounded-md border border-input bg-card px-2 py-1.5">
        {value.length === 0 && (
          <span className="px-1 text-xs text-muted-foreground">{plainExts ? emptyLabel ?? t("Все файлы") : t("Все файлы (*)")}</span>
        )}
        {value.map((v) => (
          <span key={v} className="inline-flex items-center gap-1 rounded-md bg-accent px-2 py-0.5 text-xs font-medium">
            {v}
            <button type="button" id={id ? `${id}-chip-remove-${v.replace(/[*.]/g, "-")}` : undefined} aria-label={t("Убрать {v1}", { v1: (v) })} onClick={() => remove(v)} className="text-muted-foreground transition-colors hover:text-destructive">
              <X className="h-3 w-3" />
            </button>
          </span>
        ))}
        <input
          id={id ? `${id}-input` : undefined}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={() => {
            if (plainExts && draft.trim()) add(draft);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === ",") {
              e.preventDefault();
              add(draft);
            } else if (e.key === "Backspace" && !draft && value.length > 0) {
              remove(value[value.length - 1]);
            }
          }}
          placeholder={placeholder ?? (plainExts ? t("zip, rar, 7z и Enter…") : t("*.zip и Enter…"))}
          className="min-w-[7rem] flex-1 bg-transparent px-1 py-0.5 text-sm outline-none placeholder:text-muted-foreground/60"
          aria-label={ariaLabel ?? (plainExts ? t("Добавить тип файла") : t("Добавить шаблон"))}
        />
      </div>
      {(unselectedPresets.length > 0 || onScanFolder) && (
        <div className="flex items-center gap-1.5">
          {unselectedPresets.length > 0 && (
            <div className="flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto whitespace-nowrap pb-0.5 [scrollbar-width:thin]">
              <span className="shrink-0 text-[11px] text-muted-foreground">{t("Быстро:")}</span>
              {unselectedPresets.map((p) => (
                <button
                  key={p}
                  type="button"
                  id={id ? `${id}-preset-${p.replace(/[*.]/g, "-")}` : undefined}
                  onClick={() => add(p)}
                  className="inline-flex shrink-0 items-center gap-0.5 rounded-md border border-dashed border-border px-1.5 py-0.5 text-[11px] text-muted-foreground transition-colors hover:border-primary/50 hover:text-foreground"
                >
                  <Plus className="h-3 w-3" />
                  {p}
                </button>
              ))}
            </div>
          )}
          {onScanFolder && (
            <button
              type="button"
              id={id ? `${id}-scan-folder` : undefined}
              onClick={onScanFolder}
              disabled={folderScanBusy || scanFolderDisabled}
              className="inline-flex shrink-0 items-center gap-1 rounded-md border border-border bg-muted/40 px-1.5 py-0.5 text-[11px] text-muted-foreground transition-colors hover:border-primary/50 hover:text-foreground disabled:cursor-not-allowed disabled:opacity-50"
            >
              <RefreshCw className={cn("h-3 w-3", folderScanBusy && "animate-spin")} />
              {t("Типы из папки")}
            </button>
          )}
        </div>
      )}
      {sortedFolderTypes.length > 0 && (
        <div
          id={id ? `${id}-folder-types` : undefined}
          className="flex max-h-24 flex-wrap items-center gap-1.5 overflow-y-auto pr-1 [scrollbar-width:thin]"
        >
          <span className="shrink-0 text-[11px] text-muted-foreground">{t("В папке:")}</span>
          {sortedFolderTypes.map((s) => {
            const ext = cleanPlainExt(s.ext);
            const selected = !!ext && value.includes(ext);
            return (
              <button
                key={s.ext || "_none"}
                type="button"
                id={id ? `${id}-folder-type-${(ext || "none").replace(/[^a-z0-9а-яё_-]+/gi, "-")}` : undefined}
                disabled={!ext || selected}
                onClick={() => add(ext)}
                className={cn(
                  "inline-flex shrink-0 items-center gap-0.5 rounded-md border px-1.5 py-0.5 text-[11px] transition-colors",
                  selected
                    ? "cursor-default border-primary/40 bg-primary/10 text-foreground opacity-70"
                    : "border-dashed border-border text-muted-foreground hover:border-primary/50 hover:text-foreground",
                  !ext && "cursor-default opacity-50",
                )}
              >
                <Plus className="h-3 w-3" />
                <span>{ext || t("без расширения")}</span>
                <span className="text-[10px] opacity-70">{fmtBytes(s.bytes)}</span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

// ─────────────── Подсказка для обрезанного текста (весь интерфейс) ───────────────

const TT_MARGIN = 8;

/**
 * Единая подсказка для обрезанного текста: наведение на любой элемент с классом
 * `truncate` (или `data-truncate`), который реально обрезан, показывает полный
 * текст ОДНОЙ строкой. Ширина и положение ограничены окном, поэтому подсказка
 * никогда не вылезает за его края. Родной `title` на время наведения снимается,
 * чтобы не появлялись две подсказки сразу.
 */
export function TruncateTooltipProvider({ children }: { children?: React.ReactNode }) {
  const [tip, setTip] = useState<{ text: string; rect: DOMRect } | null>(null);
  const ref = useRef<HTMLSpanElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number; maxWidth: number; wrap: boolean } | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const restored = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const hide = () => {
      if (timer.current) clearTimeout(timer.current);
      timer.current = null;
      if (restored.current) {
        if (restored.current.dataset.title) restored.current.setAttribute("title", restored.current.dataset.title);
        delete restored.current.dataset.title;
        restored.current = null;
      }
      setTip(null);
    };

    const onOver = (e: MouseEvent) => {
      if (window.location.pathname.includes("tray.html")) return;
      const el = (e.target as Element | null)?.closest?.(".truncate, [data-truncate]") as HTMLElement | null;
      if (!el || el === restored.current) return;
      // у элемента уже есть своя подсказка — не дублируем
      if (el.closest('[class~="group/tt"]')) return;
      const overflowX = el.scrollWidth > el.clientWidth + 1;
      const overflowY = el.classList.contains("truncate") ? false : el.scrollHeight > el.clientHeight + 1;
      if (!overflowX && !overflowY) return;
      const text = (el.dataset.fullText || el.textContent || "").replace(/\s+/g, " ").trim();
      if (!text) return;
      hide();
      if (timer.current) clearTimeout(timer.current);
      const target = el;
      timer.current = setTimeout(() => {
        timer.current = null;
        if (target.hasAttribute("title")) {
          target.dataset.title = target.getAttribute("title") || "";
          target.removeAttribute("title");
          restored.current = target;
        }
        setTip({ text, rect: target.getBoundingClientRect() });
      }, 200);
    };

    const onOut = (e: MouseEvent) => {
      const el = (e.target as Element | null)?.closest?.(".truncate, [data-truncate]") as HTMLElement | null;
      if (!el) return;
      const to = e.relatedTarget as Node | null;
      if (to && el.contains(to)) return;
      hide();
    };

    document.addEventListener("mouseover", onOver, true);
    document.addEventListener("mouseout", onOut, true);
    window.addEventListener("scroll", hide, true);
    window.addEventListener("resize", hide);
    document.addEventListener("mousedown", hide, true);
    return () => {
      document.removeEventListener("mouseover", onOver, true);
      document.removeEventListener("mouseout", onOut, true);
      window.removeEventListener("scroll", hide, true);
      window.removeEventListener("resize", hide);
      document.removeEventListener("mousedown", hide, true);
      hide();
    };
  }, []);

  // одна строка, пока текст помещается в окно; иначе — перенос, но всё равно в границах
  useLayoutEffect(() => {
    if (!tip) return;
    const node = ref.current;
    if (!node) return;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const maxW = vw - TT_MARGIN * 2;
    const r = tip.rect;
    let left = Math.round(r.left + r.width / 2 - node.offsetWidth / 2);
    let top: number;
    if (r.top - node.offsetHeight - 6 >= TT_MARGIN) top = r.top - node.offsetHeight - 6;
    else top = r.bottom + 6;
    left = Math.max(TT_MARGIN, Math.min(left, vw - node.offsetWidth - TT_MARGIN));
    top = Math.max(TT_MARGIN, Math.min(top, vh - node.offsetHeight - TT_MARGIN));
    const next = { left, top, maxWidth: maxW, wrap: node.scrollWidth > maxW + 1 };
    setPos((p) => (p && p.left === next.left && p.top === next.top && p.wrap === next.wrap ? p : next));
  }, [tip]);

  if (!tip) return <>{children}</>;

  return (
    <>
      {children}
      {createPortal(
    <span
      ref={ref}
      role="tooltip"
      data-truncate-tip="true"
      className={cn("pointer-events-none z-[80] block rounded-md border border-border/70 bg-popover/95 px-2 py-1 text-[11px] leading-snug text-popover-foreground shadow-lg backdrop-blur-sm")}
      style={{
        position: "fixed",
        left: pos?.left ?? Math.round(tip.rect.left + tip.rect.width / 2),
        top: pos?.top ?? Math.round(tip.rect.top - 40),
        maxWidth: pos?.maxWidth ?? `calc(100vw - ${TT_MARGIN * 2}px)`,
        whiteSpace: pos?.wrap ? "normal" : "nowrap",
        visibility: pos ? "visible" : "hidden",
      }}
    >
      {tip.text}
    </span>,
    document.body
      )}
    </>
  );
}
