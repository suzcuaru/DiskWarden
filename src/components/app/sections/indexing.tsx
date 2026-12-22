"use client";

import { t, plural, numberLocale } from "@/lib/i18n";

import { useCallback, useEffect, useRef, useState } from "react";
import {
  Database,
  File,
  FileArchive,
  FileImage,
  FileText,
  FileVideo,
  FolderOpen,
  FolderPlus,
  HardDriveDownload,
  Music,
  Package,
  RefreshCw,
  Search,
  SearchX,
  TriangleAlert,
  Trash2,
  X,
} from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { fmtAgo, fmtBytes, fmtDurationSec } from "@/lib/format";
import { fetchJson, fetchJsonOk, pickFolder } from "@/lib/client-api";
import { CustomSelect } from "../custom-select";
import { InfoHint } from "../custom-tooltip";
import { useReadOnly } from "@/components/app/access";
import {
  Badge,
  ConfirmDialog,
  DataTable,
  EmptyState,
  LoadingRows,
  PageHeader,
  Panel,
  ProgressBar,
  Segmented,
  Spinner,
  StatTile,
  SwitchRow,
  Th,
} from "../ui-kit";
import type {
  IndexFullSearchDTO,
  IndexJobDTO,
  IndexSourceDTO,
  IndexStatusDTO,
  OcrPackDTO,
} from "@/lib/types";

interface IndexSectionProps {
  refresh: () => Promise<void>;
}

/** Подразделы вкладки: полнотекстовый поиск и настройка источников индексации. */
type IndexView = "search" | "setup";

/** Страница выдачи полнотекстового поиска; «Показать ещё» добавляет следующую. */
const SEARCH_LIMIT = 50;

export function IndexSection({ refresh }: IndexSectionProps) {
  const [view, setView] = useState<IndexView>("search");

  return (
    <div className="space-y-5" data-testid="section-index">
      <PageHeader
        id="index-header"
        title={t("Индексация")}
        description={t("Индекс делает поиск файлов мгновенным, не опрашивая сами диски. Индексы выключены по умолчанию — включите их на дисках, где нужен быстрый поиск.")}
        actions={
          <Segmented<IndexView>
            id="index-viewmode"
            ariaLabel={t("Раздел индексации")}
            value={view}
            onChange={setView}
            options={[
              { value: "search", label: t("Поиск") },
              { value: "setup", label: t("Настройка индекса") },
            ]}
          />
        }
      />

      {view === "search" ? <FileSearch /> : <IndexSetup onChanged={refresh} />}
    </div>
  );
}

// ─────────────── Поиск: FTS5 по именам и содержимому файлов ───────────────

