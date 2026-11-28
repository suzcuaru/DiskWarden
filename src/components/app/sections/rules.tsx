"use client";

import { t } from "@/lib/i18n";

import { useCallback, useEffect, useState } from "react";
import { Clock, Copy, FolderOpen, HardDriveDownload, Network, Pencil, Play, Plus, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { fmtAgo, fmtBytes, fmtDateTime, fmtIn } from "@/lib/format";
import { fetchJson, pickFolder } from "@/lib/client-api";
import { TYPE_PRESETS } from "@/lib/presets";
import { ruleRunToast } from "@/lib/toasts";
import { CustomMultiSelect } from "../custom-tooltip";
import { CustomSelect, Segmented } from "../custom-select";
import { Badge, ConfirmOverlay, DataTable, Dialog, DiskPicker, EmptyState, FormField, LoadingRows, PageHeader, Panel, Spinner, SwitchRow, Th, TRIGGER_META } from "../ui-kit";
import { Checkbox } from "@/components/ui/checkbox";
import type { CleanupRuleDTO, JunkCategoryDef, RuleKind, StateDTO, TriggerType } from "@/lib/types";

const RULE_KINDS: { value: RuleKind; label: string; hint: string }[] = [
  { value: "junk", label: "Системный мусор", hint: "Только системные категории: временные файлы, кэши, старые загрузки" },
  { value: "files", label: "Файлы в папке", hint: "Удаление по шаблону в указанной папке" },
  { value: "duplicates", label: "Поиск дубликатов", hint: "Отчёт об одинаковых файлах — ничего не удаляет" },
];
const kindLabel = (k: RuleKind) => t(RULE_KINDS.find((x) => x.value === k)?.label ?? "");

// профиль отображения правил — как в обзоре, выбор запоминается
type RulesView = "cards" | "list" | "table";
const VIEW_KEY = "dw-rules-view";
function loadView(): RulesView {
  try {
    const v = localStorage.getItem(VIEW_KEY);
    return v === "list" || v === "table" ? v : "cards";
  } catch {
    return "cards";
  }
}

interface RuleDraft {
  name: string;
  kind: RuleKind;
  diskIds: string[];
  junkCategories: string[];
  diskId: string;
  path: string;
  fileTypes: string[];
  olderThanDays: string;
  triggerType: TriggerType;
  intervalHours: string;
  usagePercent: string;
  freeSpaceMb: string;
  includeSubfolders: boolean;
  deleteEmptyFolders: boolean;
  enabled: boolean;
  /** дни недели 0=Пн..6=Вс; пусто — каждый день */
  scheduleDays: number[];
  /** «ЧЧ:ММ» или "" — по интервалу */
  scheduleTime: string;
  /** способ запуска по расписанию: интервал ИЛИ дни+время — взаимоисключающие */
  scheduleMode: ScheduleMode;
}

type ScheduleMode = "interval" | "time";

const HOUR_OPTIONS = Array.from({ length: 24 }, (_, h) => ({ value: String(h).padStart(2, "0"), label: String(h).padStart(2, "0") }));
const MINUTE_OPTIONS = Array.from({ length: 60 }, (_, m) => ({ value: String(m).padStart(2, "0"), label: String(m).padStart(2, "0") }));

const emptyDraft: RuleDraft = {
  name: "",
  kind: "junk",
  diskIds: [],
  junkCategories: [],
  diskId: "",
  path: "",
  fileTypes: ["*"],
  olderThanDays: "",
  triggerType: "schedule",
  intervalHours: "24",
  usagePercent: "85",
  freeSpaceMb: "20480",
  includeSubfolders: true,
  deleteEmptyFolders: false,
  enabled: true,
  scheduleDays: [],
  scheduleTime: "",
  scheduleMode: "interval",
};

interface RulesSectionProps {
  state: StateDTO;
  refresh: () => Promise<void>;
  /** диск, переданный с карточки диска: открыть диалог создания с ним */
  createDiskId?: string | null;
  onConsumedCreate?: () => void;
}

export function RulesSection({ state, refresh, createDiskId, onConsumedCreate }: RulesSectionProps) {
  const [rules, setRules] = useState<CleanupRuleDTO[] | null>(null);
  const [view, setView] = useState<RulesView>("cards");
  useEffect(() => setView(loadView()), []);
  const changeView = (v: RulesView) => {
    setView(v);
    try {
      localStorage.setItem(VIEW_KEY, v);
    } catch {
      /* приватный режим — просто не запоминаем */
    }
  };
  const [dialogOpen, setDialogOpen] = useState(false);
  const [editing, setEditing] = useState<CleanupRuleDTO | null>(null);
  const [draft, setDraft] = useState<RuleDraft>(emptyDraft);

  // «Создать правило» с карточки диска: открыть диалог сразу с этим диском
  useEffect(() => {
    if (createDiskId) {
      setEditing(null);
      setDraft({ ...emptyDraft, diskId: createDiskId });
      setDialogOpen(true);
      onConsumedCreate?.();
    }
  }, [createDiskId]);
  const [saving, setSaving] = useState(false);
  /** открыт ли нативный диалог выбора папки (кнопка «Обзор» у поля «Папка») */
  const [pickingPath, setPickingPath] = useState(false);
  const [runningId, setRunningId] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<CleanupRuleDTO | null>(null);
  const [junkDefs, setJunkDefs] = useState<JunkCategoryDef[]>([]);

  useEffect(() => {
    fetchJson<JunkCategoryDef[]>("/api/junk/categories").then((d) => d && setJunkDefs(d));
  }, []);

  const loadRules = useCallback(async () => {
    const data = await fetchJson<CleanupRuleDTO[]>("/api/rules");
    if (data) setRules(data);
  }, []);

  useEffect(() => {
    loadRules();
  }, [loadRules]);

  const openCreate = () => {
    setEditing(null);
    const sys = state.disks.find((d) => d.isSystem) ?? state.disks[0];
    setDraft({ ...emptyDraft, diskId: state.disks[0]?.id ?? "", diskIds: sys ? [sys.id] : [] });
    setDialogOpen(true);
  };

  const openEdit = (r: CleanupRuleDTO) => {
    setEditing(r);
    setDraft({
      name: r.name,
      kind: r.kind ?? "files",
      diskIds: r.diskIds?.length ? r.diskIds : [],
      junkCategories: r.junkCategories ?? [],
      diskId: r.diskId ?? "",
      path: r.path,
      fileTypes: r.fileTypes === "*" ? ["*"] : r.fileTypes.split(",").map((s) => s.trim()).filter(Boolean),
      olderThanDays: r.olderThanDays?.toString() ?? "",
      triggerType: r.triggerType,
      intervalHours: r.intervalHours?.toString() ?? "24",
      usagePercent: r.usagePercent?.toString() ?? "85",
      freeSpaceMb: r.freeSpaceMb?.toString() ?? "20480",
      includeSubfolders: r.includeSubfolders,
      deleteEmptyFolders: r.deleteEmptyFolders,
      enabled: r.enabled,
      scheduleDays: r.scheduleDays ?? [],
      scheduleTime: r.scheduleTime ?? "",
      scheduleMode: (r.scheduleTime ?? "") !== "" ? "time" : "interval",
    });
    setDialogOpen(true);
  };

  const save = async () => {
    if (!draft.name.trim() || (draft.kind === "files" && !draft.path.trim())) {
      toast({ title: t("Заполните название и путь"), variant: "destructive" });
      return;
    }
    if (draft.kind !== "files" && draft.diskIds.length === 0) {
      toast({ title: t("Выберите хотя бы один диск"), variant: "destructive" });
      return;
    }
    const isTimed = draft.triggerType === "schedule" && draft.scheduleMode === "time";
    if (isTimed && !/^\d{2}:\d{2}$/.test(draft.scheduleTime)) {
      toast({ title: t("Укажите время запуска"), variant: "destructive" });
      return;
    }
    setSaving(true);
    try {
      const isFiles = draft.kind === "files";
      const payload = {
        name: draft.name,
        kind: draft.kind,
        diskIds: isFiles ? [] : draft.diskIds,
        junkCategories: draft.kind === "junk" ? draft.junkCategories : [],
        diskId: isFiles ? draft.diskId || null : null,
        path: isFiles ? draft.path : "*",
        fileTypes: draft.fileTypes.length ? draft.fileTypes.join(",") : "*",
        olderThanDays: draft.olderThanDays === "" ? null : Number(draft.olderThanDays),
        triggerType: draft.triggerType,
        intervalHours: draft.triggerType === "schedule" && !isTimed && draft.intervalHours !== "" ? Number(draft.intervalHours) : null,
        usagePercent: draft.triggerType === "usage" && draft.usagePercent !== "" ? Number(draft.usagePercent) : null,
        freeSpaceMb: draft.triggerType === "freespace" && draft.freeSpaceMb !== "" ? Number(draft.freeSpaceMb) : null,
        includeSubfolders: draft.includeSubfolders,
        deleteEmptyFolders: draft.deleteEmptyFolders,
        enabled: draft.enabled,
        scheduleDays: isTimed ? draft.scheduleDays : [],
        scheduleTime: isTimed ? draft.scheduleTime : "",
      };
      const res = await fetchJson<{ ok?: boolean; error?: string }>(editing ? `/api/rules/${editing.id}` : "/api/rules", {
        method: editing ? "PUT" : "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      if (!res || res.error) throw new Error(res?.error ?? t("Ошибка сохранения"));
      toast({ title: editing ? t("Правило обновлено") : t("Правило создано"), description: t("«{v1}»: {v2}", { v1: draft.name, v2: isFiles ? draft.path : kindLabel(draft.kind) }) });
      setDialogOpen(false);
      await loadRules();
      await refresh();
    } catch (e) {
      toast({ title: t("Ошибка"), description: e instanceof Error ? e.message : t("Не удалось сохранить правило"), variant: "destructive" });
    } finally {
      setSaving(false);
    }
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
    await fetch(`/api/rules/${r.id}`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ enabled: !r.enabled }),
    });
    await loadRules();
  };

  const doDelete = async () => {
    if (!deleteTarget) return;
    await fetch(`/api/rules/${deleteTarget.id}`, { method: "DELETE" });
    setDeleteTarget(null);
    toast({ title: t("Правило удалено"), description: `«${deleteTarget.name}»` });
    await loadRules();
    await refresh();
  };

  const diskOptions = [
    { value: "", label: t("Все диски"), hint: t("применяется к каждому тому"), icon: <Copy className="h-4 w-4 shrink-0" /> },
    ...state.disks.map((d) => ({
      value: d.id,
      label: d.name,
      hint: d.kind === "network" ? t("сеть · {v1}", { v1: (d.protocol ?? "") }) : d.fileSystem,
      icon: d.kind === "network" ? <Network className="h-4 w-4 shrink-0 text-teal-500" /> : <HardDriveDownload className="h-4 w-4 shrink-0 text-success" />,
    })),
  ];

  const triggerOptions = (Object.keys(TRIGGER_META) as TriggerType[]).map((trg) => ({
    value: trg,
    label: TRIGGER_META[trg].label,
    hint: trg === "schedule" ? t("каждые N часов") : trg === "usage" ? t("занятость ≥ N%") : trg === "freespace" ? t("свободно < N МБ") : t("запуск из панели"),
    icon: TRIGGER_META[trg].icon,
  }));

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
            <Segmented<RulesView>
              id="rules-viewmode"
              ariaLabel={t("Профиль отображения")}
              value={view}
              onChange={changeView}
              options={[
                { value: "cards", label: t("Карточки") },
                { value: "list", label: t("Список") },
                { value: "table", label: t("Таблица") },
              ]}
            />
            <Button id="btn-rule-create" onClick={openCreate}>
              <Plus className="h-4 w-4" />
              {t("Создать правило")}</Button>
          </>
        }
      />

      {rules === null ? (
        <LoadingRows rows={3} />
      ) : rules.length === 0 ? (
        <EmptyState
          id="rules-empty"
          icon={<Clock className="h-5 w-5" />}
          title={t("Правил пока нет")}
          description={t("Создайте первое правило — например, «удалять *.zip из загрузок старше 15 дней каждые 24 часа». Оно будет срабатывать автоматически.")}
          action={
            <Button id="btn-rule-create-empty" onClick={openCreate}>
              <Plus className="h-4 w-4" />
              {t("Создать первое правило")}</Button>
          }
        />
      ) : view === "table" ? (
        <RuleTable
          rules={rules}
          disks={state.disks}
          runningId={runningId}
          onRun={runRule}
          onEdit={openEdit}
          onDelete={setDeleteTarget}
          onToggle={toggleRule}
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
        <div className="grid grid-cols-1 gap-4 xl:grid-cols-2" id="rules-grid">
          {rules.map((r) => (
            <RuleCard
              key={r.id}
              rule={r}
              running={runningId === r.id}
              onRun={() => runRule(r)}
              onEdit={() => openEdit(r)}
              onDelete={() => setDeleteTarget(r)}
              onToggle={() => toggleRule(r)}
              junkDefs={junkDefs}
              disks={state.disks}
            />
          ))}
        </div>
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

      {/* диалог создания/редактирования */}
      <Dialog
        open={dialogOpen}
        onOpenChange={setDialogOpen}
        id="rule-dialog"
        testId="rule-dialog"
        closeId="btn-rule-dialog-close"
        title={editing ? t("Редактирование правила") : t("Новое правило очистки")}
        description={t("Несколько правил могут работать с одним диском одновременно")}
        size="md"
        busy={saving}
        footer={
          <div className="flex justify-end gap-2">
            <Button id="btn-rule-cancel" variant="outline" onClick={() => setDialogOpen(false)}>
              {t("Отмена")}</Button>
            <Button id="btn-rule-save" onClick={save} disabled={saving}>
              {saving && <Spinner className="h-4 w-4" />}
              {editing ? t("Сохранить") : t("Создать")}
            </Button>
          </div>
        }
      >
        <div className="space-y-4">
          <FormField id="rule-name" label={t("Название")} hint={t("Как вы будете узнавать правило в списке")} hintId="rule-name-hint" htmlFor="rule-name-input">
            <Input id="rule-name-input" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} placeholder={t("Очистка загрузок NAS")} />
          </FormField>

          <FormField id="rule-kind" label={t("Что делает правило")} hint={t("Очистить мусор по категориям, удалить файлы в папке или составить отчёт о дубликатах")} hintId="rule-kind-hint">
            <div className="grid gap-2 sm:grid-cols-3" id="rule-kind-options">
              {RULE_KINDS.map((k) => {
                const on = draft.kind === k.value;
                return (
                  <button
                    key={k.value}
                    type="button"
                    id={`rule-kind-${k.value}`}
                    aria-pressed={on}
                    onClick={() => setDraft({ ...draft, kind: k.value })}
                    className={cn(
                      "rounded-lg border p-2.5 text-left transition-colors",
                      on ? "border-success/50 bg-success/10" : "border-border bg-muted/30 hover:bg-accent"
                    )}
                  >
                    <div className="text-xs font-semibold">{t(k.label)}</div>
                    <div className="mt-0.5 text-[11px] text-muted-foreground">{t(k.hint)}</div>
                  </button>
                );
              })}
            </div>
          </FormField>

          {draft.kind !== "files" && (
            <FormField id="rule-disks" label={t("Диски")} hint={t("Отметьте диски — или все локальные. Для мусора и дубликатов можно добавить сетевые ресурсы")} hintId="rule-disks-hint">
              <DiskPicker
                id="rule-disks-picker"
                label={draft.kind === "junk" ? t("Диски для очистки") : t("Диски для поиска дубликатов")}
                disks={state.disks}
                value={draft.diskIds}
                onChange={(v) => setDraft({ ...draft, diskIds: v })}
              />
            </FormField>
          )}

          {draft.kind === "junk" && (
            <FormField id="rule-junk-cats" label={t("Категории мусора")} hint={t("Отметьте, что удалять. Если ничего не отмечено — безопасный набор: временные файлы, кэши и старые загрузки, без корзины")} hintId="rule-junk-cats-hint">
              <div className="grid gap-1.5 sm:grid-cols-2" id="rule-junk-cats-list">
                {junkDefs.filter((c) => !c.networkOnly && c.id !== "recycle-bin").map((c) => (
                  <label key={c.id} className="flex cursor-pointer items-start gap-2 rounded-md border border-border bg-muted/30 px-2 py-1.5 text-xs hover:bg-accent/40">
                    <Checkbox
                      id={`rule-junk-check-${c.id}`}
                      checked={draft.junkCategories.includes(c.id)}
                      onCheckedChange={(v) => setDraft({ ...draft, junkCategories: v === true ? [...draft.junkCategories, c.id] : draft.junkCategories.filter((x) => x !== c.id) })}
                      className="mt-0.5"
                    />
                    <span className="min-w-0">
                      <span className="block font-medium">{t(c.label)}</span>
                      <span className="block truncate font-mono text-[10px] text-muted-foreground">{c.path}</span>
                    </span>
                  </label>
                ))}
              </div>
            </FormField>
          )}

          {draft.kind === "files" && (
            <>
              <FormField id="rule-disk" label={t("Диск")} hint={t("«Все диски» — правило применяется к каждому тому")} hintId="rule-disk-hint">
                <CustomSelect id="rule-disk-select" value={draft.diskId} onChange={(v) => setDraft({ ...draft, diskId: v })} options={diskOptions} ariaLabel={t("Диск правила")} />
              </FormField>

              <FormField id="rule-path" label={t("Папка")} hint={t("Какая папка очищается. Для сетевых ресурсов используйте UNC-путь, например \\\\NAS-HOME\\Media\\Downloads")} hintId="rule-path-hint" htmlFor="rule-path-input">
                <div className="flex items-center gap-2">
                  <Input id="rule-path-input" value={draft.path} onChange={(e) => setDraft({ ...draft, path: e.target.value })} placeholder={t("\\\\NAS-HOME\\Media\\Downloads или C:\\Temp")} className="font-mono text-xs" />
                  <Button id="rule-path-browse" variant="outline" size="icon" disabled={pickingPath} title={t("Выбрать папку в проводнике")} aria-label={t("Выбрать папку")} onClick={async () => { setPickingPath(true); try { const picked = await pickFolder(); if (picked) setDraft({ ...draft, path: picked }); } finally { setPickingPath(false); } }}>
                    {pickingPath ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
                  </Button>
                </div>
              </FormField>

              <FormField id="rule-types" label={t("Типы файлов")} hint={t("Шаблоны вида *.zip. Пусто или * — удаляются все файлы в папке")} hintId="rule-types-hint">
                <CustomMultiSelect id="rule-types-multiselect" value={draft.fileTypes} onChange={(v) => setDraft({ ...draft, fileTypes: v })} presets={TYPE_PRESETS} />
              </FormField>

              <FormField id="rule-age" label={t("Возраст файлов")} hint={t("Удалять только файлы старше указанного числа дней; пусто — без ограничения по возрасту")} hintId="rule-age-hint" htmlFor="rule-age-input">
                <Input id="rule-age-input" type="number" min={0} value={draft.olderThanDays} onChange={(e) => setDraft({ ...draft, olderThanDays: e.target.value })} placeholder={t("например 15")} />
              </FormField>
            </>
          )}

          <FormField id="rule-trigger" label={t("Условие срабатывания")} hint={t("Когда правило запускается: по расписанию или при выходе диска за порог")} hintId="rule-trigger-hint">
            <CustomSelect id="rule-trigger-select" value={draft.triggerType} onChange={(v) => setDraft({ ...draft, triggerType: v as TriggerType })} options={triggerOptions} ariaLabel={t("Тип триггера")} />
          </FormField>

          {draft.triggerType === "schedule" && (
            <>
              {/* одно из двух: интервал ИЛИ дни недели + точное время */}
              <FormField id="rule-schedule-kind" label={t("Способ запуска")} hint={t("Либо повтор через интервал, либо дни недели и точное время — одно из двух")} hintId="rule-schedule-kind-hint">
                <Segmented<ScheduleMode>
                  id="rule-schedule-mode"
                  ariaLabel={t("Способ запуска")}
                  value={draft.scheduleMode}
                  onChange={(v) => setDraft({ ...draft, scheduleMode: v, scheduleTime: v === "time" && draft.scheduleTime === "" ? "09:00" : draft.scheduleTime })}
                  options={[
                    { value: "interval", label: t("По интервалу") },
                    { value: "time", label: t("По расписанию") },
                  ]}
                />
              </FormField>

              {draft.scheduleMode === "interval" ? (
                <FormField id="rule-interval" label={t("Интервал запуска, ч")} hint={t("Как часто повторять очистку")} hintId="rule-interval-hint" htmlFor="rule-interval-input">
                  <Input id="rule-interval-input" type="number" min={1} value={draft.intervalHours} onChange={(e) => setDraft({ ...draft, intervalHours: e.target.value })} />
                </FormField>
              ) : (
                <>
                  {/* дни недели: пусто — каждый день */}
                  <FormField id="rule-days" label={t("Дни недели")} hint={t("Ничего не отмечено — запускать каждый день")} hintId="rule-days-hint">
                <div className="flex flex-wrap items-center gap-1.5" id="rule-days-chips">
                  {WD_KEYS.map((w, i) => {
                    const on = draft.scheduleDays.includes(i);
                    return (
                      <button
                        key={w}
                        type="button"
                        id={`rule-day-${i}`}
                        aria-pressed={on}
                        onClick={() => setDraft({ ...draft, scheduleDays: on ? draft.scheduleDays.filter((x) => x !== i) : [...draft.scheduleDays, i].sort((a, b) => a - b) })}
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
                    <button type="button" id="rule-days-week" className="text-muted-foreground underline-offset-2 hover:text-foreground hover:underline" onClick={() => setDraft({ ...draft, scheduleDays: [0, 1, 2, 3, 4] })}>
                      {t("Будни")}
                    </button>
                    <button type="button" id="rule-days-end" className="text-muted-foreground underline-offset-2 hover:text-foreground hover:underline" onClick={() => setDraft({ ...draft, scheduleDays: [5, 6] })}>
                      {t("Выходные")}
                    </button>
                    <button type="button" id="rule-days-all" className="text-muted-foreground underline-offset-2 hover:text-foreground hover:underline" onClick={() => setDraft({ ...draft, scheduleDays: [] })}>
                      {t("Каждый день")}
                    </button>
                  </span>
                </div>
              </FormField>

                  {/* время: свои компактные селекты 24ч вместо системного AM/PM-пикера */}
                  <FormField id="rule-time" label={t("Время запуска")} hint={t("Часы и минуты в 24-часовом формате")} hintId="rule-time-hint">
                    <div className="flex items-center gap-2" id="rule-time-picker">
                      <CustomSelect id="rule-time-hour" compact className="w-[4.5rem]" ariaLabel={t("Часы")} value={draft.scheduleTime.slice(0, 2)} onChange={(h) => setDraft({ ...draft, scheduleTime: `${h}:${draft.scheduleTime.slice(3, 5) || "00"}` })} options={HOUR_OPTIONS} />
                      <span className="font-mono text-sm font-semibold text-muted-foreground">:</span>
                      <CustomSelect id="rule-time-minute" compact className="w-[4.5rem]" ariaLabel={t("Минуты")} value={draft.scheduleTime.slice(3, 5)} onChange={(m) => setDraft({ ...draft, scheduleTime: `${draft.scheduleTime.slice(0, 2)}:${m}` })} options={MINUTE_OPTIONS} />
                    </div>
                  </FormField>
                </>
              )}
            </>
          )}
          {draft.triggerType === "usage" && (
            <FormField id="rule-usage" label={t("Запуск при занятости диска ≥, %")} hint={t("Правило сработает, когда занятое место превысит порог")} hintId="rule-usage-hint" htmlFor="rule-usage-input">
              <Input id="rule-usage-input" type="number" min={1} max={99} value={draft.usagePercent} onChange={(e) => setDraft({ ...draft, usagePercent: e.target.value })} />
            </FormField>
          )}
          {draft.triggerType === "freespace" && (
            <FormField id="rule-freespace" label={t("Запуск при остатке <, МБ")} hint={t("Например 20480 МБ = 20 ГБ")} hintId="rule-freespace-hint" htmlFor="rule-freespace-input">
              <Input id="rule-freespace-input" type="number" min={1} value={draft.freeSpaceMb} onChange={(e) => setDraft({ ...draft, freeSpaceMb: e.target.value })} />
            </FormField>
          )}
          {draft.triggerType === "manual" && (
            <div className="rounded-lg border border-dashed border-border bg-muted/30 px-3 py-2 text-xs text-muted-foreground" id="rule-manual-hint">
              {t("Правило будет запускаться только вручную — кнопкой «Запустить» в карточке.")}</div>
          )}

          <div className="space-y-3 pt-1" id="rule-flags">
            {draft.kind === "files" && (
              <>
                <SwitchRow id="rule-subfolders" mutedLabel label={t("Включая вложенные папки")} checked={draft.includeSubfolders} onChange={(v) => setDraft({ ...draft, includeSubfolders: v })} />
                <SwitchRow id="rule-empty-folders" mutedLabel label={t("Удалять пустые папки после очистки")} checked={draft.deleteEmptyFolders} onChange={(v) => setDraft({ ...draft, deleteEmptyFolders: v })} />
              </>
            )}
            <SwitchRow id="rule-enabled" mutedLabel label={t("Правило включено")} checked={draft.enabled} onChange={(v) => setDraft({ ...draft, enabled: v })} />
          </div>
        </div>
      </Dialog>
    </div>
  );
}

function RuleCard({ rule, running, onRun, onEdit, onDelete, onToggle, junkDefs, disks }: { rule: CleanupRuleDTO; running: boolean; onRun: () => void; onEdit: () => void; onDelete: () => void; onToggle: () => void; junkDefs: JunkCategoryDef[]; disks: StateDTO["disks"] }) {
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

/** Куда правило применяется: «Все локальные диски», «Очистка мусора · Локальный диск (C:)» или путь. */
function ruleTarget(rule: CleanupRuleDTO, disks: StateDTO["disks"]): string {
  if (rule.kind === "files") return rule.path;
  return `${kindLabel(rule.kind)} · ${rule.diskIds.length === 0 ? t("Все локальные диски") : rule.diskIds.map((id) => diskLabel(id, disks)).join(", ")}`;
}

/** Название диска из списка («Локальный диск (C:)»), а не голая буква — по просьбе пользователя. */
function diskLabel(id: string, disks: StateDTO["disks"]): string {
  return disks.find((d) => d.id === id)?.name ?? id;
}

/** Короткие подписи дней недели (индекс = 0=Пн..6=Вс, как в scheduleDays). */
const WD_KEYS = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];

/** «Пн, Ср» по списку дней; пусто/undefined — «» (каждый день). */
function daysLabel(days?: number[] | null): string {
  if (!days?.length) return "";
  return days.slice().sort((a, b) => a - b).map((d) => t(WD_KEYS[d] ?? "")).join(", ");
}

/** Подпись условия: «каждые 24 ч» / «ежедневно в 03:00» + выбранные дни. */
function triggerValueText(rule: CleanupRuleDTO): string {
  const base =
    rule.triggerType === "schedule"
      ? rule.scheduleTime
        ? t("ежедневно в {v1}", { v1: rule.scheduleTime })
        : rule.intervalHours
          ? t("каждые {v1} ч", { v1: rule.intervalHours })
          : ""
      : rule.triggerType === "usage" && rule.usagePercent
        ? t("занятость ≥ {v1}%", { v1: rule.usagePercent })
        : rule.triggerType === "freespace" && rule.freeSpaceMb
          ? t("свободно < {v1}", { v1: fmtBytes(rule.freeSpaceMb * 1024 * 1024, 0) })
          : t("из панели");
  const days = daysLabel(rule.scheduleDays);
  return [base, days].filter(Boolean).join(" · ");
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

function RuleListRow({ rule, running, onRun, onEdit, onDelete, onToggle, disks }: {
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

function RuleTable({ rules, disks, runningId, onRun, onEdit, onDelete, onToggle }: {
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
