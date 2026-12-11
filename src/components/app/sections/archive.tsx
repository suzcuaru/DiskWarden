"use client";

import { t, plural } from "@/lib/i18n";

import { useCallback, useEffect, useState } from "react";
import { ArrowRight, Check, Copy, Download, Eye, FileText, FolderOpen, FolderTree, Pencil, Play, Plus, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { fmtAgo, fmtBytes, monthNameRu } from "@/lib/format";
import { fetchJson, pickFolder } from "@/lib/client-api";
import { ARCHIVE_TYPE_PRESETS } from "@/lib/presets";
import { Badge, ConfirmOverlay, Dialog, EmptyState, FormField, LoadingRows, PageHeader, Panel, Spinner, StatTile, SwitchRow } from "../ui-kit";
import { CustomMultiSelect } from "../custom-tooltip";
import { CustomSelect } from "../custom-select";
import { daysLabel, ScheduleMode, SchedulePicker } from "../schedule-fields";
import type { ArchivePreviewDTO, ArchiveRuleDTO, ArchiveRunResultDTO, StateDTO } from "@/lib/types";

interface ArchiveDraft {
  name: string;
  sourcePath: string;
  targetPath: string;
  fileTypes: string[];
  dateSource: "created" | "moved";
  intervalHours: string;
  /** дни недели 0=Пн..6=Вс; пусто — каждый день */
  scheduleDays: number[];
  /** «ЧЧ:ММ» или "" — по интервалу */
  scheduleTime: string;
  /** способ запуска: интервал, дни+время или подключение устройства */
  scheduleMode: ScheduleMode;
  /** disk.id устройства для запуска «при подключении»; пусто — любое съёмное */
  deviceKey: string;
  /** что делать с исходниками: переместить / оставить / удалить после копирования */
  originalAction: "move" | "keep" | "delete";
  enabled: boolean;
}

const emptyDraft: ArchiveDraft = {
  name: "",
  sourcePath: "",
  targetPath: "",
  fileTypes: ["*.zip"],
  dateSource: "created",
  intervalHours: "24",
  scheduleDays: [],
  scheduleTime: "",
  scheduleMode: "interval",
  deviceKey: "",
  originalAction: "move",
  enabled: true,
};

interface ArchiveSectionProps {
  state: StateDTO;
  refresh: () => Promise<void>;
}

type PreviewTab = "global" | "year" | "month" | "day";

export function ArchiveSection({ state, refresh }: ArchiveSectionProps) {
  const [rules, setRules] = useState<ArchiveRuleDTO[] | null>(null);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [editing, setEditing] = useState<ArchiveRuleDTO | null>(null);
  const [draft, setDraft] = useState<ArchiveDraft>(emptyDraft);
  const [saving, setSaving] = useState(false);
  const [runningId, setRunningId] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ArchiveRuleDTO | null>(null);

  const [previewId, setPreviewId] = useState<string | null>(null);
  const [preview, setPreview] = useState<ArchivePreviewDTO | null>(null);
  const [previewTab, setPreviewTab] = useState<PreviewTab>("global");
  const [copied, setCopied] = useState(false);
  /** какое поле пути ждёт нативный диалог выбора папки: source | target */
  const [pickingField, setPickingField] = useState<"source" | "target" | null>(null);

  const [runResult, setRunResult] = useState<{ ruleName: string; result: ArchiveRunResultDTO } | null>(null);

  // флешки и MTP-устройства — кандидаты для триггера «при подключении»
  const connectDevices = state.disks.filter((d) => d.kind === "portable" || d.driveType === "removable");

  const loadRules = useCallback(async () => {
    const data = await fetchJson<ArchiveRuleDTO[]>("/api/archive-rules");
    if (data) setRules(data);
  }, []);

  useEffect(() => {
    loadRules();
  }, [loadRules]);

  const openCreate = () => {
    setEditing(null);
    setDraft(emptyDraft);
    setDialogOpen(true);
  };

  const openEdit = (r: ArchiveRuleDTO) => {
    setEditing(r);
    setDraft({
      name: r.name,
      sourcePath: r.sourcePath,
      targetPath: r.targetPath,
      fileTypes: r.fileTypes === "*" ? ["*"] : r.fileTypes.split(",").map((s) => s.trim()).filter(Boolean),
      dateSource: r.dateSource,
      intervalHours: String(r.intervalHours),
      scheduleDays: r.scheduleDays ?? [],
      scheduleTime: r.scheduleTime ?? "",
      scheduleMode: r.triggerType === "onconnect" ? "onconnect" : (r.scheduleTime ?? "") !== "" ? "time" : "interval",
      deviceKey: r.deviceKey ?? "",
      originalAction: r.originalAction ?? "move",
      enabled: r.enabled,
    });
    setDialogOpen(true);
  };

  const save = async () => {
    if (!draft.name.trim() || !draft.targetPath.trim() || (draft.scheduleMode !== "onconnect" && !draft.sourcePath.trim())) {
      toast({ title: t("Заполните название, приёмник и источник (кроме запуска при подключении)"), variant: "destructive" });
      return;
    }
    setSaving(true);
    try {
      const payload = {
        name: draft.name,
        sourcePath: draft.sourcePath,
        targetPath: draft.targetPath,
        fileTypes: draft.fileTypes.length ? draft.fileTypes.join(",") : "*",
        dateSource: draft.dateSource,
        intervalHours: Number(draft.intervalHours) || 24,
        scheduleDays: draft.scheduleMode === "time" ? draft.scheduleDays : [],
        scheduleTime: draft.scheduleMode === "time" ? draft.scheduleTime : "",
        triggerType: draft.scheduleMode === "onconnect" ? "onconnect" : "schedule",
        deviceKey: draft.scheduleMode === "onconnect" ? draft.deviceKey : "",
        originalAction: draft.originalAction,
        enabled: draft.enabled,
      };
      const res = await fetchJson<{ ok?: boolean; error?: string }>(editing ? `/api/archive-rules/${editing.id}` : "/api/archive-rules", {
        method: editing ? "PUT" : "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      if (!res || res.error) throw new Error(res?.error ?? t("Ошибка сохранения"));
      toast({ title: editing ? t("Правило архивации обновлено") : t("Правило архивации создано"), description: `${draft.sourcePath} → ${draft.targetPath}` });
      setDialogOpen(false);
      await loadRules();
      await refresh();
    } catch (e) {
      toast({ title: t("Ошибка"), description: e instanceof Error ? e.message : t("Не удалось сохранить"), variant: "destructive" });
    } finally {
      setSaving(false);
    }
  };

  const runRule = async (r: ArchiveRuleDTO) => {
    setRunningId(r.id);
    try {
      const data = await fetchJson<ArchiveRunResultDTO>(`/api/archive-rules/${r.id}/run`, { method: "POST" });
      if (data) {
        setRunResult({ ruleName: r.name, result: data });
        toast({ title: t("«{v1}» выполнено", { v1: (r.name) }), description: t("Перемещено {v1} {v2} · {v3} · создано {v4} index.MD", { v1: (data.movedCount), v2: (plural(data.movedCount, "файл", "файла", "файлов")), v3: (fmtBytes(data.movedBytes)), v4: (data.indexesCreated.length) }) });
        await loadRules();
        await refresh();
      }
    } finally {
      setRunningId(null);
    }
  };

  const toggleRule = async (r: ArchiveRuleDTO) => {
    await fetchJson(`/api/archive-rules/${r.id}`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ enabled: !r.enabled }),
    });
    await loadRules();
  };

  const doDelete = async () => {
    if (!deleteTarget) return;
    await fetchJson(`/api/archive-rules/${deleteTarget.id}`, { method: "DELETE" });
    setDeleteTarget(null);
    toast({ title: t("Правило архивации удалено"), description: `«${deleteTarget.name}»` });
    await loadRules();
    await refresh();
  };

  const openPreview = async (r: ArchiveRuleDTO) => {
    setPreviewId(r.id);
    setPreview(null);
    setPreviewTab("global");
    const data = await fetchJson<ArchivePreviewDTO>(`/api/archive-rules/${r.id}/preview`);
    if (data) setPreview(data);
  };

  return (
    <div className="space-y-5" data-testid="section-archive">
      <PageHeader
        id="archive-header"
        title={t("Автоархивация файлов")}
        description={t("Правила перемещают файлы из папки-источника в архив и раскладывают их по папкам Год / Месяц / День. В каждом уровне автоматически ведётся wiki-индекс index.MD.")}
        hint={t("Файлы перемещаются в папку-приёмник и раскладываются по структуре Год/Месяц/День. В каждом уровне автоматически ведётся wiki-индекс index.MD.")}
        hintId="hint-archive"
        actions={
          <Button id="btn-archive-create" onClick={openCreate}>
            <Plus className="h-4 w-4" />
            {t("Создать правило")}</Button>
        }
      />

      {/* визуальная схема структуры */}
      <div className="rounded-xl border border-border bg-muted/30 px-4 py-3" id="archive-structure-hint">
        <div className="flex flex-wrap items-center gap-1.5 font-mono text-xs text-muted-foreground">
          <FolderTree className="h-3.5 w-3.5 shrink-0 text-success" />
          <span className="break-all text-foreground">{rules && rules.length > 0 ? rules[0].targetPath : "\\NAS\\Archive"}</span>
          <span> \index.MD </span>
          <span> → </span>
          <span className="text-foreground"> 2026 </span>
          <span> \index.MD </span>
          <span> → </span>
          <span className="text-foreground"> 02 </span>
          <span> \index.MD </span>
          <span> → </span>
          <span className="text-foreground"> 14 </span>
          <span> \index.MD </span>
          <span> → </span>
          <span>{t("файлы")}</span>
        </div>
      </div>

      {rules === null ? (
        <LoadingRows rows={2} />
      ) : rules.length === 0 ? (
        <EmptyState
          id="archive-empty"
          icon={<FolderTree className="h-5 w-5" />}
          title={t("Правил архивации нет")}
          description={t("Создайте правило — например, «*.zip из загрузок раскладывать по дате создания». Файлы переедут в архив и получат структуру Год/Месяц/День с index.MD.")}
          action={
            <Button id="btn-archive-create-empty" onClick={openCreate}>
              <Plus className="h-4 w-4" />
              {t("Создать первое правило")}</Button>
          }
        />
      ) : (
        <div className="grid grid-cols-1 gap-4 xl:grid-cols-2" id="archive-grid">
          {rules.map((r) => (
            <Panel
              key={r.id}
              id={`archive-card-${r.id}`}
              testId="archive-card"
              className={cn("transition-opacity", !r.enabled && "opacity-60")}
              title={<span className="truncate">{r.name}</span>}
              actions={<Switch id={`archive-switch-${r.id}`} checked={r.enabled} onCheckedChange={() => toggleRule(r)} aria-label={t("Включено: {v1}", { v1: (r.name) })} />}
              bodyClassName="p-4 pt-3"
            >
              <div className="space-y-3">
                <div className="flex min-w-0 items-center gap-2 text-xs" id={`archive-paths-${r.id}`}>
                  <Badge variant="neutral" className="min-w-0 font-mono" title={r.sourcePath}>
                    <span className="truncate">{r.sourcePath}</span>
                  </Badge>
                  <ArrowRight className="h-3.5 w-3.5 shrink-0 text-success" />
                  <Badge variant="accent" className="min-w-0 font-mono" title={r.targetPath}>
                    <span className="truncate">{r.targetPath}</span>
                  </Badge>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  <Badge variant="neutral" className="font-mono">{r.fileTypes}</Badge>
                  <Badge variant="neutral">
                    {t("по")}{" "}{r.dateSource === "created" ? t("дате создания") : t("дате перемещения")}
                  </Badge>
                  <Badge variant="neutral">
                    {r.triggerType === "onconnect"
                      ? t("при подключении {v1}", { v1: (r.deviceKey ? connectDevices.find((d) => d.id === r.deviceKey)?.name ?? r.deviceKey : t("устройства")) })
                      : (r.scheduleTime ?? "") !== ""
                        ? [t("ежедневно в {v1}", { v1: (r.scheduleTime ?? "") }), daysLabel(r.scheduleDays)].filter(Boolean).join(" · ")
                        : t("каждые {v1} ч", { v1: (r.intervalHours) })}
                  </Badge>
                  <Badge variant="neutral">
                    {r.originalAction === "keep" ? t("копировать, оставить оригинал") : r.originalAction === "delete" ? t("копировать, удалить оригинал") : t("перемещать")}
                  </Badge>
                </div>
                <div className="text-[11px] text-muted-foreground" id={`archive-status-${r.id}`}>
                  {t("Последний запуск:")}{fmtAgo(r.lastRunAt)}
                  {r.lastRunResult ? ` · ${r.lastRunResult}` : ""}
                </div>
                <div className="flex items-center justify-end gap-1.5 border-t border-border pt-3">
                  <Button id={`btn-archive-preview-${r.id}`} size="sm" variant="outline" onClick={() => openPreview(r)} className="gap-1.5">
                    <Eye className="h-3.5 w-3.5" />
                     index.MD </Button>
                  <Button id={`btn-archive-run-${r.id}`} size="sm" variant="outline" onClick={() => runRule(r)} disabled={runningId === r.id} className="gap-1.5">
                    {runningId === r.id ? <Spinner className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
                    {t("Выполнить")}</Button>
                  <Button id={`btn-archive-edit-${r.id}`} size="sm" variant="ghost" onClick={() => openEdit(r)} aria-label={t("Редактировать {v1}", { v1: (r.name) })}>
                    <Pencil className="h-3.5 w-3.5" />
                  </Button>
                  <Button id={`btn-archive-delete-${r.id}`} size="sm" variant="ghost" onClick={() => setDeleteTarget(r)} className="text-destructive hover:bg-destructive/10 hover:text-destructive" aria-label={t("Удалить {v1}", { v1: (r.name) })}>
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                </div>
              </div>
            </Panel>
          ))}
        </div>
      )}

      {deleteTarget && (
        <ConfirmOverlay
          id="confirm-archive-delete"
          title={t("Удалить правило архивации?")}
          body={t("Правило «{v1}» ({v2} → {v3}) будет удалено.", { v1: (deleteTarget.name), v2: (deleteTarget.sourcePath), v3: (deleteTarget.targetPath) })}
          confirmLabel={t("Удалить")}
          onCancel={() => setDeleteTarget(null)}
          onConfirm={doDelete}
        />
      )}

      {/* превью index.MD — дерево уровней + копия/скачивание; разворот на весь экран встроен в Dialog */}
      <Dialog
        open={previewId !== null}
        onOpenChange={(o) => { if (!o) setPreviewId(null); }}
        id="archive-preview-dialog"
        testId="archive-preview-dialog"
        closeId="archive-preview-dialog-close"
        title={t("Структура index.MD · {v1}", { v1: (preview?.ruleName ?? "…") })}
        size="lg"
        expandable
        bodyClassName="overflow-hidden p-0"
      >
        {preview === null ? (
          <div className="flex h-full items-center justify-center">
            <Spinner className="h-5 w-5 text-muted-foreground" />
          </div>
        ) : (
          <div className="flex h-full min-h-0" data-testid="archive-md-preview">
            {/* дерево индексов */}
            <nav className="app-scroll w-56 shrink-0 space-y-1 overflow-y-auto border-r border-border p-3" id="archive-md-tree" aria-label={t("Уровни индекса")}>
              <div className="px-2 pb-2 pt-1 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">{t("Уровни индекса")}</div>
              <TreeNode
                id="tree-node-global"
                active={previewTab === "global"}
                onClick={() => setPreviewTab("global")}
                icon={<FolderTree className="h-3.5 w-3.5 text-success" />}
                label={t("Глобальный")}
                sub="index.MD"
              />
              <TreeNode
                id="tree-node-year"
                active={previewTab === "year"}
                onClick={() => setPreviewTab("year")}
                icon={<FolderTree className="h-3.5 w-3.5 text-success/80" />}
                label={String(preview.year)}
                sub="index.MD"
              />
              <TreeNode
                id="tree-node-month"
                active={previewTab === "month"}
                onClick={() => setPreviewTab("month")}
                icon={<FolderTree className="h-3.5 w-3.5 text-success/60" />}
                label={monthNameRu(parseInt(preview.month, 10) - 1)}
                sub="index.MD"
              />
              <TreeNode
                id="tree-node-day"
                active={previewTab === "day"}
                onClick={() => setPreviewTab("day")}
                icon={<FolderTree className="h-3.5 w-3.5 text-success/40" />}
                label={t("{v1} число", { v1: (preview.day) })}
                sub="index.MD"
              />
              <div className="mt-4 rounded-lg border border-dashed border-border px-2.5 py-2 text-[11px] leading-relaxed text-muted-foreground">
                {t("Wiki-ссылки")}{" "}<span className="font-mono text-foreground/80">{t("[[…|имя]]")}</span> {t("открываются в Obsidian и совместимых редакторах — вся папка становится базой знаний архива.")}</div>
            </nav>

            {/* содержимое выбранного индекса */}
            <div className="flex min-w-0 flex-1 flex-col">
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-2.5" id="archive-md-toolbar">
                <div className="flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
                  <FileText className="h-3.5 w-3.5 shrink-0 text-success" />
                  <span className="truncate font-mono" data-testid="archive-md-path">{mdPathFor(preview, previewTab)}</span>
                </div>
                <div className="flex shrink-0 items-center gap-1.5">
                  <Button
                    id="btn-archive-md-copy"
                    size="sm"
                    variant="outline"
                    className="h-7 gap-1.5 px-2 text-[11px]"
                    onClick={async () => {
                      const text = currentMd(preview, previewTab);
                      try {
                        await navigator.clipboard.writeText(text);
                      } catch {
                        const ta = document.createElement("textarea");
                        ta.value = text;
                        document.body.appendChild(ta);
                        ta.select();
                        document.execCommand("copy");
                        ta.remove();
                      }
                      setCopied(true);
                      setTimeout(() => setCopied(false), 1500);
                    }}
                  >
                    {copied ? <Check className="h-3 w-3 text-success" /> : <Copy className="h-3 w-3" />}
                    {copied ? t("Скопировано") : t("Копировать")}
                  </Button>
                  <Button
                    id="btn-archive-md-download"
                    size="sm"
                    variant="outline"
                    className="h-7 gap-1.5 px-2 text-[11px]"
                    onClick={() => {
                      const text = currentMd(preview, previewTab);
                      const blob = new Blob([text], { type: "text/markdown;charset=utf-8" });
                      const url = URL.createObjectURL(blob);
                      const a = document.createElement("a");
                      a.href = url;
                      a.download = `index-${previewTab}.md`;
                      a.click();
                      URL.revokeObjectURL(url);
                      toast({ title: t("Файл скачан"), description: `index-${previewTab}.md` });
                    }}
                  >
                    <Download className="h-3 w-3" />
                    {t("Скачать")}</Button>
                </div>
              </div>
              <pre id={`archive-md-${previewTab}`} className="app-scroll min-h-0 flex-1 overflow-auto whitespace-pre-wrap p-4 font-mono text-xs leading-relaxed text-foreground/90" data-testid={`archive-md-content-${previewTab}`}>
                {currentMd(preview, previewTab)}
              </pre>
            </div>
          </div>
        )}
      </Dialog>

      {/* результат запуска */}
      {runResult && (
        <Dialog
          open
          onOpenChange={(o) => { if (!o) setRunResult(null); }}
          id="archive-run-dialog"
          testId="archive-run-dialog"
          closeId="archive-run-dialog-close"
          title={t("Архивация выполнена · {v1}", { v1: (runResult.ruleName) })}
          size="md"
        >
          <div className="space-y-3">
            <div className="grid grid-cols-3 gap-2" id="archive-run-stats">
              <StatTile id="archive-run-files" label={t("Перемещено")} value={String(runResult.result.movedCount)} className="text-center" />
              <StatTile id="archive-run-size" label={t("Объём")} value={fmtBytes(runResult.result.movedBytes)} className="text-center" />
              <StatTile id="archive-run-time" label={t("Время")} value={t("{v1} с", { v1: ((runResult.result.durationMs / 1000).toFixed(1)) })} className="text-center" />
            </div>
            <div className="rounded-lg border border-border p-3" id="archive-run-indexes">
              <div className="mb-1.5 text-xs font-medium">{t("Созданные индексы:")}</div>
              {runResult.result.indexesCreated.map((idx) => (
                <div key={idx} className="flex items-center gap-1.5 truncate font-mono text-[11px] text-muted-foreground">
                  <Check className="h-3 w-3 shrink-0 text-success" />
                  {idx}
                </div>
              ))}
            </div>
            <div className="app-scroll max-h-60 overflow-y-auto rounded-lg border border-border" id="archive-run-files">
              <table className="w-full text-xs">
                <thead className="bg-muted/70">
                  <tr className="text-left text-[10px] uppercase text-muted-foreground">
                    <th className="px-2.5 py-1.5">{t("Файл")}</th>
                    <th className="px-2.5 py-1.5 text-right">{t("Размер")}</th>
                    <th className="hidden px-2.5 py-1.5 sm:table-cell">{t("Назначение")}</th>
                  </tr>
                </thead>
                <tbody>
                  {runResult.result.files.map((f) => (
                    <tr key={f.fromPath} className="border-t border-border">
                      <td className="max-w-40 truncate px-2.5 py-1.5 font-medium">{f.name}</td>
                      <td className="px-2.5 py-1.5 text-right font-mono text-muted-foreground tabular-nums">{fmtBytes(f.size)}</td>
                      <td className="hidden max-w-48 truncate px-2.5 py-1.5 font-mono text-muted-foreground/80 sm:table-cell" title={f.toPath}>{f.toPath}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </Dialog>
      )}

      {/* диалог создания/редактирования */}
      <Dialog
        open={dialogOpen}
        onOpenChange={setDialogOpen}
        id="archive-dialog"
        testId="archive-dialog"
        closeId="btn-archive-dialog-close"
        title={editing ? t("Редактирование правила архивации") : t("Новое правило архивации")}
        description={draft.originalAction === "keep" ? t("Файлы копируются в архив и раскладываются по датам; оригиналы остаются") : t("Файлы раскладываются в архиве по датам; оригинал может быть перемещён или удалён")}
        size="md"
        busy={saving}
        footer={
          <div className="flex justify-end gap-2">
            <Button id="btn-archive-cancel" variant="outline" onClick={() => setDialogOpen(false)}>{t("Отмена")}</Button>
            <Button id="btn-archive-save" onClick={save} disabled={saving}>
              {saving && <Spinner className="h-4 w-4" />}
              {editing ? t("Сохранить") : t("Создать")}
            </Button>
          </div>
        }
      >
        <div className="space-y-4">
          <FormField label={t("Название")} hint={t("Как будет называться правило в списке")} hintId="archive-name-hint" htmlFor="archive-name-input">
            <Input id="archive-name-input" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} placeholder={t("Архив загрузок → NAS")} />
          </FormField>
          <FormField label={t("Источник")} hint={draft.scheduleMode === "onconnect" ? t("Папка на устройстве; пусто — вся память телефона или корень флешки") : t("Папка, из которой перемещаются файлы")} hintId="archive-source-hint" htmlFor="archive-source-input">
            <div className="flex items-center gap-2">
              <Input id="archive-source-input" value={draft.sourcePath} onChange={(e) => setDraft({ ...draft, sourcePath: e.target.value })} placeholder={draft.scheduleMode === "onconnect" ? t("DCIM/Camera") : "\\NAS-HOME\\Media\\Downloads"} className="font-mono text-xs" />
              <Button id="archive-source-browse" variant="outline" size="icon" disabled={pickingField !== null || draft.scheduleMode === "onconnect"} title={t("Выбрать папку в проводнике")} aria-label={t("Выбрать папку")} onClick={async () => { setPickingField("source"); try { const picked = await pickFolder(); if (picked) setDraft((d) => ({ ...d, sourcePath: picked })); } finally { setPickingField(null); } }}>
                {pickingField === "source" ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
              </Button>
            </div>
          </FormField>
          <FormField label={t("Приёмник")} hint={t("Корень архива; внутри создаются Год\\Месяц\\День + index.MD")} hintId="archive-target-hint" htmlFor="archive-target-input">
            <div className="flex items-center gap-2">
              <Input id="archive-target-input" value={draft.targetPath} onChange={(e) => setDraft({ ...draft, targetPath: e.target.value })} placeholder="\\NAS-HOME\Archive" className="font-mono text-xs" />
              <Button id="archive-target-browse" variant="outline" size="icon" disabled={pickingField !== null} title={t("Выбрать папку в проводнике")} aria-label={t("Выбрать папку")} onClick={async () => { setPickingField("target"); try { const picked = await pickFolder(); if (picked) setDraft((d) => ({ ...d, targetPath: picked })); } finally { setPickingField(null); } }}>
                {pickingField === "target" ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
              </Button>
            </div>
          </FormField>
          <FormField label={t("Типы файлов")} hint={t("Какие файлы архивировать, например *.zip; * — все")} hintId="archive-types-hint">
            <CustomMultiSelect id="archive-types-multiselect" value={draft.fileTypes} onChange={(v) => setDraft({ ...draft, fileTypes: v })} presets={ARCHIVE_TYPE_PRESETS} />
          </FormField>
          <FormField label={t("Дата для структуры")} hint={t("Какая дата определяет папку Год\\Месяц\\День")} hintId="archive-datesource-hint">
            <CustomSelect
              id="archive-datesource-select"
              value={draft.dateSource}
              onChange={(v) => setDraft({ ...draft, dateSource: v as "created" | "moved" })}
              options={[
                { value: "created", label: t("По дате создания файла"), hint: t("структура из даты создания") },
                { value: "moved", label: t("По дате перемещения"), hint: t("структура из дня архивации") },
              ]}
              ariaLabel={t("Основание даты")}
            />
          </FormField>
          <FormField label={t("Что делать с оригиналами")} hint={t("После копирования файла в архив") } hintId="archive-original-hint">
            <CustomSelect
              id="archive-original-select"
              value={draft.originalAction}
              onChange={(v) => setDraft({ ...draft, originalAction: v as "move" | "keep" | "delete" })}
              options={[
                { value: "move", label: t("Перемещать в архив"), hint: t("оригинал исчезает с источника") },
                { value: "keep", label: t("Оставлять оригиналы"), hint: t("в архив копия, источник не трогается") },
                { value: "delete", label: t("Удалять после копирования"), hint: t("сначала копия, потом удаление") },
              ]}
              ariaLabel={t("Действие с оригиналами")}
            />
          </FormField>
          <SchedulePicker
            idPrefix="archive"
            value={{ intervalHours: draft.intervalHours, scheduleDays: draft.scheduleDays, scheduleTime: draft.scheduleTime, mode: draft.scheduleMode }}
            onChange={(v) => setDraft({ ...draft, intervalHours: v.intervalHours, scheduleDays: v.scheduleDays, scheduleTime: v.scheduleTime, scheduleMode: v.mode })}
            intervalLabel={t("Интервал проверки, ч")}
            intervalHint={t("Как часто правило проверяет папку-источник")}
            allowOnConnect
          />
          {draft.scheduleMode === "onconnect" && (
            <FormField label={t("Устройство")} hint={t("Подключите флешку или телефон — правило сработает само; пусто — любое съёмное устройство")} hintId="archive-device-hint" htmlFor="archive-device-select">
              <CustomSelect
                id="archive-device-select"
                value={draft.deviceKey}
                onChange={(v) => setDraft({ ...draft, deviceKey: v })}
                options={[
                  { value: "", label: t("Любое съёмное устройство") },
                  ...connectDevices.map((d) => ({ value: d.id, label: d.name })),
                ]}
                ariaLabel={t("Устройство для запуска")}
              />
            </FormField>
          )}
          <SwitchRow id="archive-enabled" mutedLabel label={t("Правило включено")} checked={draft.enabled} onChange={(v) => setDraft({ ...draft, enabled: v })} />
        </div>
      </Dialog>
    </div>
  );
}

function currentMd(p: ArchivePreviewDTO, tab: PreviewTab): string {
  switch (tab) {
    case "global": return p.globalIndex;
    case "year": return p.yearIndex;
    case "month": return p.monthIndex;
    case "day": return p.dayIndex;
  }
}

function mdPathFor(p: ArchivePreviewDTO, tab: PreviewTab): string {
  switch (tab) {
    case "global": return "index.MD";
    case "year": return `${p.year}\\index.MD`;
    case "month": return `${p.year}\\${p.month}\\index.MD`;
    case "day": return `${p.year}\\${p.month}\\${String(p.day).padStart(2, "0")}\\index.MD`;
  }
}

function TreeNode({ id, active, onClick, icon, label, sub }: { id: string; active: boolean; onClick: () => void; icon: React.ReactNode; label: string; sub: string }) {
  return (
    <button
      type="button"
      id={id}
      onClick={onClick}
      aria-current={active ? "true" : undefined}
      className={cn(
        "flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-xs transition-colors",
        active ? "bg-success/10 text-success" : "text-muted-foreground hover:bg-accent hover:text-foreground"
      )}
    >
      {icon}
      <span className="min-w-0 flex-1 truncate font-medium">{label}</span>
      <span className="shrink-0 font-mono text-[10px] opacity-70">{sub}</span>
    </button>
  );
}
