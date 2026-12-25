"use client";

import { t, plural, numberLocale } from "@/lib/i18n";

import { useCallback, useEffect, useRef, useState } from "react";
import {
  ChevronDown,
  ChevronUp,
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
  Square,
  TriangleAlert,
  Trash2,
  X,
} from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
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
  IndexFileContentDTO,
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
    <div className={view === "search" ? "flex h-full min-h-0 flex-col gap-4" : "space-y-5"} data-testid="section-index">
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
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [preview, setPreview] = useState<{ id: string; dto: IndexFileContentDTO | null; loading: boolean; error: string | null } | null>(null);
  const [reloadTick, setReloadTick] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const rowRefs = useRef<Map<string, HTMLTableRowElement>>(new Map());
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
  const shownResults = shown?.results ?? [];
  const selIdx = selectedId ? shownResults.findIndex((r) => r.fileId === selectedId) : -1;

  /** Enter — искать сразу, не дожидаясь debounce. */
  const searchNow = () => {
    if (debounceRef.current) {
      clearTimeout(debounceRef.current);
      debounceRef.current = null;
    }
    setDebounced(query.trim());
  };

  /** Открыть файл в проводнике (кнопка в панели просмотра). */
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

  // содержимое выбранного документа для боковой панели просмотра
  useEffect(() => {
    if (!selectedId) {
      setPreview(null);
      return;
    }
    let cancelled = false;
    setPreview({ id: selectedId, dto: null, loading: true, error: null });
    fetchJsonOk<IndexFileContentDTO>(`/api/index/file-content?id=${encodeURIComponent(selectedId)}`).then((d) => {
      if (cancelled) return;
      if (d && typeof d.content === "string") {
        setPreview({ id: selectedId, dto: d, loading: false, error: null });
      } else {
        setPreview({ id: selectedId, dto: null, loading: false, error: t("Не удалось загрузить документ") });
      }
    });
    return () => {
      cancelled = true;
    };
  }, [selectedId, reloadTick]);

  // выбранный файл пропал из новой выдачи — закрываем панель
  useEffect(() => {
    if (!selectedId || !shown || stale) return;
    if (!shown.results.some((r) => r.fileId === selectedId)) setSelectedId(null);
  }, [shown, stale, selectedId]);

  // выбранная строка всегда видна в прокрутке списка
  useEffect(() => {
    if (!selectedId) return;
    rowRefs.current.get(selectedId)?.scrollIntoView({ block: "nearest" });
  }, [selectedId]);

  /** Переход к соседнему результату (по кругу) — кнопки и стрелки ↑↓. */
  const stepSelection = useCallback(
    (dir: 1 | -1) => {
      if (!shown || !shown.results.length) return;
      const list = shown.results;
      const n = list.length;
      const cur = selectedId ? list.findIndex((r) => r.fileId === selectedId) : -1;
      const nextIdx = cur < 0 ? (dir > 0 ? 0 : n - 1) : (cur + dir + n) % n;
      setSelectedId(list[nextIdx].fileId);
    },
    [shown, selectedId],
  );

  // быстрая навигация с клавиатуры, пока открыта панель просмотра
  useEffect(() => {
    if (!selectedId) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      const el = e.target as HTMLElement | null;
      const tag = el?.tagName?.toLowerCase();
      if (tag === "input" || tag === "textarea" || tag === "select" || el?.isContentEditable) return;
      if (e.key === "ArrowDown") {
        e.preventDefault();
        stepSelection(1);
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        stepSelection(-1);
      } else if (e.key === "Escape") {
        setSelectedId(null);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selectedId, stepSelection]);

  const sourceOptions = [
    { value: "", label: t("Все источники") },
    ...(sources ?? []).filter((s) => s.enabled).map((s) => ({ value: s.id, label: s.path })),
  ];
  const selectedHit = selIdx >= 0 ? shownResults[selIdx] : null;
  const previewDto = preview?.id === selectedId ? preview.dto : null;
  const previewLoading = !preview || preview.id !== selectedId || preview.loading;
  const previewError = preview?.id === selectedId ? preview.error : null;

  return (
    <Panel
      id="index-search-card"
      testId="index-search"
      className="flex min-h-0 flex-1 flex-col overflow-hidden"
      bodyClassName="flex min-h-0 flex-1 flex-col gap-3 p-4"
    >
      {/* поисковая строка + фильтр источника */}
      <div className="flex shrink-0 flex-wrap items-center gap-2">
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

      <div className="min-h-[1rem] shrink-0 text-[11px] text-muted-foreground" id="index-search-status">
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

      {/* выдача слева + боковая панель просмотра справа */}
      <div className="flex min-h-0 flex-1 gap-0">
        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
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
            <div className={cn("app-scroll min-h-0 flex-1 overflow-y-auto", dimmed && "pointer-events-none opacity-60")}>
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
                    {shown.results.map((f) => {
                      const active = f.fileId === selectedId;
                      return (
                        <tr
                          key={f.fileId}
                          ref={(el) => {
                            if (el) rowRefs.current.set(f.fileId, el);
                            else rowRefs.current.delete(f.fileId);
                          }}
                          className={cn(
                            "border-t border-border transition-colors hover:bg-accent/40",
                            active && "bg-accent/55 hover:bg-accent/55",
                          )}
                          data-testid="index-search-row"
                          data-active={active ? "1" : undefined}
                        >
                          <td className="max-w-72 px-3 py-2 text-xs">
                            <button
                              type="button"
                              data-testid="index-reveal-file"
                              onClick={() => setSelectedId(f.fileId)}
                              className={cn(
                                "flex w-full items-center gap-2 truncate rounded text-left font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring/50",
                                active ? "text-success" : "text-foreground hover:text-success",
                              )}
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
                      );
                    })}
                  </>
                }
              />
              {shown.results.length < shown.total && (
                <div className="py-3 text-center">
                  <Button id="index-search-more" variant="outline" size="sm" disabled={loadingMore || dimmed} onClick={() => void showMore()} data-testid="index-search-more">
                    {loadingMore ? <Spinner className="h-3.5 w-3.5" /> : <RefreshCw className="h-3.5 w-3.5" />}
                    {t("Показать ещё")} ({shown.results.length.toLocaleString(numberLocale)} {t("из")} {shown.total.toLocaleString(numberLocale)})
                  </Button>
                </div>
              )}
            </div>
          )}
        </div>

        {/* боковая панель: содержимое выбранного документа с подсветкой совпадений */}
        {selectedId && (
          <aside
            id="index-preview"
            data-testid="index-preview"
            aria-label={t("Просмотр документа")}
            className="flex min-h-0 w-[44%] min-w-[17rem] max-w-[34rem] shrink-0 flex-col gap-2 border-l border-border pl-3"
          >
            <div className="flex shrink-0 items-start justify-between gap-2">
              <div className="min-w-0">
                <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
                  <ExtIcon ext={previewDto?.ext ?? selectedHit?.ext ?? ""} />
                  <span className="truncate" data-testid="index-preview-name">{previewDto?.name ?? selectedHit?.name ?? ""}</span>
                </div>
                <div className="mt-0.5 truncate font-mono text-[10px] text-muted-foreground" data-testid="index-preview-path">
                  {previewDto?.path ?? selectedHit?.path ?? ""}
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-0.5">
                <span className="px-1 font-mono text-[10px] tabular-nums text-muted-foreground" data-testid="index-preview-counter">
                  {selIdx >= 0 ? `${selIdx + 1}/${shownResults.length}` : ""}
                </span>
                <Button
                  id="index-preview-prev"
                  variant="ghost"
                  size="icon"
                  className="size-7"
                  aria-label={t("Предыдущий файл")}
                  disabled={shownResults.length < 2}
                  onClick={() => stepSelection(-1)}
                  data-testid="index-preview-prev"
                >
                  <ChevronUp className="h-3.5 w-3.5" />
                </Button>
                <Button
                  id="index-preview-next"
                  variant="ghost"
                  size="icon"
                  className="size-7"
                  aria-label={t("Следующий файл")}
                  disabled={shownResults.length < 2}
                  onClick={() => stepSelection(1)}
                  data-testid="index-preview-next"
                >
                  <ChevronDown className="h-3.5 w-3.5" />
                </Button>
                <Button
                  id="index-preview-close"
                  variant="ghost"
                  size="icon"
                  className="size-7"
                  aria-label={t("Закрыть просмотр")}
                  onClick={() => setSelectedId(null)}
                  data-testid="index-preview-close"
                >
                  <X className="h-3.5 w-3.5" />
                </Button>
              </div>
            </div>

            <div className="flex shrink-0 flex-wrap items-center gap-x-2 gap-y-1 text-[10px] text-muted-foreground">
              {previewDto && (
                <>
                  <Badge variant="neutral" className="text-[10px] uppercase">{previewDto.ext || "—"}</Badge>
                  <span className="font-mono tabular-nums">{fmtBytes(previewDto.sizeBytes, 1)}</span>
                  <span>{fmtAgo(previewDto.modifiedAt)}</span>
                </>
              )}
              <span className="ml-auto inline-flex items-center gap-1">
                <kbd className="rounded border border-border bg-muted/40 px-1 font-mono text-[9px]">↑</kbd>
                <kbd className="rounded border border-border bg-muted/40 px-1 font-mono text-[9px]">↓</kbd>
                {t("переключение файлов")}
              </span>
            </div>

            <div className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border border-border bg-muted/20" data-testid="index-preview-body">
              {previewLoading ? (
                <div className="flex flex-1 items-center justify-center gap-2 py-10 text-xs text-muted-foreground">
                  <Spinner className="h-4 w-4" />
                  {t("Загрузка документа…")}
                </div>
              ) : previewError ? (
                <div className="flex flex-1 flex-col items-center justify-center gap-2 px-4 py-10 text-center text-xs text-muted-foreground">
                  <TriangleAlert className="h-5 w-5 text-warning" />
                  <span>{previewError}</span>
                  <Button id="index-preview-retry" variant="outline" size="sm" onClick={() => setReloadTick((n) => n + 1)}>
                    <RefreshCw className="h-3 w-3" />
                    {t("Повторить")}
                  </Button>
                </div>
              ) : previewDto ? (
                previewDto.content.trim().length === 0 ? (
                  <div className="flex flex-1 items-center justify-center px-4 py-10 text-center text-xs text-muted-foreground">
                    {t("Текст документа не извлечён или файл пуст")}
                  </div>
                ) : (
                  <>
                    <div className="app-scroll min-h-0 flex-1 overflow-y-auto whitespace-pre-wrap break-words p-3 text-[12px] leading-relaxed text-foreground" data-testid="index-preview-content">
                      <HighlightedText text={previewDto.content} query={debounced} />
                    </div>
                    {previewDto.truncated && (
                      <div className="shrink-0 border-t border-border bg-warning/10 px-3 py-1.5 text-[10px] text-warning" data-testid="index-preview-truncated">
                        {t("Показано начало документа — файл слишком большой для полного просмотра")}
                      </div>
                    )}
                  </>
                )
              ) : null}
            </div>

            <div className="flex shrink-0 items-center justify-between gap-2">
              <Button
                id="index-preview-reveal"
                variant="outline"
                size="sm"
                disabled={readOnly || !(previewDto?.path ?? selectedHit?.path)}
                onClick={() => {
                  const path = previewDto?.path ?? selectedHit?.path;
                  if (path) void revealFile(path);
                }}
                data-testid="index-preview-reveal"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                {t("Показать в проводнике")}
              </Button>
              <span className="truncate font-mono text-[10px] text-muted-foreground" data-testid="index-preview-id">
                {selectedId}
              </span>
            </div>
          </aside>
        )}
      </div>
    </Panel>
  );
}

