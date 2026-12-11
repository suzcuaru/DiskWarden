"use client";

// Правила очистки, привязанные к конкретному диску (блок на вкладке диска).

import { t } from "@/lib/i18n";

import { useCallback, useEffect, useState } from "react";
import { Clock, Play } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { fmtIn } from "@/lib/format";
import { fetchJson } from "@/lib/client-api";
import { ruleRunToast } from "@/lib/toasts";
import { EmptyState, Panel, Spinner, TRIGGER_META } from "../../ui-kit";
import type { CleanupRuleDTO } from "@/lib/types";
// ─────────────── Правила диска ───────────────

export function DiskRulesBlock({ diskId, refresh }: { diskId: string; refresh: () => Promise<void> }) {
  const [rules, setRules] = useState<CleanupRuleDTO[] | null>(null);
  const [runningId, setRunningId] = useState<string | null>(null);

  const load = useCallback(async () => {
    const data = await fetchJson<CleanupRuleDTO[]>("/api/rules");
    if (data) setRules(data.filter((r) => r.diskId === diskId));
  }, [diskId]);

  useEffect(() => {
    load();
  }, [load]);

  const run = async (r: CleanupRuleDTO) => {
    setRunningId(r.id);
    try {
      const data = await fetchJson<{ filesDeleted: number; freedBytes: number }>(`/api/rules/${r.id}/run`, { method: "POST" });
      if (data) {
        ruleRunToast(r.name, data.filesDeleted, data.freedBytes);
        await load();
        await refresh();
      }
    } finally {
      setRunningId(null);
    }
  };

  return (
    <Panel
      id="disk-tab-rules"
      title={t("Правила очистки для этого диска")}
      hintId="hint-disk-rules"
      hint={t("Правила с условием по занятости/остатку срабатывают автоматически при выходе за порог. Создать новые можно во вкладке «Правила».")}
    >
      {rules === null ? (
        <div className="flex items-center justify-center py-6">
          <Spinner className="text-muted-foreground" />
        </div>
      ) : rules.length === 0 ? (
        <EmptyState
          id="disk-rules-empty"
          icon={<Clock className="h-5 w-5" />}
          title={t("Персональных правил нет")}
          description={t("Для этого диска не создано ни одного правила. Во вкладке «Правила» можно настроить автоочистку по расписанию или порогу занятости.")}
          className="py-6"
        />
      ) : (
        <div className="space-y-2">
          {rules.map((r) => {
            const trigger = TRIGGER_META[r.triggerType] ?? TRIGGER_META.manual;
            return (
              <div key={r.id} id={`disk-rule-${r.id}`} className={cn("flex flex-wrap items-center gap-2 rounded-lg border border-border bg-muted/20 px-3 py-2", !r.enabled && "opacity-55")}>
                <span className="inline-flex items-center gap-1 text-xs font-medium">{trigger.icon}{trigger.label}</span>
                <span className="min-w-0 flex-1 truncate text-xs" title={`${r.name} · ${r.path}`}>
                  <span className="font-medium">{r.name}</span>
                  <span className="text-muted-foreground">  · {r.path}</span>
                </span>
                {r.enabled && r.nextRunAt && r.triggerType === "schedule" && (
                  <span className="hidden shrink-0 items-center gap-1 text-[11px] font-medium text-success tabular-nums sm:inline-flex">
                    <Clock className="h-3 w-3" />
                    {fmtIn(r.nextRunAt - Date.now())}
                  </span>
                )}
                <Button id={`btn-disk-rule-run-${r.id}`} size="sm" variant="outline" className="h-7 gap-1 px-2 text-[11px]" onClick={() => run(r)} disabled={!r.enabled || runningId === r.id}>
                  {runningId === r.id ? <Spinner className="h-3 w-3" /> : <Play className="h-3 w-3" />}
                  {t("Запустить")}</Button>
              </div>
            );
          })}
        </div>
      )}
    </Panel>
  );
}
