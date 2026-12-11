"use client";

// SMART-таблица диска и общая плашка «SMART недоступен» (сеть / нет прав драйвера).

import { t, plural, lazy } from "@/lib/i18n";

import { AlertTriangle } from "lucide-react";
import { cn } from "@/lib/utils";
import { CustomTooltip, InfoHint } from "../../custom-tooltip";
import { DataTable, Panel, Th, toneText } from "../../ui-kit";
import type { DiskDetailsDTO } from "@/lib/types";
// ─────────────── SMART-таблица: все атрибуты сразу, прокрутка внутри блока ───────────────

const SMART_STATUS: Record<string, { label: string; variant: "success" | "warning" | "danger" }> = lazy({
  ok: { label: () => t("Норма"), variant: "success" },
  caution: { label: () => t("Внимание"), variant: "warning" },
  critical: { label: () => t("Критично"), variant: "danger" },
});

/** Что означает атрибут — показываем при наведении на его название. */
const SMART_ATTR_INFO: Record<number, string> = lazy({
  0: () => t("Служебный атрибут SMART: смысл зависит от производителя диска."),
  5: () => t("Переназначенные секторы: диск заменил повреждённые участки из резерва. Рост означает износ поверхности."),
  9: () => t("Наработка: суммарное время работы диска в часах."),
  12: () => t("Циклы включения: сколько раз диск включался."),
  170: () => t("Доступный резерв SSD в процентах: чем меньше, тем меньше места для замены изношенных ячеек."),
  174: () => t("Аварийные отключения: питание пропало без корректного завершения работы — риск потери данных."),
  176: () => t("Ошибки носителя NVMe: число неисправленных или неисправимых ошибок чтения/записи."),
  177: () => t("Сбои NVMe: количество отключений из-за ошибок контроллера."),
  187: () => t("Нестабильные секторы: операции завершались с задержкой или таймаутом — возможны повреждения."),
  194: () => t("Температура носителя по SMART. Высокие значения ускоряют износ."),
  197: () => t("Переназначенные секторы (C5): повреждённые секторы ожидают замены. Рост — сигнал деградации."),
  198: () => t("Неисправимые секторы (C6): прочитать данные не удалось — часть информации уже потеряна."),
  199: () => t("Ошибки коррекции: число ошибок, исправленных аппаратной коррекцией. Рост говорит о проблемах носителя."),
  231: () => t("Остаток ресурса SSD в процентах: износ ячеек памяти."),
  241: () => t("Всего записано данных за жизнь диска (TBW) — паспортный ресурс SSD."),
});

const SMART_STATUS_INFO: Record<string, string> = lazy({
  caution: () => t("Внимание: значение близко к порогу или есть дефекты. Проверьте диск и сделайте резервную копию."),
  critical: () => t("Критично: порог превышен или есть неисправимые дефекты. Высокая вероятность отказа — срочно замените диск и восстановите данные из копии."),
});