function FileSearch() {
  const [query, setQuery] = useState("");
  const [debounced, setDebounced] = useState("");
  const [sourceId, setSourceId] = useState("");
  const [sources, setSources] = useState<IndexSourceDTO[] | null>(null);
  const [data, setData] = useState<{ key: string; dto: IndexFullSearchDTO } | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const readOnly = useReadOnly();

  const ready = debounced.length >= 2;
  /** Ключ запроса (запрос + источник) — по нему отличаем свежий ответ от устаревшего. */
  const key = `${debounced}\u0001${sourceId}`;

  // источники для фильтра
  useEffect(() => {
    let cancelled = false;
    fetchJson<IndexSourceDTO[]>("/api/index/sources").then((d) => {
      if (!cancelled && Array.isArray(d)) setSources(d);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  // debounce ввода: 250 мс после последнего нажатия
  useEffect(() => {
    debounceRef.current = setTimeout(() => setDebounced(query.trim()), 250);
    return () => {
      if (debounceRef.current) clearTimeout(debounceRef.current);
    };
  }, [query]);

  // запрос к API: первая страница выдачи (короткий запрос не отправляется)
  useEffect(() => {
    if (debounced.length < 2) return;
    let cancelled = false;
    fetchJsonOk<IndexFullSearchDTO>(
      `/api/index/full-search?q=${encodeURIComponent(debounced)}&limit=${SEARCH_LIMIT}&offset=0${sourceId ? `&sourceId=${encodeURIComponent(sourceId)}` : ""}`,
    ).then((d) => {
      if (!cancelled && d && Array.isArray(d.results)) setData({ key, dto: d });
    });
    return () => {
      cancelled = true;
    };
  }, [debounced, sourceId]);

  const stale = ready && (!data || data.key !== key);
  /** Свежая выдача; во время ввода показываем прошлую приглушённо. */
  const shown = data ? data.dto : null;
  const dimmed = ready && stale && !!data;

  /** Enter — искать сразу, не дожидаясь debounce. */
  const searchNow = () => {
    if (debounceRef.current) {
      clearTimeout(debounceRef.current);
      debounceRef.current = null;
    }
    setDebounced(query.trim());
  };

  /** Открыть файл в проводнике (клик по имени в результатах). */
  const revealFile = async (path: string) => {
    const r = await fetchJson<{ ok?: boolean; error?: string }>("/api/index/reveal", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path }),
    });
    if (!r?.ok) {
      toast({ title: t("Не удалось открыть файл в проводнике"), description: r?.error });
    }
  };

  // «Показать ещё»: следующая страница, дописываем к результатам
  const showMore = async () => {
    if (!data || data.key !== key || loadingMore) return;
    setLoadingMore(true);
    const d = await fetchJsonOk<IndexFullSearchDTO>(
      `/api/index/full-search?q=${encodeURIComponent(debounced)}&limit=${SEARCH_LIMIT}&offset=${data.dto.results.length}${sourceId ? `&sourceId=${encodeURIComponent(sourceId)}` : ""}`,
    );
    if (d && Array.isArray(d.results)) {
      setData((prev) => {
        if (!prev || prev.key !== key) return prev;
        const seen = new Set(prev.dto.results.map((r) => r.fileId));
        return {
          key,
          dto: { total: d.total, results: [...prev.dto.results, ...d.results.filter((r) => !seen.has(r.fileId))] },
        };
      });
    }
    setLoadingMore(false);
  };

  const sourceOptions = [
    { value: "", label: t("Все источники") },
    ...(sources ?? []).filter((s) => s.enabled).map((s) => ({ value: s.id, label: s.path })),
  ];

  return (
    <Panel
      id="index-search-card"
      testId="index-search"
    >
      <div className="space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative min-w-0 flex-1">
            <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              id="index-search-input"
              ref={inputRef}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") searchNow();
              }}
              placeholder={t("Найти файл… например, отчёт или .pdf")}
              className="pl-9 pr-8"
              aria-label={t("Поиск файлов по индексу")}
              data-testid="index-search-input"
            />
            {query && (
              <button
                type="button"
                id="index-search-clear"
                aria-label={t("Очистить")}
                onClick={() => {
                  setQuery("");
                  inputRef.current?.focus();
                }}
                className="absolute right-2 top-1/2 -translate-y-1/2 rounded p-1 text-muted-foreground transition-colors hover:text-foreground"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            )}
          </div>
          <CustomSelect
            id="index-search-source"
            className="w-40 shrink-0"
            triggerClassName="h-9 px-2.5 text-xs"
            ariaLabel={t("Источник для поиска")}
            value={sourceId}
            onChange={setSourceId}
            options={sourceOptions}
          />
        </div>

        <div className="min-h-[1rem] text-[11px] text-muted-foreground" id="index-search-status">
          {!ready ? (
            <span>{t("Введите минимум 2 символа — поиск идёт по индексу мгновенно, диски не опрашиваются.")}</span>
          ) : stale ? (
            <span className="inline-flex items-center gap-1.5">
              <Spinner className="h-3 w-3" />
              {t("Поиск…")}</span>
          ) : shown ? (
            <span data-testid="index-search-status">
              {t("Найдено:")}{" "}<b className="text-foreground">{shown.total.toLocaleString(numberLocale)}</b> {plural(shown.total, "файл", "файла", "файлов")}
            </span>
          ) : null}
        </div>

        {!ready ? (
          <EmptyState
            id="index-search-idle"
            testId="index-search-idle"
            icon={<Search className="h-5 w-5" />}
            title={t("Введите запрос")}
            description={t("Поиск работает по индексу: имена файлов и их содержимое. Введите минимум 2 символа.")}
          />
        ) : !shown ? (
          <LoadingRows rows={2} />
        ) : shown.results.length === 0 && !dimmed ? (
          <EmptyState
            id="index-search-empty"
            testId="index-search-empty"
            icon={<SearchX className="h-5 w-5" />}
            title={t("Ничего не найдено")}
            description={t("Попробуйте более короткий запрос, проверьте раскладку или выберите другой источник.")}
          />
        ) : (
          <div className={cn(dimmed && "pointer-events-none opacity-60")}>
            <DataTable
              testId="index-search-results"
              head={
                <tr>
                  <Th>{t("Файл")}</Th>
                  <Th className="hidden sm:table-cell">{t("Папка")}</Th>
                  <Th className="text-right">{t("Размер")}</Th>
                  <Th className="hidden text-right md:table-cell">{t("Изменён")}</Th>
                  <Th className="text-center">{t("Тип")}</Th>
                </tr>
              }
              rows={
                <>
                  {shown.results.map((f) => (
                    <tr key={f.fileId} className="border-t border-border transition-colors hover:bg-accent/40" data-testid="index-search-row">
                      <td className="max-w-72 px-3 py-2 text-xs">
                        <button
                          type="button"
                          data-testid="index-reveal-file"
                          disabled={readOnly}
                          onClick={() => void revealFile(f.path)}
                          className="flex w-full items-center gap-2 truncate rounded text-left font-medium text-foreground outline-none transition-colors hover:text-success focus-visible:ring-2 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50"
                        >
                          <ExtIcon ext={f.ext} />
                          <span className="truncate">{f.name}</span>
                        </button>
                        {f.snippet && (
                          <div className="mt-1 line-clamp-2 text-[11px] leading-snug text-muted-foreground" data-testid="index-search-snippet">
                            <Snippet snippet={f.snippet} />
                          </div>
                        )}
                      </td>
                      <td className="hidden max-w-56 px-3 py-2 text-xs sm:table-cell">
                        <div className="flex items-center gap-1 truncate font-mono text-[11px] text-muted-foreground">
                          <FolderOpen className="h-3 w-3 shrink-0 text-muted-foreground/60" />
                          {f.path}
                        </div>
                      </td>
                      <td className="whitespace-nowrap px-2 py-2 text-right font-mono text-[11px] text-muted-foreground tabular-nums">{fmtBytes(f.sizeBytes, 1)}</td>
                      <td className="hidden whitespace-nowrap px-2 py-2 text-right font-mono text-[11px] text-muted-foreground md:table-cell">{fmtAgo(f.modifiedAt)}</td>
                      <td className="px-3 py-2 text-center">
                        <Badge variant="neutral" className="max-w-24 text-[10px] uppercase">
                          <span className="truncate">{f.ext}</span>
                        </Badge>
                      </td>
                    </tr>
                  ))}
                </>
              }
            />
            {shown.results.length < shown.total && (
              <div className="pt-3 text-center">
                <Button id="index-search-more" variant="outline" size="sm" disabled={loadingMore || dimmed} onClick={() => void showMore()} data-testid="index-search-more">
                  {loadingMore ? <Spinner className="h-3.5 w-3.5" /> : <RefreshCw className="h-3.5 w-3.5" />}
                  {t("Показать ещё")} ({shown.results.length.toLocaleString(numberLocale)} {t("из")} {shown.total.toLocaleString(numberLocale)})
                </Button>
              </div>
            )}
          </div>
        )}
      </div>
    </Panel>
  );
}

