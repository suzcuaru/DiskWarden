import { cn } from "@/lib/utils";

const TONES: Record<string, string> = {
  success: "bg-success",
  warning: "bg-warning",
  danger: "bg-destructive",
  info: "bg-info",
  primary: "bg-primary",
  teal: "bg-teal-500",
};

export type ProgressBarTone = keyof typeof TONES;

interface ProgressBarProps {
  /** 0..100 */
  value: number;
  tone?: ProgressBarTone;
  /** высота полоски */
  size?: "h-1" | "h-1.5";
  /** переопределить класс заливки (например bg-teal-500/70) */
  fillClassName?: string;
  className?: string;
  ariaLabel?: string;
  testId?: string;
}

/**
 * Единственный прогресс-бар приложения (docs/DESIGN.md §6): дорожка bg-muted,
 * заливка по тону, переход 500ms. Заменяет пять самописных реализаций.
 */
export function ProgressBar({ value, tone = "primary", size = "h-1.5", fillClassName, className, ariaLabel, testId }: ProgressBarProps) {
  const clamped = Math.max(0, Math.min(100, value));
  return (
    <div
      role="progressbar"
      aria-valuenow={Math.round(clamped)}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-label={ariaLabel}
      data-testid={testId}
      className={cn("overflow-hidden rounded-full bg-muted", size, className)}
    >
      <div
        className={cn("h-full rounded-full transition-[width] duration-500", fillClassName ?? TONES[tone])}
        style={{ width: `${clamped}%` }}
      />
    </div>
  );
}
