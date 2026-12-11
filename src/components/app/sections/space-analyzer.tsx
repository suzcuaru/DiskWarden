"use client";

import { t, numberLocale, plural } from "@/lib/i18n";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ChevronDown, ChevronRight, Database, FileText, Folder, FolderOpen, HardDrive, Info, PieChart, RefreshCw, Square, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { fetchJson } from "@/lib/client-api";
import { ConfirmOverlay, Dialog, ProgressBar, Spinner, StatTile, Th, toneFill, toneText, usageLevel } from "../ui-kit";
import { CustomTooltip } from "../custom-tooltip";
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
  /** служебная строка «…и ещё N»: не выделяется и не раскрывается */
  more?: number;
}

/** Сколько дочерних строк показываем у одного узла: больше — строка «…и ещё N». */
const MAX_ROWS = 300;

/** Системные папки можно показывать, но удалять из них — нельзя никогда. */
const PROTECTED_DIRS = new Set([
  "windows", "program files", "program files (x86)", "programdata",
  "system volume information", "$recycle.bin", "recovery", "boot", "efi",
  "usr", "etc", "sys", "var",
]);

function isProtectedPath(p: string): boolean {
  const trimmed = p.replace(/[\\/]+$/, "").toLowerCase();
  if (trimmed.length <= 3) return true;
  return trimmed.split(/[\\/]/).some((part) => PROTECTED_DIRS.has(part));
}

/** Известный системный мусор: [регулярка по нижнему регистру пути, подпись категории]. Список зеркалит `CATEGORIES` ядра. */
const JUNK_PATTERNS: Array<[RegExp, string]> = [
  [/\\windows\\temp$/, "Временные файлы Windows"],
  [/\\windows\\minidump$/, "Дампы памяти и отчёты"],
  [/\\windows\\softwaredistribution\\download$/, "Остатки обновлений Windows"],
  [/\\windows\\winsxs\\temp$/, "Остатки обновлений Windows"],
  [/\\\$recycle\.bin$/, "Корзина"],
  [/\\appdata\\local\\temp$/, "Временные файлы пользователя"],
  [/\\appdata\\local\\microsoft\\windows\\explorer$/, "Кэш эскизов проводника"],
  [/\\appdata\\local\\microsoft\\windows\\wer$/, "Дампы памяти и отчёты"],
  [/\\programdata\\microsoft\\windows\\wer$/, "Дампы памяти и отчёты"],
  [/\\appdata\\local\\packages\\[^\\]*winstore[^\\]*$/i, "Кэш Microsoft Store"],
  [/\\(google\\chrome|microsoft\\edge)\\user data\\[^\\]+\\(cache|code cache|gpucache|cache_data)$/, "Кэш браузеров"],
  [/\\mozilla\\firefox\\profiles\\[^\\]+\\cache2$/, "Кэш браузеров"],
  [/\\@tmp$|\\\.tmp$/, "Временные папки ресурса"],
  [/\\@eadir$/, "Кэш превью NAS"],
];

