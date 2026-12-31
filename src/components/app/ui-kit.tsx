"use client";

import { t, lazy } from "@/lib/i18n";

import { createPortal } from "react-dom";
import { useId, useMemo } from "react";
import { Activity, Apple, Archive, Clock, Copy, Cog, Gauge, HardDrive, HardDriveDownload, Monitor, MousePointerClick, Network, RefreshCw, Smartphone, Sparkles, Trash2, TriangleAlert } from "lucide-react";
import { cn, capFirst } from "@/lib/utils";
import { CustomTooltip, InfoHint } from "./custom-tooltip";
import type { DiskDTO, DiskKind, Health, HistoryPoint } from "@/lib/types";
import { Badge } from "./ui/badge";
import { ProgressBar } from "./ui/progress-bar";
import { RingProgress } from "./ui/ring-progress";
import { SwitchRow } from "./ui/switch-row";
import { ConfirmDialog } from "./ui/confirm-dialog";
import { usageLevel, lifeLevel, tempLevelTone, toneText, toneFill, TEMP_WARN, TEMP_CRIT, type Tone } from "@/lib/levels";

// ─────────────── Реэкспорт дизайн-системы: единая точка импорта для секций ───────────────

export { Badge, badgeVariants } from "./ui/badge";
export { ProgressBar } from "./ui/progress-bar";
export { Spinner } from "./ui/spinner";
export { RingProgress } from "./ui/ring-progress";
export { SwitchRow } from "./ui/switch-row";
export { DiskIcon } from "./ui/disk-icon";
export { AppDialog as Dialog } from "./ui/dialog";
export { ConfirmDialog } from "./ui/confirm-dialog";
export { DataTable, Th } from "./ui/data-table";
export { Segmented } from "./custom-select";
export { usageLevel, lifeLevel, tempLevelTone, toneText, toneFill };

/** Классы чипа и точки по уровню (для мета-словарей и локальных бейджей). */
export const TONE_BADGE: Record<Tone, string> = {
  success: "border-success/30 bg-success/10 text-success",
  warning: "border-warning/30 bg-warning/10 text-warning",
  danger: "border-destructive/30 bg-destructive/10 text-destructive",
};
export const TONE_DOT: Record<Tone, string> = toneFill;

// ─────────────── Кольцевой индикатор заполнения ───────────────

export function RingGauge({ percent, size = 112, stroke = 11, className }: { percent: number; size?: number; stroke?: number; className?: string }) {
  const p = Math.max(0, Math.min(100, percent));
  return (
    <RingProgress
      fraction={p / 100}
      size={size}
      stroke={stroke}
      className={className}
      arcClassName={toneText[usageLevel(p)]}
      ariaLabel={t("Заполнение {v1}%", { v1: (p.toFixed(1)) })}
      testId={`ring-gauge-${Math.round(p)}`}
    />
  );
}

export function RingGaugeCenter({ percent, total, used, size = 112 }: { percent: number; total: string; used: string; size?: number }) {
  const tone = usageLevel(percent);
  const big = size >= 140;
  // внутри круга только процент: «занято/всего» не помещается по ширине,
  // длинные числа вылезали за круг; подробности — строкой под кольцом
  return (
    <div className="flex shrink-0 flex-col items-center gap-1.5">
      <RingProgress
        fraction={percent / 100}
        size={size}
        stroke={11}
        arcClassName={toneText[tone]}
        testId="ring-gauge-center"
        center={<span className={cn("font-mono font-bold tracking-tighter leading-none tabular-nums", big ? "text-4xl" : "text-2xl", toneText[tone])}>{percent.toFixed(0)}<span className={cn("ml-0.5 align-top font-semibold text-muted-foreground", big ? "text-base" : "text-xs")}> %</span></span>}
      />
      <div className={cn("max-w-full text-center leading-tight tabular-nums", big ? "text-sm" : "text-[11px]")}>
        <span className="font-medium text-muted-foreground">{used}</span>{" "}
        <span className="text-muted-foreground/70">{t("из")}{" "}{total}</span>
      </div>
    </div>
  );
}

// ─────────────── Спарклайн ───────────────

