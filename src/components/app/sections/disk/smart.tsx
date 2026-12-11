"use client";

// SMART-таблица диска и общая плашка «SMART недоступен» (сеть / нет прав драйвера).

import { t, plural, lazy } from "@/lib/i18n";

import { AlertTriangle } from "lucide-react";
import { cn } from "@/lib/utils";
import { InfoHint } from "../../custom-tooltip";
import { DataTable, Panel, Th, toneText } from "../../ui-kit";
import type { DiskDetailsDTO } from "@/lib/types";
// ─────────────── SMART-таблица: все атрибуты сразу, прокрутка внутри блока ───────────────

const SMART_STATUS: Record<string, { label: string; variant: "success" | "warning" | "danger" }> = lazy({
  ok: { label: () => t("Норма"), variant: "success" },
  caution: { label: () => t("Внимание"), variant: "warning" },
  critical: { label: () => t("Критично"), variant: "danger" },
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
        head={
          <tr>
            <Th> ID </Th>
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
                  <td className="px-3 py-2 font-mono text-xs text-muted-foreground">{String(s.attrId).padStart(2, "0")}</td>
                  <td className="px-3 py-2">{s.name}</td>
                  <td className="px-2 py-2 text-right font-mono text-xs tabular-nums">{s.value}</td>
                  <td className={cn("px-2 py-2 text-right font-mono text-xs tabular-nums", !tone && "text-muted-foreground")}>{s.worst}</td>
                  <td className={cn("hidden px-2 py-2 text-right font-mono text-xs tabular-nums sm:table-cell", !tone && "text-muted-foreground")}>{s.threshold}</td>
                  <td className={cn("hidden px-3 py-2 text-right font-mono text-xs tabular-nums md:table-cell", !tone && "text-muted-foreground")}>{s.raw}</td>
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
