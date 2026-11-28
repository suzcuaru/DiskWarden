"use client";

import { useEffect, useState } from "react";

import { cn } from "@/lib/utils";

interface RingProgressProps {
  /** 0..1 — доля кольца; анимируется от 0 при появлении */
  fraction?: number;
  /** режим неопределённого прогресса: вращающаяся дуга */
  running?: boolean;
  /** размер контейнера в px (viewBox всегда 140) */
  size?: number;
  stroke?: number;
  /** содержимое в центре (не показывается в режиме running) */
  center?: React.ReactNode;
  /** класс цвета дуги (по умолчанию text-success); задаётся через text-* */
  arcClassName?: string;
  className?: string;
  testId?: string;
  ariaLabel?: string;
}

/**
 * Единое кольцо прогресса (docs/DESIGN.md §6): долевое кольцо или вращающаяся дуга.
 * RingGauge/RingGaugeCenter и бывший CleanRing — его режимы.
 */
export function RingProgress({ fraction = 1, running, size = 140, stroke = 10, center, arcClassName, className, testId, ariaLabel }: RingProgressProps) {
  const R = 56;
  const C = 2 * Math.PI * R;
  const [anim, setAnim] = useState(0);
  useEffect(() => {
    if (running) return;
    const t = setTimeout(() => setAnim(Math.max(0, Math.min(1, fraction))), 80);
    return () => clearTimeout(t);
  }, [fraction, running]);
  return (
    <div className={cn("relative shrink-0", className)} style={{ width: size, height: size }} data-testid={testId ?? "ring-progress"}>
      <svg
        viewBox="0 0 140 140"
        className={cn("h-full w-full", running && "animate-[spin_1.6s_linear_infinite]")}
        role={running ? "progressbar" : "img"}
        aria-label={ariaLabel}
      >
        <circle cx="70" cy="70" r={R} fill="none" strokeWidth={stroke} className="stroke-muted" />
        {running ? (
          <circle
            cx="70"
            cy="70"
            r={R}
            fill="none"
            strokeWidth={stroke}
            strokeLinecap="round"
            strokeDasharray={`${(C * 0.28).toFixed(1)} ${(C * 0.72).toFixed(1)}`}
            className={cn("stroke-current text-success", arcClassName)}
            transform="rotate(-90 70 70)"
          />
        ) : (
          <circle
            cx="70"
            cy="70"
            r={R}
            fill="none"
            strokeWidth={stroke}
            strokeLinecap="round"
            strokeDasharray={C}
            strokeDashoffset={C * (1 - anim)}
            className={cn("stroke-current text-success transition-[stroke-dashoffset] duration-700 ease-out", arcClassName)}
            transform="rotate(-90 70 70)"
          />
        )}
      </svg>
      {!running && center && (
        <div className="absolute inset-0 flex flex-col items-center justify-center text-center">{center}</div>
      )}
    </div>
  );
}