/** Сниппет с маркерами <mark>…</mark> из бэкенда — рендер как настоящие React-элементы, не innerHTML. */
function Snippet({ snippet }: { snippet: string }) {
  const parts = snippet.split(/<\/?mark>/g);
  return (
    <>
      {parts.map((part, i) =>
        i % 2 === 1 ? (
          <mark key={i} className="rounded-sm bg-warning/25 text-inherit">
            {part}
          </mark>
        ) : (
          <span key={i}>{part}</span>
        ),
      )}
    </>
  );
}

// ─────────────── Настройка индексации: источники, статус, OCR-пак ───────────────

function IndexSetup({ onChanged }: { onChanged?: () => Promise<void> | void }) {
  const [sources, setSources] = useState<IndexSourceDTO[] | null>(null);
  const [status, setStatus] = useState<IndexStatusDTO | null>(null);
  const [ocrPack, setOcrPack] = useState<OcrPackDTO | null>(null);
  const [jobId, setJobId] = useState<string | null>(null);
  const [job, setJob] = useState<IndexJobDTO | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [removing, setRemoving] = useState<IndexSourceDTO | null>(null);
  const [newPath, setNewPath] = useState("");
  const [newAuto, setNewAuto] = useState(true);
  const [adding, setAdding] = useState(false);
  const [picking, setPicking] = useState(false);
  // установка/обновление OCR-пака из zip-архива
  const [packPath, setPackPath] = useState("");
  const [packBusy, setPackBusy] = useState(false);
  const [packPicking, setPackPicking] = useState(false);

  const loadSources = useCallback(async () => {
    const d = await fetchJson<IndexSourceDTO[]>("/api/index/sources");
    if (Array.isArray(d)) setSources(d);
  }, []);

  const loadStatus = useCallback(async () => {
    const d = await fetchJsonOk<IndexStatusDTO>("/api/index/status");
    if (d) setStatus(d);
  }, []);

  const loadOcrPack = useCallback(async () => {
    const d = await fetchJsonOk<OcrPackDTO>("/api/index/ocr-pack");
    if (d) setOcrPack(d);
  }, []);

  /** Установка/обновление OCR-пака из zip-архива: бэкенд проверяет состав
      (llama-server.exe, модель и mmproj GGUF, манифест PACK.json с SHA-256),
      распаковывает в %ProgramData%\DiskWarden\ocr-pack\ и поднимает sidecar. */
  const installPack = async () => {
    const p = packPath.trim();
    if (!p) {
      toast({ title: t("Укажите путь к zip-архиву OCR-пака"), variant: "destructive" });
      return;
    }
    setPackBusy(true);
    try {
      const res = await fetchJson<{ ok?: boolean; version?: string | null; error?: string }>("/api/index/ocr-pack/install", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ zipPath: p }),
      });
      if (!res?.ok) throw new Error(res?.error ?? t("Не удалось установить OCR-пак"));
      toast({ title: res.version ? t("OCR-пак установлен, версия: {v1}", { v1: res.version }) : t("OCR-пак установлен") });
      setPackPath("");
      await loadOcrPack();
    } catch (e) {
      toast({ title: t("Ошибка установки OCR-пака"), description: e instanceof Error ? e.message : undefined, variant: "destructive" });
    } finally {
      setPackBusy(false);
    }
  };

  /** нативный выбор zip-архива (в веб-режиме кнопка скрыта) */
  const browsePack = async () => {
    setPackPicking(true);
    try {
      const p = await pickFolder();
      if (p) setPackPath(p);
    } catch {
      toast({ title: t("Не удалось открыть диалог выбора папки"), variant: "destructive" });
    } finally {
      setPackPicking(false);
    }
  };

  // первичная загрузка при открытии вкладки
  useEffect(() => {
    void loadSources();
    void loadStatus();
    void loadOcrPack();
  }, [loadSources, loadStatus, loadOcrPack]);

  // что-то сканируется: наш job, глобальный статус или отдельный источник
  const scanning =
    (status?.scanning ?? false) ||
    jobId !== null ||
    (sources ?? []).some((s) => s.status === "scanning");

  // глобальный статус и счётчики: раз в секунду, пока идёт сканирование
  useEffect(() => {
    if (!scanning) return;
    const iv = setInterval(() => {
      void loadStatus();
      void loadSources();
    }, 1000);
    return () => clearInterval(iv);
  }, [scanning, loadStatus, loadSources]);

  // поллинг активного job'а пересканирования: каждые 400 мс до done=true (паттерн sections/cleanup)
  useEffect(() => {
    if (!jobId) return;
    let cancelled = false;
    let finished = false;
    const poll = async () => {
      if (cancelled || finished) return;
      const j = await fetchJsonOk<IndexJobDTO>(`/api/index/job?id=${encodeURIComponent(jobId)}`);
      if (cancelled || finished || !j) return;
      setJob(j);
      if (j.done) {
        finished = true;
        setJobId(null);
        setJob(null);
        if (j.summary) {
          toast({
            title: t("Индексация завершена"),
            description: t("{v1} файлов · {v2}", { v1: (j.summary.filesIndexed.toLocaleString(numberLocale)), v2: (fmtDurationSec(j.summary.durationSec)) }),
          });
        }
        if (j.errors > 0) {
          toast({ title: t("Индексация завершена с ошибками"), description: t("Ошибок: {v1}", { v1: (j.errors.toLocaleString(numberLocale)) }), variant: "destructive" });
        }
        await loadSources();
        await loadStatus();
        void onChanged?.();
      }
    };
    void poll();
    const iv = setInterval(() => void poll(), 400);
    return () => {
      cancelled = true;
      clearInterval(iv);
    };
  }, [jobId, loadSources, loadStatus, onChanged]);

  // тумблеры источника: PATCH {enabled?, auto?}
  const patchSource = async (s: IndexSourceDTO, body: { enabled?: boolean; auto?: boolean }) => {
    setBusyId(s.id);
    try {
      await fetchJson(`/api/index/sources/${encodeURIComponent(s.id)}`, {
        method: "PATCH",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      });
      await loadSources();
      await loadStatus();
    } finally {
      setBusyId(null);
    }
  };

  // полный перескан источника: запуск job'а → поллинг в эффекте выше
  const rescan = async (s: IndexSourceDTO) => {
    setBusyId(s.id);
    try {
      const r = await fetchJson<{ ok?: boolean; jobId?: string; error?: string }>(`/api/index/sources/${encodeURIComponent(s.id)}/rescan`, { method: "POST" });
      if (!r?.ok || !r.jobId) {
        toast({ title: t("Не удалось запустить пересканирование"), description: r?.error, variant: "destructive" });
        return;
      }
      setJob(null);
      setJobId(r.jobId);
    } finally {
      setBusyId(null);
    }
  };

  // удаление источника (после подтверждения): DELETE удаляет и строки индекса
  const confirmRemove = async () => {
    const s = removing;
    if (!s) return;
    setBusyId(s.id);
    try {
      const r = await fetchJson<{ ok?: boolean; error?: string }>(`/api/index/sources/${encodeURIComponent(s.id)}`, { method: "DELETE" });
      setRemoving(null);
      if (!r?.ok) {
        toast({ title: t("Не удалось удалить источник"), description: r?.error, variant: "destructive" });
        return;
      }
      toast({ title: t("Источник удалён из индекса"), description: s.path });
      await loadSources();
      await loadStatus();
      void onChanged?.();
    } finally {
      setBusyId(null);
    }
  };

  // добавить папку: POST {kind:"folder", path}
  const addFolder = async () => {
    const path = newPath.trim();
    if (!path) return;
    setAdding(true);
    try {
      const r = await fetchJson<{ ok?: boolean; id?: string; error?: string }>("/api/index/sources", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ kind: "folder", path }),
      });
      if (!r?.ok) {
        toast({ title: t("Не удалось добавить папку"), description: r?.error, variant: "destructive" });
        return;
      }
      // авто-режим у нового источника включён по умолчанию; если тумблер снят — выключаем сразу
      if (!newAuto && r.id) {
        await fetchJson(`/api/index/sources/${encodeURIComponent(r.id)}`, {
          method: "PATCH",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ auto: false }),
        });
      }
      setNewPath("");
      setNewAuto(true);
      toast({ title: t("Папка добавлена в индекс"), description: path });
      await loadSources();
      await loadStatus();
      void onChanged?.();
    } finally {
      setAdding(false);
    }
  };

  // выбор пути: нативный диалог на машине с ядром; в веб-режиме — ручной ввод
  const browseFolder = async () => {
    setPicking(true);
    try {
      const picked = await pickFolder();
      if (picked) setNewPath(picked);
    } catch {
      toast({ title: t("Не удалось открыть диалог выбора папки"), description: t("Введите путь к папке вручную"), variant: "destructive" });
    } finally {
      setPicking(false);
    }
  };

  const totals = status?.totals;

  return (
    <div className="space-y-4" data-testid="index-setup">
      {/* сводка по индексу */}
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4" id="index-setup-summary">
        <StatTile id="index-summary-files" icon={<Database className="h-3.5 w-3.5 text-success" />} label={t("В индексе")} value={totals ? totals.files.toLocaleString(numberLocale) : "—"} />
        <StatTile id="index-summary-pending" icon={<RefreshCw className="h-3.5 w-3.5 text-warning" />} label={t("В очереди")} value={totals ? totals.pending.toLocaleString(numberLocale) : "—"} />
        <StatTile id="index-summary-failed" icon={<TriangleAlert className="h-3.5 w-3.5 text-destructive" />} label={t("С ошибками")} value={totals ? totals.failed.toLocaleString(numberLocale) : "—"} />
        <StatTile id="index-summary-ocr" icon={<Package className="h-3.5 w-3.5 text-violet-500" />} label={t("OCR-очередь")} value={totals ? totals.ocrPending.toLocaleString(numberLocale) : "—"} />
      </div>

      {/* прогресс активного job'а пересканирования */}
      {jobId && (
        <Panel
          id="index-job-progress"
          testId="index-job-progress"
          icon={<Spinner className="h-3.5 w-3.5 text-warning" />}
          title={t("Идёт индексация")}
          actions={job && job.errors > 0 ? <Badge variant="danger">{t("Ошибок: {v1}", { v1: (job.errors.toLocaleString(numberLocale)) })}</Badge> : undefined}
        >
          <div className="space-y-2">
            <ProgressBar value={job && job.filesTotal > 0 ? (job.filesDone / job.filesTotal) * 100 : 0} ariaLabel={t("Прогресс индексации")} testId="index-job-bar" />
            <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted-foreground">
              <span>
                {job
                  ? t("Файлы: {v1} из {v2} · {v3}", { v1: (job.filesDone.toLocaleString(numberLocale)), v2: (job.filesTotal.toLocaleString(numberLocale)), v3: (job.phase === "extract" ? t("Извлечение текста") : t("Сканирование файлов")) })
                  : t("Запуск задачи…")}
              </span>
              {job?.currentPath && <span className="min-w-0 max-w-full truncate font-mono">{job.currentPath}</span>}
            </div>
          </div>
        </Panel>
      )}

      {/* OCR-пак: в Ф1 — карточка-заглушка, установка/удаление — Ф2 */}
      <Panel
        id="index-ocr-card"
        testId="index-ocr"
        icon={<Package className="h-4 w-4 text-violet-500" />}
        title={t("OCR-пак")}
        hint={t("OCR-пак добавляет распознавание текста на картинках и в PDF без текстового слоя. Поиск по обычному тексту работает и без него.")}
        hintId="hint-index-ocr"
        actions={
          ocrPack ? (
            <Badge variant={ocrPack.installed ? "success" : "neutral"} dot testId="index-ocr-state">
              {ocrPack.installed ? t("Установлен") : t("Не установлен")}
            </Badge>
          ) : undefined
        }
        bodyClassName="p-4 pt-3"
      >
        {ocrPack === null ? (
          <div className="flex items-center gap-2 text-xs text-muted-foreground">
            <Spinner className="h-3 w-3" />
            {t("Проверяем…")}
          </div>
        ) : (
          <div className="space-y-3" data-testid={ocrPack.installed ? "index-ocr-installed" : "index-ocr-missing"}>
            {ocrPack.installed ? (
              <div className="space-y-1 text-xs leading-relaxed text-muted-foreground">
                <div>
                  {t("Распознавание текста на картинках и в PDF включено.")}
                  {ocrPack.version ? " " + t("Версия: {v1}", { v1: (ocrPack.version) }) : ""}
                  {ocrPack.model ? " · " + t("Модель: {v1}", { v1: ocrPack.model }) : ""}
                </div>
                {ocrPack.path && <div className="truncate font-mono text-[11px]">{ocrPack.path}</div>}
                {(ocrPack.missing?.length ?? 0) > 0 && (
                  <div className="text-warning">{t("В папке пака не хватает файлов: {v1}", { v1: ocrPack.missing.join(", ") })}</div>
                )}
              </div>
            ) : (
              <div className="text-xs leading-relaxed text-muted-foreground">
                {t("OCR-пак не установлен — поиск по тексту работает, распознавание картинок/PDF появится после установки пака.")}
              </div>
            )}

            {/* установка/обновление из zip-архива: путь до архива указывается здесь,
                распаковку, проверку манифеста и контрольных сумм делает бэкенд */}
            <div className="flex flex-wrap items-center gap-2" id="index-ocr-install-row">
              <Input
                id="index-ocr-zip"
                value={packPath}
                onChange={(e) => setPackPath(e.target.value)}
                onKeyDown={(e) => { if (e.key === "Enter" && packPath.trim()) void installPack(); }}
                placeholder={t("Путь к zip-архиву OCR-пака")}
                className="min-w-0 flex-1 font-mono text-xs"
                aria-label={t("Путь к zip-архиву OCR-пака")}
                data-testid="index-ocr-zip"
              />
              <Button id="index-ocr-browse" variant="outline" size="icon" disabled={packPicking || packBusy} aria-label={t("Выбрать архив")} onClick={() => void browsePack()} data-testid="index-ocr-browse">
                {packPicking ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
              </Button>
              <Button id="index-ocr-install" disabled={packBusy || !packPath.trim()} onClick={() => void installPack()} data-testid="index-ocr-install">
                {packBusy ? <Spinner className="h-3.5 w-3.5" /> : <HardDriveDownload className="h-3.5 w-3.5" />}
                {ocrPack.installed ? t("Обновить пак") : t("Установить")}
              </Button>
            </div>
            <div className="text-[11px] leading-relaxed text-muted-foreground" id="index-ocr-hint">
              {t("Архив должен содержать llama-server.exe, модели .gguf и манифест PACK.json (версия и SHA-256). Установка поверх обновляет пак; повреждённые файлы отбраковываются по контрольным суммам.")}
            </div>
          </div>
        )}
      </Panel>

      {/* добавить папку: нативный выбор пути или ручной ввод (веб-режим) */}
      <Panel
        id="index-add-card"
        testId="index-add"
        icon={<FolderPlus className="h-4 w-4 text-success" />}
        title={t("Добавить папку")}
        subtitle={t("Папка или сетевой путь будет проиндексирована целиком")}
        bodyClassName="p-4 pt-3"
      >
        <div className="space-y-2">
          <div className="flex flex-wrap items-center gap-2">
            <Input
              id="index-add-path"
              value={newPath}
              onChange={(e) => setNewPath(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && newPath.trim()) void addFolder();
              }}
              placeholder={t("Путь к папке, например D:\\Docs или \\\\server\\share")}
              className="min-w-0 flex-1 font-mono text-xs"
              aria-label={t("Путь к папке")}
              data-testid="index-add-path"
            />
            <Button id="index-add-browse" variant="outline" size="icon" disabled={picking || adding} aria-label={t("Выбрать папку")} onClick={() => void browseFolder()} data-testid="index-add-browse">
              {picking ? <Spinner className="h-4 w-4" /> : <FolderOpen className="h-4 w-4" />}
            </Button>
            <Button id="index-add-submit" disabled={adding || !newPath.trim()} onClick={() => void addFolder()} data-testid="index-add-submit">
              {adding ? <Spinner className="h-3.5 w-3.5" /> : <FolderPlus className="h-3.5 w-3.5" />}
              {t("Добавить")}
            </Button>
          </div>
          <div className="rounded-lg border border-border bg-muted/30 px-3 py-2">
            <SwitchRow
              id="index-add-auto"
              label={t("Авто-индексация новых файлов")}
              hint={t("Новые и изменённые файлы будут попадать в индекс автоматически")}
              checked={newAuto}
              onChange={setNewAuto}
              mutedLabel
              testId="index-add-auto"
            />
          </div>
        </div>
      </Panel>

      {/* источники */}
      {sources === null ? (
        <LoadingRows rows={2} />
      ) : sources.length === 0 ? (
        <EmptyState
          id="index-sources-empty"
          testId="index-sources-empty"
          icon={<Database className="h-5 w-5" />}
          title={t("Источников индексации пока нет")}
          description={t("Добавьте диск или папку — программа построит полнотекстовый индекс содержимого для мгновенного поиска.")}
        />
      ) : (
        <div className="grid grid-cols-1 gap-4 xl:grid-cols-2" id="index-sources-grid">
          {sources.map((s) => (
            <SourceCard
              key={s.id}
              source={s}
              busy={busyId === s.id || removing?.id === s.id}
              onToggle={(patch) => void patchSource(s, patch)}
              onRescan={() => void rescan(s)}
              onRemove={() => setRemoving(s)}
            />
          ))}
        </div>
      )}

      <ConfirmDialog
        open={removing !== null}
        id="index-source-remove"
        title={t("Удалить источник из индекса?")}
        body={removing ? t("Из индекса будут удалены {v1} и все его записи — файлы на диске не затрагиваются.", { v1: (removing.path) }) : undefined}
        confirmLabel={t("Удалить")}
        busy={busyId !== null}
        onCancel={() => setRemoving(null)}
        onConfirm={() => confirmRemove()}
      />
    </div>
  );
}