/** Категория мусора для пути папки или null, если папка обычная. */
function junkKind(p: string): string | null {
  const s = p.replace(/[\\/]+$/, "").replace(/\//g, "\\").toLowerCase();
  if (s.length <= 3) return null;
  for (const [re, label] of JUNK_PATTERNS) if (re.test(s)) return label;
  return null;
}

function junkId(p: string): string {
  let h = 0;
  for (let i = 0; i < p.length; i++) h = ((h << 5) - h + p.charCodeAt(i)) | 0;
  return `space-junk-${(h >>> 0).toString(36)}`;
}

const WIN_SEP = "\\";

/** Канонический вид пути папки: без хвостовых разделителей, кроме корня («C:\»). */
function norm(p: string): string {
  if (p.length <= 3) return p;
  let end = p.length;
  while (end > 3 && (p[end - 1] === "\\" || p[end - 1] === "/")) end--;
  return p.slice(0, end);
}

/** Имя последнего компонента пути. */
function baseName(p: string): string {
  let end = p.length;
  while (end > 0 && (p[end - 1] === "\\" || p[end - 1] === "/")) end--;
  let idx = end - 1;
  while (idx >= 0 && p[idx] !== "\\" && p[idx] !== "/") idx--;
  return p.slice(idx + 1, end) || p;
}

/** Путь ребёнка: «C:\» + «a» → «C:\a», «C:\a» + «b» → «C:\a\b». */
function joinPath(dir: string, name: string): string {
  return dir.endsWith("\\") || dir.endsWith("/") ? dir + name : dir + WIN_SEP + name;
}

/** Родитель пути: «C:\a\b» → «C:\a», «C:\a» → «C:\», корень → null. */
function parentOf(p: string): string | null {
  const q = norm(p);
  if (q.length <= 3) return null;
  let idx = q.length - 1;
  while (idx >= 0 && q[idx] !== "\\" && q[idx] !== "/") idx--;
  if (idx < 0) return null;
  if (idx <= 2) return q.slice(0, idx + 1);
  return q.slice(0, idx);
}

/**
 * Анализ пространства (как WinDirStat): скан тома, дерево папок с размерами,
 * сортировка по колонкам, выделение (клик/ctrl/shift) и удаление —
 * в корзину или навсегда.
 */
export function SpaceAnalyzerDialog({ disk, open, onOpenChange, onChanged }: { disk: DiskDTO; open: boolean; onOpenChange: (o: boolean) => void; onChanged?: () => void }) {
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
  /** ход удаления: сколько объектов из скольких уже обработано и сколько освобождено */
  const [delProg, setDelProg] = useState<{ done: number; total: number; freed: number; current?: string } | null>(null);
  /** фильтр по имени (показывает плоский список совпадений) */
  const [filter, setFilter] = useState("");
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
          setExpanded(new Set([norm(disk.target)]));
          setFilesByDir(new Map());
          setFilter("");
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
  const cancelScan = useCallback(async () => {
    await fetchJson("/api/space/cancel", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ diskId: disk.id }) });
  }, [disk.id]);

  /**
   * Крестик/Escape/клик по фону во время скана = «Отменить»: сначала просим ядро
   * остановить обход, затем закрываем окно. При удалении закрытие заблокировано.
   */
  const requestClose = useCallback(() => {
    if (deleting) return;
    if (!scanning) {
      onOpenChange(false);
      return;
    }
    void cancelScan()
      .catch(() => toast({ title: t("Не удалось отменить анализ"), variant: "destructive" }))
      .finally(() => onOpenChange(false));
  }, [deleting, scanning, cancelScan, onOpenChange]);

  useEffect(() => {
    if (open) void runScan(false);
  }, [open, runScan]);

  // ленивая догрузка файлов раскрытой папки. Стабильная функция: актуальные карты
  // читаются через реф, иначе она пересоздаётся на каждом выделении, и быстрые
  // клики по стрелкам успевали запустить одну догрузку несколько раз
  const filesRef = useRef(filesByDir);
  const loadingRef = useRef(loadingFiles);
  const diskIdRef = useRef(disk.id);
  filesRef.current = filesByDir;
  loadingRef.current = loadingFiles;
  diskIdRef.current = disk.id;
  const ensureFiles = useCallback(async (dirPath: string) => {
    if (filesRef.current.has(dirPath) || loadingRef.current.has(dirPath)) return;
    loadingRef.current = new Set(loadingRef.current).add(dirPath);
    setLoadingFiles(loadingRef.current);
    try {
      const data = await fetchJson<{ entries: SpaceEntry[] }>(`/api/space/list?diskId=${encodeURIComponent(diskIdRef.current)}&path=${encodeURIComponent(dirPath)}`);
      if (data?.entries) {
        const files = data.entries.filter((e) => !e.d);
        filesRef.current = new Map(filesRef.current).set(dirPath, files);
        setFilesByDir(filesRef.current);
      }
    } finally {
        loadingRef.current = new Set(loadingRef.current);
        loadingRef.current.delete(dirPath);
        setLoadingFiles(loadingRef.current);
      }
  }, []);

  // дети узла из плоского списка папок (по родителю)
  const byParent = useMemo(() => {
    const m = new Map<string, SpaceDirStat[]>();
    if (!scan) return m;
    for (const d of scan.dirs) {
      const p = norm(d.p);
      const par = parentOf(p);
      if (!par) continue;
      const arr = m.get(par) ?? [];
      arr.push({ p, s: d.s, f: d.f });
      m.set(par, arr);
    }
    return m;
  }, [scan]);

  const sortEntries = useCallback(
    <T extends { name: string; s: number; f: number }>(list: T[]): T[] => {
      const dir = sort.dir === "asc" ? 1 : -1;
      return [...list].sort((a, b) => {
        if (sort.key === "n") return a.name.localeCompare(b.name) * dir;
        return ((a[sort.key] as number) - (b[sort.key] as number)) * dir;
      });
    },
    [sort],
  );

  const rootPath = norm(disk.target);

  /** Плоский список видимых строк (в порядке рендера) — для shift-выделения. */
  const rows = useMemo<Row[]>(() => {
    if (!scan) return [];
    const out: Row[] = [];
    const q = filter.trim().toLowerCase();
    // фильтр: плоский список совпадений по всем папкам и уже загруженным файлам
    if (q) {
      const hits: Row[] = [];
      for (const d of scan.dirs) {
        const p = norm(d.p);
        if (p === rootPath) continue;
        if (baseName(p).toLowerCase().includes(q)) hits.push({ path: p, name: p.slice(rootPath.length), isDir: true, s: d.s, f: d.f, depth: 0 });
      }
      for (const [dir, files] of filesByDir) {
        for (const e of files) {
          if (e.n.toLowerCase().includes(q)) hits.push({ path: joinPath(dir, e.n), name: joinPath(dir.slice(rootPath.length), e.n), isDir: false, s: e.s, f: 1, depth: 0 });
        }
      }
      return sortEntries(hits).slice(0, MAX_ROWS);
    }
    const walk = (dirPath: string, depth: number) => {
      type Child = { path: string; name: string; isDir: boolean; s: number; f: number };
      const dirChildren: Child[] = (byParent.get(dirPath) ?? []).map((d) => ({
        path: d.p,
        name: baseName(d.p),
        isDir: true,
        s: d.s,
        f: d.f,
      }));
      const files = expanded.has(dirPath) ? (filesByDir.get(dirPath) ?? []) : [];
      const fileChildren: Child[] = files.map((e) => ({
        path: joinPath(dirPath, e.n),
        name: e.n,
        isDir: false,
        s: e.s,
        f: 1,
      }));
      // папки — первыми, внутри групп своя сортировка
      const merged = [...sortEntries(dirChildren), ...sortEntries(fileChildren)];
      const shown = merged.slice(0, MAX_ROWS);
      for (const item of shown) {
        out.push({ path: item.path, name: item.name, isDir: item.isDir, s: item.s, f: item.f, depth });
        if (item.isDir && expanded.has(item.path)) walk(item.path, depth + 1);
      }
      if (merged.length > MAX_ROWS) out.push({ path: `${dirPath}\\…`, name: t("…и ещё {n}", { n: merged.length - MAX_ROWS }), isDir: false, s: 0, f: 0, depth, more: merged.length - MAX_ROWS });
    };
    const rootNode = scan.dirs.find((d) => norm(d.p) === rootPath);
    out.push({ path: rootPath, name: disk.target, isDir: true, s: rootNode?.s ?? scan.totalBytes - scan.freeBytes, f: scan.files, depth: 0 });
    if (expanded.has(rootPath)) walk(rootPath, 1);
    return out;
  }, [scan, disk.target, rootPath, byParent, expanded, filesByDir, sort, sortEntries, filter]);

  // задержка раскрытия папки при наведении курсора на строку
  const hoverTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const toggleExpand = useCallback(
    (row: Row) => {
      if (!row.isDir || row.more) return;
      // побочный эффект (догрузка файлов) — вне апдейтера состояния: в StrictMode
      // апдейтер вызывается дважды, из-за чего узел «залипал» развёрнутым
      const willExpand = !expanded.has(row.path);
      setExpanded((prev) => {
        const next = new Set(prev);
        if (next.has(row.path)) next.delete(row.path);
        else next.add(row.path);
        return next;
      });
      if (willExpand) void ensureFiles(row.path);
    },
    [expanded, ensureFiles],
  );

  const clickRow = (row: Row, idx: number, e: React.MouseEvent) => {
    if (row.more) return;
    // одиночный клик — выбрать строку; для папки ещё и свернуть/развернуть её
    if (!e.shiftKey && !e.ctrlKey && !e.metaKey) {
      setLastIdx(idx);
      setSel(new Set([row.path]));
      if (row.isDir && !filter.trim()) {
        if (hoverTimer.current) {
          clearTimeout(hoverTimer.current);
          hoverTimer.current = null;
        }
        toggleExpand(row);
      }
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
  const protectedCount = useMemo(() => [...sel].filter(isProtectedPath).length, [sel]);
  const deleteBlocked = protectedCount > 0 || scanning || deleting;

  /** Убрать удалённый объект из результатов скана математически, без пересканирования:
   *  сам объект и его потомки исчезают, у всех предков вычитаются размер и число файлов,
   *  свободное место и счётчик файлов диска пересчитываются. */
  const applyDeleted = useCallback((rawPath: string, size: number, count: number) => {
    const target = norm(rawPath);
    // размер и число файлов передаются из снимка строк: искать их внутри апдейтера
    // нельзя — после первого же удаления списки уже меняются, и следующие объекты
    // «не находились» (так в дереве исчезал только первый из нескольких файлов)
    setScan((prev) => {
      if (!prev) return prev;
      const dirs: SpaceDirStat[] = [];
      // первый проход: сам объект и его потомки выбывают из результатов
      for (const d of prev.dirs) {
        const n = norm(d.p);
        if (n === target) continue;
        if (n.startsWith(target.endsWith("\\") ? target : target + "\\")) continue;
        dirs.push(d);
      }
      // второй проход: у всех предков вычитаем размер и число файлов
      for (let i = 0; i < dirs.length; i++) {
        const n = norm(dirs[i].p);
        const pre = n.endsWith("\\") ? n : n + "\\";
        if (target.startsWith(pre)) dirs[i] = { ...dirs[i], s: Math.max(0, dirs[i].s - size), f: Math.max(0, dirs[i].f - count) };
      }
      return { ...prev, dirs, files: Math.max(0, prev.files - count), freeBytes: prev.freeBytes + size };
    });
    // удалённый файл пропадает и из списка файлов своей папки
    const parent = parentOf(target);
    if (parent && filesRef.current.has(parent)) {
      const name = baseName(target);
      filesRef.current = new Map(filesRef.current).set(
        parent,
        (filesRef.current.get(parent) ?? []).filter((e) => e.n !== name),
      );
      setFilesByDir(filesRef.current);
    }
    setExpanded((prev) => {
      const next = new Set([...prev].filter((p) => norm(p) !== target));
      return next;
    });
    setSel((prev) => {
      const next = new Set([...prev].filter((p) => p !== target));
      return next;
    });
  }, []);

  const doDelete = async () => {
    if (!confirm || protectedCount > 0) return;
    const mode = confirm;
    // снимок выделения: размеры и тип берём из текущих строк, пока дерево не изменилось
    const rowOf = new Map(rows.map((r) => [r.path, r]));
    const list = [...sel];
    setDeleting(true);
    setConfirm(null);
    setDelProg({ done: 0, total: list.length, freed: 0 });
    let freed = 0;
    let deleted = 0;
    const failed: string[] = [];
    try {
      // по одному объекту за запрос: ядро обрабатывает большой каталог секунды,
      // и только так можно честно показывать ход
      for (let i = 0; i < list.length; i++) {
        const p = list[i];
        const row = rowOf.get(p);
        const cached = row?.s ?? 0;
        const count = row?.isDir ? row.f : 1;
        // большой каталог ядро удаляет секунды — показываем, чем оно занято
        setDelProg({ done: i, total: list.length, freed, current: row?.name ?? baseName(p) });
        try {
          const res = await fetchJson<{ ok?: boolean; deleted?: number; freedBytes?: number; failed?: string[]; error?: string }>("/api/space/delete", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ diskId: disk.id, paths: [p], mode }),
          });
          if (res?.error) {
            failed.push(p);
          } else {
            if (res?.ok === false) failed.push(...(res.failed ?? []));
            else deleted += res?.deleted ?? 1;
            // если ядро не назвало объём — берём размер из дерева
            const gain = res?.freedBytes || cached;
            freed += gain;
            if (res?.ok !== false) {
              applyDeleted(p, gain, count);
              // данные вкладки диска (занятость, история) обновляются сразу, не дожидаясь опроса
              onChanged?.();
            }
          }
        } catch {
          failed.push(p);
        }
        setDelProg({ done: i + 1, total: list.length, freed });
      }
    } finally {
      setDeleting(false);
      setDelProg(null);
      setSel(new Set());
    }
    if (failed.length) toast({ title: t("Часть не удалена"), description: failed.join("; "), variant: "destructive" });
    else toast({ title: t("Удалено {v1} ({v2})", { v1: String(deleted), v2: fmtBytes(freed) }), description: mode === "recycle" ? t("Файлы можно восстановить из корзины") : t("Удалено безвозвратно") });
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
          if (!o) requestClose();
        }}
        busy={deleting}
        id="space-analyzer"
        testId="space-analyzer"
        closeId="btn-space-close"
        closeLabel={scanning ? t("Отменить анализ и закрыть") : undefined}
        size="xl"
        expandable
        className="bg-card/95"
        icon={
          <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-info/10">
            <PieChart className="h-4 w-4 text-info" />
          </span>
        }
        title={t("Анализ места — {v1}", { v1: disk.name })}
        description={t("Структура папок и размеры — {v1}", { v1: disk.target })}
        headerExtra={
          <Button id="btn-space-rescan" variant="outline" size="sm" onClick={() => void runScan(true)} disabled={busy} className="gap-1.5">
            {scanning ? <Spinner className="h-3.5 w-3.5" /> : <RefreshCw className="h-3.5 w-3.5" />}
            {t("Пересканировать")}
          </Button>
        }
        footer={
          <div className="flex flex-wrap items-center justify-between gap-2" id="space-actions">
            <div className="text-xs text-muted-foreground tabular-nums" data-testid="space-selection">
              {deleting && delProg ? (
                <span className="flex flex-wrap items-center gap-2" data-testid="space-delete-progress">
                  <Spinner className="h-3.5 w-3.5" />
                  <span>
                    {t("Удаляем {v1} из {v2} · освобождено {v3}", { v1: String(delProg.done), v2: String(delProg.total), v3: fmtBytes(delProg.freed) })}
                    {delProg.current && <span className="text-foreground">{t("· сейчас: {v1}", { v1: delProg.current })}</span>}
                  </span>
                </span>
              ) : (
                t("Выделено: {n} ({v})", { n: sel.size, v: fmtBytes(selBytes) })
              )}
              {protectedCount > 0 && <span className="ml-2 font-medium text-warning">{t("Системные папки удалять нельзя")}</span>}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                id="btn-space-recycle"
                variant="outline"
                size="sm"
                className="border-warning/40 text-warning hover:bg-warning/10"
                disabled={deleteBlocked || sel.size === 0}
                onClick={() => setConfirm("recycle")}
              >
                <Trash2 className="h-3.5 w-3.5" />
                {t("В корзину")}
              </Button>
              <Button id="btn-space-permanent" variant="outline" size="sm" className="border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive" disabled={deleteBlocked || sel.size === 0} onClick={() => setConfirm("permanent")}>
                <Trash2 className="h-3.5 w-3.5" />
                {t("Удалить навсегда")}
              </Button>
              <Button id="btn-space-done" variant="default" size="sm" onClick={requestClose} disabled={deleting} className="ml-1">
                {t("Готово")}
              </Button>
            </div>
          </div>
        }
      >
        {scanning && (
          <div className="flex flex-col items-center gap-4 py-8" data-testid="space-scan-progress">
            <div className="flex flex-col items-center gap-1.5 text-center">
              <span className="flex h-11 w-11 items-center justify-center rounded-xl bg-info/10">
                <Spinner className="h-5 w-5 text-info" />
              </span>
              <div className="text-sm font-medium">{t("Анализируем структуру диска…")}</div>
              <div className="text-[11px] text-muted-foreground">{t("Обход всех папок тома — как индексация, может занять до минуты.")}</div>
            </div>
            {/* прогресс по байтам относительно занятого объёма тома */}
            <div className="w-full max-w-lg space-y-3 rounded-xl border border-border bg-muted/20 p-4" id="space-scan-progressbar">
              <div className="flex items-end justify-between gap-3">
                <span className="text-3xl font-bold leading-none tabular-nums tracking-tight text-info" data-testid="space-scan-percent">{Math.round(prog?.percent ?? 0)}%</span>
                <span className="text-right text-[11px] text-muted-foreground tabular-nums">
                  {(prog?.files ?? 0).toLocaleString(numberLocale)}{" "}{plural(prog?.files ?? 0, "файл", "файла", "файлов")}{" "}·{" "}{fmtBytes(prog?.bytes ?? 0)}
                </span>
              </div>
              <ProgressBar value={prog?.percent ?? 0} tone="info" size="h-1.5" ariaLabel={t("Прогресс анализа")} testId="space-scan-bar" />
              <div className="flex items-center gap-1.5 rounded-md bg-background/60 px-2 py-1.5 font-mono text-[10px] text-muted-foreground" title={prog?.path}>
                <Folder className="h-3 w-3 shrink-0" />
                <span className="truncate">{prog?.path || disk.target}</span>
              </div>
            </div>
            <Button id="btn-space-scan-cancel" variant="outline" size="sm" className="gap-1.5" onClick={() => void cancelScan()}>
              <Square className="h-3 w-3" />
              {t("Отменить")}
            </Button>
          </div>
        )}
        {!scanning && err && (
          <div className="flex flex-col items-center gap-2 py-12 text-center" data-testid="space-scan-error">
            <span className="flex h-10 w-10 items-center justify-center rounded-xl bg-destructive/10">
              <Info className="h-5 w-5 text-destructive" />
            </span>
            <div className="text-sm font-medium text-destructive">{err}</div>
          </div>
        )}
        {!scanning && scan && (
          <div className="space-y-3">
            {/* сводка по диску — те же плитки, что и на обзоре */}
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4" id="space-summary" data-testid="space-summary">
              <StatTile label={t("Всего")} value={fmtBytes(scan.totalBytes, 1)} icon={<HardDrive className="h-3.5 w-3.5" />} sub={disk.code.toUpperCase()} />
              <StatTile label={t("Занято")} value={fmtBytes(scan.totalBytes - scan.freeBytes, 1)} icon={<Database className="h-3.5 w-3.5" />} tone="amber" barPercent={scan.totalBytes > 0 ? ((scan.totalBytes - scan.freeBytes) / scan.totalBytes) * 100 : 0} />
              <StatTile label={t("Свободно")} value={fmtBytes(scan.freeBytes, 1)} icon={<HardDrive className="h-3.5 w-3.5" />} tone="emerald" />
              <StatTile label={t("Файлов")} value={scan.files.toLocaleString(numberLocale)} icon={<FileText className="h-3.5 w-3.5" />} tone="default" />
            </div>
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[11px] text-muted-foreground" id="space-hint">
              <Info className="h-3.5 w-3.5 shrink-0" />
              <span>{t("Клик или наведение — раскрыть папку, Ctrl — добавить, Shift — диапазон.")}</span>
              {scan.cancelled && <span className="font-medium text-warning">{t("Частично")}</span>}
              <input
                type="search"
                id="space-filter"
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
                placeholder={t("Найти по имени")}
                aria-label={t("Найти по имени")}
                className="ml-auto h-7 w-44 rounded-md border border-input bg-background px-2 text-xs text-foreground outline-none placeholder:text-muted-foreground focus:border-ring"
              />
            </div>
            {/* дерево: строго одной ширины, без горизонтальной прокрутки — колонки сжимаются
                под модалку, длинные имена обрезаются; папка раскрывается при наведении */}
            {/* полоса прокрутки — тонкая и всегда одинаковой ширины (без «съезжающей» разметки
                при наведении); gutters нет, поэтому колонки не прыгают, когда появляется полоса */}
            <div
              className="h-[26rem] overflow-y-auto overflow-x-hidden rounded-xl border border-border bg-background/40 [scrollbar-width:thin] [scrollbar-color:oklch(0.556_0_0_/_0.28)_transparent]"
              id="space-tree"
              data-testid="space-tree"
            >
              <table className="w-full table-fixed border-collapse text-sm">
                {/* ширины колонок заданы здесь и не зависят от содержимого: «Файлов», «Размер» и
                    «Доля» всегда на своих местах, под глубину вложенности отдаётся только имя */}
                <colgroup>
                  <col />
                  <col style={{ width: "5.5rem" }} />
                  <col style={{ width: "6.5rem" }} />
                  <col style={{ width: "9rem" }} />
                  <col style={{ width: "2rem" }} />
                </colgroup>
                <thead className="sticky top-0 z-10 bg-muted/90 backdrop-blur">
                  <tr>
                    {sortTh("n", t("Папка / файл"))}
                    {sortTh("f", t("Файлов"), "text-right")}
                    {sortTh("s", t("Размер"), "text-right")}
                    <Th>{t("Доля")}</Th>
                    <Th />
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row, idx) => {
                    const pct = scan.totalBytes > 0 ? Math.min(100, (row.s / scan.totalBytes) * 100) : 0;
                    const expandedNow = row.isDir && expanded.has(row.path);
                    const junk = row.isDir && !row.more ? junkKind(row.path) : null;
                    return (
                      <tr
                        key={row.path}
                        data-testid="space-row"
                        data-selected={sel.has(row.path) || undefined}
                        onClick={(e) => clickRow(row, idx, e)}
                        onMouseEnter={() => {
                          // задержка не даёт дереву «распушаться», когда курсор просто проезжает мимо
                          if (!row.isDir || row.more || filter.trim() || expanded.has(row.path)) return;
                          if (hoverTimer.current) clearTimeout(hoverTimer.current);
                          hoverTimer.current = setTimeout(() => {
                            hoverTimer.current = null;
                            toggleExpand(row);
                          }, 400);
                        }}
                        onMouseLeave={() => {
                          if (hoverTimer.current) {
                            clearTimeout(hoverTimer.current);
                            hoverTimer.current = null;
                          }
                        }}
                        className={cn(
                          "border-b border-border transition-colors",
                          !row.more && "cursor-pointer hover:bg-accent/40",
                          sel.has(row.path) && "bg-success/10",
                        )}
                      >
                        <td className="px-3 py-1.5 text-xs">
                          <div className="flex min-w-0 items-center gap-1.5" style={{ paddingLeft: Math.min(row.depth, 10) * 14 }}>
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
                            {row.more ? (
                              <>
                                <span className="w-[1.375rem] shrink-0" />
                                <span className="text-muted-foreground">{row.name}</span>
                              </>
                            ) : (
                              <>
                                {row.isDir ? (
                                  expandedNow ? (
                                    <FolderOpen className="h-3.5 w-3.5 shrink-0 text-info" />
                                  ) : (
                                    <Folder className="h-3.5 w-3.5 shrink-0 text-info/80" />
                                  )
                                ) : (
                                  <FileText className="h-3.5 w-3.5 shrink-0 text-muted-foreground/70" />
                                )}
                                <span className={cn("min-w-0 flex-1 truncate", row.isDir && "font-medium")} title={row.path}>
                                  {row.name}
                                </span>
                                {junk && (
                                  <CustomTooltip
                                    id={junkId(row.path)}
                                    content={
                                      <span className="block max-w-xs">
                                        <b>{t(junk)}</b>
                                        <span className="block">{t("Системный мусор — можно удалить во вкладке «Очистка» или прямо здесь.")}</span>
                                      </span>
                                    }
                                  >
                                    <span
                                      data-testid="space-junk"
                                      className="flex shrink-0 items-center gap-1 text-warning"
                                      onClick={(e) => e.stopPropagation()}
                                    >
                                      <Trash2 className="h-3.5 w-3.5" />
                                      <span className="text-[10px] font-semibold uppercase tracking-wide">{t("мусор")}</span>
                                    </span>
                                  </CustomTooltip>
                                )}
                              </>
                            )}
                            {loadingFiles.has(row.path) && <Spinner className="h-3 w-3 shrink-0 text-muted-foreground" />}
                          </div>
                        </td>
                        <td className="px-2 py-1.5 text-right font-mono text-[11px] text-muted-foreground tabular-nums">{row.more ? "" : row.f.toLocaleString(numberLocale)}</td>
                        <td className="px-2 py-1.5 text-right font-mono text-[11px] font-medium tabular-nums">{row.more ? "" : fmtBytes(row.s, 1)}</td>
                        <td className="px-3 py-1.5">
                          {/* сначала процент, справа от него — цветной бар заполнения */}
                          {row.more ? null : (
                          <div className="flex items-center justify-end gap-2">
                            <span className={cn("w-12 shrink-0 text-right text-[11px] font-semibold tabular-nums", toneText[usageLevel(pct)])}>
                              {pct > 0 && pct < 0.1 ? "<0,1 %" : `${pct.toLocaleString(numberLocale, { maximumFractionDigits: 1 })} %`}
                            </span>
                            <div className="flex w-24 shrink-0 items-center" data-testid="space-row-bar">
                              <ProgressBar className="w-full" value={pct} fillClassName={toneFill[usageLevel(pct)]} ariaLabel={`${row.name}: ${pct.toFixed(1)}%`} />
                            </div>
                          </div>
                          )}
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
