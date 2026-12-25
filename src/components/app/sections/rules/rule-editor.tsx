"use client";

// Редактор правила очистки: единая модалка (EditorDialog) —
// слева содержимое вкладки, справа меню вкладок и общие настройки правила.

import { t } from "@/lib/i18n";

import { useEffect, useRef, useState } from "react";
import { Archive, FileText, FolderOpen, SlidersHorizontal, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Checkbox } from "@/components/ui/checkbox";
import { cn } from "@/lib/utils";
import { fetchJson, pickFolder } from "@/lib/client-api";
import { RULE_TYPE_PRESETS } from "@/lib/presets";
import { fmtBytes } from "@/lib/format";
import { CustomMultiSelect } from "../../custom-tooltip";
import { CustomSelect } from "../../custom-select";
import { EditorDialog } from "../../editor-dialog";
import { SchedulePicker } from "../../schedule-fields";
import { DiskIcon, FormField, Panel, Spinner, SwitchRow, toneText, usageLevel, TRIGGER_META } from "../../ui-kit";
import { emptyDraft, kindLabel, RULE_KINDS, RuleDraft } from "./helpers";
import type { CleanupRuleDTO, JunkCategoryDef, StateDTO, TriggerType } from "@/lib/types";

interface RuleEditorDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  state: StateDTO;
  /** правило для правки; null — создание нового */
  editing: CleanupRuleDTO | null;
  /** диск, с которого открыли форму: черновик сразу привязывается к нему */
  presetDiskId?: string | null;
  /** перезагрузка общего состояния после сохранения */
  refresh: () => Promise<void>;
  /** перезагрузка списка правил раздела после сохранения */
  onSaved?: () => Promise<void> | void;
}

interface ExtStat {
  ext: string;
  bytes: number;
  files: number;
}

type RuleTab = "main" | "trigger" | "archive";

/** Нормализуем расширение к виду «zip» (без точки и звёздочки). */
const normExt = (raw: string) => raw.trim().toLowerCase().replace(/^\*\.?/, "").replace(/^\.+/, "");

/** DTO хранит «*.zip,*.rar» или «*»; в UI показываем «zip, rar» (пусто — все файлы). */
function parseFileTypes(raw: string | undefined): string[] {
  if (!raw) return [];
  return Array.from(
    new Set(
      raw
        .split(",")
        .map(normExt)
        .filter((x) => x && x !== "*"),
    ),
  );
}

