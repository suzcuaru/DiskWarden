"use client";

// Секция «Правила»: список правил (список / таблица) + диалог создания и редактирования.

import { t } from "@/lib/i18n";

import { useCallback, useEffect, useState } from "react";
import { Clock, List, Plus, Table2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { fetchJson } from "@/lib/client-api";
import { ruleRunToast } from "@/lib/toasts";
import { Segmented } from "../../custom-select";
import { Badge, ConfirmOverlay, Dialog, DiskIcon, EmptyState, LoadingRows, PageHeader } from "../../ui-kit";
import { kindLabel, loadView, VIEW_KEY } from "./helpers";
import type { RulesView } from "./helpers";
import { RuleListRow, RuleTable } from "./rule-cards";
import { RuleEditorDialog } from "./rule-editor";
import type { CleanupRuleDTO, StateDTO } from "@/lib/types";
interface RulesSectionProps {
  state: StateDTO;
  refresh: () => Promise<void>;
  /** nonce от быстрого действия боковой панели: увеличился — открыть создание правила */
  createNonce?: number;
}

export function RulesSection({ state, refresh, createNonce = 0 }: RulesSectionProps) {
  const [rules, setRules] = useState<CleanupRuleDTO[] | null>(null);
  const [view, setView] = useState<RulesView>("table");
  useEffect(() => {
    setView(loadView());
  }, []);
  const changeView = (v: RulesView) => {
    setView(v);
    try {
      localStorage.setItem(VIEW_KEY, v);
    } catch {
      /* приватный режим — просто не запоминаем */
    }
  };
  /** редактор правила — модалка RuleEditorDialog: создание и правка без отдельного окна */
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingRule, setEditingRule] = useState<CleanupRuleDTO | null>(null);
  /** диск, с которого открыли форму: черновик сразу привязывается к нему */
  const [presetDisk, setPresetDisk] = useState<string | null>(null);
  /** модалка выбора диска перед созданием правила */
  const [pickOpen, setPickOpen] = useState(false);

  const [runningId, setRunningId] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<CleanupRuleDTO | null>(null);

  const loadRules = useCallback(async () => {
    const data = await fetchJson<CleanupRuleDTO[]>("/api/rules");
    if (data) setRules(data);
  }, []);

  useEffect(() => {
    loadRules();
  }, [loadRules]);

  const openCreate = () => {
    setEditingRule(null);
    setPresetDisk(null);
    setPickOpen(true);
  };

  /** форма нового правила для выбранного диска — сразу модалка */
  // быстрое действие боковой панели «Создать правило очистки»
  useEffect(() => {
    if (createNonce > 0) openCreate();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [createNonce]);

  const openCreateFor = (diskId: string) => {
    setEditingRule(null);
    setPresetDisk(diskId);
    setEditorOpen(true);
  };

  const openEdit = (r: CleanupRuleDTO) => {
    setEditingRule(r);
    setPresetDisk(null);
    setEditorOpen(true);
  };

  const runRule = async (r: CleanupRuleDTO) => {
    setRunningId(r.id);
    try {
      const data = await fetchJson<{ filesDeleted: number; freedBytes: number }>(`/api/rules/${r.id}/run`, { method: "POST" });
      if (data) {
        ruleRunToast(r.name, data.filesDeleted, data.freedBytes);
        await loadRules();
        await refresh();
      }
    } finally {
      setRunningId(null);
    }
  };

  const toggleRule = async (r: CleanupRuleDTO) => {
    await fetchJson(`/api/rules/${r.id}`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ enabled: !r.enabled }),
    });
    await loadRules();
  };

  const doDelete = async () => {
    if (!deleteTarget) return;
    await fetchJson(`/api/rules/${deleteTarget.id}`, { method: "DELETE" });
    setDeleteTarget(null);
    toast({ title: t("Правило удалено"), description: `«${deleteTarget.name}»` });
    await loadRules();
    await refresh();
  };

  return (
    <div className="space-y-5" data-testid="section-rules">
      <PageHeader
        id="rules-header"
        title={t("Правила очистки")}
        description={t("Правила работают автоматически: по расписанию, при заполнении диска или при нехватке свободного места. Правило может очищать мусор по категориям, удалять файлы в папке или искать дубликаты — на выбранных или на всех дисках.")}
        hint={t("На одном диске может быть сколько угодно правил: у каждого своё условие срабатывания, свой набор дисков и свои категории или типы файлов.")}
        hintId="hint-rules"
        actions={
          <>
            {state.settings.rulesPaused && (
              <Badge variant="warning" dot>{t("Движок на паузе")}</Badge>
            )}
            <div className="flex items-center gap-1.5">
              <Segmented<RulesView>
                id="rules-viewmode"
                ariaLabel={t("Профиль отображения")}
                value={view}
                onChange={changeView}
                options={[
                  { value: "table", label: t("Таблица"), icon: <Table2 className="h-3.5 w-3.5" /> },
                  { value: "list", label: t("Список"), icon: <List className="h-3.5 w-3.5" /> },
                ]}
              />
              <Button id="btn-rule-create" variant="bare" size="sm" className="gap-1.5" onClick={openCreate}>
                <Plus className="h-3.5 w-3.5" />
                {t("Создать правило")}</Button>
            </div>
          </>
        }
      />

      {rules === null ? (
        <LoadingRows rows={3} />
      ) : rules.length === 0 ? (
        <EmptyState
          id="rules-empty"
          icon={<Clock className="h-5 w-5" />}
          title={t("Правил очистки пока нет")}
          description={t("Создайте первое правило — например, «удалять *.zip из загрузок старше 15 дней каждые 24 часа». Оно будет срабатывать автоматически.")}
          action={
            <Button id="btn-rule-create-empty" variant="bare" size="sm" className="gap-1.5" onClick={openCreate}>
              <Plus className="h-3.5 w-3.5" />
              {t("Создать первое правило")}</Button>
          }
        />
      ) : view === "list" ? (
        <div className="space-y-2" id="rules-list">
          {rules.map((r) => (
            <RuleListRow
              key={r.id}
              rule={r}
              running={runningId === r.id}
              onRun={() => runRule(r)}
              onEdit={() => openEdit(r)}
              onDelete={() => setDeleteTarget(r)}
              onToggle={() => toggleRule(r)}
              disks={state.disks}
            />
          ))}
        </div>
      ) : (
        <RuleTable
          rules={rules}
          disks={state.disks}
          runningId={runningId}
          onRun={runRule}
          onEdit={openEdit}
          onDelete={setDeleteTarget}
          onToggle={toggleRule}
        />
      )}

      {deleteTarget && (
        <ConfirmOverlay
          id="confirm-rule-delete"
          title={t("Удалить правило?")}
          body={t("Правило «{v1}» ({v2}) будет удалено без возможности восстановления.", { v1: (deleteTarget.name), v2: (deleteTarget.kind === "files" ? deleteTarget.path : kindLabel(deleteTarget.kind)) })}
          confirmLabel={t("Удалить")}
          onCancel={() => setDeleteTarget(null)}
          onConfirm={doDelete}
        />
      )}

      {/* редактор правила: создание и правка — модалка, отдельного окна больше нет */}
      <RuleEditorDialog
        open={editorOpen}
        onOpenChange={setEditorOpen}
        state={state}
        editing={editingRule}
        presetDiskId={presetDisk}
        refresh={refresh}
        onSaved={loadRules}
      />

      {/* выбор диска перед созданием правила: сразу открываем модалку формы правила */}
      <Dialog
        open={pickOpen}
        onOpenChange={setPickOpen}
        id="rule-pick-disk"
        title={t("Выберите диск для правила")}
        description={t("Откроется форма нового правила для выбранного диска")}
        size="sm"
        bodyClassName="p-2"
      >
        <div className="flex flex-col gap-1.5">
          {state.disks.map((d) => (
            <button
              key={d.id}
              type="button"
              id={`rule-pick-${d.id}`}
              className="flex items-center gap-2.5 rounded-lg border border-transparent px-2.5 py-1.5 text-left transition-colors hover:border-success/50 hover:bg-success/10"
              onClick={() => { setPickOpen(false); openCreateFor(d.id); }}
            >
              <DiskIcon kind={d.kind} driveType={d.driveType} virtual={d.virtualDisk} className="h-4 w-4 shrink-0" />
              <span className="min-w-0 flex-1 truncate text-sm">{d.name || d.code}</span>
            </button>
          ))}
        </div>
      </Dialog>
    </div>
  );
}
