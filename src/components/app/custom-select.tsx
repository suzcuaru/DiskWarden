"use client";

import { t } from "@/lib/i18n";

import { useEffect, useRef, useState } from "react";
import { Check, ChevronDown } from "lucide-react";
import { cn } from "@/lib/utils";
import { useReadOnly } from "@/components/app/access";

export interface SelectOption {
  value: string;
  label: string;
  hint?: string;
  icon?: React.ReactNode;
  disabled?: boolean;
}

interface CustomSelectProps {
  id?: string;
  value: string;
  options: SelectOption[];
  onChange: (value: string) => void;
  placeholder?: string;
  className?: string;
  /** доп. классы кнопки-триггера (высота/ширина/текст) */
  triggerClassName?: string;
  ariaLabel?: string;
  compact?: boolean;
}

/**
 * Полностью кастомный выпадающий список (без Radix):
 * клавиатура, aria-роли, анимация, кастомные id.
 */
export function CustomSelect({ id, value, options, onChange, placeholder, className, triggerClassName, ariaLabel, compact }: CustomSelectProps) {
  const [open, setOpen] = useState(false);
  const [hi, setHi] = useState(-1);
  const [dropUp, setDropUp] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const selected = options.find((o) => o.value === value);

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);

  // если снизу мало места (диалоги, низ страницы) — раскрываем список вверх
  const toggle = () => {
    setOpen((o) => {
      if (!o) {
        const rect = rootRef.current?.getBoundingClientRect();
        if (rect) setDropUp(window.innerHeight - rect.bottom < 280 && rect.top > 300);
      }
      return !o;
    });
  };

  const commit = (v: string) => {
    onChange(v);
    setOpen(false);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!open) {
      if (["Enter", " ", "ArrowDown", "ArrowUp"].includes(e.key)) {
        e.preventDefault();
        setOpen(true);
        setHi(Math.max(0, options.findIndex((o) => o.value === value)));
      }
      return;
    }
    if (e.key === "Escape") setOpen(false);
    else if (e.key === "ArrowDown") {
      e.preventDefault();
      setHi((h) => Math.min(options.length - 1, h + 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setHi((h) => Math.max(0, h - 1));
    } else if (e.key === "Enter" && hi >= 0) {
      e.preventDefault();
      const o = options[hi];
      if (o && !o.disabled) commit(o.value);
    }
  };

  const readOnly = useReadOnly();
  return (
    <div ref={rootRef} className={cn("relative", className)} id={id} data-testid={id}>
      <button
        type="button"
        id={id ? `${id}-trigger` : undefined}
        role="combobox"
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-controls={id ? `${id}-listbox` : undefined}
        aria-label={ariaLabel}
        className={cn(
          "flex w-full items-center justify-between gap-2 rounded-md border border-input bg-card px-3 py-2 text-sm shadow-sm transition-colors hover:bg-accent/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          compact && "px-2.5 py-1.5 text-xs",
          triggerClassName,
        )}
        onClick={toggle}
        onKeyDown={onKeyDown}
      >
        <span className="flex min-w-0 items-center gap-2">
          {selected?.icon}
          <span className={cn("truncate", !selected && "text-muted-foreground")}>{selected?.label ?? placeholder ?? t("Выберите…")}</span>
        </span>
        <ChevronDown className={cn("h-4 w-4 shrink-0 text-muted-foreground transition-transform duration-200", open && "rotate-180")} />
      </button>
      {open && (
        <div
          role="listbox"
          aria-label={ariaLabel}
          id={id ? `${id}-listbox` : undefined}
          className={cn(
            "absolute z-50 w-full min-w-[10rem] overflow-hidden rounded-lg border border-border bg-popover p-1 shadow-xl animate-in fade-in zoom-in-95 duration-150",
            dropUp ? "bottom-full mb-1.5" : "top-full mt-1.5"
          )}
        >
          <div className="app-scroll max-h-64 overflow-y-auto">
            {options.map((o, i) => (
              <button
                key={o.value}
                type="button"
                role="option"
                aria-selected={o.value === value}
                disabled={o.disabled}
                className={cn(
                  "flex w-full items-start gap-2 rounded-md px-2.5 py-2 text-left text-sm transition-colors",
                  o.disabled ? "cursor-not-allowed opacity-40" : "hover:bg-accent",
                  o.value === value && "bg-accent/70",
                  hi === i && !o.disabled && o.value !== value && "bg-accent"
                )}
                onMouseEnter={() => setHi(i)}
                onClick={() => commit(o.value)}
              >
                {o.icon}
                <span className="flex min-w-0 flex-col">
                  <span className="truncate">{o.label}</span>
                  {o.hint && <span className="truncate text-xs text-muted-foreground">{o.hint}</span>}
                </span>
                {o.value === value && <Check className="ml-auto h-4 w-4 shrink-0 text-primary" />}
              </button>
            ))}
            {options.length === 0 && <div className="px-3 py-4 text-sm text-muted-foreground">{t("Нет вариантов")}</div>}
          </div>
        </div>
      )}
    </div>
  );
}

interface SegmentedOption<T extends string> {
  value: T;
  label: string;
  icon?: React.ReactNode;
}

interface SegmentedProps<T extends string> {
  id?: string;
  value: T;
  options: SegmentedOption<T>[];
  onChange: (v: T) => void;
  className?: string;
  ariaLabel?: string;
}

/** Кастомный сегментированный переключатель (периоды, табы) */
export function Segmented<T extends string>({ id, value, options, onChange, className, ariaLabel }: SegmentedProps<T>) {
  return (
    // Единый вид переключателей как в архивации: обведённая рамка, активный —
    // на подложке secondary. Используется на всех вкладках с режимами/периодами.
    <div id={id} data-testid={id} role="tablist" aria-label={ariaLabel} className={cn("inline-flex max-w-full shrink-0 items-center gap-0.5 overflow-x-auto whitespace-nowrap rounded-lg border border-border p-0.5", className)}>
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="tab"
          aria-selected={o.value === value}
          id={id ? `${id}-opt-${o.value}` : undefined}
          onClick={() => onChange(o.value)}
          className={cn(
            "flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md px-2.5 py-1.5 text-xs transition-all duration-150 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            o.value === value
              ? "bg-secondary font-medium text-secondary-foreground shadow-xs"
              : "font-medium text-muted-foreground hover:bg-accent hover:text-accent-foreground"
          )}
        >
          {o.icon}
          {o.label}
        </button>
      ))}
    </div>
  );
}
