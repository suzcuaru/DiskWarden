"use client";

// Представления правил: карточка, строка списка, таблица.

import { t } from "@/lib/i18n";

import { Clock, HardDriveDownload, Network, Pencil, Play, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { fmtAgo, fmtDateTime, fmtIn } from "@/lib/format";
import { Badge, DataTable, Panel, Spinner, Th, TRIGGER_META } from "../../ui-kit";
import { diskLabel, kindLabel, ruleTarget, triggerValueText } from "./helpers";
import type { CleanupRuleDTO, JunkCategoryDef, StateDTO } from "@/lib/types";
export function RuleCard({ rule, running, onRun, onEdit, onDelete, onToggle, junkDefs, disks }: { rule: CleanupRuleDTO; running: boolean; onRun: () => void; onEdit: () => void; onDelete: () => void; onToggle: () => void; junkDefs: JunkCategoryDef[]; disks: StateDTO["disks"] }) {
  const trigger = TRIGGER_META[rule.triggerType] ?? TRIGGER_META.manual;
  const triggerValue = triggerValueText(rule);

  return (
    <Panel
      id={`rule-card-${rule.id}`}
      testId="rule-card"
      className={cn("transition-opacity", !rule.enabled && "opacity-60")}
      title={<span className="truncate">{rule.name}</span>}
      subtitle={
        rule.kind === "files" ? (
          <span className="truncate font-mono" title={rule.path}>{rule.path}</span>
        ) : (
          <span className="truncate">
            {kindLabel(rule.kind)} · {rule.diskIds.length === 0 ? t("Все локальные диски") : rule.diskIds.map((id) => diskLabel(id, disks)).join(", ")}
          </span>
        )
      }
      actions={<Switch id={`rule-switch-${rule.id}`} checked={rule.enabled} onCheckedChange={onToggle} aria-label={t("Включено: {v1}", { v1: (rule.name) })} />}
      bodyClassName="p-4 pt-3"
    >
      <div className="space-y-3">
        <div className="flex flex-wrap gap-1.5" id={`rule-chips-${rule.id}`}>
          {rule.kind === "files" ? (
            <Badge
              variant="neutral"
              icon={rule.diskName ? (rule.diskKind === "network" ? <Network className="h-3 w-3 text-teal-500" /> : <HardDriveDownload className="h-3 w-3" />) : undefined}
            >
              {rule.diskName ? rule.diskName : t("Все диски")}
            </Badge>
          ) : (
            <Badge variant="accent" testId="rule-kind-chip">
              {kindLabel(rule.kind)}
            </Badge>
          )}
          <Badge variant="neutral" testId="trigger-chip" icon={trigger.icon}>
            {triggerValue}
          </Badge>
          {rule.kind === "files" && <Badge variant="neutral" className="font-mono">{rule.fileTypes}</Badge>}
          {rule.kind === "junk" && rule.junkCategories.length > 0 && (
            <Badge variant="neutral">{rule.junkCategories.map((c) => t(junkDefs.find((d) => d.id === c)?.label ?? c)).join(", ")}</Badge>
          )}
          {rule.kind === "files" && rule.olderThanDays !== null && (
            <Badge variant="neutral">{t("старше")}{" "}{rule.olderThanDays} {t("дн")}</Badge>
          )}
          {rule.kind === "files" && rule.includeSubfolders && <Badge variant="neutral">{t("рекурсивно")}</Badge>}
          {rule.kind === "files" && rule.deleteEmptyFolders && <Badge variant="neutral">{t("пустые папки")}</Badge>}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted-foreground" id={`rule-status-${rule.id}`}>
          <span>
            {t("Последний запуск:")}{fmtDateTime(rule.lastRunAt)}
            <span className="text-muted-foreground/70">{" "}({fmtAgo(rule.lastRunAt)})</span>
            {rule.lastRunResult ? ` · ${rule.lastRunResult}` : ""}
          </span>
          {rule.enabled && rule.nextRunAt && rule.triggerType === "schedule" && (
            <span className="inline-flex items-center gap-1 font-medium text-success tabular-nums">
              <Clock className="h-3 w-3" />
              {fmtIn(rule.nextRunAt - Date.now())}
            </span>
          )}
        </div>

        <div className="flex items-center justify-end gap-1.5 border-t border-border pt-3">
          <Button id={`btn-rule-run-${rule.id}`} size="sm" variant="outline" onClick={onRun} disabled={running} className="gap-1.5">
            {running ? <Spinner className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
            {t("Запустить")}</Button>
          <Button id={`btn-rule-edit-${rule.id}`} size="sm" variant="ghost" onClick={onEdit} aria-label={t("Редактировать {v1}", { v1: (rule.name) })}>
            <Pencil className="h-3.5 w-3.5" />
          </Button>
          <Button id={`btn-rule-delete-${rule.id}`} size="sm" variant="ghost" onClick={onDelete} className="text-destructive hover:bg-destructive/10 hover:text-destructive" aria-label={t("Удалить {v1}", { v1: (rule.name) })}>
            <Trash2 className="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>
    </Panel>
  );
}
/** Дата и время последнего запуска + «сколько назад» приглушённым. */
function LastRunCell({ rule, withResult }: { rule: CleanupRuleDTO; withResult?: boolean }) {
  return (
    <span
      className="inline-flex flex-col leading-tight"
      title={rule.lastRunResult ? `${t("Последний запуск:")} ${rule.lastRunResult}` : undefined}
    >
      <span className="tabular-nums">{fmtDateTime(rule.lastRunAt)}</span>
      <span className="text-[10px] text-muted-foreground/70">
        {fmtAgo(rule.lastRunAt)}
        {withResult && rule.lastRunResult ? ` · ${rule.lastRunResult}` : ""}
      </span>
    </span>
  );
}

export function RuleListRow({ rule, running, onRun, onEdit, onDelete, onToggle, disks }: {
  rule: CleanupRuleDTO;
  running: boolean;
  onRun: () => void;
  onEdit: () => void;
  onDelete: () => void;
  onToggle: () => void;
  disks: StateDTO["disks"];
}) {
  const trigger = TRIGGER_META[rule.triggerType] ?? TRIGGER_META.manual;
  const triggerValue = triggerValueText(rule);
  return (
    <div
      id={`rule-row-${rule.id}`}
      data-testid="rule-row"
      className={cn(
        "rounded-xl border border-border bg-card px-3.5 py-2.5 shadow-card transition-all hover:ring-2 hover:ring-success/30",
        !rule.enabled && "opacity-60",
        // сетка: переключатель | название/цель | триггер | последний запуск | следующий | кнопки
        "flex flex-col gap-y-2 sm:grid sm:grid-cols-[2rem_minmax(10rem,1fr)_auto_auto_auto_auto] sm:items-center sm:gap-x-3",
      )}
    >
      <Switch id={`rule-switch-${rule.id}`} checked={rule.enabled} onCheckedChange={onToggle} aria-label={t("Включено: {v1}", { v1: (rule.name) })} />
      <div className="min-w-0">
        <div className="truncate text-sm font-semibold leading-tight">{rule.name}</div>
        <div className="truncate text-[11px] text-muted-foreground" title={ruleTarget(rule, disks)}>{ruleTarget(rule, disks)}</div>
      </div>
      <span className="hidden min-w-0 sm:block" data-testid="trigger-chip">
        <Badge variant="neutral" icon={trigger.icon}>{triggerValue}</Badge>
      </span>
      <span className="min-w-0 text-[11px] text-muted-foreground">
        <LastRunCell rule={rule} />
      </span>
      <span className="hidden text-[11px] font-medium text-success tabular-nums md:inline-flex md:items-center md:gap-1">
        {rule.enabled && rule.nextRunAt && rule.triggerType === "schedule" && (
          <>
            <Clock className="h-3 w-3" />
            {fmtIn(rule.nextRunAt - Date.now())}
          </>
        )}
      </span>
      <div className="flex items-center justify-end gap-1">
        <Button id={`btn-rule-run-${rule.id}`} size="sm" variant="outline" onClick={onRun} disabled={running} className="gap-1.5">
          {running ? <Spinner className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
          {t("Запустить")}</Button>
        <Button id={`btn-rule-edit-${rule.id}`} size="sm" variant="ghost" onClick={onEdit} aria-label={t("Редактировать {v1}", { v1: (rule.name) })}>
          <Pencil className="h-3.5 w-3.5" />
        </Button>
        <Button id={`btn-rule-delete-${rule.id}`} size="sm" variant="ghost" onClick={onDelete} className="text-destructive hover:bg-destructive/10 hover:text-destructive" aria-label={t("Удалить {v1}", { v1: (rule.name) })}>
          <Trash2 className="h-3.5 w-3.5" />
        </Button>
      </div>
    </div>
  );
}

export function RuleTable({ rules, disks, runningId, onRun, onEdit, onDelete, onToggle }: {
  rules: CleanupRuleDTO[];
  disks: StateDTO["disks"];
  runningId: string | null;
  onRun: (r: CleanupRuleDTO) => void;
  onEdit: (r: CleanupRuleDTO) => void;
  onDelete: (r: CleanupRuleDTO) => void;
  onToggle: (r: CleanupRuleDTO) => void;
}) {
  const trigger = (rule: CleanupRuleDTO) => {
    const meta = TRIGGER_META[rule.triggerType] ?? TRIGGER_META.manual;
    const value = triggerValueText(rule);
    return { icon: meta.icon, value };
  };
  return (
    <Panel id="rules-table" testId="rules-table" bodyClassName="p-0">
      <DataTable
        head={
          <tr>
            <Th className="w-12">{t("Вкл")}</Th>
            <Th>{t("Правило")}</Th>
            <Th>{t("Условие")}</Th>
            <Th className="text-right">{t("Последний запуск")}</Th>
            <Th className="hidden text-right md:table-cell">{t("Следующий запуск")}</Th>
            <Th className="text-right">{t("Действия")}</Th>
          </tr>
        }
        rows={
          <>
            {rules.map((r) => {
              const trg = trigger(r);
              return (
                <tr key={r.id} id={`rule-row-${r.id}`} data-testid="rule-row" className={cn("border-t border-border transition-colors hover:bg-accent/40", !r.enabled && "opacity-60")}>
                  <td className="px-3 py-2">
                    <Switch id={`rule-switch-${r.id}`} checked={r.enabled} onCheckedChange={() => onToggle(r)} aria-label={t("Включено: {v1}", { v1: (r.name) })} />
                  </td>
                  <td className="max-w-64 px-3 py-2">
                    <div className="truncate text-xs font-semibold">{r.name}</div>
                    <div className="truncate text-[11px] text-muted-foreground" title={ruleTarget(r, disks)}>{ruleTarget(r, disks)}</div>
                  </td>
                  <td className="px-3 py-2">
                    <Badge variant="neutral" icon={trg.icon}>{trg.value}</Badge>
                  </td>
                  <td className="px-3 py-2 text-right">
                    <LastRunCell rule={r} />
                  </td>
                  <td className="hidden px-3 py-2 text-right md:table-cell">
                    {r.enabled && r.nextRunAt && r.triggerType === "schedule" ? (
                      <span className="inline-flex items-center gap-1 text-[11px] font-medium text-success tabular-nums">
                        <Clock className="h-3 w-3" />
                        {fmtIn(r.nextRunAt - Date.now())}
                      </span>
                    ) : (
                      <span className="text-[11px] text-muted-foreground/60">—</span>
                    )}
                  </td>
                  <td className="px-3 py-2">
                    <div className="flex items-center justify-end gap-1">
                      <Button id={`btn-rule-run-${r.id}`} size="sm" variant="outline" onClick={() => onRun(r)} disabled={runningId === r.id} className="gap-1.5">
                        {runningId === r.id ? <Spinner className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
                        {t("Запустить")}</Button>
                      <Button id={`btn-rule-edit-${r.id}`} size="sm" variant="ghost" onClick={() => onEdit(r)} aria-label={t("Редактировать {v1}", { v1: (r.name) })}>
                        <Pencil className="h-3.5 w-3.5" />
                      </Button>
                      <Button id={`btn-rule-delete-${r.id}`} size="sm" variant="ghost" onClick={() => onDelete(r)} className="text-destructive hover:bg-destructive/10 hover:text-destructive" aria-label={t("Удалить {v1}", { v1: (r.name) })}>
                        <Trash2 className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </td>
                </tr>
              );
            })}
          </>
        }
      />
    </Panel>
  );
}
