"use client";

import { t, numberLocale, plural } from "@/lib/i18n";

import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { ChevronDown, ChevronRight, Database, FileText, Folder, FolderOpen, HardDrive, Info, PieChart, RefreshCw, Square, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { fetchJson } from "@/lib/client-api";
import { ConfirmOverlay, Dialog, ProgressBar, Spinner, Th, toneFill, toneText, usageLevel } from "../ui-kit";
import { CustomTooltip } from "../custom-tooltip";
import { TreeMenu, type TreeMenuState } from "./tree-menu";
import { STICKY_HEAD_CLASS } from "../ui/data-table";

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
  /** размеры по типам файлов (расширениям), крупные сверху */
  extStats?: SpaceExtStat[];
}

/** Размер и число файлов одного расширения (без точки). */
interface SpaceExtStat {
  ext: string;
  bytes: number;
  files: number;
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

/** Ребёнок из /api/space/browse: только папки; размер есть, пока идёт/готов анализ. */
interface BrowseEntry {
  n: string;
  p: string;
  s?: number | null;
}

type SortKey = "n" | "s" | "f";

interface Row {
  path: string;
  name: string;
  isDir: boolean;
  /** null — размер ещё считается (живое дерево во время анализа) */
  s: number | null;
  f: number;
  depth: number;
  /** служебная строка «…и ещё N»: не выделяется и не раскрывается */
  more?: number;
}

/** Сколько дочерних строк показываем у одного узла: больше — строка «…и ещё N». */
const MAX_ROWS = 300;

/** Пауза между опросами прогресса (запросы строго последовательные) и предел ожидания ответа. */
const PROGRESS_POLL_MS = 400;
const PROGRESS_TIMEOUT_MS = 8000;

/** Пункт сводки в одну строку: иконка, название и значение на одной базовой линии. */
function SummaryItem({ label, value, icon }: { label: string; value: string; icon: ReactNode }) {
  return (
    <div className="flex items-center gap-2 px-3.5 sm:first:border-l-0 sm:first:pl-0.5 sm:border-l sm:border-border">
      <span className="shrink-0 text-muted-foreground">{icon}</span>
      <span className="text-[11px] uppercase tracking-wide text-muted-foreground">{label}</span>
      <span className="text-sm font-semibold tabular-nums text-foreground">{value}</span>
    </div>
  );
}

/** Системные папки можно показывать, но удалять из них — нельзя никогда (общий список в @/lib/protected). */
import { isProtectedPath } from "@/lib/protected";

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
export function SpaceAnalyzerDialog({
  disk,
  open,
  onOpenChange,
  onChanged,
  embedded = false,
  onWindowAction,
}: {
  disk: DiskDTO;
  open: boolean;
  onOpenChange: (o: boolean) => void;
  onChanged?: () => void;
  /** отдельное окно Windows: без оверлея/модальности, занимает всё окно */
  embedded?: boolean;
  /** кнопки окна без рамки (свернуть/развернуть/закрыть, перетаскивание за шапку) — только в Tauri-окне */
  onWindowAction?: (action: "minimize" | "maximize" | "close" | "drag") => void;
}) {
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
  // ПКМ по строке — контекстное меню: выделить/снять, удалить в корзину/навсегда
  const [ctx, setCtx] = useState<TreeMenuState | null>(null);
  /** фильтр по имени (показывает плоский список совпадений) */
  const [filter, setFilter] = useState("");
  /** живой прогресс скана (проценты по байтам относительно занятого объёма) */
  const [prog, setProg] = useState<SpaceProgressDTO | null>(null);
  /** живое дерево до готовности полного анализа: /browse отдаёт структуру сразу */
  const [browseKids, setBrowseKids] = useState<Map<string, BrowseEntry[]>>(new Map());
  const [browseLoading, setBrowseLoading] = useState<Set<string>>(new Set());

  const applyScan = useCallback(
    (data: SpaceScanDTO | null) => {
      if (data?.dirs) {
        setScan(data);
        // раскрытия пользователя сохраняем: после скана дерево остаётся как он его листал
        setExpanded((prev) => (prev.size ? prev : new Set([norm(disk.target)])));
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
      setScanning(false);
    },
    [disk.target],
  );

  /**
   * Скан запускается «fire-and-forget»: POST висит до конца обхода тома, но мы НЕ ждём его,
   * иначе окно перестаёт отвечать на кнопку «Отменить». Прогресс идёт отдельным опросом,
   * а результат придёт в .then — интерфейс всё это время остаётся живым.
   */
  const runScan = useCallback(
    (refresh: boolean) => {
      setScanning(true);
      setErr(null);
      void fetchJson<SpaceScanDTO>("/api/space/scan", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ diskId: disk.id, refresh }),
      })
        .then(applyScan)
        .catch(() => {
          setErr(t("Не удалось проанализировать диск"));
          setScanning(false);
        });
    },
    [disk.id, applyScan],
  );

  // опрос прогресса, пока идёт скан. Строго ПОСЛЕДОВАТЕЛЬНО: следующий запрос уходит
  // только после ответа предыдущего. Раньше был setInterval, который копил запросы,
  // когда ядро отвечало медленно, — они забивали соединения, и окно «замерзало» с 0 %.
  useEffect(() => {
    if (!scanning) {
      setProg(null);
      return;
    }
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let ctrl: AbortController | undefined;
    const tick = async () => {
      ctrl = new AbortController();
      const kill = setTimeout(() => ctrl?.abort(), PROGRESS_TIMEOUT_MS);
      try {
        const d = await fetchJson<SpaceProgressDTO>(`/api/space/progress?diskId=${encodeURIComponent(disk.id)}`, {
          signal: ctrl.signal,
          cache: "no-store",
        });
        if (alive && d && !("done" in d && d.done)) setProg(d);
      } finally {
        clearTimeout(kill);
      }
      if (alive) timer = setTimeout(() => void tick(), PROGRESS_POLL_MS);
    };
    void tick();
    return () => {
      alive = false;
      if (timer) clearTimeout(timer);
      ctrl?.abort();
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

  /** «Отменить» в шапке: только останавливаем обход, окно остаётся открытым
      и показывает частичный результат (результат придёт в .then скана). */
  const cancelOnly = useCallback(() => {
    void cancelScan().catch(() => toast({ title: t("Не удалось отменить анализ"), variant: "destructive" }));
  }, [cancelScan]);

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
  // живое дерево: актуальные карты через реф, чтобы колбэки не пересоздавались
  const browseRef = useRef(browseKids);
  const browseLoadRef = useRef(browseLoading);
  const expandedRef = useRef(expanded);
  const scanRef = useRef(scan);
  browseRef.current = browseKids;
  browseLoadRef.current = browseLoading;
  expandedRef.current = expanded;
  scanRef.current = scan;

  /** Дети папки из /api/space/browse (один read_dir, без обхода тома).
      Повторный вызов во время анализа обновляет размеры — они «появляются» вживую. */
  const loadBrowse = useCallback(async (dirPath: string) => {
    if (browseLoadRef.current.has(dirPath)) return;
    browseLoadRef.current = new Set(browseLoadRef.current).add(dirPath);
    setBrowseLoading(browseLoadRef.current);
    try {
      const data = await fetchJson<{ entries: BrowseEntry[] }>("/api/space/browse", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ diskId: diskIdRef.current, path: dirPath }),
      });
      if (data?.entries) {
        const next = new Map(browseRef.current);
        next.set(dirPath, data.entries);
        browseRef.current = next;
        setBrowseKids(next);
      }
    } catch {
      /* папка могла исчезнуть между сканами — просто оставляем как было */
    } finally {
      const rest = new Set(browseLoadRef.current);
      rest.delete(dirPath);
      browseLoadRef.current = rest;
      setBrowseLoading(rest);
    }
  }, []);

  // окно открывается мгновенно: сразу структура корня, размеры догружаются живьём
  useEffect(() => {
    if (open) {
      void runScan(false);
      setExpanded((prev) => (prev.size ? prev : new Set([disk.target])));
      void loadBrowse(disk.target);
    }
  }, [open, runScan, loadBrowse, disk.target]);

  // пока полный анализ идёт, раз в 1.5 с обновляем видимые папки: размеры растут на глазах
  useEffect(() => {
    if (!scanning || scan) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const tick = async () => {
      const dirs = [disk.target, ...[...expandedRef.current]];
      for (const d of dirs) {
        if (!alive) return;
        await loadBrowse(d);
      }
      if (alive) timer = setTimeout(() => void tick(), 1500);
    };
    void tick();
    return () => {
      alive = false;
      if (timer) clearTimeout(timer);
    };
  }, [scanning, scan, disk.target, loadBrowse]);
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
    <T extends { name: string; s: number | null; f: number }>(list: T[]): T[] => {
      const dir = sort.dir === "asc" ? 1 : -1;
      return [...list].sort((a, b) => {
        if (sort.key === "n") return a.name.localeCompare(b.name) * dir;
        return (((a[sort.key] as number | null) ?? -1) - ((b[sort.key] as number | null) ?? -1)) * dir;
      });
    },
    [sort],
  );

  const rootPath = norm(disk.target);

  /** Плоский список видимых строк (в порядке рендера) — для shift-выделения. */
  const rows = useMemo<Row[]>(() => {
    // живое дерево: полного анализа ещё нет — строим из /browse, размеры догружаются
    if (!scan) {
      const out: Row[] = [];
      const root = disk.target;
      out.push({ path: root, name: root, isDir: true, s: null, f: 0, depth: 0 });
      const walk = (dirPath: string, depth: number) => {
        const kids = (browseKids.get(dirPath) ?? []).map((e) => ({ path: e.p, name: e.n, s: e.s ?? -1, f: 0 }));
        for (const k of sortEntries(kids)) {
          out.push({ path: k.path, name: k.name, isDir: true, s: k.s < 0 ? null : k.s, f: 0, depth });
          if (expanded.has(k.path)) walk(k.path, depth + 1);
        }
      };
      if (expanded.has(root)) walk(root, 1);
      return out.slice(0, MAX_ROWS);
    }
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
  }, [scan, disk.target, rootPath, byParent, expanded, filesByDir, sort, sortEntries, filter, browseKids]);

  const toggleExpand = useCallback(
    (row: Row) => {
      if (!row.isDir || row.more) return;
      // побочный эффект (догрузка файлов) — вне апдейтера состояния: в StrictMode
      // апдейтер вызывается дважды, из-за чего узел «залипал» развёрнутым
      const willExpand = !expanded.has(row.path);
      setExpanded((prev) => {
        const next = new Set(prev);
        const key = norm(row.path);
        if (next.has(key)) {
          // сворачивание закрывает и вложенные: открытые подпапки не «запоминаются» (как в окне очистки)
          for (const x of [...next]) if (x === key || x.startsWith(key + "\\")) next.delete(x);
        } else {
          next.add(key);
        }
        return next;
      });
      if (willExpand) {
        void ensureFiles(row.path);
        // живое дерево: у только что раскрытой папки ещё нет детей — догружаем их из browse
        if (!scanRef.current && !browseRef.current.has(row.path)) void loadBrowse(row.path);
      }
    },
    [expanded, ensureFiles, loadBrowse],
  );

  /** Папка + всё её известное содержимое (подпапки из дерева, файлы раскрытых папок):
      Ctrl/Shift выделяют ветку целиком, без раскрытия узлов. */
  const subtreePaths = useCallback((rowPath: string, isDir: boolean): string[] => {
    const out: string[] = [rowPath];
    if (!isDir) return out;
    const walk = (dir: string) => {
      for (const d of byParent.get(dir) ?? []) { out.push(d.p); walk(d.p); }
      for (const e of filesByDir.get(dir) ?? []) out.push(joinPath(dir, e.n));
    };
    walk(norm(rowPath));
    return out;
  }, [byParent, filesByDir]);

  const clickRow = (row: Row, idx: number, e: React.MouseEvent) => {
    if (row.more) return;
    // одиночный клик — раскрыть/свернуть папку; выделение — только Ctrl/Shift+клик
    if (!e.shiftKey && !e.ctrlKey && !e.metaKey) {
      if (row.isDir && !filter.trim()) toggleExpand(row);
      return;
    }
    // Ctrl/Shift не должны порождать нативное выделение текста по странице
    e.preventDefault();
    const shiftRange = e.shiftKey && lastIdx !== null;
    setSel((prev) => {
      if (shiftRange) {
        const [a, b] = [Math.min(lastIdx!, idx), Math.max(lastIdx!, idx)];
        // диапазон с ветками: у папок берём и всё вложенное (файлы + подпапки);
        // системные папки не выделяются вообще
        const range = rows.slice(a, b + 1).filter((r) => !r.more).flatMap((r) => subtreePaths(r.path, r.isDir)).filter((p) => !isProtectedPath(p));
        const allOn = range.every((p) => prev.has(p));
        // shift+клик и ставит, и снимает выделение диапазона
        const next = new Set(prev);
        for (const p of range) { if (allOn) next.delete(p); else next.add(p); }
        return next;
      }
      // ctrl-клик — переключить папку вместе со всем её содержимым (без раскрытия);
      // системные папки не выделяются
      const targets = subtreePaths(row.path, row.isDir).filter((p) => !isProtectedPath(p));
      const allOn = targets.every((p) => prev.has(p));
      const next = new Set(prev);
      for (const p of targets) { if (allOn) next.delete(p); else next.add(p); }
      return next;
    });
    // запоминание якоря диапазона — вне апдейтера: setState внутри setState
    // React считает побочным эффектом рендера и падает
    if (!shiftRange) setLastIdx(idx);
  };

  /** Стабильная карта размеров: папки из полного списка скана + загруженные файлы.
      Не зависит от видимых строк — сворачивание веток не «минусует» сумму. */
  const sizeMap = useMemo(() => {
    const m = new Map<string, number>();
    if (scan) for (const d of scan.dirs) m.set(norm(d.p), d.s);
    for (const [dir, files] of filesByDir) for (const e of files) m.set(norm(joinPath(dir, e.n)), e.s);
    return m;
  }, [scan, filesByDir]);
  const selBytes = useMemo(() => {
    if (sel.size === 0) return 0;
    const keys = new Set<string>();
    for (const p of sel) keys.add(norm(p));
    let sum = 0;
    for (const k of keys) {
      // без двойного учёта: вложенное внутрь выделенной папки не прибавляем —
      // размер папки уже включает всё её содержимое. Поиск предка — подъёмом
      // по пути с lookup в Set, а не startsWith по каждому ключу:
      // квадратичный перебор на сотнях тысяч выделенных путей вешал окно.
      let q = k;
      let nested = false;
      for (;;) {
        const i = q.lastIndexOf("\\");
        if (i <= 2) break;
        q = q.slice(0, i);
        if (keys.has(q)) { nested = true; break; }
      }
      if (!nested) sum += sizeMap.get(k) ?? 0;
    }
    return sum;
  }, [sel, sizeMap]);
  const protectedCount = useMemo(() => [...sel].filter(isProtectedPath).length, [sel]);

  /** Выделена ли строка: сама или любой её предок — файлы и подпапки внутри
      выделенной папки подсвечиваются вместе с ней (подъём по пути, O(глубина)). */
  const rowSelected = useCallback((raw: string): boolean => {
    let q = norm(raw);
    for (;;) {
      if (sel.has(q)) return true;
      const i = q.lastIndexOf("\\");
      if (i <= 2) return false;
      q = q.slice(0, i);
    }
  }, [sel]);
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

  // из контекстного меню: переключить выделение (у папки — вместе со всем содержимым);
  // системные папки не выделяются вообще
  const ctxToggle = (path: string, isDir: boolean) => {
    if (isProtectedPath(path)) return;
    setSel((prev) => {
      const targets = subtreePaths(path, isDir).filter((p) => !isProtectedPath(p));
      const allOn = targets.every((p) => prev.has(p));
      const next = new Set(prev);
      for (const p of targets) { if (allOn) next.delete(p); else next.add(p); }
      return next;
    });
  };
  // удалить по ПКМ: выделяем строку и открываем штатное подтверждение удаления
  const ctxDelete = (path: string, mode: "recycle" | "permanent") => {
    setSel(new Set([path]));
    setConfirm(mode);
  };

  return (
    <>
      <TreeMenu menu={ctx} onClose={() => setCtx(null)} onToggle={ctxToggle} onDelete={ctxDelete} />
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
        expandable={!embedded}
        embedded={embedded}
        onWindowAction={onWindowAction}
        // в отдельном окне без рамки шапку закрывает своя кнопка, крестик модалки не нужен
        hideClose={embedded && !onWindowAction}
        className={embedded ? undefined : "bg-card/95"}
        // в отдельном окне тело — flex-колонка: дерево занимает всю оставшуюся высоту
        bodyClassName={embedded ? "flex flex-col" : undefined}
        icon={
          <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-info/10">
            <PieChart className="h-4 w-4 text-info" />
          </span>
        }
        title={t("Анализ места — {v1}", { v1: disk.name })}
        description={t("Структура папок и размеры — {v1}", { v1: disk.target })}
        // в отдельном окне показываем кнопки свернуть/развернуть/закрыть (их даёт onWindowAction);
        // в модалке главного окна их нет — закрывают «Готово» или Esc
        captionButtons={!onWindowAction}
        // во время скана действия с выделением не нужны: футер приходит вместе с деревом
        footer={
          scanning ? undefined : (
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
              {/* подсказка видна и на неактивной кнопке: CSS-hover срабатывает на обёртке,
                  даже когда сам Button disabled (нативных title нет — только кастомные) */}
              <span className="group/tip relative inline-flex">
                <Button
                  id="btn-space-recycle"
                  variant="outline"
                  size="sm"
                  className="border-warning/40 text-warning hover:bg-warning/10"
                  disabled={deleteBlocked || sel.size === 0}
                  aria-label={t("Удалить выделенное в корзину")}
                  onClick={() => setConfirm("recycle")}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  {t("В корзину")}
                </Button>
                <span role="tooltip" className="pointer-events-none absolute -top-1 left-1/2 z-30 -translate-x-1/2 -translate-y-full whitespace-nowrap rounded-md border border-border bg-popover px-2 py-1 text-[11px] text-popover-foreground opacity-0 shadow-md transition-opacity duration-150 group-hover/tip:opacity-100">
                  {deleteBlocked || sel.size === 0 ? t("Выделите папки в дереве") : t("Удалить выделенное в корзину")}
                </span>
              </span>
              <span className="group/tip relative inline-flex">
                <Button id="btn-space-permanent" variant="outline" size="sm" className="border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive" disabled={deleteBlocked || sel.size === 0} aria-label={t("Удалить выделенное навсегда")} onClick={() => setConfirm("permanent")}>
                  <Trash2 className="h-3.5 w-3.5" />
                  {t("Удалить навсегда")}
                </Button>
                <span role="tooltip" className="pointer-events-none absolute -top-1 left-1/2 z-30 -translate-x-1/2 -translate-y-full whitespace-nowrap rounded-md border border-border bg-popover px-2 py-1 text-[11px] text-popover-foreground opacity-0 shadow-md transition-opacity duration-150 group-hover/tip:opacity-100">
                  {deleteBlocked || sel.size === 0 ? t("Выделите папки в дереве") : t("Удалить выделенное навсегда")}
                </span>
              </span>
              <Button id="btn-space-done" variant="default" size="sm" onClick={requestClose} disabled={deleting} className="ml-1">
                {t("Готово")}
              </Button>
            </div>
          </div>
          )
        }
      >
        {/* строка инструментов: подсказка, поиск по дереву и пересканирование.
            Во время скана здесь пусто — отмена сидит в карточке прогресса */}
        {!scanning && (
          <div className={cn("flex shrink-0 flex-wrap items-center gap-x-2 gap-y-2", embedded ? "pb-3" : "pb-1")} id="space-hint">
            {scan && (
              <>
                <Info className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                <span className="text-[11px] text-muted-foreground">{t("Клик или наведение — раскрыть папку, Ctrl — добавить, Shift — диапазон.")}</span>
                {scan.cancelled && <span className="text-[11px] font-medium text-warning">{t("Частично")}</span>}
                <input
                  type="search"
                  id="space-filter"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                  placeholder={t("Найти по имени")}
                  aria-label={t("Найти по имени")}
                  className="ml-auto h-8 w-56 rounded-md border border-input bg-background px-2.5 text-xs text-foreground outline-none placeholder:text-muted-foreground focus:border-ring"
                />
              </>
            )}
            <Button id="btn-space-rescan" variant="outline" size="sm" onClick={() => void runScan(true)} disabled={deleting} className={cn("gap-1.5", !scan && "ml-auto")}>
              <RefreshCw className="h-3.5 w-3.5" />
              {t("Пересканировать")}
            </Button>
          </div>
        )}
        {scanning && (
          // компактная полоса вместо большой карточки: дерево уже видно рядом,
          // и пользователь наблюдает, как размеры появляются вживую
          <div className="shrink-0 space-y-2 rounded-xl border border-border bg-muted/25 px-3.5 py-2" data-testid="space-scan-progress" id="space-scan-progressbar">
            <div className="flex items-center gap-3">
              <span className="shrink-0 text-sm font-semibold tabular-nums text-info" data-testid="space-scan-percent">
                {Math.round(prog?.percent ?? 0)}%
              </span>
              <span className="flex min-w-0 flex-1 items-center gap-1.5 font-mono text-[11px] text-muted-foreground">
                <Folder className="h-3 w-3 shrink-0" />
                <span className="truncate">{prog?.path || disk.target}</span>
              </span>
              <span className="shrink-0 text-[11px] tabular-nums text-muted-foreground">
                {(prog?.files ?? 0).toLocaleString(numberLocale)}{" "}{plural(prog?.files ?? 0, "файл", "файла", "файлов")}{" "}·{" "}{fmtBytes(prog?.bytes ?? 0)}
              </span>
              <Button id="btn-space-scan-cancel" variant="outline" size="sm" onClick={cancelOnly} className="shrink-0 gap-1.5">
                <Square className="h-3.5 w-3.5" />
                {t("Отменить")}
              </Button>
            </div>
            <ProgressBar value={prog?.percent ?? 0} tone="info" size="h-1" ariaLabel={t("Прогресс анализа")} testId="space-scan-bar" />
            <div className="text-[11px] text-muted-foreground">{t("Структура уже видна — размеры появляются по мере обхода.")}</div>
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
        {(scan || (scanning && browseKids.size > 0)) && (
          <div className={cn("gap-3", embedded ? "flex min-h-0 flex-1 flex-col" : "space-y-3")}>
            {/* сводка по диску — ОДНА строка: название и значение на одной базовой линии,
                тонкая полоса показывает, какая часть тома занята */}
            {scan && (
            <div className="flex shrink-0 flex-wrap items-center gap-y-1.5 rounded-xl border border-border bg-muted/25 px-3.5 py-2" id="space-summary" data-testid="space-summary">
              <SummaryItem label={t("Всего")} value={fmtBytes(scan.totalBytes, 1)} icon={<HardDrive className="h-3.5 w-3.5" />} />
              <SummaryItem label={t("Занято")} value={fmtBytes(scan.totalBytes - scan.freeBytes, 1)} icon={<Database className="h-3.5 w-3.5" />} />
              <SummaryItem label={t("Свободно")} value={fmtBytes(scan.freeBytes, 1)} icon={<HardDrive className="h-3.5 w-3.5" />} />
              <SummaryItem label={t("Файлов")} value={scan.files.toLocaleString(numberLocale)} icon={<FileText className="h-3.5 w-3.5" />} />
              <SummaryItem label={t("Освободится")} value={fmtBytes(selBytes, 1)} icon={<Trash2 className="h-3.5 w-3.5" />} />
              {/* статус-бар занятого места: крупный и жирный, как в окне правил;
                  штрих справа налево показывает, сколько уйдёт с выделенным */}
              {(() => {
                const used = scan.totalBytes - scan.freeBytes;
                const usagePct = scan.totalBytes > 0 ? (used / scan.totalBytes) * 100 : 0;
                const freedPct = Math.min(usagePct, scan.totalBytes > 0 ? (selBytes / scan.totalBytes) * 100 : 0);
                // сегменты по типам файлов: 5 крупнейших расширений + «Прочее»;
                // цвета — палитра графиков, каждый сегмент — своя кастомная подсказка
                const stats = scan.extStats ?? [];
                const top = stats.slice(0, 5);
                const rest = stats.slice(5);
                const restBytes = rest.reduce((s, e) => s + e.bytes, 0);
                const restFiles = rest.reduce((s, e) => s + e.files, 0);
                const SEG_COLORS = ["var(--chart-1)", "var(--chart-2)", "var(--chart-3)", "var(--chart-4)", "var(--chart-5)"];
                const segLabel = (ext: string) => (ext ? `.${ext}` : t("без расширения"));
                const segs = top.map((e, i) => ({ label: segLabel(e.ext), files: e.files, bytes: e.bytes, pct: scan.totalBytes > 0 ? (e.bytes / scan.totalBytes) * 100 : 0, color: SEG_COLORS[i % SEG_COLORS.length], muted: false }));
                if (restBytes > 0) segs.push({ label: t("Прочее"), files: restFiles, bytes: restBytes, pct: scan.totalBytes > 0 ? (restBytes / scan.totalBytes) * 100 : 0, color: "var(--muted-foreground)", muted: true });
                let offset = 0;
                return (
                  <div id="space-usage-bar" data-testid="space-usage-bar" className="relative h-4 w-full overflow-hidden rounded-md bg-muted">
                    {/* подложка занятого места: зелёная база под сегментами типов */}
                    <div className="absolute inset-y-0 left-0 bg-success" style={{ width: `${usagePct}%` }} />
                    {segs.map((s, i) => {
                      const left = offset;
                      offset += s.pct;
                      return (
                        <CustomTooltip
                          key={i}
                          style={{ position: "absolute", left: `${left}%`, width: `${s.pct}%`, top: 0, bottom: 0 }}
                          content={
                            <span className="block text-left">
                              <span className="font-semibold">{s.label}</span>
                              {" — "}{fmtBytes(s.bytes, 1)}{" ("}
                              {s.pct.toLocaleString(numberLocale, { maximumFractionDigits: 1 })}{" %)"}
                              <br />
                              {t("файлов")}: {s.files.toLocaleString(numberLocale)}
                            </span>
                          }
                        >
                          <span
                            data-testid="space-usage-seg"
                            className="absolute inset-0 block"
                            style={{ backgroundColor: s.color, opacity: s.muted ? 0.35 : 1 }}
                          />
                        </CustomTooltip>
                      );
                    })}
                    {freedPct > 0 && (
                      <div
                        id="space-usage-bar-freed"
                        className="absolute inset-y-0 opacity-80"
                        style={{ left: `${Math.max(0, usagePct - freedPct)}%`, width: `${freedPct}%`, backgroundImage: "repeating-linear-gradient(135deg, var(--background) 0 4px, transparent 4px 8px)" }}
                      />
                    )}
                  </div>
                );
              })()}
            </div>
            )}
            {/* дерево: строго одной ширины, без горизонтальной прокрутки — колонки сжимаются
                под модалку, длинные имена обрезаются; папка раскрывается при наведении */}
            {/* полоса прокрутки — тонкая и всегда одинаковой ширины (без «съезжающей» разметки
                при наведении); gutters нет, поэтому колонки не прыгают, когда появляется полоса */}
            <div
              className={cn(
                // скроллбар «накладной» по смыслу: полоса зарезервирована ВСЕГДА (overflow-y-scroll),
                // поэтому при появлении прокрутки ширина таблицы не меняется;
                // трек прозрачный — виден только бегунок
                "overflow-y-scroll overflow-x-hidden select-none rounded-xl border border-border [scrollbar-width:thin] [scrollbar-color:oklch(0.556_0_0_/_0.28)_transparent]",
                embedded ? "min-h-[18rem] flex-1" : "h-[26rem]",
              )}
              id="space-tree"
              data-testid="space-tree"
            >
              <table className={cn("w-full table-fixed border-collapse text-sm", STICKY_HEAD_CLASS)}>
                {/* ширины колонок заданы здесь и не зависят от содержимого: «Файлов», «Размер» и
                    «Доля» всегда на своих местах, под глубину вложенности отдаётся только имя */}
                <colgroup>
                  <col />
                  <col style={{ width: "5.5rem" }} />
                  <col style={{ width: "6.5rem" }} />
                  <col style={{ width: "11.5rem" }} />
                  <col style={{ width: "2rem" }} />
                </colgroup>
                <thead>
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
                    const pct = scan && scan.totalBytes > 0 && row.s != null ? Math.min(100, (row.s / scan.totalBytes) * 100) : 0;
                    const expandedNow = row.isDir && expanded.has(row.path);
                    const junk = row.isDir && !row.more ? junkKind(row.path) : null;
                    return (
                      <tr
                        key={row.path}
                        data-testid="space-row"
                        data-selected={!row.more && rowSelected(row.path) || undefined}
                        onClick={(e) => clickRow(row, idx, e)}
                        onContextMenu={(e) => { e.preventDefault(); setCtx({ x: e.clientX, y: e.clientY, path: row.path, name: row.name, isDir: row.isDir, selected: !row.more && rowSelected(row.path) }); }}
                        className={cn(
                          "border-b border-border transition-colors",
                          !row.more && "cursor-pointer hover:bg-accent/40",
                        )}
                      >
                        <td className="px-3 py-1.5 text-xs">
                          <div className="flex min-w-0 items-center gap-1.5" style={{ paddingLeft: Math.min(row.depth, 10) * 14 }}>
                            {row.isDir ? (
                              <button
                                type="button"
                                aria-label={expandedNow ? t("Свернуть") : t("Развернуть")}
                                className="shrink-0 rounded p-0.5 text-muted-foreground hover:text-foreground"
                                onContextMenu={(e) => { e.preventDefault(); }}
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
                                {/* подсветка выделения — только именем: открытое синим, выделенное зелёным */}
                                <span className={cn(
                                  "min-w-0 flex-1 truncate",
                                  row.isDir && "font-medium",
                                  row.isDir && expandedNow && "font-semibold text-info",
                                  // выделение видно только цветом имени: жёлтый = выделено
                                  // или открытая на нём панель ПКМ
                                  (rowSelected(row.path) || (ctx && norm(ctx.path) === norm(row.path))) && "font-semibold text-warning",
                                )}>
                                  {row.name}
                                </span>
                                {junk && (
                                  <span className="flex shrink-0 items-center gap-1 text-warning">
                                    <Trash2 className="h-3.5 w-3.5" />
                                    <span className="text-[10px] font-semibold uppercase tracking-wide">{t("мусор")}</span>
                                  </span>
                                )}
                              </>
                            )}
                            {loadingFiles.has(row.path) || browseLoading.has(row.path) ? <Spinner className="h-3 w-3 shrink-0 text-muted-foreground" /> : null}
                          </div>
                        </td>
                        <td className="px-2 py-1.5 text-right font-mono text-[11px] text-muted-foreground tabular-nums">{row.more ? "" : row.f.toLocaleString(numberLocale)}</td>
                        <td className="px-2 py-1.5 text-right font-mono text-[11px] font-medium tabular-nums">{row.more ? "" : row.s == null ? "…" : fmtBytes(row.s, 1)}</td>
                        <td className="px-3 py-1.5">
                          {/* цветной бар заполнения, справа от него — процент (у правого края колонки) */}
                          {row.more ? null : (
                          <div className="flex items-center justify-end gap-2">
                            <div className="flex w-24 shrink-0 items-center" data-testid="space-row-bar">
                              <ProgressBar className="w-full" value={pct} fillClassName={toneFill[usageLevel(pct)]} ariaLabel={`${row.name}: ${pct.toFixed(1)}%`} />
                            </div>
                            <span className={cn("w-12 shrink-0 text-right text-[11px] font-semibold tabular-nums", toneText[usageLevel(pct)])}>
                              {pct > 0 && pct < 0.1 ? "<0,1 %" : `${pct.toLocaleString(numberLocale, { maximumFractionDigits: 1 })} %`}
                            </span>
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