// ─────────────── Карточка источника индексации ───────────────

interface SourceCardProps {
  source: IndexSourceDTO;
  busy: boolean;
  onToggle: (patch: { enabled?: boolean; auto?: boolean }) => void;
  onRescan: () => void;
  onRemove: () => void;
}

function SourceCard({ source: s, busy, onToggle, onRescan, onRemove }: SourceCardProps) {
  return (
    <Panel
      id={`index-source-${s.id}`}
      testId="index-source-card"
      className={cn(busy && "opacity-80")}
      title={
        <span className="flex min-w-0 items-center gap-2">
          {s.kind === "disk" ? <HardDriveDownload className="h-3.5 w-3.5 shrink-0 text-success" /> : <FolderOpen className="h-3.5 w-3.5 shrink-0 text-teal-500" />}
          <span className="truncate font-mono text-xs">{s.path}</span>
        </span>
      }
      actions={
        <div className="flex items-center gap-1.5">
          <Badge variant={s.kind === "disk" ? "neutral" : "teal"} testId={`index-source-kind-${s.id}`}>
            {s.kind === "disk" ? t("Диск") : t("Папка")}
          </Badge>
          <SourceStatusBadge source={s} />
        </div>
      }
      bodyClassName="p-4 pt-3"
    >
      <div className="space-y-3">
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-4" id={`index-source-stats-${s.id}`}>
          <StatTile label={t("Файлов")} value={s.files.toLocaleString(numberLocale)} className="px-3 py-2" />
          <StatTile label={t("В очереди")} value={s.pending.toLocaleString(numberLocale)} tone={s.pending > 0 ? "amber" : "default"} className="px-3 py-2" />
          <StatTile label={t("С ошибками")} value={s.failed.toLocaleString(numberLocale)} tone={s.failed > 0 ? "red" : "default"} className="px-3 py-2" />
          <StatTile label={t("OCR-очередь")} value={s.ocrPending.toLocaleString(numberLocale)} tone={s.ocrPending > 0 ? "violet" : "default"} className="px-3 py-2" />
        </div>

        {s.error && (
          <div className="flex items-start gap-1.5 rounded-lg border border-destructive/30 bg-destructive/10 px-3 py-2 text-[11px] leading-snug text-destructive" data-testid="index-source-error">
            <TriangleAlert className="mt-0.5 h-3 w-3 shrink-0" />
            <span className="min-w-0 break-words">{s.error}</span>
          </div>
        )}

        <div className="space-y-2 rounded-lg border border-border bg-muted/30 px-3 py-2">
          <SwitchRow
            id={`index-source-enabled-${s.id}`}
            label={t("Индексировать источник")}
            hint={s.status === "unavailable" ? t("Путь недоступен — проверьте, что диск или сетевая папка подключены") : undefined}
            checked={s.enabled}
            busy={busy}
            onChange={(v) => onToggle({ enabled: v })}
            testId={`index-source-enabled-${s.id}`}
          />
          <SwitchRow
            id={`index-source-auto-${s.id}`}
            label={t("Авто-индексация")}
            hint={t("Новые и изменённые файлы будут попадать в индекс автоматически")}
            checked={s.auto}
            disabled={!s.enabled || busy}
            onChange={(v) => onToggle({ auto: v })}
            mutedLabel
            testId={`index-source-auto-${s.id}`}
          />
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2" id={`index-source-actions-${s.id}`}>
          <span className="text-[11px] text-muted-foreground">
            {t("Сканировано:")} {fmtAgo(s.lastScanAt)}
          </span>
          <span className="flex gap-2">
            <Button id={`btn-index-rescan-${s.id}`} variant="outline" size="sm" disabled={busy || s.status === "scanning"} onClick={onRescan} data-testid="index-source-rescan">
              {busy || s.status === "scanning" ? <Spinner className="h-3.5 w-3.5" /> : <RefreshCw className="h-3.5 w-3.5" />}
              {t("Пересканировать")}
            </Button>
            <Button id={`btn-index-remove-${s.id}`} variant="outline" size="sm" disabled={busy} onClick={onRemove} aria-label={t("Удалить")} data-testid="index-source-remove">
              <Trash2 className="h-3.5 w-3.5 text-destructive" />
              {t("Удалить")}
            </Button>
          </span>
        </div>
      </div>
    </Panel>
  );
}

