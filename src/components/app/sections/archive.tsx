"use client";

import { t, plural } from "@/lib/i18n";

import { useCallback, useEffect, useState } from "react";
import { Archive, ArrowDown, ArrowRight, ArrowUp, Clock, Eye, FileText, FolderOpen, FolderTree, History, List, Pencil, Play, Plus, RotateCcw, Search, Table2, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { fmtAgo, fmtBytes } from "@/lib/format";
import { fetchJson, pickFolder } from "@/lib/client-api";
import { ARCHIVE_TYPE_PRESETS } from "@/lib/presets";
import { Badge, ConfirmOverlay, Dialog, EmptyState, FormField, LoadingRows, PageHeader, Panel, Spinner, StatTile, SwitchRow } from "../ui-kit";
import { ProgressBar } from "../ui/progress-bar";
import { CustomMultiSelect } from "../custom-tooltip";
import { CustomSelect, Segmented } from "../custom-select";
import { EditorDialog } from "../editor-dialog";
import { LoadingOverlay } from "../loading-overlay";
import { ScheduleMode, SchedulePicker } from "../schedule-fields";
import type { ArchivePreviewDTO, ArchiveRuleDTO, ArchiveRunResultDTO, ArchiveVersionsFile, StateDTO } from "@/lib/types";

type ArchiveTab = "main" | "mode" | "structure" | "conditions" | "versions";
type CompressFormat = "zip" | "7z" | "tar.gz" | "tar.zst";

interface ArchiveDraft {
  name: string;
  sourcePath: string;
  targetPath: string;
  /** голые расширения без точки и звёздочки; ["*"] — все файлы */
  fileTypes: string[];
  /** "plain" — перенос/копирование по структуре; "zip" — сжатие в один архив */
  archiveMode: "plain" | "zip";
  /** режим plain: что делать с оригиналами */
  kind: "move" | "copy";
  /** режим zip: удалить оригиналы после упаковки */
  zipDeleteOriginals: boolean;
  /** формат архива при сжатии (движок RustyRar) */
  compressFormat: CompressFormat;
  /** имя архива (режим zip), без расширения */
  archiveName: string;
  /** степень сжатия: "1" быстрая … "9" максимальная */
  zipLevel: string;
  /** структура приёмника: упорядоченные уровни y/m/d/h (год/месяц/день/час); [] — плоско */
  structure: string[];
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
  /** удержание: сколько дней/сколько архивов хранить */
  retentionMode: "none" | "days" | "count";
  retentionValue: string;
  /** тихие часы «ЧЧ:ММ»: внутри окна правило не запускается; "" — не задано */
  quietStart: string;
  quietEnd: string;
  /** минимальное свободное место на приёмнике, МБ; "0" — не проверять */
  minFreeMb: string;
  /** версионирование: перезаписанные файлы сохраняются в .dw-versions */
  versioning: boolean;
  /** сколько версий файла или сколько дней хранить */
  versionKeepMode: "count" | "days";
  versionKeepValue: string;
  /** режим «Версии»: наблюдаемая папка (versioning = самостоятельный режим правила) */
  versionSource: string;
  /** триггер версии-режима: "change" (при изменении файлов) | "schedule" (по расписанию) */
  versionTrigger: "change" | "schedule";
  enabled: boolean;
}

const emptyDraft: ArchiveDraft = {
  name: "",
  sourcePath: "",
  targetPath: "",
  fileTypes: ["zip"],
  archiveMode: "plain",
  kind: "move",
  zipDeleteOriginals: false,
  compressFormat: "zip",
  archiveName: "",
  zipLevel: "6",
  structure: ["y", "m", "d"],
  dateSource: "created",
  intervalHours: "24",
  scheduleDays: [],
  scheduleTime: "",
  scheduleMode: "interval",
  deviceKey: "",
  retentionMode: "none",
  retentionValue: "30",
  quietStart: "",
  quietEnd: "",
  minFreeMb: "0",
  versioning: false,
  versionKeepMode: "count",
  versionKeepValue: "10",
  versionSource: "",
  versionTrigger: "change",
  enabled: true,
};

interface ArchiveSectionProps {
  state: StateDTO;
  refresh: () => Promise<void>;
  /** nonce от быстрого действия боковой панели: увеличился — открыть создание правила */
  createNonce?: number;
}

const FORMAT_EXT: Record<string, string> = { zip: ".zip", "7z": ".zip", "tar.gz": ".zip", "tar.zst": ".zip" };

const SHORT_DAYS = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];

/** уровни структуры приёмника: включение — добавляет в конец, стрелками меняется порядок */
const STRUCT_LEVELS: { id: "y" | "m" | "d" | "h"; label: string; hint: string }[] = [
  { id: "y", label: "Папка года (2026)", hint: "уровень — номер года" },
  { id: "m", label: "Папка месяца (12)", hint: "уровень — номер месяца" },
  { id: "d", label: "Папка дня (24)", hint: "уровень — число месяца" },
  { id: "h", label: "Папка часа (15)", hint: "уровень — час запуска; удобно при частых прогонах" },
];

interface SourcePreview {
  files: number;
  bytes: number;
  samples: string[];
  truncated: boolean;
}

interface EngineStatus {
  found: boolean;
  version: string | null;
}

