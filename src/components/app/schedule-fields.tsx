"use client";

import { t } from "@/lib/i18n";

import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { Segmented } from "./custom-select";
import { CustomSelect } from "./custom-select";
import { FormField } from "./ui-kit";

// ─────────────── Расписание: интервал ИЛИ дни недели + время ───────────────
// Общий блок для правил очистки и правил архивации: взаимоисключающие режимы,
// одинаковые чипы дней и свой 24-часовой пикер времени. id элементов
// производятся от idPrefix, чтобы каждая форма сохраняла свои исходные id.

/** Режим запуска: «каждые N часов», «дни недели + точное время» или «при подключении». */
export type ScheduleMode = "interval" | "time" | "onconnect";

/** Значение блока расписания (все поля строковые/числовые — форма сама приводит типы). */
export interface ScheduleValue {
  /** интервал в часах, строка для Input type=number */
  intervalHours: string;
  /** дни недели 0=Пн..6=Вс; пусто — каждый день */
  scheduleDays: number[];
  /** «ЧЧ:ММ» или "" — по интервалу */
  scheduleTime: string;
  /** взаимоисключающий режим */
  mode: ScheduleMode;
}

const HOUR_OPTIONS = Array.from({ length: 24 }, (_, h) => ({ value: String(h).padStart(2, "0"), label: String(h).padStart(2, "0") }));
const MINUTE_OPTIONS = Array.from({ length: 60 }, (_, m) => ({ value: String(m).padStart(2, "0"), label: String(m).padStart(2, "0") }));

/** Короткие подписи дней недели (индекс = 0=Пн..6=Вс, как в scheduleDays). */
export const WD_KEYS = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];

/** «Пн, Ср» по списку дней; пусто/undefined — «» (каждый день). */
export function daysLabel(days?: number[] | null): string {
  if (!days?.length) return "";
  return days.slice().sort((a, b) => a - b).map((d) => t(WD_KEYS[d] ?? "")).join(", ");
}

export function SchedulePicker({
  idPrefix,
  value,
  onChange,
  intervalLabel,
  intervalHint,
  allowOnConnect = false,
}: {
  idPrefix: string;
  value: ScheduleValue;
  onChange: (v: ScheduleValue) => void;
  intervalLabel: string;
  intervalHint: string;
  /** третья вкладка «При подключении» — только у правил архивации */
  allowOnConnect?: boolean;
}) {
  const p = idPrefix;
  return (
    <>
      {/* одно из двух: интервал ИЛИ дни недели + точное время */}
      <FormField id={`${p}-schedule-kind`} label={t("Способ запуска")} hint={allowOnConnect ? t("Интервал, точное время или запуск при подключении устройства") : t("Либо повтор через интервал, либо дни недели и точное время — одно из двух")} hintId={`${p}-schedule-kind-hint`}>
        <Segmented<ScheduleMode>
          id={`${p}-schedule-mode`}
          ariaLabel={t("Способ запуска")}
          value={value.mode}
          onChange={(v) => onChange({ ...value, mode: v, scheduleTime: v === "time" && value.scheduleTime === "" ? "09:00" : value.scheduleTime })}
          options={[
            { value: "interval", label: t("По интервалу") },
            { value: "time", label: t("По расписанию") },
            ...(allowOnConnect ? [{ value: "onconnect" as const, label: t("При подключении") }] : []),
          ]}
        />
      </FormField>

      {value.mode === "onconnect" ? null : value.mode === "interval" ? (
        <FormField id={`${p}-interval`} label={intervalLabel} hint={intervalHint} hintId={`${p}-interval-hint`} htmlFor={`${p}-interval-input`}>
          <Input id={`${p}-interval-input`} type="number" min={1} value={value.intervalHours} onChange={(e) => onChange({ ...value, intervalHours: e.target.value })} />
        </FormField>
      ) : (
        <>
          {/* дни недели: пусто — каждый день */}
          <FormField id={`${p}-days`} label={t("Дни недели")} hint={t("Ничего не отмечено — запускать каждый день")} hintId={`${p}-days-hint`}>
            <div className="flex flex-wrap items-center gap-1.5" id={`${p}-days-chips`}>
              {WD_KEYS.map((w, i) => {
                const on = value.scheduleDays.includes(i);
                return (
                  <button
                    key={w}
                    type="button"
                    id={`${p}-day-${i}`}
                    aria-pressed={on}
                    onClick={() => onChange({ ...value, scheduleDays: on ? value.scheduleDays.filter((x) => x !== i) : [...value.scheduleDays, i].sort((a, b) => a - b) })}
                    className={cn(
                      "rounded-full border px-2.5 py-1 text-xs font-medium transition-colors",
                      on ? "border-success/50 bg-success/10 text-success" : "border-border bg-muted/30 text-muted-foreground hover:bg-accent hover:text-foreground"
                    )}
                  >
                    {t(w)}
                  </button>
                );
              })}
              <span className="ml-2 flex gap-3 text-[11px]">
                <button type="button" id={`${p}-days-week`} className="text-muted-foreground underline-offset-2 hover:text-foreground hover:underline" onClick={() => onChange({ ...value, scheduleDays: [0, 1, 2, 3, 4] })}>
                  {t("Будни")}
                </button>
                <button type="button" id={`${p}-days-end`} className="text-muted-foreground underline-offset-2 hover:text-foreground hover:underline" onClick={() => onChange({ ...value, scheduleDays: [5, 6] })}>
                  {t("Выходные")}
                </button>
                <button type="button" id={`${p}-days-all`} className="text-muted-foreground underline-offset-2 hover:text-foreground hover:underline" onClick={() => onChange({ ...value, scheduleDays: [0, 1, 2, 3, 4, 5, 6] })}>
                  {t("Каждый день")}
                </button>
              </span>
            </div>
          </FormField>

          {/* время: свои компактные селекты 24ч вместо системного AM/PM-пикера */}
          <FormField id={`${p}-time`} label={t("Время запуска")} hint={t("Часы и минуты в 24-часовом формате")} hintId={`${p}-time-hint`}>
            <div className="flex items-center gap-2" id={`${p}-time-picker`}>
              <CustomSelect id={`${p}-time-hour`} compact className="w-[4.5rem]" ariaLabel={t("Часы")} value={value.scheduleTime.slice(0, 2)} onChange={(h) => onChange({ ...value, scheduleTime: `${h}:${value.scheduleTime.slice(3, 5) || "00"}` })} options={HOUR_OPTIONS} />
              <span className="font-mono text-sm font-semibold text-muted-foreground">:</span>
              <CustomSelect id={`${p}-time-minute`} compact className="w-[4.5rem]" ariaLabel={t("Минуты")} value={value.scheduleTime.slice(3, 5)} onChange={(m) => onChange({ ...value, scheduleTime: `${value.scheduleTime.slice(0, 2)}:${m}` })} options={MINUTE_OPTIONS} />
            </div>
          </FormField>
        </>
      )}
    </>
  );
}
