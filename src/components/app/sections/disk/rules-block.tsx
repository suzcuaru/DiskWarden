"use client";

// Правила очистки и архивации, привязанные к конкретному диску (блок в обзоре диска).

import { t, plural } from "@/lib/i18n";

import { useCallback, useEffect, useState } from "react";
import { Archive, Clock, Play } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { fmtBytes, fmtIn } from "@/lib/format";
import { fetchJson } from "@/lib/client-api";
import { ruleRunToast } from "@/lib/toasts";
import { EmptyState, Panel, Spinner, TRIGGER_META } from "../../ui-kit";
import type { ArchiveRuleDTO, CleanupRuleDTO } from "@/lib/types";

const normPath = (v: string) => v.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
const isUnder = (path: string, root: string) => {
  const p = normPath(path);
  const r = normPath(root);
  return !!r && (p === r || p.startsWith(r + "\\"));
};

const ARCHIVE_TRIGGER: Record<string, string> = {
  schedule: "По расписанию",
  onconnect: "При подключении",
};

// ─────────────── Правила диска ───────────────

export function DiskRulesBlock({ diskId, diskTarget, refresh, reloadSignal }: { diskId: string; diskTarget?: string; refresh: () => Promise<void>; reloadSignal?: number }) {
  const [rules, setRules] = useState<CleanupRuleDTO[] | null>(null);
  const [archiveRules, setArchiveRules] = useState<ArchiveRuleDTO[] | null>(null);
  const [runningId, setRunningId] = useState<string | null>(null);

  const load = useCallback(async () => {
    const [data, archive] = await Promise.all([
      fetchJson<CleanupRuleDTO[]>("/api/rules"),
      fetchJson<ArchiveRuleDTO[]>("/api/archive-rules"),
    ]);
    if (data) setRules(data.filter((r) => r.diskId === diskId));
    if (archive) {
      setArchiveRules(
        archive.filter((r) => {
          if (r.deviceKey && r.deviceKey === diskId) return true;
          if (diskTarget && isUnder(r.sourcePath, diskTarget)) return true;
          if (diskTarget && isUnder(r.targetPath, diskTarget)) return true;
          return false;
        }),
      );
    }
  }, [diskId, diskTarget]);

  useEffect(() => {
    load();
  }, [load, reloadSignal]);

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

  const runArchive = async (r: ArchiveRuleDTO) => {
    setRunningId(r.id);
    try {
      const data = await fetchJson<{ movedCount: number; movedBytes: number; indexesCreated: string[] }>(`/api/archive-rules/${r.id}/run`, { method: "POST" });
      if (data) {
        toast({
          title: t("«{v1}» выполнено", { v1: r.name }),
          description: t("Перемещено {v1} {v2} · {v3} · создано {v4} index.MD", {
            v1: data.movedCount,
            v2: plural(data.movedCount, "файл", "файла", "файлов"),
            v3: fmtBytes(data.movedBytes),
            v4: data.indexesCreated.length,
          }),
        });
        await load();
        await refresh();
      }
    } finally {
      setRunningId(null);
    }
  };

  const loading = rules === null || archiveRules === null;
  const empty = (rules?.length ?? 0) === 0 && (archiveRules?.length ?? 0) === 0;

  return (
    <Panel
      id="disk-tab-rules"
      title={t("Правила для этого диска")}
      hintId="hint-disk-rules"
      hint={t("Правила очистки и архивации привязаны к этому диску: очистка срабатывает по расписанию или порогу, архивация переносит и упаковывает файлы. Создать новые можно во вкладках «Правила» и «Архивация».")}
    >
      {loading ? (
        <div className="flex items-center justify-center py-6">
          <Spinner className="text-muted-foreground" />
        </div>
      ) : empty ? (
        <EmptyState
          id="disk-rules-empty"
          icon={<Clock className="h-5 w-5" />}
          title={t("Персональных правил нет")}
          description={t("Для этого диска не создано ни одного правила. Во вкладке «Правила» можно настроить автоочистку по расписанию или порогу занятости, а во вкладке «Архивация» — перенос и архивацию файлов.")}
          className="py-6"
        />
      ) : (
        <div className="space-y-3">
          {(rules?.length ?? 0) > 0 && (
            <div className="space-y-2">
              <div className="text-[10px] font-semibold uppercase tracking-wide text-muted-foreground/70">{t("Очистка")}</div>
              {rules!.map((r) => {
                const trigger = TRIGGER_META[r.triggerType] ?? TRIGGER_META.manual;
                return (
                  <div key={r.id} id={`disk-rule-${r.id}`} className={cn("flex flex-wrap items-center gap-2 rounded-lg border border-border bg-muted/20 px-3 py-2", !r.enabled && "opacity-55")}>
                    <span className="inline-flex items-center gap-1 text-xs font-medium">{trigger.icon}{trigger.label}</span>
                    <span className="min-w-0 flex-1 truncate text-xs">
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
          {(archiveRules?.length ?? 0) > 0 && (
            <div className="space-y-2">
              <div className="text-[10px] font-semibold uppercase tracking-wide text-muted-foreground/70">{t("Архивация")}</div>
              {archiveRules!.map((r) => (
                <div key={r.id} id={`disk-archive-rule-${r.id}`} className={cn("flex flex-wrap items-center gap-2 rounded-lg border border-border bg-muted/20 px-3 py-2", !r.enabled && "opacity-55")}>
                  <span className="inline-flex items-center gap-1 text-xs font-medium">
                    {r.triggerType === "onconnect" ? <Archive className="h-3.5 w-3.5" /> : <Clock className="h-3.5 w-3.5" />}
                    {t(ARCHIVE_TRIGGER[r.triggerType] ?? "По расписанию")}
                  </span>
                  <span className="min-w-0 flex-1 truncate text-xs">
                    <span className="font-medium">{r.name}</span>
                    <span className="text-muted-foreground">  · {r.sourcePath} → {r.targetPath}</span>
                  </span>
                  <Button id={`btn-disk-archive-rule-run-${r.id}`} size="sm" variant="outline" className="h-7 gap-1 px-2 text-[11px]" onClick={() => runArchive(r)} disabled={!r.enabled || runningId === r.id}>
                    {runningId === r.id ? <Spinner className="h-3 w-3" /> : <Play className="h-3 w-3" />}
                    {t("Запустить")}</Button>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </Panel>
  );
}