/** Статус источника: idle / scanning / unavailable (пояснение ошибки — через InfoHint, не title). */
function SourceStatusBadge({ source: s }: { source: IndexSourceDTO }) {
  const testId = `index-source-status-${s.id}`;
  if (s.status === "unavailable" || s.error) {
    return (
      <span className="inline-flex items-center gap-1">
        <Badge variant="danger" dot testId={testId}>
          {t("Недоступен")}
        </Badge>
        {s.error && <InfoHint id={`index-source-err-${s.id}`} content={s.error} />}
      </span>
    );
  }
  if (s.status === "scanning") {
    return (
      <Badge variant="warning" dot testId={testId}>
        <span className="inline-flex items-center gap-1">
          <Spinner className="h-2.5 w-2.5" />
          {t("Сканирование…")}
        </span>
      </Badge>
    );
  }
  return (
    <Badge variant={s.enabled ? "success" : "neutral"} dot testId={testId}>
      {s.enabled ? t("Готов") : t("Выключен")}
    </Badge>
  );
}

function ExtIcon({ ext }: { ext: string }) {
  const e = ext.toLowerCase();
  const cls = "h-3.5 w-3.5 shrink-0";
  if (["jpg", "jpeg", "png", "tiff", "arw", "gif", "webp"].includes(e)) return <FileImage className={cn(cls, "text-violet-500")} />;
  if (["mp4", "mkv", "avi", "mov"].includes(e)) return <FileVideo className={cn(cls, "text-warning")} />;
  if (["mp3", "flac", "wav", "ogg"].includes(e)) return <Music className={cn(cls, "text-teal-500")} />;
  if (["zip", "rar", "7z", "tar", "gz", "iso"].includes(e)) return <FileArchive className={cn(cls, "text-orange-500")} />;
  if (["pdf", "docx", "xlsx", "pptx", "txt", "md"].includes(e)) return <FileText className={cn(cls, "text-success")} />;
  return <File className={cn(cls, "text-muted-foreground/70")} />;
}