export function Sparkline({ points, width = 140, height = 34, className }: { points: HistoryPoint[]; width?: number; height?: number; className?: string }) {
  const id = useId();
  const path = useMemo(() => {
    if (points.length < 2) return null;
    const vals = points.map((p) => p.used);
    const min = Math.min(...vals);
    const max = Math.max(...vals);
    const span = max - min || 1;
    const pad = 4;
    const stepX = (width - pad * 2) / (points.length - 1);
    const coords = points.map((p, i) => {
      const x = pad + i * stepX;
      const y = pad + (1 - (p.used - min) / span) * (height - pad * 2);
      return [x, y] as const;
    });
    const line = coords.map(([x, y], i) => `${i === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`).join(" ");
    const area = `${line} L${coords[coords.length - 1][0].toFixed(1)},${height - 1} L${coords[0][0].toFixed(1)},${height - 1} Z`;
    return { line, area };
  }, [points, width, height]);

  if (!path) {
    return (
      <svg viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none" className={cn("h-auto w-full max-w-[140px]", className)} aria-hidden>
        <line x1={2} y1={height / 2} x2={width - 2} y2={height / 2} stroke="currentColor" className="text-muted-foreground/30" strokeWidth={1.5} />
      </svg>
    );
  }

  return (
    <svg
      viewBox={`0 0 ${width} ${height}`}
      preserveAspectRatio="none"
      className={cn("h-auto w-full max-w-[140px]", className)}
      aria-hidden
    >
      <defs>
        <linearGradient id={`spark-${id}`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="var(--chart-1)" stopOpacity="0.35" />
          <stop offset="100%" stopColor="var(--chart-1)" stopOpacity="0" />
        </linearGradient>
      </defs>
      <path d={path.area} fill={`url(#spark-${id})`} />
      <path d={path.line} fill="none" stroke="var(--chart-1)" strokeWidth={1.8} strokeLinejoin="round" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
    </svg>
  );
}

// ─────────────── Каркас вкладки: заголовок страницы ───────────────

interface PageHeaderProps {
  id?: string;
  /** Название вкладки */
  title: string;
  /** Однострочное человеческое объяснение, что здесь делать */
  description: string;
  /** Главная кнопка действия и дополнительные кнопки — справа */
  actions?: React.ReactNode;
  /** Подсказка-вопросик рядом с названием */
  hint?: React.ReactNode;
  hintId?: string;
  testId?: string;
}

/**
 * Единая шапка каждой вкладки: название + понятное объяснение слева,
 * главные действия справа. Используется во всех sections для одинаковых отступов.
 */
export function PageHeader({ id, actions, testId }: PageHeaderProps) {
  // по просьбе пользователя (28.11.2026): название и пояснение вкладки НЕ рендерятся
  // (ни в шапке окна, ни во вкладке) — пояснения живут в подсказках «?» панелей;
  // от PageHeader остаётся только блок действий справа
  const bar = typeof document !== "undefined" ? document.getElementById("bar-title") : null;
  const content = (
    <div
      id={id}
      data-testid={testId}
      className="flex min-w-0 flex-1 items-center gap-2"
      onMouseDown={(e) => {
        // шапка тянется из любого свободного места, включая заголовок вкладки
        if (e.button !== 0) return;
        const el = e.target as HTMLElement;
        if (el.closest("button, a, input, select, textarea, [role='switch'], [data-no-drag]")) return;
        window.dispatchEvent(new Event("dw-drag"));
      }}
      onDoubleClick={(e) => {
        const el = e.target as HTMLElement;
        if (el.closest("button, a, input, select, textarea, [role='switch'], [data-no-drag]")) return;
        window.dispatchEvent(new Event("dw-dbl"));
      }}
    >
      {actions && (
        // размер текста кнопок шапки единый — как у белых (text-xs); расстояние
        // держим только между группами зелёных и белых элементов (просьба пользователя)
        <div className="ml-auto flex min-w-0 max-w-full flex-wrap items-center justify-end gap-1.5 sm:gap-2 [&_button]:text-xs">{actions}</div>
      )}
    </div>
  );
  return bar ? createPortal(content, bar) : content;
}

// ─────────────── Панель (карточка с заголовком) ───────────────

interface PanelProps {
  id?: string;
  /** Заголовок панели; без него рендерится просто карточка */
  title?: React.ReactNode;
  /** Иконка слева от заголовка */
  icon?: React.ReactNode;
  /** Подсказка-вопросик рядом с заголовком (content для InfoHint) */
  hint?: React.ReactNode;
  /** id подсказки */
  hintId?: string;
  /** Кнопки/контролы в шапке панели справа */
  actions?: React.ReactNode;
  /** Подпись под заголовком */
  subtitle?: React.ReactNode;
  children: React.ReactNode;
  className?: string;
  /** Классы блока содержимого (паддинги по умолчанию p-4) */
  bodyClassName?: string;
  testId?: string;
}

/**
 * Базовая карточка приложения: единые радиус, граница, отступы и шапка.
 */
export function Panel({ id, title, icon, hint, hintId, actions, subtitle, children, className, bodyClassName, testId }: PanelProps) {
  return (
    <section id={id} data-testid={testId} className={cn("rounded-xl border border-border bg-card shadow-card", className)}>
      {(title || actions) && (
        <header className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 border-b border-border px-4 py-3">
          <div className="flex min-w-0 items-center gap-2">
            {icon && <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-muted/50">{icon}</span>}
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-1.5 text-sm font-semibold leading-tight">{title}</div>
              {subtitle && <div className="mt-0.5 truncate text-[11px] text-muted-foreground">{subtitle}</div>}
            </div>
            {hint && <InfoHint id={hintId} content={hint} />}
          </div>
          {actions && <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div>}
        </header>
      )}
      <div className={cn("p-4", bodyClassName)}>{children}</div>
    </section>
  );
}

// ─────────────── Стат-плитка (крупная цифра, стиль Argus) ───────────────

type StatTone = "default" | "emerald" | "amber" | "red" | "teal" | "violet";

const TONE_VALUE: Record<StatTone, string> = {
  default: "text-foreground",
  emerald: "text-success",
  amber: "text-warning",
  red: "text-destructive",
  teal: "text-teal-600 dark:text-teal-400",
  violet: "text-violet-600 dark:text-violet-400",
};

const TONE_BAR: Record<StatTone, string> = {
  default: "bg-primary",
  emerald: "bg-success",
  amber: "bg-warning",
  red: "bg-destructive",
  teal: "bg-teal-500",
  violet: "bg-violet-500",
};

interface StatTileProps {
  id?: string;
  label: string;
  /** Крупное значение (число/строка) */
  value: React.ReactNode;
  /** Пояснение под значением */
  sub?: React.ReactNode;
  icon?: React.ReactNode;
  tone?: StatTone;
  /** Прогресс-полоска 0..100 под значением */
  barPercent?: number;
  barClassName?: string;
  /** линейный график (история занятости) во всю ширину плитки */
  sparkline?: HistoryPoint[];
  className?: string;
  testId?: string;
}

/**
 * Плитка с крупной цифрой и подписью — базовый элемент сводок и блоков ресурса.
 */
export function StatTile({ id, label, value, sub, icon, tone = "default", barPercent, barClassName, sparkline, className, testId }: StatTileProps) {
  return (
    <div id={id} data-testid={testId} className={cn("flex h-full min-w-0 flex-col rounded-xl border border-border bg-muted/25 px-3.5 py-3", className)}>
      <div className="flex items-center gap-1.5 text-[11px] font-medium uppercase tracking-wide text-muted-foreground">
        {icon}
        <span className="truncate">{label}</span>
      </div>
      {/* flex-1: значение растягивается, подписи и спарклайн прижаты к низу — плитка заполняется целиком */}
      <div className={cn("mt-1.5 flex-1 truncate text-2xl font-bold leading-tight tracking-tight tabular-nums", TONE_VALUE[tone])}>{value}</div>
      {barPercent !== undefined && (
        <ProgressBar className="mt-2" value={barPercent} fillClassName={barClassName ?? TONE_BAR[tone]} ariaLabel={label} />
      )}
      {sub && <div className="mt-1 truncate text-[11px] leading-snug text-muted-foreground">{typeof sub === "string" ? capFirst(sub) : sub}</div>}
      {sparkline && sparkline.length >= 2 && <Sparkline points={sparkline} width={220} height={22} className="mt-2 max-w-none text-muted-foreground" />}
    </div>
  );
}

/** Крупная плитка-герой (например «Остаток ресурса» на вкладке диска). */
export function HeroTile({ id, label, value, sub, icon, tone = "default", className, testId }: StatTileProps) {
  return (
    <div id={id} data-testid={testId} className={cn("min-w-0 rounded-xl border border-border bg-muted/25 px-4 py-3.5", className)}>
      <div className="flex items-center gap-1.5 text-[11px] font-medium uppercase tracking-wide text-muted-foreground">
        {icon}
        <span className="truncate">{label}</span>
      </div>
      <div className={cn("mt-1 truncate text-4xl font-bold tracking-tight tabular-nums", TONE_VALUE[tone])}>{value}</div>
      {sub && <div className="mt-1 truncate text-[11px] leading-snug text-muted-foreground">{typeof sub === "string" ? capFirst(sub) : sub}</div>}
    </div>
  );
}

// ─────────────── Значок операционной системы ───────────────

/** windows / linux / mac / other — компактный значок вместо слова «Системный». */
export function OsIcon({ os, className }: { os: "windows" | "linux" | "mac" | "other"; className?: string }) {
  const cls = cn("h-5 w-5 shrink-0", className);
  if (os === "windows") {
    return (
      <svg viewBox="0 0 24 24" className={cls} aria-hidden="true" fill="currentColor">
        <path d="M2.5 4.6 10.4 3.5v8.1H2.5V4.6Zm9.2-1.2L21.5 2v9.6h-9.8V3.4ZM2.5 12.8h7.9v8.1l-7.9-1.1v-7Zm9.2 0h9.8V22l-9.8-1.4v-7.8Z" />
      </svg>
    );
  }
  if (os === "mac") return <Apple className={cls} aria-hidden="true" />;
  if (os === "linux") {
    return (
      <svg viewBox="0 0 24 24" className={cls} aria-hidden="true" fill="currentColor">
        <path d="M12 2c-2.3 0-3.4 2.1-3.3 4.3-.8 1-1.8 2.6-2.2 4.5-.5 2.4-.2 3.7.6 4.8-.9.8-1.5 1.9-1.5 3.1 0 1.6 1.4 2.9 3.2 2.9 1 0 1.9-.4 2.5-1 .6.6 1.5 1 2.5 1 1.8 0 3.2-1.3 3.2-2.9 0-1.2-.6-2.3-1.5-3.1.8-1.1 1.1-2.4.6-4.8-.4-1.9-1.4-3.5-2.2-4.5C15.4 4.1 14.3 2 12 2Zm-1.1 5.1c.5 0 .9.5.9 1.1s-.4 1.1-.9 1.1-.9-.5-.9-1.1.4-1.1.9-1.1Zm2.2 0c.5 0 .9.5.9 1.1s-.4 1.1-.9 1.1-.9-.5-.9-1.1.4-1.1.9-1.1Z" />
      </svg>
    );
  }
  return <Monitor className={cls} aria-hidden="true" />;
}

/** ОС хоста для значкаSystem-тома: guarded на сервере (нет navigator). */
export function detectOs(): "windows" | "linux" | "mac" | "other" {
  if (typeof navigator === "undefined") return "other";
  const p = (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData?.platform ?? navigator.platform ?? navigator.userAgent;
  const s = String(p).toLowerCase();
  if (s.includes("win")) return "windows";
  if (s.includes("mac") || s.includes("iphone") || s.includes("ipad")) return "mac";
  if (s.includes("linux") || s.includes("android")) return "linux";
  return "other";
}

// ─────────────── Пустое состояние ───────────────

interface EmptyStateProps {
  id?: string;
  icon?: React.ReactNode;
  title: string;
  description?: React.ReactNode;
  /** Кнопка «что сделать дальше» */
  action?: React.ReactNode;
  className?: string;
  testId?: string;
}

/** Понятное пустое состояние: иконка, объяснение и кнопка следующего шага. */
export function EmptyState({ id, icon, title, description, action, className, testId }: EmptyStateProps) {
  return (
    <div id={id} data-testid={testId} className={cn("flex flex-col items-center gap-2 rounded-xl border border-dashed border-border bg-muted/20 px-6 py-10 text-center", className)}>
      {icon && <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-muted/60 text-muted-foreground">{icon}</div>}
      <div className="text-sm font-semibold">{title}</div>
      {description && <div className="max-w-md text-xs leading-relaxed text-muted-foreground">{description}</div>}
      {action && <div className="pt-2">{action}</div>}
    </div>
  );
}

// ─────────────── Ошибка загрузки с повтором ───────────────

interface ErrorStateProps {
  id?: string;
  title?: string;
  description?: string;
  onRetry: () => void;
  retryId?: string;
  retryLabel?: string;
  className?: string;
}

/** Состояние ошибки загрузки с кнопкой «Повторить». */
export function ErrorState({ id, title = t("Не удалось загрузить данные"), description = t("Проверьте, что приложение запущено, и попробуйте ещё раз."), onRetry, retryId, retryLabel = t("Повторить"), className }: ErrorStateProps) {
  return (
    <div id={id} className={cn("flex flex-col items-center gap-2 rounded-xl border border-destructive/30 bg-destructive/5 px-6 py-10 text-center", className)}>
      <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-destructive/10">
        <TriangleAlert className="h-5 w-5 text-destructive" />
      </div>
      <div className="text-sm font-semibold">{title}</div>
      {description && <div className="max-w-md text-xs leading-relaxed text-muted-foreground">{description}</div>}
      <button
        type="button"
        id={retryId}
        onClick={onRetry}
        className="mt-1 inline-flex items-center gap-1.5 rounded-lg border border-border bg-card px-3 py-1.5 text-xs font-medium transition-colors hover:bg-accent"
      >
        <RefreshCw className="h-3.5 w-3.5" />
        {retryLabel}
      </button>
    </div>
  );
}

// ─────────────── Скелетон загрузки ───────────────

/** Строки-заглушки на время загрузки списков. */
export function LoadingRows({ rows = 3, className, rowClassName }: { rows?: number; className?: string; rowClassName?: string }) {
  return (
    <div className={cn("space-y-3", className)} aria-hidden>
      {Array.from({ length: rows }).map((_, i) => (
        <div key={i} className={cn("h-20 animate-pulse rounded-xl bg-muted/50", rowClassName)} />
      ))}
    </div>
  );
}

// ─────────────── Поле формы (лейбл + подсказка + контрол) ───────────────

interface FormFieldProps {
  id?: string;
  label: React.ReactNode;
  /** Человеческая подсказка «что это и зачем» — рядом с лейблом */
  hint?: React.ReactNode;
  hintId?: string;
  /** Текстовое пояснение под контролом */
  description?: React.ReactNode;
  htmlFor?: string;
  children: React.ReactNode;
  className?: string;
}

/** Единое поле формы: лейбл, вопросик с подсказкой, контрол. */
export function FormField({ id, label, hint, hintId, description, htmlFor, children, className }: FormFieldProps) {
  return (
    <div id={id} className={cn("space-y-1.5", className)}>
      <label className="flex items-center gap-1.5 text-xs font-medium text-foreground/90" htmlFor={htmlFor}>
        {label}
        {hint && <InfoHint id={hintId} content={hint} />}
      </label>
      {children}
      {description && <div className="text-[11px] leading-snug text-muted-foreground">{description}</div>}
    </div>
  );
}

// ─────────────── Мета-словари ───────────────

export const HEALTH_META: Record<Health, { label: string; badge: string; dot: string }> = lazy({
  healthy: { label: (() => t("Здоров")), badge: TONE_BADGE.success, dot: TONE_DOT.success },
  warning: { label: (() => t("Внимание")), badge: TONE_BADGE.warning, dot: TONE_DOT.warning },
  critical: { label: (() => t("Критично")), badge: TONE_BADGE.danger, dot: TONE_DOT.danger },
  unknown: { label: (() => t("SMART недоступен")), badge: "border-border bg-muted text-muted-foreground", dot: "bg-slate-400" },
});

/** Состояние здоровья: по просьбе пользователя — только цветной крупный текст, без панели-чипа.
    cause — имя показателя вместо слова «Внимание/Критично» (какой SMART-атрибут или метрика испортила здоровье). */
export function HealthBadge({ health, cause, className }: { health: Health; cause?: string | null; className?: string }) {
  const m = HEALTH_META[health];
  const tone = health === "healthy" ? "text-success" : health === "warning" ? "text-warning" : health === "critical" ? "text-destructive" : "text-muted-foreground";
  const label = (health === "warning" || health === "critical") && cause ? cause : m.label;
  return (
    <span className={cn("text-sm font-semibold", tone, className)} data-testid={`health-badge-${health}`}>
      {label}
    </span>
  );
}

// ─────────────── Температура носителя ───────────────

export function tempLevel(tempC: number): { badge: string; dot: string; note: string } {
  const tone = tempLevelTone(tempC);
  const note = tone === "danger"
    ? t("перегрев — проверьте охлаждение")
    : tone === "warning"
      ? t("выше нормы — улучшите вентиляцию")
      : t("в пределах нормы");
  return { badge: TONE_BADGE[tone], dot: TONE_DOT[tone], note };
}

/** Температура SMART (194): по просьбе пользователя — только цветной крупный текст, без панели-чипа.
    Для сетевых томов температура недоступна — не показывается. */
export function TemperatureBadge({ tempC, className }: { tempC: number; className?: string }) {
  const level = tempLevel(tempC);
  return (
    <span
      className={cn("text-sm font-semibold leading-none tabular-nums", toneText[tempLevelTone(tempC)], className)}
      data-testid="temperature-badge"
      aria-label={t("Температура {v1} градусов Цельсия", { v1: (tempC) })}
     
    >
      {tempC} °C
    </span>
  );
}

/** Обводка карточки при проблемном состоянии диска (тревога/предупреждение). */
export function healthOutline(health: Health): string {
  switch (health) {
    case "critical":
      return alertOutline("critical");
    case "warning":
      return alertOutline("warning");
    default:
      return "";
  }
}

export type AlertLevel = "warning" | "critical" | null;

/**
 * Итоговый уровень тревоги по диску: SMART-состояние + заполненность + температура.
 * Пороги — только из levels.ts (docs/DESIGN.md §3).
 */
export function diskAlertLevel(disk: { health: Health; usagePercent: number; temperatureC: number | null }): AlertLevel {
  const usage = disk.usagePercent;
  const temp = disk.temperatureC;
  if (disk.health === "critical" || usageLevel(usage) === "danger" || (temp !== null && temp >= TEMP_CRIT)) return "critical";
  if (disk.health === "warning" || usageLevel(usage) === "warning" || (temp !== null && temp >= TEMP_WARN)) return "warning";
  return null;
}

/** Классы обводки по уровню тревоги. */
export function alertOutline(level: AlertLevel): string {
  switch (level) {
    case "critical":
      return "border-destructive/60 ring-2 ring-destructive/30";
    case "warning":
      return "border-warning/60 ring-2 ring-warning/25";
    default:
      return "";
  }
}

export function KindBadge({ kind, protocol, className }: { kind: DiskKind; protocol?: string | null; className?: string }) {
  const isNet = kind === "network";
  const isPortable = kind === "portable";
  return (
    <Badge
      variant={isNet ? "teal" : isPortable ? "accent" : "neutral"}
      className={className}
      testId={`kind-badge-${kind}`}
      icon={isNet ? <Network className="h-3 w-3" /> : isPortable ? <Smartphone className="h-3 w-3" /> : <HardDrive className="h-3 w-3" />}
    >
      {isNet ? t("Сеть · {v1}", { v1: (protocol ?? "SMB") }) : isPortable ? t("Устройство · MTP") : t("Локальный")}
    </Badge>
  );
}

export const SEV_META: Record<string, { label: string; badge: string; dot: string }> = lazy({
  info: { label: (() => t("Инфо")), badge: "border-border bg-muted text-muted-foreground", dot: "bg-slate-400" },
  success: { label: (() => t("Успех")), badge: TONE_BADGE.success, dot: TONE_DOT.success },
  warning: { label: (() => t("Внимание")), badge: TONE_BADGE.warning, dot: TONE_DOT.warning },
  error: { label: (() => t("Ошибка")), badge: TONE_BADGE.danger, dot: TONE_DOT.danger },
});

export function SevBadge({ severity }: { severity: string }) {
  const m = SEV_META[severity] ?? SEV_META.info;
  return (
    // цвет по уровню: успех зелёный, внимание янтарь, ошибка красный, инфо нейтральный
    <Badge dot testId={`sev-${severity}`} className={m.badge}>
      {m.label}
    </Badge>
  );
}

export const CAT_META: Record<string, { label: string; icon: React.ReactNode }> = lazy({
  cleanup: { label: (() => t("Очистка")), icon: <Sparkles className="h-3 w-3" /> },
  archive: { label: (() => t("Архив")), icon: <Archive className="h-3 w-3" /> },
  index: { label: (() => t("Индексация")), icon: <Cog className="h-3 w-3" /> },
  smart: { label: "SMART", icon: <Activity className="h-3 w-3" /> },
  system: { label: (() => t("Система")), icon: <Cog className="h-3 w-3" /> },
  trash: { label: (() => t("Корзина")), icon: <Trash2 className="h-3 w-3" /> },
  duplicates: { label: (() => t("Дубликаты")), icon: <Copy className="h-3 w-3" /> },
});

export function CatBadge({ category }: { category: string }) {
  const m = CAT_META[category] ?? { label: category, icon: <Cog className="h-3 w-3" /> };
  return (
    <Badge testId={`cat-${category}`} icon={m.icon}>
      {m.label}
    </Badge>
  );
}

export const TRIGGER_META: Record<string, { label: string; icon: React.ReactNode }> = lazy({
  schedule: { label: (() => t("Расписание")), icon: <Clock className="h-3 w-3" /> },
  usage: { label: (() => t("Занятость диска")), icon: <Gauge className="h-3 w-3" /> },
  freespace: { label: (() => t("Мало места")), icon: <HardDriveDownload className="h-3 w-3" /> },
  manual: { label: (() => t("Вручную")), icon: <MousePointerClick className="h-3 w-3" /> },
});

/** Строка «название + описание» с переключателем справа — единый паттерн настроек и правил. */
export function SettingSwitch(props: { id: string; label: string; hint?: string; checked: boolean; busy?: boolean; onChange: (v: boolean) => void; mutedLabel?: boolean }) {
  return <SwitchRow {...props} />;
}

/** Вертикальный разделитель сегментов статус-бара. */
export function BarSep() {
  return <span aria-hidden className="h-3 w-px shrink-0 bg-border" />;
}

// ─────────────── Общие блоки, раньше жившие в секциях ───────────────

/** Отметка нескольких дисков: чипы + быстрые выборы (переехал из секции «Очистка»). */
export function DiskPicker({ id, label, disks, value, onChange }: { id: string; label: string; disks: DiskDTO[]; value: string[]; onChange: (v: string[]) => void }) {
  const locals = disks.filter((d) => d.kind !== "network");
  const sys = disks.find((d) => d.isSystem);
  const toggle = (did: string) => onChange(value.includes(did) ? value.filter((x) => x !== did) : [...value, did]);
  const link = "text-[11px] text-muted-foreground underline-offset-2 hover:text-foreground hover:underline";
  return (
    <div className="min-w-0 flex-1 space-y-1.5" id={id} role="group" aria-label={label}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-xs font-medium">{label}</span>
        <span className="flex gap-3">
          <button type="button" id={`${id}-all`} className={link} onClick={() => onChange(locals.map((d) => d.id))}>
            {t("Все локальные")}
          </button>
          <button type="button" id={`${id}-all-disks`} className={link} onClick={() => onChange(disks.map((d) => d.id))}>
            {t("Все диски")}
          </button>
          {sys && (
            <button type="button" id={`${id}-sys`} className={link} onClick={() => onChange([sys.id])}>
              {t("Только системный")}
            </button>
          )}
        </span>
      </div>
      <div className="flex flex-wrap gap-1.5">
        {disks.map((d) => {
          const on = value.includes(d.id);
          return (
            <button
              key={d.id}
              type="button"
              id={`${id}-${d.code}`}
              aria-pressed={on}
              // выделение сразу на нажатие (не дожидаясь отпускания); Ctrl+нажатие —
              // ставит и снимает; ПКМ ничего не делает, текст не выделяется
              onMouseDown={(e) => {
                if (!e.ctrlKey && !e.metaKey) return;
                e.preventDefault();
                toggle(d.id);
              }}
              onContextMenu={(e) => e.preventDefault()}
              className={cn(
                "inline-flex select-none items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs transition-colors",
                on ? "border-success/50 bg-success/10 text-success" : "border-border bg-muted/30 text-muted-foreground hover:bg-accent hover:text-foreground"
              )}
            >
              <span className="max-w-[10rem] truncate">{d.name || d.code}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

/** Совместимая обёртка над ConfirmDialog: прежний API секций (монтируется условно). */
export function ConfirmOverlay({ id, title, body, confirmLabel, onCancel, onConfirm }: { id: string; title: string; body: string; confirmLabel: string; onCancel: () => void; onConfirm: () => void }) {
  return <ConfirmDialog open id={id} title={title} body={body} confirmLabel={confirmLabel} onCancel={onCancel} onConfirm={onConfirm} />;
}