/** Текст документа с подсветкой всех совпадений поискового запроса (без innerHTML). */
function HighlightedText({ text, query }: { text: string; query: string }) {
  const terms = Array.from(new Set(query.trim().toLowerCase().split(/\s+/).filter((w) => w.length >= 2)));
  if (terms.length === 0) return <>{text}</>;
  const esc = terms.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  let re: RegExp;
  try {
    re = new RegExp(`(${esc.join("|")})`, "gi");
  } catch {
    return <>{text}</>;
  }
  const parts = text.split(re);
  return (
    <>
      {parts.map((part, i) =>
        i % 2 === 1 ? (
          <mark key={i} className="rounded-sm bg-warning/30 px-0.5 text-inherit">
            {part}
          </mark>
        ) : (
          <span key={i}>{part}</span>
        ),
      )}
    </>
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
  const [jobSourceId, setJobSourceId] = useState<string | null>(null);
  const [job, setJob] = useState<IndexJobDTO | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [removing, setRemoving] = useState<IndexSourceDTO | null>(null);
  const [newPath, setNewPath] = useState("");
  const [newAuto, setNewAuto] = useState(true);
  const [adding, setAdding] = useState(false);
  const [picking, setPicking] = useState(false);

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
  // устройство инференса OCR: cpu | gpu (sidecar перезапускается сам)
  const setOcrDevice = useCallback(async (dev: string) => {
    const r = await fetchJson<OcrPackDTO>("/api/index/ocr-pack/device", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ device: dev }),
    });
    if (r) setOcrPack(r);
  }, []);

  // режим нагрузки OCR: max | medium | background (потоки CPU, приоритет, порог простоя)
  const setOcrLoad = useCallback(async (mode: string) => {
    const r = await fetchJson<OcrPackDTO>("/api/index/ocr-pack/load", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ mode }),
    });
    if (r) setOcrPack(r);
  }, []);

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
        setJobSourceId(null);
        setJob(null);
        if (j.summary) {
          if (j.ok === false) {
            toast({
              title: t("Индексация остановлена"),
              description: t("{v1} файлов · {v2}", { v1: (j.summary.filesIndexed.toLocaleString(numberLocale)), v2: (fmtDurationSec(j.summary.durationSec)) }),
            });
          } else {
            toast({
              title: t("Индексация завершена"),
              description: t("{v1} файлов · {v2}", { v1: (j.summary.filesIndexed.toLocaleString(numberLocale)), v2: (fmtDurationSec(j.summary.durationSec)) }),
            });
          }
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
      setJobSourceId(s.id);
      setJobId(r.jobId);
    } finally {
      setBusyId(null);
    }
  };
  // остановка активной индексации: бэкенд ставит stop-флаг, job завершится с ok=false
  const stopScan = useCallback(async () => {
    const r = await fetchJson<{ ok?: boolean; error?: string }>("/api/index/stop", { method: "POST" });
    if (!r?.ok) {
      toast({ title: t("Не удалось остановить индексацию"), description: r?.error, variant: "destructive" });
    }
  }, []);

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

      {/* распознавание текста: статус пака и наши настройки (пак ставится на вкладке «Пак») */}
      <Panel
        id="index-ocr-card"
        testId="index-ocr"
        icon={<Package className="h-4 w-4 text-violet-500" />}
        title={t("Распознавание текста")}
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
        ) : ocrPack.installed ? (
          <div className="space-y-1 text-xs leading-relaxed text-muted-foreground" data-testid="index-ocr-installed">
            <div>
              {t("Распознавание текста на картинках и в PDF включено.")}
              {ocrPack.model ? " " + t("Модель: {v1}", { v1: ocrPack.model }) : ""}
            </div>
            {(ocrPack.missing?.length ?? 0) > 0 && (
              <div className="text-warning">{t("В папке пака не хватает файлов: {v1}", { v1: ocrPack.missing.join(", ") })}</div>
            )}
            {/* устройство инференса: CPU/GPU */}
            <div className="flex flex-wrap items-center gap-2 pt-1.5">
              <span className="shrink-0">{t("Устройство:")}</span>
              <CustomSelect
                id="index-ocr-device"
                className="w-32"
                triggerClassName="h-7 px-2 text-xs"
                ariaLabel={t("Устройство OCR")}
                value={ocrPack.device === "gpu" ? "gpu" : "cpu"}
                onChange={(v) => void setOcrDevice(v)}
                options={[
                  { value: "cpu", label: t("CPU") },
                  { value: "gpu", label: t("GPU") },
                ]}
              />
              {ocrPack.device === "gpu" && ocrPack.gpuSupported === false && (
                <span className="text-warning">{t("Нужен пак с GPU-сборкой llama.cpp — сейчас работает CPU")}</span>
              )}
              {ocrPack.deviceUsed === "gpu" && <span className="text-success">{t("Работает на GPU")}</span>}
            </div>
            {/* режим нагрузки модели: сколько ресурсов системы отдаём OCR */}
            <div className="flex flex-wrap items-center gap-2 pt-1.5">
              <span className="shrink-0">{t("Нагрузка:")}</span>
              <CustomSelect
                id="index-ocr-load"
                className="w-40"
                triggerClassName="h-7 px-2 text-xs"
                ariaLabel={t("Нагрузка OCR-модели")}
                value={ocrPack.loadMode ?? "medium"}
                onChange={(v) => void setOcrLoad(v)}
                options={[
                  { value: "max", label: t("Максимальная") },
                  { value: "medium", label: t("Умеренная") },
                  { value: "background", label: t("Фоновая") },
                ]}
              />
              <span className="text-[11px] text-muted-foreground/70">
                {ocrPack.loadMode === "max"
                  ? t("Все ядра CPU, модель не выгружается из памяти")
                  : ocrPack.loadMode === "background"
                    ? t("2 потока, пониженный приоритет, пауза через 2 мин простоя")
                    : t("Половина ядер CPU, пауза через 5 мин простоя")}
              </span>
            </div>
          </div>
        ) : (
          <div className="space-y-2 text-xs leading-relaxed text-muted-foreground" data-testid="index-ocr-missing">
            <div>
              {t("OCR-пак не установлен — PDF и картинки без текстового слоя не индексируются. Установите пак на вкладке «Пак» в настройках.")}
            </div>
            <Button
              id="index-ocr-install"
              size="sm"
              variant="outline"
              onClick={() => window.dispatchEvent(new CustomEvent("dw:navigate", { detail: { section: "settings", view: "pack" } }))}
              data-testid="index-ocr-install"
            >
              <Package className="h-3.5 w-3.5" />
              {t("Установить пак")}
            </Button>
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

      {/* источники — таблица: папки, счётчики и действия в одной строке */}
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
        <DataTable
          testId="index-sources-table"
          head={
            <tr>
              <Th>{t("Источник")}</Th>
              <Th className="text-right">{t("Файлов")}</Th>
              <Th className="hidden text-right md:table-cell">{t("В очереди")}</Th>
              <Th className="hidden text-right lg:table-cell">{t("С ошибками")}</Th>
              <Th className="hidden text-right xl:table-cell">{t("OCR-очередь")}</Th>
              <Th className="hidden text-right lg:table-cell">{t("Сканировано:")}</Th>
              <Th className="text-center">{t("Включён")}</Th>
              <Th className="text-center">{t("Авто")}</Th>
              <Th className="text-right">{t("Действия")}</Th>
            </tr>
          }
          rows={
            <>
              {sources.map((s) => (
                <SourceRow
                  key={s.id}
                  source={s}
                  busy={busyId === s.id || removing?.id === s.id}
                  job={jobSourceId === s.id && jobId !== null ? job : null}
                  onToggle={(patch) => void patchSource(s, patch)}
                  onStop={() => void stopScan()}
                  onRescan={() => void rescan(s)}
                  onRemove={() => setRemoving(s)}
                />
              ))}
            </>
          }
        />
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

// ─────────────── Строка источника индексации (таблица) ───────────────

interface SourceRowProps {
  source: IndexSourceDTO;
  busy: boolean;
  /** активный job пересканирования именно этого источника (иначе null) */
  job: IndexJobDTO | null;
  onToggle: (patch: { enabled?: boolean; auto?: boolean }) => void;
  onRescan: () => void;
  onRemove: () => void;
  onStop: () => void;
}

function SourceRow({ source: s, busy, job, onToggle, onRescan, onRemove, onStop }: SourceRowProps) {
  const scanningThis = job !== null;
  const pct = job && job.filesTotal > 0 ? Math.max(0, Math.min(100, Math.round((job.filesDone / job.filesTotal) * 100))) : 0;
  return (
    <tr id={`index-source-${s.id}`} className={cn("border-t border-border align-top transition-colors hover:bg-accent/30", busy && "opacity-80")} data-testid="index-source-row">
      <td className="max-w-[26rem] px-3 py-2.5">
        <div className="flex min-w-0 items-center gap-2">
          {s.kind === "disk" ? <HardDriveDownload className="h-3.5 w-3.5 shrink-0 text-success" /> : <FolderOpen className="h-3.5 w-3.5 shrink-0 text-teal-500" />}
          <span className="truncate font-mono text-xs text-foreground" data-testid={`index-source-path-${s.id}`}>{s.path}</span>
        </div>
        <div className="mt-1 flex flex-wrap items-center gap-1.5">
          <Badge variant={s.kind === "disk" ? "neutral" : "teal"} testId={`index-source-kind-${s.id}`}>
            {s.kind === "disk" ? t("Диск") : t("Папка")}
          </Badge>
          <SourceStatusBadge source={s} />
        </div>
        {s.error && (
          <div className="mt-1.5 flex items-start gap-1.5 text-[11px] leading-snug text-destructive" data-testid="index-source-error">
            <TriangleAlert className="mt-0.5 h-3 w-3 shrink-0" />
            <span className="min-w-0 break-words">{s.error}</span>
          </div>
        )}
      </td>
      <td className="whitespace-nowrap px-2 py-2.5 text-right font-mono text-xs tabular-nums" data-testid={`index-source-files-${s.id}`}>
        {s.files.toLocaleString(numberLocale)}
      </td>
      <td className={cn("hidden whitespace-nowrap px-2 py-2.5 text-right font-mono text-xs tabular-nums md:table-cell", s.pending > 0 ? "text-warning" : "text-muted-foreground")} data-testid={`index-source-pending-${s.id}`}>
        {s.pending.toLocaleString(numberLocale)}
      </td>
      <td className={cn("hidden whitespace-nowrap px-2 py-2.5 text-right font-mono text-xs tabular-nums lg:table-cell", s.failed > 0 ? "text-destructive" : "text-muted-foreground")} data-testid={`index-source-failed-${s.id}`}>
        {s.failed.toLocaleString(numberLocale)}
      </td>
      <td className={cn("hidden whitespace-nowrap px-2 py-2.5 text-right font-mono text-xs tabular-nums xl:table-cell", s.ocrPending > 0 ? "text-violet-400" : "text-muted-foreground")} data-testid={`index-source-ocr-${s.id}`}>
        {s.ocrPending.toLocaleString(numberLocale)}
      </td>
      <td className="hidden whitespace-nowrap px-2 py-2.5 text-right font-mono text-[11px] text-muted-foreground lg:table-cell" data-testid={`index-source-scanned-${s.id}`}>
        {fmtAgo(s.lastScanAt)}
      </td>
      <td className="px-2 py-2.5 text-center">
        <Switch
          id={`index-source-enabled-${s.id}`}
          checked={s.enabled}
          disabled={busy}
          onCheckedChange={(v) => onToggle({ enabled: v })}
          aria-label={t("Индексировать источник")}
          data-testid={`index-source-enabled-${s.id}`}
        />
      </td>
      <td className="px-2 py-2.5 text-center">
        <Switch
          id={`index-source-auto-${s.id}`}
          checked={s.auto}
          disabled={!s.enabled || busy}
          onCheckedChange={(v) => onToggle({ auto: v })}
          aria-label={t("Авто-индексация")}
          data-testid={`index-source-auto-${s.id}`}
        />
      </td>
      <td className="whitespace-nowrap px-3 py-2.5 text-right">
        <div className="inline-flex items-center gap-1.5" id={`index-source-actions-${s.id}`}>
          {scanningThis && (
            <Button
              id={`btn-index-cancel-${s.id}`}
              variant="outline"
              size="sm"
              onClick={onStop}
              aria-label={t("Остановить индексацию")}
              data-testid="index-source-cancel"
            >
              <Square className="h-3.5 w-3.5" />
              {t("Стоп")}
            </Button>
          )}
          <Button
            id={`btn-index-rescan-${s.id}`}
            variant="outline"
            size="sm"
            className="relative min-w-[10rem] overflow-hidden"
            disabled={busy || s.status === "scanning" || scanningThis}
            onClick={onRescan}
            data-testid="index-source-rescan"
          >
            {scanningThis && (
              <span
                aria-hidden
                className="pointer-events-none absolute inset-y-0 left-0 bg-success/20 transition-[width] duration-300"
                style={{ width: `${pct}%` }}
                data-testid="index-rescan-progress"
              />
            )}
            <span className="relative z-10 inline-flex items-center gap-1.5">
              {scanningThis || busy || s.status === "scanning" ? <Spinner className="h-3.5 w-3.5" /> : <RefreshCw className="h-3.5 w-3.5" />}
              {scanningThis
                ? job && job.filesTotal > 0
                  ? `${t("Пересканировать")} · ${pct}%`
                  : t("Сканирование…")
                : t("Пересканировать")}
            </span>
          </Button>
          <Button
            id={`btn-index-remove-${s.id}`}
            variant="outline"
            size="icon"
            className="size-8"
            disabled={busy}
            onClick={onRemove}
            aria-label={t("Удалить")}
            data-testid="index-source-remove"
          >
            <Trash2 className="h-3.5 w-3.5 text-destructive" />
          </Button>
        </div>
      </td>
    </tr>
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
