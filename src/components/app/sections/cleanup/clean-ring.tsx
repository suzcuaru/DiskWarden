"use client";

// Круговой индикатор очистки: при работе — вращение, после — итог.

import { t } from "@/lib/i18n";

import { RingProgress } from "../../ui-kit";
export function CleanRing({ fraction, label, sub, running, percent }: { fraction?: number; label?: string; sub?: string; running?: boolean; /** процент проверки/очистки — дуга показывает путь, в центре — число */ percent?: number | null; progressLabel?: string; /** проверено файлов на текущем шаге — живой счётчик под процентом */ progressFiles?: number }) {
  // есть процент — кольцо долевое (дуга = путь, в центре процент); нет — вращающаяся дуга
  const hasProgress = running && percent != null;
  const pct = Math.max(0, Math.min(100, Math.round(percent ?? 0)));

  if (hasProgress) {
    // внутри кольца — только процент; никаких подписей под кольцом
    return (
      <div className="flex w-full max-w-[22rem] flex-col items-center gap-2 px-3" data-testid="clean-ring">
        <RingProgress
          fraction={Math.max(0.02, Math.min(1, pct / 100))}
          center={<div className="text-lg font-bold tabular-nums">{pct} %</div>}
          testId="clean-ring-svg"
          ariaLabel={t("Прогресс")}
        />
      </div>
    );
  }

  if (running) {
    return (
      <div className="flex w-full max-w-[22rem] flex-col items-center gap-2 px-3" data-testid="clean-ring">
        <RingProgress running ariaLabel={t("Прогресс")} testId="clean-ring-svg" />
      </div>
    );
  }

  return (
    <RingProgress
      fraction={fraction}
      testId="clean-ring"
      center={
        <>
          <div className="max-w-full truncate px-1 text-xl font-bold tabular-nums">{label}</div>
          {sub && <div className="mt-0.5 text-[11px] text-muted-foreground">{sub}</div>}
        </>
      }
    />
  );
}
