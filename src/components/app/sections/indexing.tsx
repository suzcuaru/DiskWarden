"use client";

import { t, plural, numberLocale } from "@/lib/i18n";

import { useCallback, useEffect, useRef, useState } from "react";
import { Database, Eye, File, FileArchive, FileImage, FileText, FileVideo, FolderOpen, HardDriveDownload, Music, Network, RefreshCw, Search, SearchX, X } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { fmtAgo, fmtBytes, fmtDurationSec } from "@/lib/format";
import { fetchJson } from "@/lib/client-api";
import { CustomSelect } from "../custom-select";
import { useReadOnly } from "@/components/app/access";
import { Badge, DataTable, Th, EmptyState, LoadingRows, PageHeader, Panel, Segmented, Spinner, StatTile, SwitchRow } from "../ui-kit";
import type { IndexDTO, IndexSearchDTO } from "@/lib/types";

interface IndexSectionProps {
  refresh: () => Promise<void>;
}

/** Подразделы вкладки: мгновенный поиск и настройка индексов по дискам. */
type IndexView = "search" | "setup";

export function IndexSection({ refresh }: IndexSectionProps) {
  const [rows, setRows] = useState<IndexDTO[] | null>(null);
  const [scanningId, setScanningId] = useState<string | null>(null);
  const [togglingId, setTogglingId] = useState<string | null>(null);
  const [view, setView] = useState<IndexView>("search");

  const load = useCallback(async () => {
    const data = await fetchJson<IndexDTO[]>("/api/index");
    if (data) setRows(data);
  }, []);

  useEffect(() => {
    load();
    const t = setInterval(load, 15000);
    return () => clearInterval(t);
  }, [load]);

  const scan = async (row: IndexDTO) => {
    setScanningId(row.diskId);
    try {
      const data = await fetchJson<{ filesCount: number; scanDurationSec: number; error?: string }>(`/api/index/${row.diskId}/scan`, { method: "POST" });
      if (data && !data.error) {
        toast({
          title: t("Индексация {v1} завершена", { v1: (row.diskName) }),
          description: t("{v1} файлов · {v2}{v3}", { v1: (data.filesCount.toLocaleString(numberLocale)), v2: (fmtDurationSec(data.scanDurationSec)), v3: (row.diskKind === "network" ? t(" (по сети)") : "") }),
        });
        await load();
        await refresh();
      } else if (data?.error) {
        toast({ title: t("Ошибка индексации"), description: data.error, variant: "destructive" });
        await load();
      }
    } catch {
      toast({ title: t("Ошибка индексации"), description: t("Не удалось выполнить сканирование"), variant: "destructive" });
      await load();
    } finally {
      setScanningId(null);
    }
  };

  const toggle = async (row: IndexDTO, patch: { enabled?: boolean; watchChanges?: boolean }) => {
    setTogglingId(row.diskId);
    try {
      await fetch(`/api/index/${row.diskId}`, {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(patch),
      });
      await load();
      if (patch.enabled) {
        toast({ title: t("Индекс {v1} включён", { v1: row.diskName }), description: t("Запущено первое сканирование — оно может занять много времени для больших дисков.") });
        await scan(row);
      }
    } finally {
      setTogglingId(null);
    }
  };

  const totalFiles = rows?.reduce((a, r) => a + r.filesCount, 0) ?? 0;
  const totalDb = rows?.reduce((a, r) => a + r.dbSizeMb, 0) ?? 0;
  const watching = rows?.filter((r) => r.enabled && r.watchChanges).length ?? 0;

  return (
    <div className="space-y-5" data-testid="section-index">
      <PageHeader
        id="index-header"
        title={t("Индексация дисков")}
        description={t("Индекс делает поиск файлов мгновенным, не опрашивая сами диски. Индексы выключены по умолчанию — включите их на дисках, где нужен быстрый поиск.")}
        hint={t("Быстрый полнотекстовый поиск по именам файлов. Наблюдение за изменениями обновляет индекс между сканированиями — для сетевых дисков рекомендуется отключить.")}
        hintId="hint-index"
        actions={
          <div className="flex items-center gap-2">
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
            <Button id="btn-index-refresh" variant="outline" size="sm" onClick={load}>
              <RefreshCw className="h-3.5 w-3.5" />
              {t("Обновить")}</Button>
          </div>
        }
      />

      {/* подраздел «Поиск»: мгновенный поиск файлов по индексу */}
      {view === "search" ? (
        <FileSearch rows={rows} />
      ) : (
        <>
      {/* сводка */}
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3" id="index-summary">
        <StatTile id="index-summary-files" icon={<Database className="h-3.5 w-3.5 text-success" />} label={t("В индексе")} value={t("{v1} файлов", { v1: (totalFiles.toLocaleString(numberLocale)) })} />
        <StatTile id="index-summary-db" icon={<Search className="h-3.5 w-3.5 text-teal-500" />} label={t("Размер БД индекса")} value={t("{v1} МБ", { v1: (totalDb.toFixed(1)) })} />
        <StatTile id="index-summary-watch" icon={<Eye className="h-3.5 w-3.5 text-warning" />} label={t("Наблюдение активно")} value={t("{v1} дисков", { v1: (watching) })} />
      </div>

      {rows === null ? (
        <LoadingRows rows={3} />
      ) : rows.length === 0 ? (
        <EmptyState
          id="index-empty"
          icon={<Database className="h-5 w-5" />}
          title={t("Диски не найдены")}
          description={t("Подключите диск — он появится здесь, и на нём можно будет включить индекс.")}
        />
      ) : (
        <div className="grid grid-cols-1 gap-4 xl:grid-cols-2" id="index-grid">
          {rows.map((r) => (
            <Panel
              key={r.diskId}
              id={`index-card-${r.diskId}`}
              testId="index-card"
              className={cn(scanningId === r.diskId && "opacity-80")}
              title={
                <span className="flex items-center gap-2 truncate">
                  {r.diskKind === "network" ? <Network className="h-3.5 w-3.5 shrink-0 text-teal-500" /> : <HardDriveDownload className="h-3.5 w-3.5 shrink-0 text-success" />}
                  {r.diskName}
                </span>
              }
              subtitle={<span className="truncate font-mono">{r.diskTarget}</span>}
              actions={
                <Badge
                  variant={r.enabled ? "success" : "neutral"}
                  dot
                  id={`index-state-${r.diskId}`}
                  testId={`index-state-${r.diskId}`}
                >
                  {r.enabled ? t("Индекс включён") : t("Индекс выключен")}
                </Badge>
              }
              bodyClassName="p-4 pt-3"
            >
              <div className="space-y-3">
                <div className="grid grid-cols-3 gap-2" id={`index-stats-${r.diskId}`}>
                  <StatTile label={t("Файлов")} value={r.filesCount.toLocaleString(numberLocale)} className="px-3 py-2" />
                  <StatTile label={t("Объём")} value={fmtBytes(r.totalBytes, 1)} className="px-3 py-2" />
                  <StatTile label={t("БД индекса")} value={t("{v1} МБ", { v1: (r.dbSizeMb.toFixed(1)) })} className="px-3 py-2" />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted-foreground" id={`index-status-${r.diskId}`}>
                  <span>
                    {r.enabled
                      ? t("Сканировано:") + " " + fmtAgo(r.lastScanAt) + (r.scanDurationSec > 0 ? ` · ${fmtDurationSec(r.scanDurationSec)}` : "")
                      : t("Поиск по этому диску недоступен, пока индекс выключен")}
                    {r.diskKind === "network" && r.enabled ? t(" · по сети (медленнее)") : ""}
                  </span>
                  {r.enabled && (
                    <span className={cn("inline-flex items-center gap-1 font-medium", r.status === "scanning" ? "text-warning" : "text-success")}>
                      {r.status === "scanning" ? (
                        <>
                          <Spinner className="h-3 w-3" />
                          {t("Сканирование…")}
                        </>
                      ) : (
                        <>
                          <span className="h-1.5 w-1.5 rounded-full bg-success" />
                          {t("Готов")}
                        </>
                      )}
                    </span>
                  )}
                </div>

                <div className="rounded-lg border border-border bg-muted/30 px-3 py-2">
                  <SwitchRow
                    id={`index-watch-${r.diskId}`}
                    label={t("Слежение за изменениями")}
                    hint={r.diskKind === "network"
                      ? t("По сети уведомления ненадёжны — индекс обновляется при пересканировании")
                      : t("Обновляет индекс автоматически при изменении файлов")}
                    checked={r.watchChanges}
                    disabled={!r.enabled || togglingId === r.diskId}
                    onChange={(v) => toggle(r, { watchChanges: v })}
                  />
                </div>

                {r.enabled ? (
                  <div className="flex gap-2">
                    <Button id={`btn-index-scan-${r.diskId}`} className="flex-1" onClick={() => scan(r)} disabled={scanningId === r.diskId || r.status === "scanning"}>
                      {scanningId === r.diskId || r.status === "scanning" ? <Spinner className="h-3.5 w-3.5" /> : <Search className="h-3.5 w-3.5" />}
                      {scanningId === r.diskId ? t("Сканирование…") : t("Пересканировать")}
                    </Button>
                    <Button id={`btn-index-off-${r.diskId}`} variant="outline" disabled={togglingId === r.diskId || r.status === "scanning"} onClick={() => toggle(r, { enabled: false })}>
                      {t("Выключить")}
                    </Button>
                  </div>
                ) : (
                  <Button id={`btn-index-on-${r.diskId}`} className="w-full" disabled={togglingId === r.diskId} onClick={() => toggle(r, { enabled: true })}>
                    {togglingId === r.diskId ? <Spinner className="h-3.5 w-3.5" /> : <Database className="h-3.5 w-3.5" />}
                    {t("Включить индекс")}
                  </Button>
                )}
              </div>
            </Panel>
          ))}
        </div>
      )}

      <div className="rounded-xl border border-dashed border-border bg-muted/30 px-4 py-3 text-xs leading-relaxed text-muted-foreground" id="index-note">
        {t("Индекс: %ProgramData%\\DiskWarden\\data.db (таблица IndexedFile) — общий для всех пользователей. Большие тома (от 16 ТБ) включайте точечно.")}</div>
        </>
      )}
    </div>
  );
}