export function RuleEditorDialog({ open, onOpenChange, state, editing, presetDiskId, refresh, onSaved }: RuleEditorDialogProps) {
  const [draft, setDraft] = useState<RuleDraft>(emptyDraft);
  const [saving, setSaving] = useState(false);
  const [tab, setTab] = useState<RuleTab>("main");
  /** открыт ли нативный диалог выбора папки (кнопка «Обзор» у поля «Папка») */
  const [pickingPath, setPickingPath] = useState(false);
  /** выбор папки для архивации */
  const [pickingArchive, setPickingArchive] = useState(false);
  const [junkDefs, setJunkDefs] = useState<JunkCategoryDef[]>([]);
  /** подсветка поля имени в заголовке, если имя не указано */
  const [nameError, setNameError] = useState(false);
  /** типы файлов в выбранной папке (крупные слева) */
  const [folderTypes, setFolderTypes] = useState<ExtStat[]>([]);
  const [folderScanBusy, setFolderScanBusy] = useState(false);
  const scanSeq = useRef(0);
  /** размеры категорий мусора на выбранном диске (для оценки «Удалось бы освободить») */
  const [junkScan, setJunkScan] = useState<Record<string, number>>({});
  const [junkScanBusy, setJunkScanBusy] = useState(false);

  useEffect(() => {
    fetchJson<JunkCategoryDef[]>("/api/junk/categories").then((d) => d && setJunkDefs(d));
  }, []);

  // при открытии готовим черновик: правка существующего или новый с диском-источником
  useEffect(() => {
    if (!open) return;
    setNameError(false);
    setFolderTypes([]);
    setTab("main");
    if (editing) {
      setDraft({
        name: editing.name,
        kind: editing.kind ?? "files",
        diskIds: editing.diskIds?.length ? editing.diskIds : [],
        junkCategories: editing.junkCategories ?? [],
        diskId: editing.diskId ?? "",
        path: editing.path,
        fileTypes: parseFileTypes(editing.fileTypes),
        olderThanDays: editing.olderThanDays?.toString() ?? "",
        triggerType: editing.triggerType,
        intervalHours: editing.intervalHours?.toString() ?? "24",
        usagePercent: editing.usagePercent?.toString() ?? "85",
        freeSpaceMb: editing.freeSpaceMb?.toString() ?? "20480",
        includeSubfolders: editing.includeSubfolders,
        deleteEmptyFolders: editing.deleteEmptyFolders,
        enabled: editing.enabled,
        scheduleDays: editing.scheduleDays ?? [],
        scheduleTime: editing.scheduleTime ?? "",
        scheduleMode: (editing.scheduleTime ?? "") !== "" ? "time" : "interval",
        archiveRuleId: "",
        archiveEnabled: editing.archiveEnabled ?? false,
        archivePath: editing.archivePath ?? "",
        archiveFormat: editing.archiveFormat === "copy" ? "copy" : "zip",
        archiveLevel: String(editing.archiveLevel ?? 6),
        archiveKeep: String(editing.archiveKeep ?? 5),
      });
    } else {
      setDraft({
        ...emptyDraft,
        diskId: presetDiskId ?? "",
        diskIds: presetDiskId ? [presetDiskId] : [],
      });
    }
  }, [open, editing, presetDiskId]);

  const firstPath = draft.path.split(",").map((s) => s.trim()).find(Boolean) ?? "";

  const scanFolder = async (p: string) => {
    if (!p) {
      setFolderTypes([]);
      return;
    }
    const seq = ++scanSeq.current;
    setFolderScanBusy(true);
    try {
      const res = await fetchJson<{ exts?: ExtStat[] }>("/api/space/exts-dir", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ path: p }),
      });
      if (seq === scanSeq.current) setFolderTypes(Array.isArray(res?.exts) ? res.exts : []);
    } catch {
      if (seq === scanSeq.current) setFolderTypes([]);
    } finally {
      if (seq === scanSeq.current) setFolderScanBusy(false);
    }
  };

  // типы файлов в папке подтягиваем при изменении пути (с небольшой задержкой)
  useEffect(() => {
    if (!open || draft.kind !== "files" || !firstPath) {
      scanSeq.current += 1;
      setFolderTypes([]);
      setFolderScanBusy(false);
      return;
    }
    const id = setTimeout(() => void scanFolder(firstPath), 600);
    return () => clearTimeout(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, draft.kind, firstPath]);

  // оценка «Системного мусора»: сканируем единственный выбранный диск и берём размеры категорий
  const junkDiskId = draft.kind === "junk" ? (draft.diskIds.length === 1 ? draft.diskIds[0] : "") : "";
  useEffect(() => {
    if (!open || !junkDiskId) {
      setJunkScan({});
      return;
    }
    let alive = true;
    setJunkScanBusy(true);
    const id = setTimeout(async () => {
      try {
        const res = await fetchJson<{ categories?: { categoryId: string; bytes: number }[] }>("/api/cleanup/scan", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskIds: [junkDiskId], scope: "disks", jobId: crypto.randomUUID() }),
        });
        const cats = Array.isArray(res?.categories) ? res.categories : [];
        if (alive) setJunkScan(Object.fromEntries(cats.map((c) => [c.categoryId, c.bytes])));
      } catch {
        if (alive) setJunkScan({});
      } finally {
        if (alive) setJunkScanBusy(false);
      }
    }, 500);
    return () => {
      alive = false;
      clearTimeout(id);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, junkDiskId]);

  const save = async () => {
    if (!draft.name.trim()) {
      setNameError(true);
      toast({ title: t("Имя не указано"), description: t("Введите имя правила — оно отображается в заголовке"), variant: "destructive" });
      return;
    }
    if (draft.kind === "files" && !draft.path.trim()) {
      toast({ title: t("Укажите папку"), variant: "destructive" });
      return;
    }
    if (draft.kind === "files" && draft.archiveEnabled && !draft.archivePath.trim()) {
      toast({ title: t("Укажите папку для архива"), variant: "destructive" });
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
        name: draft.name.trim(),
        kind: draft.kind,
        diskIds: isFiles ? [] : draft.diskIds,
        junkCategories: draft.kind === "junk" ? draft.junkCategories : [],
        diskId: isFiles ? draft.diskId || null : null,
        path: isFiles ? draft.path : "*",
        fileTypes: isFiles && draft.fileTypes.length ? draft.fileTypes.map((e) => `*.${e}`).join(",") : "*",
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
        archiveEnabled: isFiles ? draft.archiveEnabled : false,
        archivePath: isFiles && draft.archiveEnabled ? draft.archivePath.trim() : "",
        archiveFormat: draft.archiveFormat === "copy" ? "copy" : "zip",
        archiveLevel: Math.max(0, Math.min(9, Number(draft.archiveLevel) || 0)),
        archiveKeep: Math.max(0, Number(draft.archiveKeep) || 0),
      };
      const res = await fetchJson<{ ok?: boolean; error?: string }>(editing ? `/api/rules/${editing.id}` : "/api/rules", {
        method: editing ? "PUT" : "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      if (!res || res.error) throw new Error(res?.error ?? t("Ошибка сохранения"));
      toast({ title: editing ? t("Правило обновлено") : t("Правило создано"), description: t("«{v1}»: {v2}", { v1: draft.name, v2: isFiles ? draft.path : kindLabel(draft.kind) }) });
      onOpenChange(false);
      await refresh();
      await onSaved?.();
    } catch (e) {
      toast({ title: t("Ошибка"), description: e instanceof Error ? e.message : t("Не удалось сохранить правило"), variant: "destructive" });
    } finally {
      setSaving(false);
    }
  };

  const triggerOptions = (Object.keys(TRIGGER_META) as TriggerType[]).map((trg) => ({
    value: trg,
    label: TRIGGER_META[trg].label,
    hint: trg === "schedule" ? t("каждые N часов") : trg === "usage" ? t("занятость ≥ N%") : trg === "freespace" ? t("свободно < N МБ") : t("запуск из панели"),
    icon: TRIGGER_META[trg].icon,
  }));

  // один выбранный диск — для карточки занятости: files смотрит на diskId, остальное — на единственный отмеченный
  const singleDiskId = draft.kind === "files" ? draft.diskId : draft.diskIds.length === 1 ? draft.diskIds[0] : "";
  const singleDisk = singleDiskId ? state.disks.find((d) => d.id === singleDiskId) : undefined;

  // оценка освобождаемого места: files — по выбранным типам в папке, junk — по отмеченным категориям
  const junkFreed: number | null =
    draft.kind === "junk" && draft.junkCategories.length > 0
      ? draft.junkCategories.reduce((s, c) => s + (junkScan[c] ?? 0), 0)
      : null;
  const freedBytes: number | null =
    draft.kind === "files" && folderTypes.length > 0
      ? folderTypes
          .filter((f) => draft.fileTypes.length === 0 || draft.fileTypes.includes(normExt(f.ext)))
          .reduce((s, f) => s + f.bytes, 0)
      : junkFreed;
  const usagePct = singleDisk ? Math.min(100, Math.max(0, singleDisk.usagePercent)) : 0;
  const freedPct = singleDisk && freedBytes !== null && singleDisk.totalBytes > 0 ? Math.min(usagePct, (freedBytes / singleDisk.totalBytes) * 100) : 0;
  // категории мусора, доступные для правила (без сетевых и корзины)
  const junkList = junkDefs.filter((c) => !c.networkOnly && c.id !== "recycle-bin");

  return (
    <EditorDialog
      open={open}
      onOpenChange={onOpenChange}
      id="rule-dialog"
      closeId="btn-rule-dialog-close"
      busy={saving}
      name={draft.name}
      nameInputId="rule-name-input"
      nameAriaLabel={t("Название правила")}
      namePlaceholder={editing ? t("Название правила") : t("Новое правило очистки")}
      nameError={nameError}
      onNameChange={(v) => {
        setDraft((d) => ({ ...d, name: v }));
        if (nameError && v.trim()) setNameError(false);
      }}
      tabs={[
        { id: "main", label: "Что чистим", icon: <FileText /> },
        { id: "trigger", label: "Условия запуска", icon: <SlidersHorizontal /> },
        { id: "archive", label: "Архивация", icon: <Archive /> },
      ]}
      activeTab={tab}
      onTabChange={(v) => setTab(v as RuleTab)}
      sidebar={
        <div className="space-y-1.5" id="rule-flags">
          <div className="px-1 pb-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">{t("Настройки правила")}</div>
          {draft.kind === "files" && (
            <>
              <SwitchRow id="rule-subfolders" mutedLabel label={t("Включая вложенные папки")} checked={draft.includeSubfolders} onChange={(v) => setDraft({ ...draft, includeSubfolders: v })} />
              <SwitchRow id="rule-empty-folders" mutedLabel label={t("Удалять пустые папки после очистки")} checked={draft.deleteEmptyFolders} onChange={(v) => setDraft({ ...draft, deleteEmptyFolders: v })} />
            </>
          )}
          <SwitchRow id="rule-enabled" mutedLabel label={t("Правило включено")} checked={draft.enabled} onChange={(v) => setDraft({ ...draft, enabled: v })} />
        </div>
      }
      footer={
        <div className="flex justify-end gap-2">
          <Button id="btn-rule-cancel" variant="outline" onClick={() => onOpenChange(false)}>
            {t("Отмена")}
          </Button>
          <Button id="btn-rule-save" onClick={save} disabled={saving}>
            {saving && <Spinner className="h-4 w-4" />}
            {editing ? t("Сохранить") : t("Создать")}
          </Button>
        </div>
      }
    >
      {tab === "main" && (
        <div className="min-w-0 space-y-3" id="rule-col-content">
          <FormField id="rule-kind" label={t("Что делает правило")}>
            <div className="grid gap-2 sm:grid-cols-2" id="rule-kind-options">
              {RULE_KINDS.filter((k) => k.value !== "duplicates").map((k) => {
                const on = draft.kind === k.value;
                const Icon = k.value === "junk" ? Trash2 : FolderOpen;
                return (
                  <button
                    key={k.value}
                    type="button"
                    id={`rule-kind-${k.value}`}
                    aria-pressed={on}
                    onClick={() => setDraft({ ...draft, kind: k.value })}
                    className={cn(
                      "flex w-full items-start gap-2.5 rounded-lg border px-2.5 py-2 text-left transition-colors",
                      on ? "border-success/50 bg-success/10" : "border-border bg-muted/30 hover:bg-accent",
                    )}
                  >
                    <Icon className={cn("mt-0.5 h-4 w-4 shrink-0", on ? "text-success" : "text-muted-foreground")} />
                    <span className="min-w-0">
                      <span className="block text-xs font-semibold leading-tight">{t(k.label)}</span>
                      <span className="mt-0.5 block text-[11px] font-normal leading-snug text-muted-foreground">{t(k.hint)}</span>
                    </span>
                  </button>
                );
              })}
            </div>
          </FormField>

          {singleDisk && (
            <div className="flex items-center gap-2 rounded-lg border border-border bg-muted/30 px-2.5 py-1.5 text-xs" id="rule-target-disk">
              <DiskIcon kind={singleDisk.kind} driveType={singleDisk.driveType} virtual={singleDisk.virtualDisk} className="h-4 w-4 shrink-0" />
              <span className="min-w-0 truncate font-medium">{singleDisk.name || singleDisk.code}</span>
              <span className="ml-auto shrink-0 text-[11px] tabular-nums text-muted-foreground">
                {fmtBytes(singleDisk.freeBytes, 1)} {t("свободно")}
              </span>
            </div>
          )}

          {draft.kind === "junk" && (
            <FormField id="rule-junk-cats" label={t("Категории мусора")} hint={t("Отметьте, что удалять. Если ничего не отмечено — безопасный набор: временные файлы, кэши и старые загрузки, без корзины")} hintId="rule-junk-cats-hint">
              <div className="mb-1.5 flex items-center justify-between gap-2 text-[11px] text-muted-foreground" id="rule-junk-cats-bar">
                <span id="rule-junk-cats-count">{t("Выбрано: {n}", { n: `${draft.junkCategories.length} / ${junkList.length}` })}</span>
                {draft.junkCategories.length > 0 && (
                  <button
                    type="button"
                    id="rule-junk-cats-clear"
                    className="shrink-0 font-medium text-success hover:underline"
                    onClick={() => setDraft({ ...draft, junkCategories: [] })}
                  >
                    {t("Снять выделение")}
                  </button>
                )}
              </div>
              <div className="grid max-h-64 gap-1 overflow-y-auto pr-1 [scrollbar-width:thin]" id="rule-junk-cats-list">
                {junkList.map((c) => {
                  const on = draft.junkCategories.includes(c.id);
                  return (
                    <label
                      key={c.id}
                      className={cn(
                        "flex cursor-pointer items-start gap-2 rounded-md border px-2 py-1 text-xs transition-colors",
                        on ? "border-success/40 bg-success/10" : "border-border bg-muted/30 hover:bg-accent/40",
                      )}
                    >
                      <Checkbox
                        id={`rule-junk-check-${c.id}`}
                        checked={on}
                        onCheckedChange={(v) => setDraft({ ...draft, junkCategories: v === true ? [...draft.junkCategories, c.id] : draft.junkCategories.filter((x) => x !== c.id) })}
                        className="mt-0.5"
                      />
                      <span className="min-w-0">
                        <span className="block font-medium">{t(c.label)}</span>
                        <span className="block truncate font-mono text-[10px] text-muted-foreground">{c.path}</span>
                      </span>
                    </label>
                  );
                })}
              </div>
            </FormField>
          )}

          {draft.kind === "duplicates" && (
            <div className="rounded-lg border border-dashed border-border bg-muted/30 px-3 py-2 text-[11px] text-muted-foreground" id="rule-duplicates-hint">
              {t("Правило удаляет дубликаты файлов на выбранных дисках. Настройки типов и папок не требуются.")}
            </div>
          )}

          {draft.kind === "files" && (
            <>
              <FormField id="rule-path" label={t("Папка")} hint={t("Какая папка очищается. Для сетевых ресурсов используйте UNC-путь, например \\\\NAS-HOME\\Media\\Downloads")} hintId="rule-path-hint" htmlFor="rule-path-input">
                <div className="flex items-center gap-1.5">
                  <Input
                    id="rule-path-input"
                    value={draft.path}
                    onChange={(e) => setDraft({ ...draft, path: e.target.value })}
                    placeholder={t("\\\\NAS-HOME\\Media\\Downloads или C:\\Temp,C:\\Logs")}
                    className="h-8 font-mono text-[11px]"
                  />
                  <Button
                    id="rule-path-browse"
                    variant="outline"
                    size="icon"
                    disabled={pickingPath}
                    aria-label={t("Выбрать папку")}
                    className="h-8 w-8 shrink-0"
                    onClick={async () => {
                      setPickingPath(true);
                      try {
                        const picked = await pickFolder();
                        if (picked) setDraft({ ...draft, path: picked });
                      } catch {
                        toast({ title: t("Не удалось открыть диалог выбора папки"), variant: "destructive" });
                      } finally {
                        setPickingPath(false);
                      }
                    }}
                  >
                    {pickingPath ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
                  </Button>
                </div>
              </FormField>

              <div className="grid gap-2 sm:grid-cols-2" id="rule-disk-age">
                <FormField id="rule-age" label={t("Возраст файлов, дней")} hint={t("Пусто — без ограничения по возрасту")} hintId="rule-age-hint" htmlFor="rule-age-input">
                  <Input id="rule-age-input" type="number" min={0} value={draft.olderThanDays} onChange={(e) => setDraft({ ...draft, olderThanDays: e.target.value })} placeholder={t("например 15")} className="h-8" />
                </FormField>
              </div>

              <FormField id="rule-types" label={t("Типы файлов")} hint={t("Расширения без точки через запятую: zip, rar, 7z. Пусто — все файлы")} hintId="rule-types-hint">
                <CustomMultiSelect
                  id="rule-types-multiselect"
                  value={draft.fileTypes}
                  onChange={(v) => setDraft({ ...draft, fileTypes: v })}
                  presets={RULE_TYPE_PRESETS}
                  plainExts
                  emptyLabel={t("Все файлы")}
                  folderTypes={folderTypes}
                  folderScanBusy={folderScanBusy}
                  onScanFolder={() => void scanFolder(firstPath)}
                  scanFolderDisabled={!firstPath}
                />
                {folderTypes.length === 0 && firstPath && !folderScanBusy && (
                  <div className="mt-1 text-[11px] text-muted-foreground" id="rule-folder-types-empty">
                    {t("В папке не найдено файлов для оценки")}
                  </div>
                )}
              </FormField>
            </>
          )}
        </div>
      )}

      {tab === "trigger" && (
        <div className="min-w-0 space-y-3" id="rule-col-schedule">
          {singleDisk && (
            <div className="rounded-xl border border-border bg-gradient-to-br from-info/10 via-transparent to-success/10 p-3" id="rule-disk-usage-card">
              <div className="flex items-baseline gap-2">
                <span className={cn("text-xl font-semibold leading-none tracking-tight tabular-nums", toneText[usageLevel(singleDisk.usagePercent)])}>{Math.round(singleDisk.usagePercent)} %</span>
                <span className="min-w-0 truncate text-[11px] font-medium">{singleDisk.name || singleDisk.code}</span>
              </div>
              <div className="relative mt-2 h-3.5 w-full overflow-hidden rounded-md bg-muted" id="rule-usage-bar">
                <div className="absolute inset-y-0 left-0 bg-success" style={{ width: `${usagePct}%` }} />
                {freedPct > 0 && (
                  <div
                    id="rule-usage-bar-freed"
                    className="pointer-events-none absolute inset-y-0 opacity-80"
                    style={{
                      left: `${Math.max(0, usagePct - freedPct)}%`,
                      width: `${freedPct}%`,
                      backgroundImage: "repeating-linear-gradient(135deg, var(--background) 0 4px, transparent 4px 8px)",
                    }}
                  />
                )}
              </div>
              <div className="mt-2 space-y-0.5 text-[11px]">
                <div className="flex justify-between gap-2">
                  <span>{t("Удалось бы освободить")}</span>
                  <span className="font-semibold tabular-nums" id="rule-usage-freed-value">
                    {draft.kind === "files"
                      ? folderScanBusy
                        ? t("считаем…")
                        : freedBytes !== null
                          ? fmtBytes(freedBytes)
                          : "—"
                      : draft.kind === "junk"
                        ? junkScanBusy
                          ? t("считаем…")
                          : junkFreed !== null
                            ? fmtBytes(junkFreed)
                            : "—"
                        : "—"}
                  </span>
                </div>
                <div className="flex justify-between gap-2">
                  <span>{t("Занято")}</span>
                  <span className="tabular-nums">{fmtBytes(singleDisk.totalBytes - singleDisk.freeBytes)}</span>
                </div>
                <div className="flex justify-between gap-2">
                  <span>{t("Свободно")}</span>
                  <span className="tabular-nums">{fmtBytes(singleDisk.freeBytes)}</span>
                </div>
              </div>
            </div>
          )}

          <Panel id="rule-trigger-conditions" title={t("Условия срабатывания")} className="border-border/70 p-3">
            <div className="space-y-2.5">
              <FormField id="rule-trigger" label={t("Когда запускать")}>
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
                  <Input id="rule-usage-input" type="number" min={1} max={99} value={draft.usagePercent} onChange={(e) => setDraft({ ...draft, usagePercent: e.target.value })} className="h-8" />
                </FormField>
              )}
              {draft.triggerType === "freespace" && (
                <FormField id="rule-freespace" label={t("Запуск при остатке <, МБ")} hint={t("Например 20480 МБ = 20 ГБ")} hintId="rule-freespace-hint" htmlFor="rule-freespace-input">
                  <Input id="rule-freespace-input" type="number" min={1} value={draft.freeSpaceMb} onChange={(e) => setDraft({ ...draft, freeSpaceMb: e.target.value })} className="h-8" />
                </FormField>
              )}
              {draft.triggerType === "manual" && (
                <div className="rounded-lg border border-dashed border-border bg-muted/30 px-2.5 py-1.5 text-[11px] text-muted-foreground" id="rule-manual-hint">
                  {t("Правило будет запускаться только вручную — кнопкой «Запустить» в карточке.")}
                </div>
              )}
            </div>
          </Panel>
        </div>
      )}

      {tab === "archive" && (
        <div className="min-w-0 space-y-3" id="rule-col-archive">
          {draft.kind === "files" ? (
            <Panel id="rule-archive" title={t("Архивация перед удалением")} className="border-border/70 p-3">
              <div className="space-y-2.5">
                <SwitchRow
                  id="rule-archive-enabled"
                  mutedLabel
                  label={t("Архивировать файлы перед удалением")}
                  checked={draft.archiveEnabled}
                  onChange={(v) => setDraft({ ...draft, archiveEnabled: v })}
                />
                {draft.archiveEnabled && (
                  <>
                    <FormField id="rule-archive-path" label={t("Куда архивировать")} hint={t("Папка для архивов. Для ZIP можно указать полный путь к файлу .zip")} hintId="rule-archive-path-hint" htmlFor="rule-archive-path-input">
                      <div className="flex items-center gap-1.5">
                        <Input
                          id="rule-archive-path-input"
                          value={draft.archivePath}
                          onChange={(e) => setDraft({ ...draft, archivePath: e.target.value })}
                          placeholder={t("D:\\Archive")}
                          className="h-8 font-mono text-[11px]"
                        />
                        <Button
                          id="rule-archive-path-browse"
                          variant="outline"
                          size="icon"
                          disabled={pickingArchive}
                          aria-label={t("Выбрать папку для архива")}
                          className="h-8 w-8 shrink-0"
                          onClick={async () => {
                            setPickingArchive(true);
                            try {
                              const picked = await pickFolder();
                              if (picked) setDraft({ ...draft, archivePath: picked });
                            } catch {
                              toast({ title: t("Не удалось открыть диалог выбора папки"), variant: "destructive" });
                            } finally {
                              setPickingArchive(false);
                            }
                          }}
                        >
                          {pickingArchive ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
                        </Button>
                      </div>
                    </FormField>
                    <FormField
                      id="rule-archive-format"
                      label={t("Формат")}
                      hint={t("Доступны ZIP и копия без сжатия. RAR и 7z требуют внешних архиваторов и пока не поддерживаются.")}
                      hintId="rule-archive-format-hint"
                    >
                      <CustomSelect
                        id="rule-archive-format-select"
                        value={draft.archiveFormat}
                        onChange={(v) => setDraft({ ...draft, archiveFormat: v })}
                        options={[
                          { value: "zip", label: t("ZIP-архив") },
                          { value: "copy", label: t("Без сжатия (копия в папку)") },
                        ]}
                        ariaLabel={t("Формат архива")}
                      />
                    </FormField>
                    <div className="grid gap-2 sm:grid-cols-2">
                      {draft.archiveFormat === "zip" && (
                        <FormField id="rule-archive-level" label={t("Степень сжатия (0–9)")} hint={t("0 — без сжатия, 9 — максимальное")} hintId="rule-archive-level-hint" htmlFor="rule-archive-level-input">
                          <Input
                            id="rule-archive-level-input"
                            type="number"
                            min={0}
                            max={9}
                            value={draft.archiveLevel}
                            onChange={(e) => setDraft({ ...draft, archiveLevel: e.target.value })}
                            className="h-8"
                          />
                        </FormField>
                      )}
                      <FormField id="rule-archive-keep" label={t("Сколько архивов хранить")} hint={t("0 — хранить все")} hintId="rule-archive-keep-hint" htmlFor="rule-archive-keep-input">
                        <Input
                          id="rule-archive-keep-input"
                          type="number"
                          min={0}
                          value={draft.archiveKeep}
                          onChange={(e) => setDraft({ ...draft, archiveKeep: e.target.value })}
                          className="h-8"
                        />
                      </FormField>
                    </div>
                  </>
                )}
              </div>
            </Panel>
          ) : (
            <div className="rounded-lg border border-dashed border-border bg-muted/30 px-3 py-2 text-[11px] text-muted-foreground" id="rule-archive-unavailable">
              {t("Встроенная архивация доступна только для правила «Файлы».")}
            </div>
          )}
        </div>
      )}
    </EditorDialog>
  );
}