export function SmartTableBlock({ smart }: { smart: DiskDetailsDTO["smart"] }) {
  const caution = smart.filter((s) => s.status !== "ok").length;

  return (
    <Panel
      id="smart-table-block"
      testId="smart-table"
      title={t("SMART-атрибуты")}
      hintId="hint-smart"
      hint={t("SMART-атрибуты носителя: нормированное значение (ниже порога — опасно), худшее за всю жизнь диска и сырое значение с единицей измерения.")}
      subtitle={<span className="font-mono font-normal">{smart.length} {t("атрибутов")}</span>}
      actions={caution > 0 && (
        <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-warning" id="smart-caution-hint">
          <AlertTriangle className="h-3.5 w-3.5" />
          {caution} {plural(caution, "требует внимания", "требуют внимания", "требуют внимания")}
        </span>
      )}
      bodyClassName="space-y-2"
    >
      <DataTable
        // без минимальной ширины: таблица подстраивается под панель, а не уезжает за её край
        minWidth="min-w-0"
        className="[&_td:first-child]:pl-2.5 [&_td:last-child]:pr-2.5 [&_th:first-child]:pl-2.5 [&_th:last-child]:pr-2.5"
        head={
          <tr>
            <Th className="w-8"> ID </Th>
            <Th>{t("Атрибут")}</Th>
            <Th className="text-right">{t("Значение")}</Th>
            <Th className="text-right">{t("Худшее")}</Th>
            <Th className="hidden text-right sm:table-cell">{t("Порог")}</Th>
            <Th className="hidden text-right md:table-cell">{t("Сырое значение")}</Th>
          </tr>
        }
        rows={
          <>
            {smart.map((s) => {
              const st = SMART_STATUS[s.status] ?? SMART_STATUS.ok;
              // столбца «Состояние» больше нет: проблемные атрибуты подкрашиваются
              // текстом всей строки (жёлтый/красный), нормальные — без окраски
              const tone = st.variant === "success" ? "" : toneText[st.variant];
              return (
                <tr
                  key={s.attrId}
                  className={cn(
                    "border-t border-border transition-colors hover:bg-accent/40",
                    tone,
                  )}
                  id={`smart-row-${s.attrId}`}
                  data-status={s.status}
                >
                  <td className="whitespace-nowrap px-2 py-1.5 font-mono text-xs text-muted-foreground">{String(s.attrId).padStart(2, "0")}</td>
                  <td className="px-2 py-1.5">
                    <CustomTooltip
                      id={`smart-tt-${s.attrId}`}
                      content={
                        <span className="block max-w-xs space-y-1">
                          <b className="font-semibold">{s.name}</b>
                          <span className="block">{SMART_ATTR_INFO[s.attrId] ?? SMART_ATTR_INFO[0]}</span>
                          {SMART_STATUS_INFO[s.status] && <span className={cn("block font-medium", st.variant === "danger" ? "text-destructive" : "text-warning")}>{SMART_STATUS_INFO[s.status]}</span>}
                        </span>
                      }
                    >
                      <span className="cursor-help whitespace-normal break-words">{s.name}</span>
                    </CustomTooltip>
                  </td>
                  <td className="whitespace-nowrap px-2 py-1.5 text-right font-mono text-xs tabular-nums">{s.value}</td>
                  <td className={cn("whitespace-nowrap px-2 py-1.5 text-right font-mono text-xs tabular-nums", !tone && "text-muted-foreground")}>{s.worst}</td>
                  <td className={cn("hidden whitespace-nowrap px-2 py-1.5 text-right font-mono text-xs tabular-nums sm:table-cell", !tone && "text-muted-foreground")}>{s.threshold}</td>
                  <td className={cn("hidden whitespace-nowrap px-2 py-1.5 text-right font-mono text-xs tabular-nums sm:table-cell", !tone && "text-muted-foreground")}>{s.raw}</td>
                </tr>
              );
            })}
          </>
        }
      />
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-muted-foreground" id="smart-legend">
        <span>{t("Норма")}</span>
        <span className="text-warning">{t("Требует внимания")}</span>
        <span className="text-destructive">{t("Критично")}</span>
        <span>{t("Порог 0 — атрибут не считается диагностическим")}</span>
      </div>
    </Panel>
  );
}
// ─────────────── Общая плашка «SMART недоступен» (сеть / нет прав драйвера) ───────────────

export function SmartUnavailableBox({ id, tone, icon, title, hintId, hint, body }: { id: string; tone: "teal" | "success"; icon: React.ReactNode; title: string; hintId: string; hint: string; body: React.ReactNode }) {
  return (
    <div className={cn("rounded-xl border border-dashed border-border bg-muted/30 p-4", tone === "teal" && "border-teal-500/25")} id={id}>
      <div className="flex items-start gap-3">
        <div className={cn("flex h-9 w-9 shrink-0 items-center justify-center rounded-lg", tone === "teal" ? "bg-teal-500/10" : "bg-success/10")}>
          {icon}
        </div>
        <div className="min-w-0 space-y-1">
          <div className="flex items-center gap-2 text-sm font-medium">
            {title}{" "}{" "}<InfoHint id={hintId} content={hint} />
          </div>
          <p className="text-xs leading-relaxed text-muted-foreground">{body}</p>
        </div>
      </div>
    </div>
  );
}