// ─────────────── Мгновенный поиск файлов по индексу ───────────────

function FileSearch({ rows }: { rows: IndexDTO[] | null }) {
  const [query, setQuery] = useState("");
  const [diskId, setDiskId] = useState("");
  const [data, setData] = useState<{ dto: IndexSearchDTO; disk: string } | null>(null);
  const [debounced, setDebounced] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const readOnly = useReadOnly();

  /** Открыть проводник с выделенным файлом (клик по имени в результатах). */
  const revealFile = async (dir: string, name: string) => {
    const r = await fetchJson<{ ok?: boolean; error?: string }>("/api/index/reveal", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path: `${dir.replace(/[\\/]+$/, "")}\\${name}` }),
    });
    if (!r?.ok) {
      toast({ title: t("Не удалось открыть файл в проводнике"), description: r?.error });
    }
  };

  // debounce ввода
  useEffect(() => {
    const t = setTimeout(() => setDebounced(query.trim()), 250);
    return () => clearTimeout(t);
  }, [query]);

  // запрос к API
  useEffect(() => {
    if (debounced.length < 2) return;
    let cancelled = false;
    fetch(`/api/index/search?q=${encodeURIComponent(debounced)}${diskId ? `&diskId=${diskId}` : ""}`)
      .then((r) => (r.ok ? r.json() : Promise.reject(new Error("bad status"))))
      .then((d: IndexSearchDTO) => {
        if (!cancelled) setData({ dto: d, disk: diskId });
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [debounced, diskId]);

  // производное состояние загрузки: ответ ещё не соответствует текущему запросу
  const stale = debounced.length >= 2 && (!data || data.dto.query !== debounced || data.disk !== diskId);
  const fresh = data && !stale && data.dto.query === debounced ? data.dto : null;

  const diskOptions = [
    { value: "", label: t("Все диски") },
    ...(rows ?? []).filter((r) => r.enabled).map((r) => ({ value: r.diskId, label: r.diskName })),
  ];

  return (
    <Panel
      id="index-search-card"
      testId="index-search"
      icon={<Search className="h-4 w-4 text-success" />}
      title={t("Мгновенный поиск файлов")}
      subtitle={t("Ищет по индексу, сами диски не опрашиваются")}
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
            id="index-search-disk"
            compact
            className="w-44"
            ariaLabel={t("Диск для поиска")}
            value={diskId}
            onChange={setDiskId}
            options={diskOptions}
          />
        </div>

        <div className="min-h-[1rem] text-[11px] text-muted-foreground" id="index-search-status">
          {debounced.length < 2 ? (
            <span>{t("Введите минимум 2 символа — поиск идёт по индексу мгновенно, диски не опрашиваются.")}</span>
          ) : stale ? (
            <span className="inline-flex items-center gap-1.5">
              <Spinner className="h-3 w-3" />
              {t("Поиск…")}</span>
          ) : fresh ? (
            <span data-testid="index-search-status">
              {t("Найдено:")}{" "}<b className="text-foreground">{fresh.total.toLocaleString(numberLocale)}</b> {plural(fresh.total, "файл", "файла", "файлов")}
              {fresh.truncated ? t(" · показаны первые {v1}", { v1: (fresh.results.length) }) : ""}
            </span>
          ) : null}
        </div>

        {debounced.length >= 2 && !stale && fresh && (
          fresh.results.length === 0 ? (
            <div className="flex flex-col items-center gap-2 rounded-lg border border-dashed border-border bg-muted/30 px-4 py-6 text-center text-xs text-muted-foreground" data-testid="index-search-empty">
              <SearchX className="h-5 w-5 text-muted-foreground/60" />
              {t("Ничего не найдено. Попробуйте более короткий запрос или выберите другой диск.")}</div>
          ) : (
            <DataTable
              testId="index-search-results"
              head={
                <tr>
                  <Th>{t("Файл")}</Th>
                  <Th className="hidden sm:table-cell">{t("Папка")}</Th>
                  <Th className="text-right">{t("Размер")}</Th>
                  <Th className="hidden text-right md:table-cell">{t("Изменён")}</Th>
                  <Th className="text-center">{t("Диск")}</Th>
                </tr>
              }
              rows={
                <>
                  {fresh.results.map((f) => (
                    <tr key={f.id} className="border-t border-border transition-colors hover:bg-accent/40" data-testid="index-search-row">
                      <td className="max-w-56 px-3 py-2 text-xs">
                        <button
                          type="button"
                          data-testid="index-reveal-file"
                          title={t("Показать в проводнике")}
                          disabled={readOnly}
                          onClick={() => void revealFile(f.path, f.name)}
                          className="flex w-full items-center gap-2 truncate rounded text-left font-medium text-foreground outline-none transition-colors hover:text-success focus-visible:ring-2 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50"
                        >
                          <ExtIcon ext={f.ext} />
                          <span className="truncate">{f.name}</span>
                        </button>
                      </td>
                      <td className="hidden max-w-56 px-3 py-2 text-xs sm:table-cell">
                        <div className="flex items-center gap-1 truncate font-mono text-[11px] text-muted-foreground" title={f.path}>
                          <FolderOpen className="h-3 w-3 shrink-0 text-muted-foreground/60" />
                          {f.path}
                        </div>
                      </td>
                      <td className="whitespace-nowrap px-2 py-2 text-right font-mono text-[11px] text-muted-foreground tabular-nums">{fmtBytes(f.sizeBytes, 1)}</td>
                      <td className="hidden whitespace-nowrap px-2 py-2 text-right font-mono text-[11px] text-muted-foreground md:table-cell">{fmtAgo(f.modifiedAt)}</td>
                      <td className="px-3 py-2 text-center">
                        <Badge variant="neutral" className="max-w-32 text-[10px]" title={f.diskName}>
                          <span className="truncate">{f.diskCode.toUpperCase()}</span>
                        </Badge>
                      </td>
                    </tr>
                  ))}
                </>
              }
            />
          )
        )}
      </div>
    </Panel>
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
