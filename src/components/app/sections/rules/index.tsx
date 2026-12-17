"use client";

// Секция «Правила»: список правил в трёх профилях отображения
// (карточки / список / таблица) + диалог создания и редактирования.

import { t } from "@/lib/i18n";

import { useCallback, useEffect, useState } from "react";
import { Clock, Copy, FolderOpen, HardDriveDownload, Network, Plus } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Checkbox } from "@/components/ui/checkbox";
import { cn } from "@/lib/utils";
import { fetchJson, fetchJsonOk, pickFolder } from "@/lib/client-api";
import { TYPE_PRESETS } from "@/lib/presets";
import { ruleRunToast } from "@/lib/toasts";
import { CustomMultiSelect } from "../../custom-tooltip";
import { CustomSelect, Segmented } from "../../custom-select";
import { SchedulePicker } from "../../schedule-fields";
import { Badge, ConfirmOverlay, Dialog, DiskIcon, DiskPicker, EmptyState, FormField, LoadingRows, PageHeader, Spinner, SwitchRow, TRIGGER_META } from "../../ui-kit";
import { emptyDraft, kindLabel, loadView, RULE_KINDS, RuleDraft, VIEW_KEY } from "./helpers";
import type { RulesView } from "./helpers";
import { RuleCard, RuleListRow, RuleTable } from "./rule-cards";
import type { ArchiveRuleDTO, CleanupRuleDTO, JunkCategoryDef, StateDTO, TriggerType } from "@/lib/types";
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
  /** модалка выбора диска перед созданием правила (правило собирается в окне очистки) */
  const [pickOpen, setPickOpen] = useState(false);
  /** правила архивации этого диска для комбо «перед очисткой» */
  const [archiveRules, setArchiveRules] = useState<ArchiveRuleDTO[]>([]);
  /** быстрое создание архив-правила прямо из формы правила очистки */
  const [quickArchive, setQuickArchive] = useState({ open: false, name: "", sourcePath: "", targetPath: "", fileTypes: "*" });
  const [quickPicking, setQuickPicking] = useState<"" | "src" | "dst">("");

  // «Создать правило» с карточки диска: диск известен — окно очистки сразу с ним
  useEffect(() => {
    if (createDiskId) {
      openCleanupFor(createDiskId);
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

  useEffect(() => {
    if (!dialogOpen) return;
    let alive = true;
    fetchJson<ArchiveRuleDTO[]>("/api/archive-rules").then((d) => { if (alive && d) setArchiveRules(d); });
    return () => { alive = false; };
  }, [dialogOpen]);

  const loadRules = useCallback(async () => {
    const data = await fetchJson<CleanupRuleDTO[]>("/api/rules");
    if (data) setRules(data);
  }, []);

  useEffect(() => {
    loadRules();
  }, [loadRules]);

  /** Окно очистки для выбранного диска: отдельное окно Windows (как «Анализ места»),
      в веб-режиме — вкладка; правило пользователь собирает и сохраняет в нём. */
  const openCleanupFor = (diskId: string) => {
    const code = state.disks.find((d) => d.id === diskId)?.code ?? "";
    void fetchJsonOk("/api/app/cleanup", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ diskCode: code }),
    }).then((r) => {
      if (r === null) window.open(`/cleanup.html?disk=${encodeURIComponent(code)}`, "_blank", "noopener,noreferrer");
    });
  };

  const openCreate = () => {
    setEditing(null);
    setPickOpen(true);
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
      archiveRuleId: r.archiveRuleId ?? "",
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
        archiveRuleId: draft.archiveRuleId === "" ? null : draft.archiveRuleId,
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
            <Button id="btn-rule-create" onClick={openCreate}>
              <Plus className="h-4 w-4" />
              {t("Создать правило")}</Button>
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
        size="xl"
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
        {/* две колонки: слева «что чистим», справа «когда запускается» — влезает без прокрутки */}
        <div className="grid gap-x-6 gap-y-4 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]" id="rule-form-grid">
          {/* левая колонка: название, тип и цели правила */}
          <div className="min-w-0 space-y-4" id="rule-col-content">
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
                <FormField id="rule-path" label={t("Папка")} hint={t("Какая папка очищается. Для сетевых ресурсов используйте UNC-путь, например \\\\NAS-HOME\\Media\\Downloads")} hintId="rule-path-hint" htmlFor="rule-path-input">
                  <div className="flex items-center gap-2">
                    <Input id="rule-path-input" value={draft.path} onChange={(e) => setDraft({ ...draft, path: e.target.value.split(',').map((s) => s.trim()).filter(Boolean).join(',') })} placeholder={t("\\\\NAS-HOME\\Media\\Downloads или C:\\Temp,C:\\Logs")} className="font-mono text-xs" />
                    <Button id="rule-path-browse" variant="outline" size="icon" disabled={pickingPath} aria-label={t("Выбрать папку")} onClick={async () => { setPickingPath(true); try { const picked = await pickFolder(); if (picked) setDraft({ ...draft, path: picked }); } catch { toast({ title: t("Не удалось открыть диалог выбора папки"), variant: "destructive" }); } finally { setPickingPath(false); } }}>
                      {pickingPath ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
                    </Button>
                  </div>
                </FormField>

                {/* диск и возраст рядом — экономим высоту */}
                <div className="grid gap-4 sm:grid-cols-2" id="rule-disk-age">
                  <FormField id="rule-disk" label={t("Диск")} hint={t("«Все диски» — правило применяется к каждому тому")} hintId="rule-disk-hint">
                    <CustomSelect id="rule-disk-select" value={draft.diskId} onChange={(v) => setDraft({ ...draft, diskId: v })} options={diskOptions} ariaLabel={t("Диск правила")} />
                  </FormField>

                  <FormField id="rule-age" label={t("Возраст файлов, дней")} hint={t("Пусто — без ограничения по возрасту")} hintId="rule-age-hint" htmlFor="rule-age-input">
                    <Input id="rule-age-input" type="number" min={0} value={draft.olderThanDays} onChange={(e) => setDraft({ ...draft, olderThanDays: e.target.value })} placeholder={t("например 15")} />
                  </FormField>
                </div>

                <FormField id="rule-types" label={t("Типы файлов")} hint={t("Шаблоны вида *.zip. Пусто или * — удаляются все файлы в папке")} hintId="rule-types-hint">
                  <CustomMultiSelect id="rule-types-multiselect" value={draft.fileTypes} onChange={(v) => setDraft({ ...draft, fileTypes: v })} presets={TYPE_PRESETS} />
                </FormField>
              </>
            )}
          </div>

          {/* правая колонка: условие, расписание и переключатели */}
          <div className="min-w-0 space-y-4 lg:border-l lg:border-border lg:pl-6" id="rule-col-schedule">
            <FormField id="rule-trigger" label={t("Условие срабатывания")} hint={t("Когда правило запускается: по расписанию или при выходе диска за порог")} hintId="rule-trigger-hint">
              <CustomSelect id="rule-trigger-select" value={draft.triggerType} onChange={(v) => setDraft({ ...draft, triggerType: v as TriggerType })} options={triggerOptions} ariaLabel={t("Тип триггера")} />
            </FormField>

            {draft.triggerType === "schedule" && (
              <SchedulePicker
                idPrefix="rule"
                value={{ intervalHours: draft.intervalHours, scheduleDays: draft.scheduleDays, scheduleTime: draft.scheduleTime, mode: draft.scheduleMode }}
                onChange={(v) => setDraft({ ...draft, intervalHours: v.intervalHours, scheduleDays: v.scheduleDays, scheduleTime: v.scheduleTime, scheduleMode: v.mode })}
                intervalLabel={t("Интервал запуска, ч")}
                intervalHint={t("Как часто повторять очистку")}
              />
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

            {/* архивация перед очисткой: комбинация правил (по просьбе пользователя) */}
            <FormField id="rule-archive" label={t("Архивация перед очисткой")} hint={t("Перед удалением файлы сначала переносятся по выбранному правилу архивации. Список — правила этого диска.")} hintId="rule-archive-hint" htmlFor="rule-archive-select">
              <div className="flex items-center gap-2">
                <CustomSelect
                  id="rule-archive-select"
                  value={draft.archiveRuleId}
                  onChange={(v) => setDraft({ ...draft, archiveRuleId: v })}
                  options={[
                    { value: "", label: t("(без архивации)") },
                    ...archiveRules
                      .filter((a) => (a.deviceKey ?? "").toUpperCase() === draft.diskId.toUpperCase() || a.sourcePath.toUpperCase().startsWith(`${draft.diskId.toUpperCase()}:\\`))
                      .map((a) => ({ value: a.id, label: a.name })),
                  ]}
                />
                <Button id="rule-archive-add" variant="outline" size="icon" onClick={() => setQuickArchive({ open: true, name: "", sourcePath: draft.diskId ? `${draft.diskId.toUpperCase()}:\\` : "", targetPath: "", fileTypes: "*" })}>
                  <Plus className="h-4 w-4" />
                </Button>
              </div>
            </FormField>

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
        </div>
      </Dialog>
      {/* быстрое правило архивации: создать не выходя из формы очистки */}
      <Dialog
        open={quickArchive.open}
        onOpenChange={(o) => setQuickArchive((q) => ({ ...q, open: o }))}
        id="rule-quick-archive-dialog"
        testId="rule-quick-archive-dialog"
        closeId="btn-rule-quick-archive-close"
        title={t("Новое правило архивации")}
        description={t("Правило создаётся для этого диска; остальные настройки — во вкладке «Архивация».")}
        size="lg"
        footer={
          <div className="flex justify-end gap-2">
            <Button id="btn-rule-quick-archive-cancel" variant="outline" onClick={() => setQuickArchive((q) => ({ ...q, open: false }))}>{t("Отмена")}</Button>
            <Button
              id="btn-rule-quick-archive-save"
              onClick={async () => {
                if (!quickArchive.name.trim() || !quickArchive.sourcePath.trim() || !quickArchive.targetPath.trim()) {
                  toast({ title: t("Заполните имя, источник и назначение") });
                  return;
                }
                const res = await fetchJson<{ ok?: boolean; id?: string; error?: string }>("/api/archive-rules", {
                  method: "POST",
                  headers: { "Content-Type": "application/json" },
                  body: JSON.stringify({
                    name: quickArchive.name.trim(),
                    sourcePath: quickArchive.sourcePath.trim(),
                    targetPath: quickArchive.targetPath.trim(),
                    fileTypes: quickArchive.fileTypes.trim() || "*",
                    deviceKey: draft.diskId,
                    enabled: true,
                  }),
                });
                if (!res?.ok || !res.id) {
                  toast({ title: res?.error ?? t("Ошибка создания правила архивации") });
                  return;
                }
                const id = res.id;
                setArchiveRules((prev) => [...prev, {
                  id,
                  name: quickArchive.name.trim(),
                  sourcePath: quickArchive.sourcePath,
                  targetPath: quickArchive.targetPath,
                  fileTypes: quickArchive.fileTypes || "*",
                  deviceKey: draft.diskId,
                  enabled: true,
                } as ArchiveRuleDTO]);
                setDraft((d) => ({ ...d, archiveRuleId: id }));
                setQuickArchive((q) => ({ ...q, open: false }));
                toast({ title: t("Правило архивации создано") });
              }}
            >
              {t("Создать")}
            </Button>
          </div>
        }
      >
        <div className="space-y-3">
          <FormField id="quick-archive-name" label={t("Название")} htmlFor="rule-archive-name">
            <Input id="rule-archive-name" value={quickArchive.name} onChange={(e) => setQuickArchive((q) => ({ ...q, name: e.target.value }))} />
          </FormField>
          <FormField id="quick-archive-source" label={t("Откуда архивировать")} htmlFor="rule-archive-src">
            <div className="flex gap-2">
              <Input id="rule-archive-src" value={quickArchive.sourcePath} onChange={(e) => setQuickArchive((q) => ({ ...q, sourcePath: e.target.value }))} />
              <Button id="rule-archive-src-browse" variant="outline" size="icon" disabled={quickPicking !== ""} onClick={async () => { setQuickPicking("src"); try { const p = await pickFolder(); if (p) setQuickArchive((q) => ({ ...q, sourcePath: p })); } catch { toast({ title: t("Не удалось открыть диалог выбора папки"), variant: "destructive" }); } finally { setQuickPicking(""); } }}><FolderOpen className="h-4 w-4" /></Button>
            </div>
          </FormField>
          <FormField id="quick-archive-target" label={t("Куда архивировать")} htmlFor="rule-archive-dst">
            <div className="flex gap-2">
              <Input id="rule-archive-dst" value={quickArchive.targetPath} onChange={(e) => setQuickArchive((q) => ({ ...q, targetPath: e.target.value }))} />
              <Button id="rule-archive-dst-browse" variant="outline" size="icon" disabled={quickPicking !== ""} onClick={async () => { setQuickPicking("dst"); try { const p = await pickFolder(); if (p) setQuickArchive((q) => ({ ...q, targetPath: p })); } catch { toast({ title: t("Не удалось открыть диалог выбора папки"), variant: "destructive" }); } finally { setQuickPicking(""); } }}><FolderOpen className="h-4 w-4" /></Button>
            </div>
          </FormField>
          <FormField id="quick-archive-types" label={t("Типы файлов")} hint={t("Например: *.docx, *.xlsx или * — все файлы")} hintId="quick-archive-types-hint" htmlFor="rule-archive-types-input">
            <Input id="rule-archive-types-input" value={quickArchive.fileTypes} onChange={(e) => setQuickArchive((q) => ({ ...q, fileTypes: e.target.value }))} />
          </FormField>
        </div>
      </Dialog>

      {/* выбор диска перед созданием правила: сначала модалка, затем открывается
          окно очистки с выбранным диском — правило собирается и сохраняется там */}
      <Dialog
        open={pickOpen}
        onOpenChange={setPickOpen}
        id="rule-pick-disk"
        title={t("Выберите диск для правила")}
        description={t("Окно очистки откроется с выбранным диском")}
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
              onClick={() => { setPickOpen(false); openCleanupFor(d.id); }}
            >
              <DiskIcon kind={d.kind} className="h-4 w-4 shrink-0 text-info" />
              <span className="min-w-0 flex-1 truncate text-sm">{d.name || d.code}</span>
              <span className="shrink-0 text-xs text-muted-foreground">{d.code}</span>
            </button>
          ))}
        </div>
      </Dialog>
    </div>
  );
}
