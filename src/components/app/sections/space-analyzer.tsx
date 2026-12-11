"use client";

import { t, numberLocale, plural } from "@/lib/i18n";

import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown, ChevronRight, FileText, Folder, FolderOpen, PieChart, RefreshCw, Square, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { fetchJson } from "@/lib/client-api";
import { ConfirmOverlay, Dialog, ProgressBar, Spinner, Th } from "../ui-kit";
import type { DiskDTO } from "@/lib/types";

interface SpaceDirStat {
  p: string;
  s: number;
  f: number;
}

interface SpaceScanDTO {
  diskId: string;
  target: string;
  dirs: SpaceDirStat[];
  files: number;
  totalBytes: number;
  freeBytes: number;
  durationMs: number;
  scannedAt: number;
  /** скан остановлен кнопкой «Отменить» — результат частичный */
  cancelled?: boolean;
}

/** Живой прогресс анализа: опрашивается, пока POST /space/scan выполняется. */
interface SpaceProgressDTO {
  files: number;
  bytes: number;
  usedBytes: number;
  percent: number;
  path: string;
  done: boolean;
  cancelled: boolean;
}

interface SpaceEntry {
  n: string;
  d: boolean;
  s: number;
  f: number;
  m: number;
  p?: string;
}

type SortKey = "n" | "s" | "f";

interface Row {
  path: string;
  name: string;
  isDir: boolean;
  s: number;
  f: number;
  depth: number;
}

/** Родитель windows-пути: «C:\a\b» → «C:\a», «C:\a» → «C:\», корень → null. */
function parentOf(p: string): string | null {
  if (p.length <= 3) return null;
  const idx = p.lastIndexOf("\\");
  if (idx < 2) return null;
  if (idx === 2) return p.slice(0, 2) + "\\";
  return p.slice(0, idx);
}

/**
 * Анализ пространства (как WinDirStat): скан тома, дерево папок с размерами,
 * сортировка по колонкам, выделение (клик/ctrl/shift) и удаление —
 * в корзину или навсегда.
 */
