// ─────────────────── Единые пороги статусов ───────────────────
// docs/DESIGN.md §3: занятость 70/85 (тревога 95), ресурс 70/40, температура 45/56.
// Ни один компонент не должен дублировать эти числа.

export type Tone = "success" | "warning" | "danger";

export const USAGE_OK = 70;
export const USAGE_WARN = 85;
export const USAGE_CRIT = 95;
export const LIFE_OK = 70;
export const LIFE_WARN = 40;
export const TEMP_WARN = 45;
export const TEMP_CRIT = 56;

// Настраиваемые пороги занятости (настройки мониторинга). Живые значения по умолчанию
// совпадают с исторической шкалой 70/85; крит всегда строго больше «внимания».
let usageWarnLive = USAGE_OK;
let usageCritLive = USAGE_WARN;

/** Применить пороги занятости из настроек (жёлтый — warn, красный — crit). */
export function setUsageThresholds(warn: number, crit: number) {
  usageWarnLive = Math.min(95, Math.max(5, Math.round(warn)));
  usageCritLive = Math.min(100, Math.max(Math.round(crit), usageWarnLive + 1));
}

/** Уровень по занятости диска: ниже «внимания» — норма, от «внимания» — жёлтый, от «тревоги» — красный. */
export function usageLevel(percent: number): Tone {
  return percent < usageWarnLive ? "success" : percent < usageCritLive ? "warning" : "danger";
}

/** Уровень по остатку ресурса: >70 — норма, 40–70 — внимание, <40 — тревога. */
export function lifeLevel(remainingPct: number): Tone {
  return remainingPct > LIFE_OK ? "success" : remainingPct >= LIFE_WARN ? "warning" : "danger";
}

/** Уровень по температуре: <45 — норма, 45–55 — внимание, ≥56 — перегрев. */
export function tempLevelTone(tempC: number): Tone {
  return tempC >= TEMP_CRIT ? "danger" : tempC >= TEMP_WARN ? "warning" : "success";
}

/** Классы цвета текста по уровню (токены, работают в обеих темах). */
export const toneText: Record<Tone, string> = {
  success: "text-success",
  warning: "text-warning",
  danger: "text-destructive",
};

/** Классы заливки (бары, точки) по уровню. */
export const toneFill: Record<Tone, string> = {
  success: "bg-success",
  warning: "bg-warning",
  danger: "bg-destructive",
};