export function ArchiveSection({ state, refresh, createNonce = 0 }: ArchiveSectionProps) {
  const [rules, setRules] = useState<ArchiveRuleDTO[] | null>(null);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [archiveTab, setArchiveTab] = useState<ArchiveTab>("main");
  const [editing, setEditing] = useState<ArchiveRuleDTO | null>(null);
  const [draft, setDraft] = useState<ArchiveDraft>(emptyDraft);
  const [saving, setSaving] = useState(false);
  const [runningId, setRunningId] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ArchiveRuleDTO | null>(null);

  const [previewId, setPreviewId] = useState<string | null>(null);
  const [preview, setPreview] = useState<ArchivePreviewDTO | null>(null);
  /** какое поле пути ждёт нативный диалог выбора папки: source | target */
  const [pickingField, setPickingField] = useState<"source" | "target" | "version" | null>(null);

  const [runResult, setRunResult] = useState<{ ruleName: string; result: ArchiveRunResultDTO } | null>(null);

  // проверка папки-источника (вкладка «Основное»)
  const [srcPreview, setSrcPreview] = useState<SourcePreview | null>(null);
  const [srcChecking, setSrcChecking] = useState(false);
  // статус движка сжатия RustyRar
  const [engine, setEngine] = useState<EngineStatus | null>(null);

  // вид вкладки: таблица (по умолчанию) или список
  const [view, setView] = useState<"table" | "list">(() => {
    if (typeof window === "undefined") return "table";
    return window.localStorage.getItem("dw-archive-view") === "list" ? "list" : "table";
  });
  const switchView = (v: "table" | "list") => {
    setView(v);
    try { window.localStorage.setItem("dw-archive-view", v); } catch { /* приватный режим */ }
  };

  // версии правила («локальный git попроще»): список файлов с версиями и откат
  const [versionsOf, setVersionsOf] = useState<ArchiveRuleDTO | null>(null);
  const [versionsData, setVersionsData] = useState<ArchiveVersionsFile[] | null>(null);
  const [versionsBusy, setVersionsBusy] = useState<string | null>(null);

  // флешки и MTP-устройства — кандидаты для триггера «при подключении»
  const connectDevices = state.disks.filter((d) => d.kind === "portable" || d.driveType === "removable");

  const loadRules = useCallback(async () => {
    const data = await fetchJson<ArchiveRuleDTO[]>("/api/archive-rules");
    if (data) setRules(data);
  }, []);

  useEffect(() => {
    loadRules();
  }, [loadRules]);

  // пока есть правило в очереди/выполнении — опрашиваем список: прогресс
  // пишется бэкендом в БД и виден даже после перезагрузки страницы
  useEffect(() => {
    const active = rules?.some((r) => r.runState === "running" || r.runState === "queued");
    if (!active) return;
    const tmr = setInterval(() => void loadRules(), 3000);
    return () => clearInterval(tmr);
  }, [rules, loadRules]);

  // статус движка сжатия — один раз на сессию диалога
  useEffect(() => {
    if (!dialogOpen || engine) return;
    fetchJson<EngineStatus>("/api/archive/engine").then((d) => d && setEngine(d));
  }, [dialogOpen, engine]);

  const checkSource = useCallback(async (path: string, fileTypes: string[]) => {
    if (!path.trim()) {
      toast({ title: t("Укажите папку-источник"), variant: "destructive" });
      return;
    }
    setSrcChecking(true);
    try {
      const data = await fetchJson<SourcePreview>("/api/archive/source-preview", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ path, fileTypes: fileTypes.includes("*") ? "*" : fileTypes.join(",") }),
      });
      if (data && Array.isArray((data as SourcePreview).samples)) {
        setSrcPreview(data);
      } else if (data) {
        toast({ title: t("Проверка папки недоступна в этой версии приложения"), variant: "destructive" });
      }
    } finally {
      setSrcChecking(false);
    }
  }, []);

  // вошли на вкладку «Основное» с заполненным источником — проверяем автоматически
  useEffect(() => {
    if (dialogOpen && archiveTab === "main" && draft.sourcePath.trim() && srcPreview === null && !srcChecking) {
      checkSource(draft.sourcePath, draft.fileTypes);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dialogOpen, archiveTab]);

  const openCreate = () => {
    setEditing(null);
    setDraft(emptyDraft);
    setSrcPreview(null);
    setArchiveTab("main");
    setDialogOpen(true);
  };

  const openEdit = (r: ArchiveRuleDTO) => {
    setEditing(r);
    setSrcPreview(null);
    setDraft({
      name: r.name,
      sourcePath: r.sourcePath,
      targetPath: r.targetPath,
      fileTypes: r.fileTypes === "*" ? ["*"] : r.fileTypes.split(",").map((s) => s.trim().replace(/^\*?\.?/, "")).filter(Boolean),
      archiveMode: r.archiveMode ?? "plain",
      kind: r.originalAction === "keep" ? "copy" : "move",
      zipDeleteOriginals: r.originalAction === "delete",
      compressFormat: (r.compressFormat ?? "zip") as CompressFormat,
      archiveName: r.archiveName ?? "",
      zipLevel: String(r.zipLevel ?? 6),
      structure: (r.structure ?? "ymd").toLowerCase().split("").filter((c) => "ymdh".includes(c)),
      dateSource: r.dateSource,
      intervalHours: String(r.intervalHours),
      scheduleDays: r.scheduleDays ?? [],
      scheduleTime: r.scheduleTime ?? "",
      scheduleMode: r.triggerType === "onconnect" ? "onconnect" : (r.scheduleTime ?? "") !== "" ? "time" : "interval",
      deviceKey: r.deviceKey ?? "",
      retentionMode: r.retentionMode ?? "none",
      retentionValue: String(r.retentionValue ?? 0) === "0" ? "30" : String(r.retentionValue ?? 30),
      quietStart: r.quietStart ?? "",
      quietEnd: r.quietEnd ?? "",
      minFreeMb: String(r.minFreeMb ?? 0),
      versioning: r.versioning ?? false,
      versionKeepMode: r.versionKeepMode ?? "count",
      versionKeepValue: String(r.versionKeepValue ?? 10),
      versionSource: r.versionSource ?? "",
      versionTrigger: r.versionTrigger === "schedule" ? "schedule" : "change",
      enabled: r.enabled,
    });
    // режим «Версии» — самостоятельный: диалог открывается сразу на его вкладке
    setArchiveTab(r.versioning ? "versions" : "main");
    setDialogOpen(true);
  };

  // быстрое действие боковой панели «Создать правило архивации»
  useEffect(() => {
    if (createNonce > 0) openCreate();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [createNonce]);

  const save = async () => {
    if (draft.versioning) {
      // режим «Версии»: нужна папка наблюдения, приёмник не используется
      if (!draft.name.trim() || !draft.versionSource.trim()) {
        toast({ title: t("Заполните название и папку наблюдения"), variant: "destructive" });
        return;
      }
    } else if (!draft.name.trim() || !draft.targetPath.trim() || (draft.scheduleMode !== "onconnect" && !draft.sourcePath.trim())) {
      toast({ title: t("Заполните название, приёмник и источник (кроме запуска при подключении)"), variant: "destructive" });
      return;
    }
    setSaving(true);
    try {
      const structure = draft.structure.filter((c) => "ymdh".includes(c)).join("");
      const isVersionMode = draft.versioning;
      const vsrc = draft.versionSource.trim();
      const payload = {
        name: draft.name,
        // режим «Версии»: источник и приёмник = наблюдаемая папка
        sourcePath: isVersionMode ? vsrc : draft.sourcePath,
        targetPath: isVersionMode ? vsrc : draft.targetPath,
        fileTypes: isVersionMode ? "*" : draft.fileTypes.includes("*") ? "*" : draft.fileTypes.join(",") || "*",
        archiveMode: isVersionMode ? "plain" : draft.archiveMode,
        structure: isVersionMode ? "" : structure,
        compressFormat: "zip",
        archiveName: draft.archiveName,
        zipLevel: Number(draft.zipLevel) || 6,
        // plain: перенос/копирование; zip: оригиналы остаются или удаляются после упаковки;
        // версии: оригиналы не трогаем (keep)
        originalAction: isVersionMode
          ? "keep"
          : draft.archiveMode === "zip"
            ? draft.zipDeleteOriginals
              ? "delete"
              : "keep"
            : draft.kind === "copy"
              ? "keep"
              : "move",
        dateSource: draft.dateSource,
        intervalHours: Number(draft.intervalHours) || 24,
        scheduleDays: draft.scheduleMode === "time" ? draft.scheduleDays : [],
        scheduleTime: draft.scheduleMode === "time" ? draft.scheduleTime : "",
        triggerType: draft.scheduleMode === "onconnect" ? "onconnect" : "schedule",
        deviceKey: draft.scheduleMode === "onconnect" ? draft.deviceKey : "",
        retentionMode: isVersionMode ? "none" : draft.retentionMode,
        retentionValue: isVersionMode ? 0 : draft.retentionMode === "none" ? 0 : Math.max(1, Number(draft.retentionValue) || 1),
        quietStart: draft.quietStart,
        quietEnd: draft.quietEnd,
        minFreeMb: Math.max(0, Number(draft.minFreeMb) || 0),
        versioning: draft.versioning,
        versionKeepMode: draft.versionKeepMode,
        versionKeepValue: Math.max(1, Number(draft.versionKeepValue) || 10),
        versionSource: vsrc,
        versionTrigger: draft.versionTrigger,
        enabled: draft.enabled,
      };
      const res = await fetchJson<{ ok?: boolean; error?: string }>(editing ? `/api/archive-rules/${editing.id}` : "/api/archive-rules", {
        method: editing ? "PUT" : "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      if (!res || res.error) throw new Error(res?.error ?? t("Ошибка сохранения"));
      toast({ title: editing ? t("Правило архивации обновлено") : t("Правило архивации создано"), description: draft.versioning ? draft.versionSource : `${draft.sourcePath} → ${draft.targetPath}` });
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
      if (!data) return;
      if (data.queued) {
        // сетевой ресурс: выполнение передано клиенту (его права доступа к шаре)
        toast({ title: t("«{v1}» поставлено в очередь", { v1: (r.name) }), description: t("Правило выполняется для сетевого ресурса — результат появится в журнале") });
      } else {
        setRunResult({ ruleName: r.name, result: data });
        let desc = t("Обработано {v1} {v2} · {v3}", { v1: (data.movedCount), v2: (plural(data.movedCount, "файл", "файла", "файлов")), v3: (fmtBytes(data.movedBytes)) });
        if (data.retentionRemoved > 0) desc += ` · ${t("удержание: −{v1} {v2}", { v1: (data.retentionRemoved), v2: (plural(data.retentionRemoved, "архив", "архива", "архивов")) })}`;
        toast({ title: t("«{v1}» выполнено", { v1: (r.name) }), description: desc });
      }
      await loadRules();
      await refresh();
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
    const data = await fetchJson<ArchivePreviewDTO>(`/api/archive-rules/${r.id}/preview`);
    if (data) setPreview(data);
  };

  // компактный триггер для таблицы: «Ежедневно 13:00», «Пн·Ср·Пт 13:00», «каждые 3 ч»
  const triggerShort = (r: ArchiveRuleDTO): string => {
    if (r.triggerType === "onconnect") return t("при подключении");
    const time = r.scheduleTime ?? "";
    if (time) {
      const days = r.scheduleDays ?? [];
      if (days.length === 0 || days.length === 7) return t("Ежедневно {v1}", { v1: time });
      return `${days.map((d) => SHORT_DAYS[d] ?? "").filter(Boolean).join("·")} ${time}`;
    }
    return t("каждые {v1} ч", { v1: (r.intervalHours) });
  };

  // версии правила: открыть диалог и загрузить список файлов с версиями
  const fetchVersions = useCallback(async (r: ArchiveRuleDTO) => {
    return fetchJson<{ files?: ArchiveVersionsFile[] }>("/api/archive/versions", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ ruleId: r.id, targetPath: r.targetPath }),
    });
  }, []);

  const openVersions = async (r: ArchiveRuleDTO) => {
    setVersionsOf(r);
    setVersionsData(null);
    const data = await fetchVersions(r);
    if (data) setVersionsData(data.files ?? []);
  };

  const restoreVersion = async (rel: string, version: string) => {
    if (!versionsOf) return;
    setVersionsBusy(`${rel}|${version}`);
    try {
      const res = await fetchJson<{ ok?: boolean; error?: string }>("/api/archive/versions/restore", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ ruleId: versionsOf.id, targetPath: versionsOf.targetPath, path: rel, version }),
      });
      if (res && res.error) throw new Error(res.error);
      toast({ title: t("Версия восстановлена"), description: rel });
      const data = await fetchVersions(versionsOf);
      if (data) setVersionsData(data.files ?? []);
    } catch (e) {
      toast({ title: t("Ошибка"), description: e instanceof Error ? e.message : t("Не удалось восстановить версию"), variant: "destructive" });
    } finally {
      setVersionsBusy(null);
    }
  };

  const structurePreview = (): string => {
    const base = draft.targetPath.trim() || "D:\\Archive";
    const segOf: Record<string, string> = { y: "2026", m: "12", d: "24", h: "15" };
    const segs = draft.structure.map((id) => segOf[id]).filter(Boolean);
    const file =
      draft.archiveMode === "zip"
        ? `${draft.archiveName.trim() || "{name} {date} {time} {n}"}${FORMAT_EXT[draft.compressFormat] ?? ".zip"}`
        : "отчёт.pdf";
    return [base.replace(/[\\/]+$/, ""), ...segs, file].join("\\");
  };

  // включение уровня добавляет его в конец цепочки; порядок меняется стрелками
  const toggleLevel = (id: string) => {
    setDraft({ ...draft, structure: draft.structure.includes(id) ? draft.structure.filter((x) => x !== id) : [...draft.structure, id] });
  };
  const moveLevel = (id: string, dir: -1 | 1) => {
    const arr = [...draft.structure];
    const i = arr.indexOf(id);
    const j = i + dir;
    if (i < 0 || j < 0 || j >= arr.length) return;
    [arr[i], arr[j]] = [arr[j], arr[i]];
    setDraft({ ...draft, structure: arr });
  };

  // кнопки действий строки — общие для таблицы и списка
  const rowActions = (r: ArchiveRuleDTO) => (
    <div className="flex items-center justify-end gap-1">
      <Button id={`btn-archive-run-${r.id}`} size="sm" variant="outline" onClick={() => runRule(r)} disabled={runningId === r.id || r.runState === "running" || r.runState === "queued"} className="gap-1.5">
        {runningId === r.id || r.runState === "running" ? <Spinner className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
        {t("Выполнить")}</Button>
      {r.versioning && (
        <Button id={`btn-archive-versions-${r.id}`} size="icon" variant="ghost" onClick={() => openVersions(r)} aria-label={t("Версии {v1}", { v1: (r.name) })} className="h-8 w-8">
          <History className="h-3.5 w-3.5" />
        </Button>
      )}
      <Button id={`btn-archive-preview-${r.id}`} size="icon" variant="ghost" onClick={() => openPreview(r)} aria-label={t("Предпросмотр {v1}", { v1: (r.name) })} className="h-8 w-8">
        <Eye className="h-3.5 w-3.5" />
      </Button>
      <Button id={`btn-archive-edit-${r.id}`} size="icon" variant="ghost" onClick={() => openEdit(r)} aria-label={t("Редактировать {v1}", { v1: (r.name) })} className="h-8 w-8">
        <Pencil className="h-3.5 w-3.5" />
      </Button>
      <Button id={`btn-archive-delete-${r.id}`} size="icon" variant="ghost" onClick={() => setDeleteTarget(r)} className="h-8 w-8 text-destructive hover:bg-destructive/10 hover:text-destructive" aria-label={t("Удалить {v1}", { v1: (r.name) })}>
        <Trash2 className="h-3.5 w-3.5" />
      </Button>
    </div>
  );

  return (
    <div className="space-y-5" data-testid="section-archive">
      <PageHeader
        id="archive-header"
        title={t("Автоархивация файлов")}
        description={t("Правила переносят, копируют или сжимают файлы из папки-источника в архив по выбранной структуре папок — и следят, чтобы архив не разрастался.")}
        hint={t("Файлы перемещаются или копируются в приёмник и раскладываются по Год\\Месяц\\День; режим «Сжатие» пакует всё в один архив (движок RustyRar).")}
        hintId="hint-archive"
        actions={
          <div className="flex items-center gap-1.5">
            <Segmented<"table" | "list">
              id="archive-viewmode"
              ariaLabel={t("Режим отображения")}
              value={view}
              onChange={(v) => switchView(v)}
              options={[
                { value: "table", label: t("Таблица"), icon: <Table2 className="h-3.5 w-3.5" /> },
                { value: "list", label: t("Список"), icon: <List className="h-3.5 w-3.5" /> },
              ]}
            />
            <Button id="btn-archive-create" variant="bare" size="sm" className="gap-1.5" onClick={openCreate}>
              <Plus className="h-3.5 w-3.5" />
              {t("Создать правило")}</Button>
          </div>
        }
      />

      {rules === null ? (
        <LoadingRows rows={2} />
      ) : rules.length === 0 ? (
        <EmptyState
          id="archive-empty"
          icon={<FolderTree className="h-5 w-5" />}
          title={t("Правил архивации нет")}
          description={t("Создайте правило — например, «zip из загрузок раскладывать по дате создания». Файлы переедут в архив по структуре Год/Месяц/День или упакуются в один архив.")}
          action={
            <Button id="btn-archive-create-empty" variant="bare" size="sm" className="gap-1.5" onClick={openCreate}>
              <Plus className="h-3.5 w-3.5" />
              {t("Создать первое правило")}</Button>
          }
        />
      ) : (
        view === "table" ? (
        <Panel id="archive-table" testId="archive-table" bodyClassName="p-0">
          <div className="app-scroll overflow-x-auto">
            <table className="w-full text-xs">
              <thead className="bg-muted/70">
                <tr className="text-left text-[10px] uppercase text-muted-foreground">
                  <th className="px-3 py-2">{t("Название")}</th>
                  <th className="px-3 py-2">{t("Источник → Приёмник")}</th>
                  <th className="px-3 py-2">{t("Тип")}</th>
                  <th className="px-3 py-2">{t("Запуск")}</th>
                  <th className="px-3 py-2">{t("Последний запуск")}</th>
                  <th className="px-3 py-2 text-right">{t("Действия")}</th>
                </tr>
              </thead>
              <tbody>
                {rules.map((r) => (
                  <tr key={r.id} id={`archive-row-${r.id}`} className={cn("border-t border-border align-top", !r.enabled && "opacity-60")}>
                    <td className="max-w-48 px-3 py-2">
                      <div className="flex items-center gap-2">
                        <Switch id={`archive-switch-${r.id}`} checked={r.enabled} onCheckedChange={() => toggleRule(r)} aria-label={t("Включено: {v1}", { v1: (r.name) })} />
                        <span className="truncate font-medium">{r.name}</span>
                      </div>
                    </td>
                    <td className="max-w-56 px-3 py-2">
                      <div className="flex items-center gap-1.5">
                        <Badge variant="neutral" className="min-w-0 font-mono"><span className="truncate">{r.sourcePath}</span></Badge>
                        <ArrowRight className="h-3 w-3 shrink-0 text-success" />
                        <Badge variant="accent" className="min-w-0 font-mono"><span className="truncate">{r.targetPath}</span></Badge>
                      </div>
                    </td>
                    <td className="px-3 py-2">
                      <Badge variant="neutral">{typeLabel(r)}</Badge>
                      {r.retentionMode !== "none" && (
                        <div className="mt-0.5 text-[10px] text-muted-foreground">{retentionLabel(r)}</div>
                      )}
                    </td>
                    <td className="max-w-44 px-3 py-2">
                      <div className="text-muted-foreground">{triggerShort(r)}</div>
                      {(r.runState === "running" || r.runState === "queued") && (
                        <div className="mt-1 min-w-28 space-y-0.5" id={`archive-progress-${r.id}`}>
                          {r.runState === "queued" ? (
                            <div className="flex items-center gap-1.5 text-[10px] font-medium text-info">
                              <Spinner className="h-3 w-3" />
                              {t("В очереди…")}
                            </div>
                          ) : (
                            <>
                              <ProgressBar value={r.runProgress} tone="info" size="h-1" ariaLabel={t("Прогресс выполнения")} testId={`archive-progress-bar-${r.id}`} />
                              <div className="text-[10px] font-medium text-info tabular-nums">{t("Выполняется… {v1}%", { v1: (Math.round(r.runProgress)) })}</div>
                            </>
                          )}
                        </div>
                      )}
                    </td>
                    <td className="max-w-40 px-3 py-2 text-muted-foreground">
                      <div className="whitespace-nowrap">{fmtAgo(r.lastRunAt)}</div>
                      {r.lastRunResult && <div className="truncate text-[10px] opacity-80">{r.lastRunResult}</div>}
                    </td>
                    <td className="px-3 py-2">{rowActions(r)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Panel>
        ) : (
        <div className="space-y-2" id="archive-list" data-testid="archive-list">
          {rules.map((r) => (
            <Panel key={r.id} id={`archive-card-${r.id}`} bodyClassName="p-3" className={cn(!r.enabled && "opacity-60")}>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-2">
                  <Switch id={`archive-switch-${r.id}`} checked={r.enabled} onCheckedChange={() => toggleRule(r)} aria-label={t("Включено: {v1}", { v1: (r.name) })} />
                  <div className="min-w-0">
                    <div className="truncate text-sm font-semibold">{r.name}</div>
                    <div className="flex items-center gap-1.5 font-mono text-[11px] text-muted-foreground">
                      <span className="truncate">{r.sourcePath}</span>
                      <ArrowRight className="h-3 w-3 shrink-0 text-success" />
                      <span className="truncate">{r.targetPath}</span>
                    </div>
                  </div>
                </div>
                {rowActions(r)}
              </div>
              <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-muted-foreground">
                <span>{typeLabel(r)}</span>
                <span>{triggerShort(r)}</span>
                <span>{structureText(r.structure)}</span>
                {r.retentionMode !== "none" && <span>{retentionLabel(r)}</span>}
                <span>{fmtAgo(r.lastRunAt)}</span>
              </div>
              {(r.runState === "running" || r.runState === "queued") && (
                <div className="mt-2 space-y-0.5" id={`archive-progress-${r.id}`}>
                  {r.runState === "queued" ? (
                    <div className="flex items-center gap-1.5 text-[10px] font-medium text-info">
                      <Spinner className="h-3 w-3" />
                      {t("В очереди…")}
                    </div>
                  ) : (
                    <>
                      <ProgressBar value={r.runProgress} tone="info" size="h-1" ariaLabel={t("Прогресс выполнения")} testId={`archive-progress-bar-${r.id}`} />
                      <div className="text-[10px] font-medium text-info tabular-nums">{t("Выполняется… {v1}%", { v1: (Math.round(r.runProgress)) })}</div>
                    </>
                  )}
                </div>
              )}
            </Panel>
          ))}
        </div>
        )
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

      {/* предпросмотр: что попадёт в архив при ближайшем запуске */}
      {previewId !== null && preview === null && (
        <LoadingOverlay caption={t("Предпросмотр…")} />
      )}
      <Dialog
        open={previewId !== null && preview !== null}
        onOpenChange={(o) => { if (!o) setPreviewId(null); }}
        id="archive-preview-dialog"
        testId="archive-preview-dialog"
        closeId="archive-preview-dialog-close"
        title={t("Предпросмотр · {v1}", { v1: (preview?.ruleName ?? "…") })}
        size="lg"
        expandable
        bodyClassName="overflow-hidden p-0"
      >
        {preview === null ? (
          <div className="flex h-full items-center justify-center">
            <Spinner className="h-5 w-5 text-muted-foreground" />
          </div>
        ) : (
          <div className="flex h-full min-h-0 flex-col gap-3 p-4" data-testid="archive-preview">
            <div className="grid grid-cols-3 gap-2" id="archive-preview-stats">
              <StatTile id="archive-preview-files-count" label={t("Файлов")} value={String(preview.files?.length ?? 0)} className="text-center" />
              <StatTile id="archive-preview-size" label={t("Объём")} value={fmtBytes((preview.files ?? []).reduce((s, f) => s + f.size, 0))} className="text-center" />
              <StatTile id="archive-preview-target" label={t("Приёмник")} value={preview.targetPath} className="text-center" />
            </div>
            <div className="text-[11px] text-muted-foreground">
              {preview.archiveMode === "zip" ? t("Сжатие в один архив") : t("Перенос по структуре")}{" · "}{preview.structureLabel}
            </div>
            <div className="app-scroll min-h-0 flex-1 overflow-y-auto rounded-lg border border-border" id="archive-preview-files">
              <table className="w-full text-xs">
                <thead className="sticky top-0 bg-muted/70">
                  <tr className="text-left text-[10px] uppercase text-muted-foreground">
                    <th className="px-2.5 py-1.5">{t("Файл")}</th>
                    <th className="px-2.5 py-1.5 text-right">{t("Размер")}</th>
                    <th className="hidden px-2.5 py-1.5 sm:table-cell">{t("Куда")}</th>
                  </tr>
                </thead>
                <tbody>
                  {(preview.files ?? []).map((f) => (
                    <tr key={f.fromPath} className="border-t border-border">
                      <td className="max-w-40 truncate px-2.5 py-1.5 font-medium">{f.name}</td>
                      <td className="px-2.5 py-1.5 text-right font-mono text-muted-foreground tabular-nums">{fmtBytes(f.size)}</td>
                      <td className="hidden max-w-48 truncate px-2.5 py-1.5 font-mono text-muted-foreground/80 sm:table-cell">{f.toPath}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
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
              <StatTile id="archive-run-files" label={t("Файлов")} value={String(runResult.result.movedCount)} className="text-center" />
              <StatTile id="archive-run-size" label={t("Объём")} value={fmtBytes(runResult.result.movedBytes)} className="text-center" />
              <StatTile id="archive-run-time" label={t("Время")} value={t("{v1} с", { v1: ((runResult.result.durationMs / 1000).toFixed(1)) })} className="text-center" />
            </div>
            {runResult.result.retentionRemoved > 0 && (
              <div className="rounded-lg border border-border px-3 py-2 text-xs text-muted-foreground" id="archive-run-retention">
                {t("Удержание: удалено {v1} {v2}", { v1: (runResult.result.retentionRemoved), v2: (plural(runResult.result.retentionRemoved, "старый архив", "старых архива", "старых архивов")) })}
              </div>
            )}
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
                  {(runResult.result.files ?? []).map((f) => (
                    <tr key={f.fromPath} className="border-t border-border">
                      <td className="max-w-40 truncate px-2.5 py-1.5 font-medium">{f.name}</td>
                      <td className="px-2.5 py-1.5 text-right font-mono text-muted-foreground tabular-nums">{fmtBytes(f.size)}</td>
                      <td className="hidden max-w-48 truncate px-2.5 py-1.5 font-mono text-muted-foreground/80 sm:table-cell">{f.toPath}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </Dialog>
      )}

      {/* версии правила: прошлые копии перезаписанных файлов и откат */}
      {versionsOf !== null && versionsData === null && (
        <LoadingOverlay caption={t("Загрузка версий…")} />
      )}
      <Dialog
        open={versionsOf !== null && versionsData !== null}
        onOpenChange={(o) => { if (!o) setVersionsOf(null); }}
        id="archive-versions-dialog"
        testId="archive-versions-dialog"
        closeId="archive-versions-dialog-close"
        title={t("Версии · {v1}", { v1: (versionsOf?.name ?? "…") })}
        size="lg"
        expandable
        bodyClassName="overflow-hidden p-0"
      >
        {versionsData === null ? (
          <div className="flex h-full items-center justify-center">
            <Spinner className="h-5 w-5 text-muted-foreground" />
          </div>
        ) : versionsData.length === 0 ? (
          <div className="flex h-full min-h-40 items-center justify-center px-6 text-center text-xs text-muted-foreground" id="archive-versions-empty">
            {t("Пока нет сохранённых версий: копии появляются, когда правило перезаписывает файл в приёмнике")}
          </div>
        ) : (
          <div className="app-scroll h-full min-h-0 overflow-y-auto p-3" id="archive-versions-list">
            {versionsData.map((fv) => (
              <div key={fv.path} className="mb-3 rounded-lg border border-border" id={`archive-versions-file-${fv.path}`}>
                <div className="flex items-center justify-between gap-2 border-b border-border bg-muted/50 px-3 py-1.5">
                  <span className="min-w-0 truncate font-mono text-[11px] font-medium">{fv.path}</span>
                  <span className="shrink-0 text-[10px] text-muted-foreground tabular-nums">
                    {fv.size === null ? t("файла нет на месте") : fmtBytes(fv.size)}
                  </span>
                </div>
                <div className="divide-y divide-border">
                  {fv.versions.map((v) => (
                    <div key={v.name} className="flex items-center justify-between gap-2 px-3 py-1.5 text-[11px]">
                      <span className="truncate text-muted-foreground">{fmtAgo(v.mtime)} · {fmtBytes(v.size)}</span>
                      <Button
                        id={`btn-archive-restore-${v.name}`}
                        size="sm"
                        variant="outline"
                        className="h-7 gap-1 px-2 text-[11px]"
                        disabled={versionsBusy !== null}
                        onClick={() => void restoreVersion(fv.path, v.name)}
                      >
                        {versionsBusy === `${fv.path}|${v.name}` ? <Spinner className="h-3 w-3" /> : <RotateCcw className="h-3 w-3" />}
                        {t("Восстановить")}</Button>
                    </div>
                  ))}
                </div>
              </div>
            ))}
          </div>
        )}
      </Dialog>

      {/* диалог создания/редактирования: 5 вкладок */}
      <EditorDialog
        open={dialogOpen}
        onOpenChange={setDialogOpen}
        id="archive-dialog"
        closeId="btn-archive-dialog-close"
        busy={saving}
        name={draft.name}
        nameInputId="archive-name-input"
        nameAriaLabel={t("Название правила")}
        namePlaceholder={t("Архив загрузок → NAS")}
        onNameChange={(v) => setDraft({ ...draft, name: v })}
        tabs={draft.versioning ? [
          { id: "versions", label: "Версии", icon: <History /> },
        ] : [
          { id: "main", label: "Основное", icon: <FileText /> },
          { id: "mode", label: "Архивация", icon: <Archive /> },
          { id: "structure", label: "Структура", icon: <FolderTree /> },
          { id: "conditions", label: "Условия", icon: <Clock /> },
          { id: "versions", label: "Версии · бета", icon: <History /> },
        ]}
        activeTab={archiveTab}
        onTabChange={(v) => setArchiveTab(v as ArchiveTab)}
        sidebar={
          <SwitchRow id="archive-enabled" mutedLabel label={t("Правило включено")} checked={draft.enabled} onChange={(v) => setDraft({ ...draft, enabled: v })} />
        }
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
        {/* ── Основное: источник, приёмник, типы, проверка папки ── */}
        {archiveTab === "main" && (
          <div className="flex h-full min-h-0 flex-col gap-3">
            <div className="grid gap-3 sm:grid-cols-2">
              <FormField label={t("Источник")} hint={draft.scheduleMode === "onconnect" ? t("Папка на устройстве; пусто — вся память телефона или корень флешки") : t("Папка, из которой берутся файлы. Сетевая папка читается от имени пользователя — если просит логин и пароль, откройте её в Проводнике один раз и введите их")} hintId="archive-source-hint" htmlFor="archive-source-input">
                <div className="flex items-center gap-2">
                  <Input id="archive-source-input" value={draft.sourcePath} onChange={(e) => setDraft({ ...draft, sourcePath: e.target.value })} placeholder={draft.scheduleMode === "onconnect" ? t("DCIM/Camera") : "\\NAS-HOME\\Media\\Downloads"} className="h-8 font-mono text-xs" />
                  <Button id="archive-source-browse" size="icon" variant="outline" disabled={pickingField !== null || draft.scheduleMode === "onconnect"} aria-label={t("Выбрать папку")} className="h-8 w-8 shrink-0" onClick={async () => { setPickingField("source"); try { const picked = await pickFolder(); if (picked) setDraft((d) => ({ ...d, sourcePath: picked })); } finally { setPickingField(null); } }}>
                    {pickingField === "source" ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
                  </Button>
                </div>
              </FormField>
              <FormField label={t("Приёмник")} hint={t("Корень архива; внутри создаётся выбранная структура папок")} hintId="archive-target-hint" htmlFor="archive-target-input">
                <div className="flex items-center gap-2">
                  <Input id="archive-target-input" value={draft.targetPath} onChange={(e) => setDraft({ ...draft, targetPath: e.target.value })} placeholder="\\NAS-HOME\Archive" className="h-8 font-mono text-xs" />
                  <Button id="archive-target-browse" size="icon" variant="outline" disabled={pickingField !== null} aria-label={t("Выбрать папку")} className="h-8 w-8 shrink-0" onClick={async () => { setPickingField("target"); try { const picked = await pickFolder(); if (picked) setDraft((d) => ({ ...d, targetPath: picked })); } finally { setPickingField(null); } }}>
                    {pickingField === "target" ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
                  </Button>
                </div>
              </FormField>
            </div>
            <FormField label={t("Типы файлов")} hint={t("Без звёздочки и точки: zip, pdf. Пустой список — все файлы")} hintId="archive-types-hint">
              <CustomMultiSelect id="archive-types-multiselect" value={draft.fileTypes} onChange={(v) => setDraft({ ...draft, fileTypes: v })} presets={ARCHIVE_TYPE_PRESETS} />
            </FormField>
            <div className="flex items-center gap-2">
              <Button id="btn-archive-source-check" size="sm" variant="outline" className="gap-1.5" onClick={() => checkSource(draft.sourcePath, draft.fileTypes)} disabled={srcChecking}>
                {srcChecking ? <Spinner className="h-3.5 w-3.5" /> : <Search className="h-3.5 w-3.5" />}
                {t("Проверить папку")}</Button>
              {srcPreview && !srcChecking && (
                <span className="text-[11px] text-muted-foreground">
                  {t("Найдено {v1} {v2} на {v3}", { v1: (srcPreview.files), v2: (plural(srcPreview.files, "файл", "файла", "файлов")), v3: (fmtBytes(srcPreview.bytes)) })}
                </span>
              )}
            </div>
            <div className="app-scroll min-h-0 flex-1 overflow-y-auto rounded-lg border border-border p-2" id="archive-source-preview">
              {srcPreview === null ? (
                <div className="flex h-full min-h-24 items-center justify-center px-4 text-center text-[11px] text-muted-foreground">
                  {t("«Проверить папку» покажет, сколько файлов и какой объём сейчас попадут под правило")}
                </div>
              ) : (
                <div className="flex h-full min-h-0 flex-col gap-2">
                  <div className="grid grid-cols-2 gap-2">
                    <StatTile id="archive-src-files" label={t("Файлов")} value={String(srcPreview.files)} className="text-center" />
                    <StatTile id="archive-src-bytes" label={t("Объём")} value={fmtBytes(srcPreview.bytes)} className="text-center" />
                  </div>
                  {srcPreview.truncated && (
                    <div className="text-[11px] text-muted-foreground">{t("Показаны первые найденные файлы — счётчик включает все подходящие")}</div>
                  )}
                  <div className="app-scroll min-h-0 flex-1 overflow-y-auto font-mono text-[11px] leading-relaxed text-muted-foreground" id="archive-src-samples">
                    {srcPreview.samples.map((s) => (
                      <div key={s} className="truncate">{s}</div>
                    ))}
                  </div>
                </div>
              )}
            </div>
          </div>
        )}

        {/* ── Архивация: тип (перенос/копирование/сжатие), формат, степень, имя ── */}
        {archiveTab === "mode" && (
          <div className="space-y-3">
            <FormField label={t("Тип архивации")} hint={draft.archiveMode === "zip" ? t("Все подходящие файлы пакуются в один архив") : t("Файлы раскладываются по структуре приёмника как есть")} hintId="archive-mode-hint">
              <CustomSelect
                id="archive-mode-select"
                value={draft.archiveMode}
                onChange={(v) => setDraft({ ...draft, archiveMode: v as "plain" | "zip" })}
                options={[
                  { value: "plain", label: draft.kind === "copy" ? t("Копирование") : t("Перенос"), hint: t("папка-архив: файлы по структуре") },
                  { value: "zip", label: t("Сжатие"), hint: t("один архив; движок RustyRar") },
                ]}
                ariaLabel={t("Тип архивации")}
              />
            </FormField>
            {draft.archiveMode === "plain" && (
              <FormField label={t("Оригиналы")} hint={draft.kind === "copy" ? t("В архив кладётся копия, источник не трогается") : t("Файлы переезжают — источник становится пустым")} hintId="archive-kind-hint">
                <CustomSelect
                  id="archive-kind-select"
                  value={draft.kind}
                  onChange={(v) => setDraft({ ...draft, kind: v as "move" | "copy" })}
                  options={[
                    { value: "move", label: t("Перенос"), hint: t("оригинал исчезает с источника") },
                    { value: "copy", label: t("Копирование"), hint: t("в архив копия, источник остаётся") },
                  ]}
                  ariaLabel={t("Действие с оригиналами")}
                />
              </FormField>
            )}
            {draft.archiveMode === "zip" && (
              <>
                <FormField
                  label={t("Формат архива")}
                  hint={engine === null ? t("Проверяется наличие движка…") : engine.found ? t("Движок: RustyRar {v1}", { v1: (engine.version ?? "") }) : t("RustyRar не найден — доступен только встроенный ZIP")}
                  hintId="archive-format-hint"
                >
                  <CustomSelect
                    id="archive-format-select"
                    value={draft.compressFormat}
                    onChange={(v) => setDraft({ ...draft, compressFormat: v as CompressFormat })}
                    options={[
                      { value: "zip", label: ".zip", hint: t("встроенный ZIP — работает без внешних движков") },
                    ]}
                    ariaLabel={t("Формат архива")}
                  />
                </FormField>
                <FormField label={t("Степень сжатия")} hint={draft.compressFormat === "zip" ? t("Для ZIP: 1 быстрая … 9 максимальная") : t("Учитывается форматом архива")} hintId="archive-level-hint">
                  <CustomSelect
                    id="archive-zip-level"
                    value={draft.zipLevel}
                    onChange={(v) => setDraft({ ...draft, zipLevel: v })}
                    options={[
                      { value: "1", label: t("Быстрая"), hint: t("минимум времени, файл крупнее") },
                      { value: "6", label: t("Обычная"), hint: t("баланс скорости и размера") },
                      { value: "9", label: t("Максимальная"), hint: t("минимальный размер, дольше") },
                    ]}
                    ariaLabel={t("Степень сжатия")}
                  />
                </FormField>
                <FormField label={t("Шаблон имени архива")} hint={t("{name} — имя файла или папки, {date} — дата, {time} — время, {n} — номер архива. Пусто — шаблон по умолчанию: {name} {date} {time} {n}")} hintId="archive-name-zip-hint" htmlFor="archive-name-zip-input">
                  <Input id="archive-name-zip-input" value={draft.archiveName} onChange={(e) => setDraft({ ...draft, archiveName: e.target.value })} placeholder="{name} {date} {time} {n}" className="h-8 font-mono text-xs" />
                </FormField>
                <FormField label={t("Оригиналы после сжатия")} hint={draft.zipDeleteOriginals ? t("Источник очищается после упаковки") : t("Оригиналы остаются на месте")} hintId="archive-zip-originals-hint">
                  <CustomSelect
                    id="archive-zip-originals"
                    value={draft.zipDeleteOriginals ? "delete" : "keep"}
                    onChange={(v) => setDraft({ ...draft, zipDeleteOriginals: v === "delete" })}
                    options={[
                      { value: "keep", label: t("Оставить"), hint: t("оригиналы остаются на месте") },
                      { value: "delete", label: t("Удалить"), hint: t("источник очищается после упаковки") },
                    ]}
                    ariaLabel={t("Оригиналы после сжатия")}
                  />
                </FormField>
              </>
            )}
          </div>
        )}

        {/* ── Структура: уровни год/месяц/день/час в любом составе и порядке + живой предпросмотр ── */}
        {archiveTab === "structure" && (
          <div className="space-y-3">
            <div className="rounded-lg border border-border p-3" id="archive-structure-levels">
              <div className="mb-2 text-xs font-medium">{t("Уровни папок")}<span className="ml-2 font-normal text-muted-foreground">{t("включайте нужные, стрелками задайте порядок вложенности")}</span></div>
              <div className="space-y-1.5">
                {STRUCT_LEVELS.map((lvl) => {
                  const on = draft.structure.includes(lvl.id);
                  return (
                    <div key={lvl.id} className="flex items-center gap-2">
                      <Switch id={`archive-struct-${lvl.id}`} checked={on} onCheckedChange={() => toggleLevel(lvl.id)} aria-label={t(lvl.label)} />
                      <span className={cn("flex-1 text-xs", !on && "text-muted-foreground")}>{t(lvl.label)}</span>
                      {on && (
                        <span className="flex items-center gap-0.5">
                          <Button id={`archive-struct-up-${lvl.id}`} size="icon" variant="ghost" className="h-6 w-6" disabled={draft.structure.indexOf(lvl.id) === 0} onClick={() => moveLevel(lvl.id, -1)} aria-label={t("Выше")}>
                            <ArrowUp className="h-3 w-3" />
                          </Button>
                          <Button id={`archive-struct-down-${lvl.id}`} size="icon" variant="ghost" className="h-6 w-6" disabled={draft.structure.indexOf(lvl.id) === draft.structure.length - 1} onClick={() => moveLevel(lvl.id, 1)} aria-label={t("Ниже")}>
                            <ArrowDown className="h-3 w-3" />
                          </Button>
                        </span>
                      )}
                    </div>
                  );
                })}
              </div>
              {draft.structure.length > 0 && (
                <div className="mt-2 text-[11px] text-muted-foreground">
                  {t("Порядок:")} <span className="font-medium">{draft.structure.map((id) => STRUCT_LEVELS.find((l) => l.id === id)?.label ?? id).join(" → ")}</span>
                </div>
              )}
            </div>
            <FormField label={t("Дата для структуры")} hint={t("Какая дата определяет папки")} hintId="archive-datesource-hint">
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
            <div className="rounded-lg border border-border p-3" id="archive-structure-preview">
              <div className="mb-1.5 text-[11px] text-muted-foreground">{t("Так это будет выглядеть в приёмнике:")}</div>
              <div className="break-all font-mono text-xs" data-testid="archive-structure-path">{structurePreview()}</div>
              {draft.structure.length === 0 && (
                <div className="mt-1.5 text-[11px] text-muted-foreground">{t("Плоский режим: файлы и архивы кладутся прямо в приёмник")}</div>
              )}
            </div>
          </div>
        )}

        {/* ── Условия: расписание/подключение + удержание архивов ── */}
        {archiveTab === "conditions" && (
          <div className="space-y-3">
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
            <div className="grid gap-3 sm:grid-cols-2">
              <FormField label={t("Тихие часы: с")} hint={t("Не запускать внутри окна, например с 09:00 до 18:00 — правило подождёт его конца. Пусто — ограничений нет")} hintId="archive-quiet-hint" htmlFor="archive-quiet-start">
                <div className="flex items-center gap-1.5">
                  <Input id="archive-quiet-start" type="time" value={draft.quietStart} onChange={(e) => setDraft({ ...draft, quietStart: e.target.value })} className="h-8 w-24 font-mono text-xs" />
                  <span className="text-[11px] text-muted-foreground">{t("до")}</span>
                  <Input id="archive-quiet-end" type="time" value={draft.quietEnd} onChange={(e) => setDraft({ ...draft, quietEnd: e.target.value })} className="h-8 w-24 font-mono text-xs" />
                </div>
              </FormField>
              <FormField label={t("Мин. свободно на приёмнике, МБ")} hint={t("Перед запуском проверяется свободное место: если меньше — запуск пропускается и пишется в журнал. 0 — не проверять")} hintId="archive-minfree-hint" htmlFor="archive-minfree-input">
                <Input id="archive-minfree-input" type="number" min={0} value={draft.minFreeMb} onChange={(e) => setDraft({ ...draft, minFreeMb: e.target.value })} className="h-8 font-mono text-xs" placeholder="0" />
              </FormField>
            </div>
            <FormField label={t("Удержание архивов")} hint={t("Старые архивы удаляются автоматически после каждого успешного запуска")} hintId="archive-retention-hint">
              <CustomSelect
                id="archive-retention-mode"
                value={draft.retentionMode}
                onChange={(v) => setDraft({ ...draft, retentionMode: v as "none" | "days" | "count" })}
                options={[
                  { value: "none", label: t("Без очистки"), hint: t("архивы хранятся бессрочно") },
                  { value: "days", label: t("Хранить N дней"), hint: t("удалять архивы старше срока") },
                  { value: "count", label: t("Хранить N последних"), hint: t("держать только последние архивы") },
                ]}
                ariaLabel={t("Удержание архивов")}
              />
            </FormField>
            {draft.retentionMode !== "none" && (
              <FormField
                label={draft.retentionMode === "days" ? t("Срок хранения, дней") : t("Сколько хранить")}
                hint={draft.retentionMode === "days" ? t("Например 30 — архивы старше месяца удаляются") : t("Например 10 — останутся 10 последних дневных папок или архивов")}
                hintId="archive-retention-value-hint"
                htmlFor="archive-retention-value"
              >
                <Input id="archive-retention-value" type="number" min={1} value={draft.retentionValue} onChange={(e) => setDraft({ ...draft, retentionValue: e.target.value })} className="h-8 font-mono text-xs" />
              </FormField>
            )}
          </div>
        )}

        {/* ── Версии: «локальный git попроще» — копии перезаписанных файлов + откат ── */}
        {archiveTab === "versions" && (
          <div className="space-y-3" id="archive-versions-beta">
            <div className="rounded-lg border border-dashed border-border p-4">
              <div className="mb-2 flex items-center gap-2">
                <Badge variant="accent">БЕТА</Badge>
                <span className="text-sm font-medium">{t("Версионирование папки")}</span>
              </div>
              <p className="text-xs leading-relaxed text-muted-foreground">
                {t("Перед перезаписью файла в приёмнике его прежняя копия убирается в .dw-versions: файл можно откатить к любой из прошлых версий кнопкой «Версии» в таблице. Настраивается, сколько версий или сколько дней хранить.")}
              </p>
              <div className="mt-3">
                <SwitchRow id="archive-versions-switch" mutedLabel label={t("Включить версионирование")} checked={draft.versioning} onChange={(v) => { setDraft({ ...draft, versioning: v }); if (v) setArchiveTab("versions"); }} />
              </div>
              {draft.versioning && (
                <div className="mt-3 space-y-3">
                  <FormField label={t("Папка наблюдения")} hint={t("версии хранятся в подпапке .dw-versions этой папки")} hintId="archive-version-source-hint" htmlFor="archive-version-source">
                    <div className="flex items-center gap-2">
                      <Input id="archive-version-source" value={draft.versionSource} onChange={(e) => setDraft({ ...draft, versionSource: e.target.value })} placeholder={t("\\\\NAS-HOME\\Общая")} className="h-8 flex-1 font-mono text-xs" />
                      <Button
                        id="archive-version-browse"
                        size="icon"
                        variant="outline"
                        disabled={pickingField !== null}
                        aria-label={t("Выбрать папку")}
                        className="h-8 w-8 shrink-0"
                        onClick={async () => { setPickingField("version"); try { const picked = await pickFolder(); if (picked) setDraft((d) => ({ ...d, versionSource: picked })); } finally { setPickingField(null); } }}
                      >
                        {pickingField === "version" ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
                      </Button>
                    </div>
                  </FormField>
                  <FormField label={t("Запускать")} hint={draft.versionTrigger === "change" ? t("проверка при каждом прогоне планировщика — не чаще раза в минуту на правило") : t("фиксация версий в указанное время")} hintId="archive-version-trigger-hint">
                    <CustomSelect
                      id="archive-version-trigger"
                      value={draft.versionTrigger}
                      onChange={(v) => setDraft({ ...draft, versionTrigger: v as "change" | "schedule" })}
                      options={[
                        { value: "change", label: t("При изменении файлов"), hint: t("копия старой версии сохраняется при первой перемене файла") },
                        { value: "schedule", label: t("По расписанию"), hint: t("как правила архивации: дни, время или интервал") },
                      ]}
                      ariaLabel={t("Условия запуска версий")}
                    />
                  </FormField>
                  {draft.versionTrigger === "schedule" && (
                    <SchedulePicker
                      idPrefix="archive"
                      value={{ intervalHours: draft.intervalHours, scheduleDays: draft.scheduleDays, scheduleTime: draft.scheduleTime, mode: draft.scheduleMode }}
                      onChange={(v) => setDraft({ ...draft, intervalHours: v.intervalHours, scheduleDays: v.scheduleDays, scheduleTime: v.scheduleTime, scheduleMode: v.mode })}
                      intervalLabel={t("Интервал проверки, ч")}
                      intervalHint={t("Как часто правило проверяет папку-источник")}
                    />
                  )}
                  <div className="grid gap-3 sm:grid-cols-2">
                  <FormField label={t("Что хранить")} hint={t("Старые версии удаляются после каждого запуска")} hintId="archive-versions-keep-hint">
                    <CustomSelect
                      id="archive-versions-keep-mode"
                      value={draft.versionKeepMode}
                      onChange={(v) => setDraft({ ...draft, versionKeepMode: v as "count" | "days" })}
                      options={[
                        { value: "count", label: t("N последних версий"), hint: t("у каждого файла свои версии") },
                        { value: "days", label: t("Версии за N дней"), hint: t("более старые удаляются") },
                      ]}
                      ariaLabel={t("Хранение версий")}
                    />
                  </FormField>
                  <FormField label={draft.versionKeepMode === "days" ? t("Сколько дней") : t("Сколько версий")} hint={t("Например 10")} hintId="archive-versions-keep-value-hint" htmlFor="archive-versions-keep-value">
                    <Input id="archive-versions-keep-value" type="number" min={1} value={draft.versionKeepValue} onChange={(e) => setDraft({ ...draft, versionKeepValue: e.target.value })} className="h-8 font-mono text-xs" />
                  </FormField>
                </div>
                </div>
              )}
            </div>
          </div>
        )}
      </EditorDialog>
    </div>
  );
}

function typeLabel(r: ArchiveRuleDTO): string {
  if (r.versioning && r.versionSource) return t("Версии");
  if (r.archiveMode === "zip") {
    return `${t("Сжатие")} ${FORMAT_EXT[r.compressFormat] ?? ".zip"}`;
  }
  if (r.originalAction === "keep") return t("Копирование");
  if (r.originalAction === "delete") return t("Копирование с удалением");
  return t("Перенос");
}

function retentionLabel(r: ArchiveRuleDTO): string {
  if (r.retentionMode === "days") return t("хранить {v1} дн.", { v1: (r.retentionValue) });
  if (r.retentionMode === "count") return t("хранить {v1} арх.", { v1: (r.retentionValue) });
  return "";
}

function structureText(s: string | undefined): string {
  const v = (s ?? "ymd").toLowerCase();
  const names: Record<string, string> = { y: "Год", m: "Месяц", d: "День", h: "Час" };
  const parts = v.split("").filter((c) => names[c]).map((c) => t(names[c]));
  return parts.length ? parts.join("\\") : t("плоско");
}