export function SpaceAnalyzerDialog({ disk, open, onOpenChange }: { disk: DiskDTO; open: boolean; onOpenChange: (o: boolean) => void }) {
  const [scan, setScan] = useState<SpaceScanDTO | null>(null);
  const [scanning, setScanning] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [filesByDir, setFilesByDir] = useState<Map<string, SpaceEntry[]>>(new Map());
  const [loadingFiles, setLoadingFiles] = useState<Set<string>>(new Set());
  const [sort, setSort] = useState<{ key: SortKey; dir: "asc" | "desc" }>({ key: "s", dir: "desc" });
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [lastIdx, setLastIdx] = useState<number | null>(null);
  const [confirm, setConfirm] = useState<"recycle" | "permanent" | null>(null);
  const [deleting, setDeleting] = useState(false);
  /** живой прогресс скана (проценты по байтам относительно занятого объёма) */
  const [prog, setProg] = useState<SpaceProgressDTO | null>(null);

  const runScan = useCallback(
    async (refresh: boolean) => {
      setScanning(true);
      setErr(null);
      try {
        const data = await fetchJson<SpaceScanDTO>("/api/space/scan", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskId: disk.id, refresh }),
        });
        if (data?.dirs) {
          setScan(data);
          setExpanded(new Set([disk.target]));
          setFilesByDir(new Map());
          setSel(new Set());
          setLastIdx(null);
          if (data.cancelled) {
            toast({ title: t("Анализ остановлен"), description: t("Показаны папки, которые успели обработать") });
          }
        } else {
          setErr(data && "error" in data ? String((data as { error?: string }).error) : t("Не удалось проанализировать диск"));
        }
      } finally {
        setScanning(false);
      }
    },
    [disk.id, disk.target],
  );

  // опрос прогресса, пока идёт скан
  useEffect(() => {
    if (!scanning) {
      setProg(null);
      return;
    }
    let alive = true;
    const tick = async () => {
      const d = await fetchJson<SpaceProgressDTO>(`/api/space/progress?diskId=${encodeURIComponent(disk.id)}`);
      if (alive && d && !("done" in d && d.done)) setProg(d);
    };
    void tick();
    const iv = setInterval(() => void tick(), 300);
    return () => {
      alive = false;
      clearInterval(iv);
    };
  }, [scanning, disk.id]);

  /** Отменить анализ: ядро остановит обход и вернёт частичный результат. */
  const cancelScan = async () => {
    await fetchJson("/api/space/cancel", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ diskId: disk.id }) });
  };

  useEffect(() => {
    if (open) void runScan(false);
  }, [open, runScan]);

  // ленивая догрузка файлов раскрытой папки
  const ensureFiles = useCallback(
    async (dirPath: string) => {
      if (filesByDir.has(dirPath) || loadingFiles.has(dirPath) || !scan) return;
      setLoadingFiles((prev) => new Set(prev).add(dirPath));
      try {
        const data = await fetchJson<{ entries: SpaceEntry[] }>(`/api/space/list?diskId=${encodeURIComponent(scan.diskId)}&path=${encodeURIComponent(dirPath)}`);
        if (data?.entries) {
          setFilesByDir((prev) => new Map(prev).set(dirPath, data.entries.filter((e) => !e.d)));
        }
      } finally {
        setLoadingFiles((prev) => {
          const next = new Set(prev);
          next.delete(dirPath);
          return next;
        });
      }
    },
    [scan, filesByDir, loadingFiles],
  );

  // дети узла из плоского списка папок (по родителю)
  const byParent = useMemo(() => {
    const m = new Map<string, SpaceDirStat[]>();
    if (!scan) return m;
    for (const d of scan.dirs) {
      const par = parentOf(d.p);
      if (!par) continue;
      const arr = m.get(par) ?? [];
      arr.push(d);
      m.set(par, arr);
    }
    return m;
  }, [scan]);

  const sortEntries = useCallback(
    (list: { name: string; s: number; f: number }[]) => {
      const dir = sort.dir === "asc" ? 1 : -1;
      return [...list].sort((a, b) => {
        if (sort.key === "n") return a.name.localeCompare(b.name) * dir;
        return ((a[sort.key] as number) - (b[sort.key] as number)) * dir;
      });
    },
    [sort],
  );

  /** Плоский список видимых строк (в порядке рендера) — для shift-выделения. */
  const rows = useMemo<Row[]>(() => {
    if (!scan) return [];
    const out: Row[] = [];
    const rootPath = disk.target;
    const walk = (dirPath: string, depth: number) => {
      type Child = { path: string; name: string; isDir: boolean; s: number; f: number };
      const dirChildren: Child[] = (byParent.get(dirPath) ?? []).map((d) => ({
        path: d.p,
        name: d.p.slice(dirPath.length).replace(/\$/, "") || d.p,
        isDir: true,
        s: d.s,
        f: d.f,
      }));
      const fileChildren: Child[] = expanded.has(dirPath)
        ? (filesByDir.get(dirPath) ?? []).map((e) => ({
            path: `${dirPath.replace(/\$/, "")}\${e.n}`,
            name: e.n,
            isDir: false,
            s: e.s,
            f: 1,
          }))
        : [];
      const merged = sortEntries(
        [...dirChildren, ...fileChildren].map((c) => ({ name: c.name, s: c.s, f: c.f })),
      );
      const byName = new Map([...dirChildren, ...fileChildren].map((c) => [c.name, c]));
      for (const c of merged) {
        const item = byName.get(c.name);
        if (!item) continue;
        out.push({ path: item.path, name: item.name, isDir: item.isDir, s: item.s, f: item.f, depth });
        if (item.isDir && expanded.has(item.path)) walk(item.path, depth + 1);
      }
    };
    const rootNode = scan.dirs.find((d) => d.p === rootPath);
    out.push({ path: rootPath, name: disk.target, isDir: true, s: rootNode?.s ?? scan.totalBytes - scan.freeBytes, f: scan.files, depth: 0 });
    if (expanded.has(rootPath)) walk(rootPath, 1);
    return out;
  }, [scan, disk.target, byParent, expanded, filesByDir, sort, sortEntries]);

  const toggleExpand = (row: Row) => {
    if (!row.isDir) return;
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(row.path)) {
        next.delete(row.path);
      } else {
        next.add(row.path);
        void ensureFiles(row.path);
      }
      return next;
    });
  };

  const clickRow = (row: Row, idx: number, e: React.MouseEvent) => {
    // обычный клик: выбрать папку и сразу развернуть/свернуть её
    if (!e.shiftKey && !e.ctrlKey && !e.metaKey) {
      setLastIdx(idx);
      setSel(new Set([row.path]));
      if (row.isDir) toggleExpand(row);
      return;
    }
    setSel((prev) => {
      if (e.shiftKey && lastIdx !== null) {
        const [a, b] = [Math.min(lastIdx, idx), Math.max(lastIdx, idx)];
        const next = new Set<string>();
        for (let i = a; i <= b; i++) next.add(rows[i].path);
        return next;
      }
      // ctrl/shift-клик — только выделение, дерево не трогаем
      const next = new Set(prev);
      if (next.has(row.path)) next.delete(row.path);
      else next.add(row.path);
      setLastIdx(idx);
      return next;
    });
  };

  const selBytes = useMemo(() => {
    const rowMap = new Map(rows.map((r) => [r.path, r]));
    let sum = 0;
    for (const p of sel) sum += rowMap.get(p)?.s ?? 0;
    return sum;
  }, [sel, rows]);

  const doDelete = async () => {
    if (!confirm) return;
    setDeleting(true);
    try {
      const res = await fetchJson<{ ok?: boolean; deleted?: number; freedBytes?: number; failed?: string[]; error?: string }>("/api/space/delete", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ diskId: disk.id, paths: [...sel], mode: confirm }),
      });
      if (res && !res.ok && !res.error) {
        toast({ title: t("Часть не удалена"), description: (res.failed ?? []).join("; "), variant: "destructive" });
      } else if (res?.error) {
        toast({ title: t("Не удалось удалить"), description: res.error, variant: "destructive" });
      } else {
        toast({ title: t("Удалено {v1} ({v2})", { v1: String(res?.deleted ?? 0), v2: fmtBytes(res?.freedBytes ?? 0) }), description: confirm === "recycle" ? t("Файлы можно восстановить из корзины") : t("Удалено безвозвратно") });
      }
      setConfirm(null);
      setSel(new Set());
      // размеры устарели — пересканируем
      await runScan(true);
    } finally {
      setDeleting(false);
    }
  };

  const sortTh = (key: SortKey, label: string, className?: string) => (
    <Th className={cn("cursor-pointer select-none hover:text-foreground", className)} onClick={() => setSort((p) => (p.key === key ? { key, dir: p.dir === "desc" ? "asc" : "desc" } : { key, dir: "desc" }))}>
      <span className="inline-flex items-center gap-1">
        {label}
        {sort.key === key && <span className="text-[9px]">{sort.dir === "desc" ? "▼" : "▲"}</span>}
      </span>
    </Th>
  );

  const busy = scanning || deleting;

  return (
    <>
      <Dialog
        open={open}
        onOpenChange={(o) => {
          if (!o && !busy) onOpenChange(false);
        }}
        busy={busy}
        id="space-analyzer"
        testId="space-analyzer"
        closeId="btn-space-close"
        size="lg"
        icon={<PieChart className="h-4 w-4 shrink-0 text-info" />}
        title={t("Анализ места — {v1}", { v1: disk.name })}
        headerExtra={
          <Button id="btn-space-rescan" variant="outline" size="sm" onClick={() => void runScan(true)} disabled={busy} className="gap-1.5">
            {scanning ? <Spinner className="h-3.5 w-3.5" /> : <RefreshCw className="h-3.5 w-3.5" />}
            {t("Пересканировать")}
          </Button>
        }
        footer={
          <div className="flex flex-wrap items-center justify-between gap-2" id="space-actions">
            <div className="text-xs text-muted-foreground tabular-nums" data-testid="space-selection">
              {t("Выделено: {n} ({v})", { n: sel.size, v: fmtBytes(selBytes) })}
            </div>
            <div className="flex gap-2">
              <Button
                id="btn-space-recycle"
                variant="outline"
                size="sm"
                className="border-warning/40 text-warning hover:bg-warning/10"
                disabled={sel.size === 0 || busy}
                onClick={() => setConfirm("recycle")}
              >
                <Trash2 className="h-3.5 w-3.5" />
                {t("В корзину")}
              </Button>
              <Button id="btn-space-permanent" variant="outline" size="sm" className="border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive" disabled={sel.size === 0 || busy} onClick={() => setConfirm("permanent")}>
                <Trash2 className="h-3.5 w-3.5" />
                {t("Удалить навсегда")}
              </Button>
            </div>
          </div>
        }
      >
        {scanning && (
          <div className="flex flex-col items-center gap-2.5 py-6" data-testid="space-scan-progress">
            <div className="flex items-center gap-2">
              <Spinner className="h-5 w-5 text-info" />
              <div className="text-sm font-medium">{t("Анализируем структуру диска…")}</div>
            </div>
            {/* прогресс по байтам относительно занятого объёма тома */}
            <div className="w-full max-w-md space-y-2 rounded-lg border border-border bg-muted/20 px-4 py-3" id="space-scan-progressbar">
              <div className="flex items-baseline justify-between gap-2">
                <span className="text-2xl font-bold tabular-nums text-info" data-testid="space-scan-percent">{Math.round(prog?.percent ?? 0)}%</span>
                <span className="text-[11px] text-muted-foreground tabular-nums">
                  {(prog?.files ?? 0).toLocaleString(numberLocale)}{" "}{plural(prog?.files ?? 0, "файл", "файла", "файлов")}{" "}·{" "}{fmtBytes(prog?.bytes ?? 0)}
                </span>
              </div>
              <ProgressBar value={prog?.percent ?? 0} tone="info" size="h-1.5" ariaLabel={t("Прогресс анализа")} testId="space-scan-bar" />
              <div className="truncate text-center font-mono text-[10px] text-muted-foreground/70" title={prog?.path}>
                {prog?.path || disk.target}
              </div>
            </div>
            <div className="flex flex-wrap items-center justify-center gap-3">
              <Button id="btn-space-scan-cancel" variant="outline" size="sm" className="gap-1.5" onClick={() => void cancelScan()}>
                <Square className="h-3 w-3" />
                {t("Отменить")}</Button>
              <div className="text-[11px] text-muted-foreground">{t("Обход всех папок тома — как индексация, может занять до минуты.")}</div>
            </div>
          </div>
        )}
        {!scanning && err && (
          <div className="py-10 text-center text-sm text-destructive" data-testid="space-scan-error">
            {err}
          </div>
        )}
        {!scanning && scan && (
          <div className="space-y-3">
            {/* сводка по диску */}
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4" id="space-summary" data-testid="space-summary">
              <Stat label={t("Всего")} value={fmtBytes(scan.totalBytes, 1)} />
              <Stat label={t("Занято")} value={fmtBytes(scan.totalBytes - scan.freeBytes, 1)} tone="text-foreground" />
              <Stat label={t("Свободно")} value={fmtBytes(scan.freeBytes, 1)} tone="text-success" />
              <Stat label={t("Файлов")} value={scan.files.toLocaleString(numberLocale)} tone="text-muted-foreground" />
            </div>
            <div className="text-[11px] text-muted-foreground" id="space-hint">
              {t("Клик — выбрать и раскрыть папку, Ctrl — добавить, Shift — диапазон. Стрелка — раскрыть без выбора.")}
            </div>
            {/* дерево */}
            <div className="h-[24rem] overflow-auto app-scroll rounded-lg border border-border" id="space-tree" data-testid="space-tree">
              <table className="w-full min-w-[34rem] border-collapse text-sm">
                <thead className="sticky top-0 z-10 bg-muted/90 backdrop-blur">
                  <tr>
                    {sortTh("n", t("Папка / файл"))}
                    {sortTh("f", t("Файлов"), "w-20 text-right")}
                    {sortTh("s", t("Размер"), "w-24 text-right")}
                    <Th className="w-32">{t("Доля")}</Th>
                    <Th className="w-8" />
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row, idx) => {
                    const pct = scan.totalBytes > 0 ? Math.min(100, (row.s / scan.totalBytes) * 100) : 0;
                    const expandedNow = row.isDir && expanded.has(row.path);
                    return (
                      <tr
                        key={row.path}
                        data-testid="space-row"
                        data-selected={sel.has(row.path) || undefined}
                        onClick={(e) => clickRow(row, idx, e)}
                        className={cn(
                          "cursor-pointer border-b border-border transition-colors hover:bg-accent/40",
                          sel.has(row.path) && "bg-success/10",
                        )}
                      >
                        <td className="px-3 py-1.5 text-xs">
                          <div className="flex items-center gap-1.5" style={{ paddingLeft: row.depth * 16 }}>
                            {row.isDir ? (
                              <button
                                type="button"
                                aria-label={expandedNow ? t("Свернуть") : t("Развернуть")}
                                className="shrink-0 rounded p-0.5 text-muted-foreground hover:text-foreground"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  toggleExpand(row);
                                }}
                              >
                                {expandedNow ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
                              </button>
                            ) : (
                              <span className="w-[1.375rem] shrink-0" />
                            )}
                            {row.isDir ? (
                              expandedNow ? (
                                <FolderOpen className="h-3.5 w-3.5 shrink-0 text-info" />
                              ) : (
                                <Folder className="h-3.5 w-3.5 shrink-0 text-info/80" />
                              )
                            ) : (
                              <FileText className="h-3.5 w-3.5 shrink-0 text-muted-foreground/70" />
                            )}
                            <span className={cn("truncate", row.isDir && "font-medium")} title={row.path}>
                              {row.name}
                            </span>
                            {loadingFiles.has(row.path) && <Spinner className="h-3 w-3 shrink-0 text-muted-foreground" />}
                          </div>
                        </td>
                        <td className="px-2 py-1.5 text-right font-mono text-[11px] text-muted-foreground tabular-nums">{row.f.toLocaleString(numberLocale)}</td>
                        <td className="px-2 py-1.5 text-right font-mono text-[11px] font-medium tabular-nums">{fmtBytes(row.s, 1)}</td>
                        <td className="px-3 py-1.5">
                          <div className="flex items-center gap-2">
                            <div className="flex w-16 shrink-0 items-center">
                              <ProgressBar size="h-1.5" value={pct} fillClassName="bg-info/70" ariaLabel={`${row.name}: ${pct.toFixed(1)}%`} />
                            </div>
                            <span className="w-12 shrink-0 text-right text-[10px] font-medium text-muted-foreground tabular-nums">
                              {pct > 0 && pct < 0.1 ? "<0,1 %" : `${pct.toLocaleString(numberLocale, { maximumFractionDigits: 1 })} %`}
                            </span>
                          </div>
                        </td>
                        <td />
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </div>
        )}
      </Dialog>

      {confirm && (
        <ConfirmOverlay
          id="confirm-space-delete"
          title={confirm === "recycle" ? t("Удалить в корзину?") : t("Удалить навсегда?")}
          body={
            confirm === "recycle"
              ? t("{n} объект(ов) на {v} будут перемещены в корзину — их можно восстановить.", { n: sel.size, v: fmtBytes(selBytes) })
              : t("{n} объект(ов) на {v} будут удалены безвозвратно, мимо корзины. Действие необратимо.", { n: sel.size, v: fmtBytes(selBytes) })
          }
          confirmLabel={confirm === "recycle" ? t("В корзину") : t("Удалить навсегда")}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void doDelete()}
        />
      )}
    </>
  );
}

function Stat({ label, value, tone }: { label: string; value: string; tone?: string }) {
  return (
    <div className="rounded-lg border border-border bg-muted/25 px-3 py-2">
      <div className="text-[10px] uppercase tracking-wide text-muted-foreground/70">{label}</div>
      <div className={cn("mt-0.5 truncate text-sm font-bold tabular-nums", tone ?? "text-foreground")}>{value}</div>
    </div>
  );
}
