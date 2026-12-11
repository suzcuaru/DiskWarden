"use client";

// Круговой индикатор очистки: при работе — вращение, после — итог.

import { t, numberLocale, plural } from "@/lib/i18n";

import { RingProgress } from "../../ui-kit";
export function CleanRing({ fraction, label, sub, running, percent, progressLabel, progressFiles }: { fraction?: number; label?: string; sub?: string; running?: boolean; /** процент проверки/очистки — дуга показывает путь, в центре — число */ percent?: number | null; progressLabel?: string; /** проверено файлов на текущем шаге — живой счётчик под процентом */ progressFiles?: number }) {
  // есть процент — кольцо долевое (дуга = путь, в центре процент); нет — вращающаяся дуга
  const hasProgress = running && percent != null;
  const pct = Math.max(0, Math.min(100, Math.round(percent ?? 0)));
  const nFiles = typeof progressFiles === "number" && progressFiles > 0 ? Math.round(progressFiles) : 0;

  if (hasProgress) {
    // внутри кольца — только процент; шаг и счётчик под кольцом:
    // длинные названия категорий иначе вылезают за круг, особенно на узких экранах
    return (
      <div className="flex w-full max-w-[22rem] flex-col items-center gap-2 px-3" data-testid="clean-ring">
        <RingProgress
          fraction={Math.max(0.02, Math.min(1, pct / 100))}
          center={<div className="text-lg font-bold tabular-nums">{pct} %</div>}
          testId="clean-ring-svg"
          ariaLabel={t("Прогресс")}
        />
        <div className="w-full min-w-0 space-y-0.5 text-center">
          {progressLabel ? (
            <div className="truncate text-[11px] font-medium text-muted-foreground" title={progressLabel}>{progressLabel}</div>
          ) : (
            <div className="text-[11px] text-muted-foreground/50">…</div>
          )}
          {nFiles > 0 && (
            <div className="text-[10px] text-muted-foreground/70 tabular-nums">
              {nFiles.toLocaleString(numberLocale)} {plural(nFiles, "файл", "файла", "файлов")}
            </div>
          )}
        </div>
      </div>
    );
  }

  if (running) {
    // режим без данных: вращающаяся дуга; подпись — под кольцом, чтобы не рвать круг
    return (
      <div className="flex w-full max-w-[22rem] flex-col items-center gap-2 px-3" data-testid="clean-ring">
        <RingProgress running ariaLabel={t("Прогресс")} testId="clean-ring-svg" />
        {progressLabel && <div className="w-full min-w-0 truncate text-center text-[11px] font-medium text-muted-foreground">{progressLabel}</div>}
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
