"use client";

import { t, numberLocale, plural } from "@/lib/i18n";

import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { ChevronDown, ChevronRight, Database, FileText, Folder, FolderOpen, HardDrive, Info, PieChart, RefreshCw, ShieldAlert, Square, SquareDashed, Trash2, X } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { fmtBytes, fmtDateTime } from "@/lib/format";
import { fetchJson } from "@/lib/client-api";
import { ConfirmOverlay, Dialog, ProgressBar, Spinner, Th, toneFill, toneText, usageLevel } from "../ui-kit";
import { CustomTooltip, InfoHint } from "../custom-tooltip";
import { LoadingOverlay } from "../loading-overlay";
import { TreeMenu, type TreeMenuState } from "./tree-menu";
import { STICKY_HEAD_CLASS } from "../ui/data-table";

import type { DiskDTO } from "@/lib/types";

interface SpaceDirStat {
  p: string;
  s: number;
  f: number;
  /** время изменения папки, мс с эпохи */
  m?: number;
  /** категории типов файлов в поддереве (id из space-ext) */
  cats?: string[];
  /** ИИ-метка: system | junk | user */
  tag?: string;
  /** ИИ-подпись на языке интерфейса */
  tagCat?: string;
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

/** Состояние серверной очереди удаления (/api/space/delete-state). */
interface DelActive { jobId: number; diskId: string; mode: string; total: number; done: number; deleted: number; freedBytes: number; current?: string | null; failed: number; cancelled: boolean; }
interface DelPending { jobId: number; diskId: string; mode: string; count: number; bytes: number; }
interface DelLast { jobId: number; mode: string; deleted: number; freed: number; failed: number; cancelled: boolean; }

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
  f?: number | null;
  m?: number | null;
}

type SortKey = "n" | "s" | "f" | "m";

interface Row {
  path: string;
  name: string;
  isDir: boolean;
  /** null — размер ещё считается (живое дерево во время анализа) */
  s: number | null;
  f: number;
  /** время изменения, мс с эпохи */
  m?: number;
  depth: number;
  /** служебная строка «…и ещё N»: не выделяется и не раскрывается */
  more?: number;
  /** ИИ-метка папки (system|junk|user) и подпись */
  tag?: string;
  tagCat?: string;
}

/** Сколько дочерних строк показываем у одного узла: больше — строка «…и ещё N». */
const MAX_ROWS = 300;

/** Пауза между опросами прогресса (запросы строго последовательные) и предел ожидания ответа. */
const PROGRESS_POLL_MS = 400;
const PROGRESS_TIMEOUT_MS = 8000;

/** Пункт сводки в одну строку: иконка, название и значение на одной базовой линии. */
/** Элемент сводки: подпись + значение с иконкой. */
function SummaryItem({ label, value, icon, valueClass, hint }: { label: string; value: string; icon: ReactNode; valueClass?: string; hint?: ReactNode }) {
  return (
    <div className="flex items-center gap-2 px-3.5 sm:first:border-l-0 sm:first:pl-0.5 sm:border-l sm:border-border">
      <span className="shrink-0 text-muted-foreground">{icon}</span>
      <span className="flex items-center gap-1 text-[11px] uppercase tracking-wide text-muted-foreground">{label}{hint && <InfoHint content={hint} />}</span>
      <span className={cn("text-sm font-semibold tabular-nums", valueClass ?? "text-foreground")}>{value}</span>
    </div>
  );
}

/** Системные папки можно показывать, но удалять из них — нельзя никогда (общий список в @/lib/protected). */
import { isProtectedPath } from "@/lib/protected";
import { categorize, CAT_DEFS, extCategory } from "@/lib/space-ext";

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
  [/\\windows\\prefetch$/, "Prefetch Windows"],
  [/\\windows\\crashdumps$/, "Дампы памяти и отчёты"],
  [/\\windows\.old$/, "Windows.old"],
  [/\\windows\\appdata$/, "Временные файлы Windows"],
  [/\\dxcache$|\\nvidia\\dxcache$|\\glcache$|\\shadercache$/, "Кэш GPU и драйверов"],
  [/\\thumbcache|\\iconcache/, "Кэш эскизов проводника"],
  [/\\npm-cache$|\\pip\\cache$|\\.gradle\\caches$|\\.cargo\\registry\\cache$|\\.m2\\repository$/, "Кэш пакетных менеджеров"],
  [/\\(discord|slack|telegram desktop|teams)\\(cache|code cache|gpucache|service worker\\cachestorage)$/, "Кэш мессенджеров"],
  [/\\office\\filecache$|\\office\\16\\.\\filecache$/, "Кэш Office"],
  [/\\\$patchcache$/, "Кэш установщика Windows"],
  [/\\inetcache$|\\microsoft\\windows\\inetcache$/, "Кэш Internet"],
  [/\\deliveryoptimization$/, "Кэш доставки обновлений"],
];

// тон чипа для каждой категории мусора: корзина/временные — жёлтый, кэши — синий,
// дампы/отчёты — красный, служебные остатки Windows — бирюзовый
const JUNK_TONES: Record<string, string> = {};
for (const [label, tone] of [
  ["Корзина", "warning"], ["Временные файлы Windows", "warning"], ["Временные файлы пользователя", "warning"], ["Временные папки ресурса", "warning"],
  ["Кэш браузеров", "info"], ["Кэш эскизов проводника", "info"], ["Кэш Microsoft Store", "info"], ["Кэш GPU и драйверов", "info"], ["Кэш мессенджеров", "info"], ["Кэш Office", "info"], ["Кэш Internet", "info"], ["Кэш пакетных менеджеров", "info"], ["Кэш превью NAS", "info"],
  ["Дампы памяти и отчёты", "destructive"],
  ["Остатки обновлений Windows", "teal"], ["Prefetch Windows", "teal"], ["Windows.old", "teal"], ["Кэш установщика Windows", "teal"], ["Кэш доставки обновлений", "teal"],
] as const) {
  const cls = ({ warning: "text-warning", info: "text-info", destructive: "text-destructive", teal: "text-teal" } as const)[tone];
  if (cls) JUNK_TONES[label] = cls;
}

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
  /** живой прогресс скана (проценты по байтам относительно занятого объёма) */
  const [prog, setProg] = useState<SpaceProgressDTO | null>(null);
  /** зеркалим прогресс для колбэка завершения скана: runScan не должен зависеть от prog */
  const progRef = useRef<SpaceProgressDTO | null>(null);
  progRef.current = prog;
  /** фоновое уточнение анализа: кэш уже показан, свежий обход идёт на сервере */
  const [refreshing, setRefreshing] = useState(false);
  // подсветка типа из полосы занятости: клик по сегменту — цвет папок и файлов в дереве
  const [typeFilter, setTypeFilter] = useState<string | null>(null);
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
        setSel(new Set());
        setLastIdx(null);
        onChanged?.();
        if (data.cancelled) {
          toast({ title: t("Анализ остановлен"), description: t("Показаны папки, которые успели обработать") });
        }
      } else {
        setErr(data && "error" in data ? String((data as { error?: string }).error) : t("Не удалось проанализировать диск"));
      }
      setScanning(false);
    },
    [disk.target, onChanged],
  );

  /** Поллинг фонового уточнения: кэш показан сразу, свежий скан придёт с новым scannedAt. */
  const startRefreshPoll = useCallback(() => {
    const since = scanRef.current?.scannedAt ?? 0;
    setRefreshing(true);
    (async () => {
      for (;;) {
        await new Promise((r) => setTimeout(r, 2000));
        if (!diskIdRef.current) break;
        try {
          const d = await fetchJson<SpaceScanDTO>(`/api/space/result?diskId=${encodeURIComponent(diskIdRef.current)}`, { cache: "no-store" });
          if (!d || !("dirs" in d) || !d.dirs) break;
          if (scanRef.current && (d.scannedAt ?? 0) <= since) continue;
          applyScan(d);
          toast({ title: t("Данные уточнены"), description: t("Анализ пересчитан и сохранён") });
          break;
        } catch {
          break;
        }
      }
      setRefreshing(false);
    })();
  }, [applyScan]);

  /**
   * Скан запускается «fire-and-forget»: POST висит до конца обхода тома, но мы НЕ ждём его,
   * иначе окно перестаёт отвечать на кнопку «Отменить». Прогресс идёт отдельным опросом,
   * а результат придёт в .then — интерфейс всё это время остаётся живым.
   * Если у ядра есть сохранённый прошлый анализ — он возвращается мгновенно (fromCache),
   * а свежий обход идёт фоном: показываем кэш и уточняем его на лету.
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
        .then(async (d) => {
          const clientQueued = Boolean(d && "clientQueued" in d && (d as { clientQueued?: boolean }).clientQueued);
          const fromCache = Boolean(d && "fromCache" in d && (d as { fromCache?: boolean }).fromCache);
          const refreshing = Boolean(d && "refreshing" in d && (d as { refreshing?: boolean }).refreshing);
          const cancelled = Boolean(d && "cancelled" in d && (d as { cancelled?: boolean }).cancelled);
          if (clientQueued) {
            // сетевой том анализирует клиент — данные придут в кэш и подгрузятся сами
            setScanning(false);
            setRefreshing(true);
            toast({ title: t("Анализ выполняется на клиенте — данные появятся автоматически") });
            startRefreshPoll();
            return;
          }
          // на 100 % короткая задержка: полоса доходит до конца, затем результат
          if (!cancelled && !(fromCache && refreshing) && progRef.current) {
            setProg({ ...progRef.current, percent: 100 });
            await new Promise((r) => setTimeout(r, 500));
          }
          if (fromCache) {
            applyScan(d);
            if (refreshing) startRefreshPoll();
          } else {
            applyScan(d);
          }
        })
        .catch(() => {
          setErr(t("Не удалось проанализировать диск"));
          setScanning(false);
        });
    },
    [disk.id, applyScan, startRefreshPoll],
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
   * остановить обход, затем закрываем окно. Удаление в очередь продолжает работу
   * на сервере — окно можно спокойно закрыть.
   */
  const requestClose = useCallback(() => {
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
      void ensureFiles(disk.target);
      // если на этом диске уже идёт удаление из очереди (модалку закрывали) — прицепляемся к прогрессу
      void (async () => {
        try {
          const st = await fetchJson<{ active?: { jobId: number; diskId: string } | null; pending?: Array<{ jobId: number; diskId: string }> }>("/api/space/delete-state", { cache: "no-store" });
          const mine = st?.active ?? st?.pending?.[0];
          if (mine && mine.diskId === disk.id) startDeletePoll(mine.jobId);
        } catch { /* нет связи — не критично */ }
      })();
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
      arr.push({ p, s: d.s, f: d.f, m: d.m, cats: d.cats, tag: d.tag, tagCat: d.tagCat });
      m.set(par, arr);
    }
    return m;
  }, [scan]);

  const sortEntries = useCallback(
    <T extends { name: string; s: number | null; f: number; m?: number | null }>(list: T[]): T[] => {
      const dir = sort.dir === "asc" ? 1 : -1;
      return [...list].sort((a, b) => {
        if (sort.key === "n") return a.name.localeCompare(b.name) * dir;
        return (((a[sort.key] as number | null | undefined) ?? -1) - ((b[sort.key] as number | null | undefined) ?? -1)) * dir;
      });
    },
    [sort],
  );

  const rootPath = norm(disk.target);
  // папки, в поддереве которых есть файлы выбранной категории (из данных скана)
  const markedDirs = useMemo(() => {
    if (!scan || !typeFilter) return null;
    const set = new Set<string>();
    for (const d of scan.dirs) if (d.cats?.includes(typeFilter)) set.add(norm(d.p));
    return set;
  }, [scan, typeFilter]);
  const activeCat = typeFilter ? CAT_DEFS.find((c) => c.id === typeFilter) ?? null : null;
  const toggleType = useCallback((id: string) => setTypeFilter((prev) => (prev === id ? null : id)), []);

  /** Плоский список видимых строк (в порядке рендера) — для shift-выделения. */
  const rows = useMemo<Row[]>(() => {
    // живое дерево: полного анализа ещё нет — строим из /browse, размеры догружаются
    if (!scan) {
      const out: Row[] = [];
      const root = disk.target;
      const walk = (dirPath: string, depth: number) => {
        const kids = (browseKids.get(dirPath) ?? []).map((e) => ({ path: e.p, name: e.n, s: e.s ?? -1, f: e.f ?? 0, m: e.m ?? undefined }));
        for (const k of sortEntries(kids)) {
          out.push({ path: k.path, name: k.name, isDir: true, s: k.s < 0 ? null : k.s, f: k.f, m: k.m, depth });
          if (expanded.has(k.path)) walk(k.path, depth + 1);
        }
      };
      // корень диска не показываем: дерево сразу начинается с его содержимого
      walk(root, 0);
      return out.slice(0, MAX_ROWS);
    }
    const out: Row[] = [];
    const walk = (dirPath: string, depth: number) => {
      type Child = { path: string; name: string; isDir: boolean; s: number; f: number; m?: number; tag?: string; tagCat?: string };
      const dirChildren: Child[] = (byParent.get(dirPath) ?? []).map((d) => ({
        path: d.p,
        name: baseName(d.p),
        isDir: true,
        s: d.s,
        f: d.f,
        m: d.m,
        tag: d.tag,
        tagCat: d.tagCat,
      }));
      const files = expanded.has(dirPath) ? (filesByDir.get(dirPath) ?? []) : [];
      const fileChildren: Child[] = files.map((e) => ({
        path: joinPath(dirPath, e.n),
        name: e.n,
        isDir: false,
        s: e.s,
        f: 1,
        m: e.m,
      }));
      // папки — первыми, внутри групп своя сортировка
      const merged = [...sortEntries(dirChildren), ...sortEntries(fileChildren)];
      const shown = merged.slice(0, MAX_ROWS);
      for (const item of shown) {
        out.push({ path: item.path, name: item.name, isDir: item.isDir, s: item.s, f: item.f, m: item.m, depth, tag: item.tag, tagCat: item.tagCat });
        if (item.isDir && expanded.has(item.path)) walk(item.path, depth + 1);
      }
      if (merged.length > MAX_ROWS) out.push({ path: `${dirPath}\\…`, name: t("…и ещё {n}", { n: merged.length - MAX_ROWS }), isDir: false, s: 0, f: 0, depth, more: merged.length - MAX_ROWS });
    };
    const rootNode = scan.dirs.find((d) => norm(d.p) === rootPath);
    // корень диска не показываем: дерево сразу начинается с его содержимого
    void rootNode;
    walk(rootPath, 0);
    return out;
  }, [scan, disk.target, rootPath, byParent, expanded, filesByDir, sort, sortEntries, browseKids]);

  const toggleExpand = useCallback(
    (row: Row) => {
      if (!row.isDir || row.more) return;
      // корень диска не сворачивается: дерево всегда начинается раскрытым
      if (norm(row.path) === rootPath) return;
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

  const clickRow = (row: Row) => {
    if (row.more) return;
    // клик по самой строке (вне названия) только раскрывает/сворачивает папку;
    // выделение — строго кликом по названию (clickName)
    if (row.isDir) {
      toggleExpand(row);
      // файлы папки подгружаем сразу (в т.ч. для корня диска — там toggleExpand не срабатывает)
      void ensureFiles(row.path);
    }
  };

  /** Клик по названию работает как Ctrl+клик: выделяет строго этот файл/папку
      (без раскрытия и без поддерева), повторное нажатие снимает выделение;
      можно набрать сколько угодно папок и файлов. Shift — диапазон по видимым строкам. */
  const clickName = (row: Row, idx: number, e: React.MouseEvent) => {
    if (row.more) return;
    e.preventDefault();
    e.stopPropagation();
    if (isProtectedPath(row.path)) return;
    if (e.shiftKey && lastIdx !== null) {
      const [a, b] = [Math.min(lastIdx, idx), Math.max(lastIdx, idx)];
      const range = rows.slice(a, b + 1).filter((r) => !r.more && !isProtectedPath(r.path)).map((r) => r.path);
      setSel((prev) => {
        const allOn = range.every((p) => prev.has(p));
        const next = new Set(prev);
        for (const p of range) { if (allOn) next.delete(p); else next.add(p); }
        return next;
      });
      return;
    }
    setSel((prev) => {
      const next = new Set(prev);
      if (next.has(row.path)) next.delete(row.path); else next.add(row.path);
      return next;
    });
    setLastIdx(idx);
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

  /** Прицепиться к идущему заданию очереди (повторное открытие модалки) и ждать его конца. */
  const startDeletePoll = useCallback((_jobId: number) => {
    setDeleting(true);
    setDelProg({ done: 0, total: 0, freed: 0 });
    void (async () => {
      for (;;) {
        await new Promise((r) => setTimeout(r, 700));
        try {
          const st = await fetchJson<{ active?: DelActive | null; pending?: DelPending[]; last?: DelLast | null }>("/api/space/delete-state", { cache: "no-store" });
          const act = st?.active ?? null;
          if (act) setDelProg({ done: act.done, total: act.total, freed: act.freedBytes, current: act.current ?? undefined });
          if (!act && !(st?.pending?.length)) {
            const last = st?.last ?? null;
            if (last?.cancelled) toast({ title: t("Удаление отменено") });
            else if (last?.failed) toast({ title: t("Часть не удалена"), variant: "destructive" });
            // точный минус по дереву не знаем — просто обновляем данные вкладки диска
            onChanged?.();
            break;
          }
        } catch {
          break;
        }
      }
      setDeleting(false);
      setDelProg(null);
      setSel(new Set());
    })();
  }, [onChanged]);

  const doDelete = async () => {
    if (!confirm || protectedCount > 0) return;
    const mode = confirm;
    // снимок выделения: размеры и тип берём из текущих строк, пока дерево не изменилось
    const rowOf = new Map(rows.map((r) => [r.path, r]));
    const list = [...sel];
    const snapshot = list.map((p) => {
      const row = rowOf.get(p);
      return { p, s: row?.s ?? 0, f: row?.isDir ? Math.max(1, row.f) : 1 };
    });
    setConfirm(null);
    try {
      // одна заявка в очередь сервера: удаление продолжится даже если окно закрыть
      const res = await fetchJson<{ queued?: boolean; jobId?: number; position?: number; error?: string }>("/api/space/delete", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ diskId: disk.id, paths: list, mode, sizes: snapshot.map((x) => x.s) }),
      });
      if (res?.error || !res?.queued) {
        toast({ title: t("Не удалось начать удаление"), variant: "destructive" });
        return;
      }
      const jobId = res.jobId ?? 0;
      if ((res.position ?? 0) > 0) toast({ title: t("Задание в очереди"), description: t("Перед ним выполняются другие удаления") });
      setDeleting(true);
      setDelProg({ done: 0, total: list.length, freed: 0 });
      // событие для бокового индикатора очереди (app-shell): пусть тоже включится
      window.dispatchEvent(new CustomEvent("dw:queue-changed"));
      for (;;) {
        await new Promise((r) => setTimeout(r, 700));
        let st: { active?: DelActive | null; pending?: DelPending[]; last?: DelLast | null } | null = null;
        try {
          st = await fetchJson<{ active?: DelActive | null; pending?: DelPending[]; last?: DelLast | null }>("/api/space/delete-state", { cache: "no-store" });
        } catch {
          break;
        }
        const act = st?.active ?? null;
        if (act) {
          if (act.jobId === jobId) setDelProg({ done: act.done, total: act.total, freed: act.freedBytes, current: act.current ?? undefined });
        }
        if (!act && !(st?.pending?.length)) {
          const last = st?.last ?? null;
          let failed = 0;
          if (last) {
            if (last.cancelled) failed = -1;
            else failed = last.failed;
            if (!last.cancelled && last.deleted > 0) {
              for (const it of snapshot) {
                applyDeleted(it.p, it.s, it.f);
              }
              onChanged?.();
            }
          }
          if (failed === -1) toast({ title: t("Удаление отменено") });
          else if (failed > 0) toast({ title: t("Часть не удалена"), description: t("Папки заняты или защищены"), variant: "destructive" });
          else toast({ title: t("Удалено {v1} ({v2})", { v1: String(last?.deleted ?? snapshot.length), v2: fmtBytes(last?.freed ?? snapshot.reduce((a, x) => a + x.s, 0)) }), description: mode === "recycle" ? t("Файлы можно восстановить из корзины") : t("Удалено безвозвратно") });
          break;
        }
      }
    } catch {
      toast({ title: t("Не удалось начать удаление"), variant: "destructive" });
    } finally {
      setDeleting(false);
      setDelProg(null);
      setSel(new Set());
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

  const initialLoading = open && scanning && !scan && browseKids.size === 0 && filesByDir.size === 0 && !err;

  return (
    <>
      <TreeMenu menu={ctx} onClose={() => setCtx(null)} onToggle={ctxToggle} onDelete={ctxDelete} />
      {initialLoading && (
        <LoadingOverlay testId="space-loading" caption={t("Анализ места…")} />
      )}
      <Dialog
        open={open && !initialLoading}
        onOpenChange={(o) => {
          if (!o) requestClose();
        }}
        busy={deleting}
        id="space-analyzer"
        testId="space-analyzer"
        closeId="btn-space-close"
        closeLabel={scanning ? t("Отменить анализ и закрыть") : undefined}
        size="fullsize"
        embedded={embedded}
        onWindowAction={onWindowAction}
        // в отдельном окне без рамки шапку закрывает своя кнопка, крестик модалки не нужен
        hideClose={embedded && !onWindowAction}
        className={embedded ? undefined : "bg-card/95"}
        // в отдельном окне тело — flex-колонка: дерево занимает всю оставшуюся высоту
        bodyClassName={embedded ? "flex flex-col" : "flex min-h-0 flex-col"}
        icon={<PieChart className="h-5 w-5 shrink-0 text-info" />}
        title={t("Анализ места — {v1}", { v1: disk.name })}
        headerExtra={
          // поиск по дереву и пересканирование живут в шапке модалки — тело свободно под дерево
          <div className="ml-auto flex items-center gap-2 pr-1">
            {scan && (
              <>
                {scan.cancelled && <span className="text-[11px] font-medium text-warning">{t("Частично")}</span>}
                {refreshing && (
                  <span className="flex items-center gap-1.5 rounded-full border border-info/30 bg-info/10 px-2 py-0.5 text-[11px] font-medium text-info" data-testid="space-refreshing">
                    <Spinner className="h-3 w-3" />
                    {t("Уточнение данных…")}
                  </span>
                )}
              </>
            )}
          </div>
        }
        headerActions={
          <>
            {activeCat && (
              <Button id="space-type-clear" variant="outline" size="sm" className="mr-1 gap-1.5" onClick={() => setTypeFilter(null)} aria-label={t("Сбросить подсветку")}>
                <span className="h-2 w-2 shrink-0 rounded-full" style={{ backgroundColor: activeCat.color }} />
                <span className="max-w-40 truncate">{t(activeCat.label)}</span>
                <X className="h-3.5 w-3.5" />
              </Button>
            )}
            <Button
              id="btn-space-rescan"
              variant="ghost"
              size="icon"
              aria-label={t("Пересканировать")}
              onClick={() => void runScan(true)}
              disabled={deleting || scanning}
              className="h-8 w-8"
            >
              <RefreshCw className="h-3.5 w-3.5" />
            </Button>
          </>
        }
        // в отдельном окне показываем кнопки свернуть/развернуть/закрыть (их даёт onWindowAction);
        // в модалке главного окна их нет — закрывают крестик или Esc
        captionButtons={!onWindowAction}
        // во время скана действия с выделением не нужны: футер приходит вместе с деревом
        footer={
          scanning ? undefined : (
          <div className="flex flex-wrap items-center justify-between gap-2" id="space-actions">
            <div className="text-xs text-muted-foreground tabular-nums" data-testid="space-selection">
            <span className="mr-3 hidden text-muted-foreground/70 xl:inline">{t("Клик по названию — выделить, клик по строке — раскрыть, Shift — диапазон")}</span>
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
                  id="btn-space-clear-sel"
                  variant="ghost"
                  size="sm"
                  disabled={sel.size === 0}
                  aria-label={t("Снять выделение")}
                  onClick={() => setSel(new Set())}
                >
                  <SquareDashed className="h-3.5 w-3.5" />
                  {t("Снять выделение")}
                </Button>
                <span role="tooltip" className="pointer-events-none absolute -top-1 left-1/2 z-30 -translate-x-1/2 -translate-y-full whitespace-nowrap rounded-md border border-border bg-popover px-2 py-1 text-[11px] text-popover-foreground opacity-0 shadow-md transition-opacity duration-150 group-hover/tip:opacity-100">
                  {t("Снять выделение")}
                </span>
              </span>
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
            </div>
          </div>
          )
        }
      >
        {(scanning || scan) && (
          <div className="relative shrink-0 space-y-2 overflow-hidden rounded-xl border border-border bg-muted/25 px-3.5 py-2" id="space-summary" data-testid="space-summary">
            {scanning ? (
              <div className="dw-scan-shimmer space-y-2" data-testid="space-scan-progress" id="space-scan-progressbar">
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
              </div>
            ) : scan ? (
              <>
                <div className="flex flex-wrap items-center gap-y-1.5">
                  <SummaryItem label={t("Всего")} value={fmtBytes(scan.totalBytes, 1)} icon={<HardDrive className="h-3.5 w-3.5" />} />
                  <SummaryItem label={t("Занято")} value={fmtBytes(scan.totalBytes - scan.freeBytes, 1)} icon={<Database className="h-3.5 w-3.5" />} hint={t("Занято по данным файловой системы (всего минус свободно). Дерево показывает только доступные файлы: часть объёма занимают служебные данные — MFT, журнал USN, теневые копии, метаданные — они не видны при обходе и в папки не попадают.")} />
                  <SummaryItem label={t("Свободно")} value={fmtBytes(scan.freeBytes, 1)} icon={<HardDrive className="h-3.5 w-3.5" />} />
                  <SummaryItem label={t("Файлов")} value={scan.files.toLocaleString(numberLocale)} icon={<FileText className="h-3.5 w-3.5" />} />
                  <SummaryItem label={t("Освободится")} value={fmtBytes(selBytes, 1)} valueClass={selBytes > 0 ? "text-success" : undefined} icon={<Trash2 className="h-3.5 w-3.5" />} />
                </div>
                {(() => {
                  const used = scan.totalBytes - scan.freeBytes;
                  const usagePct = scan.totalBytes > 0 ? (used / scan.totalBytes) * 100 : 0;
                  const freedPct = Math.min(usagePct, scan.totalBytes > 0 ? (selBytes / scan.totalBytes) * 100 : 0);
                  // та же шкала и те же категории, что в панели свойств диска: ширина сегмента —
                  // доля от ПОЛНОГО объёма тома, свободное место остаётся незаполненным
                  const base = scan.totalBytes > 0 ? scan.totalBytes : 1;
                  const segs = categorize(scan.extStats ?? []).map((c) => ({
                    id: c.id,
                    label: t(c.label),
                    files: c.files,
                    bytes: c.bytes,
                    share: (c.bytes / base) * 100,
                    color: c.color,
                    muted: c.id === "other",
                  }));
                  let offset = 0;
                  return (
                    <div id="space-usage-bar" data-testid="space-usage-bar" className="relative h-4 w-full rounded-md bg-muted">
                      {segs.map((sg, i) => {
                        const left = offset;
                        offset += sg.share;
                        return (
                          <CustomTooltip
                            key={i}
                            style={{ position: "absolute", left: `${left}%`, width: `${sg.share}%`, top: 0, bottom: 0 }}
                            content={
                              <span className="block space-y-0.5 text-left">
                                <span className="block whitespace-nowrap font-semibold">{sg.label}</span>
                                <span className="block whitespace-nowrap">{fmtBytes(sg.bytes, 1)} · {sg.share.toLocaleString(numberLocale, { maximumFractionDigits: 1 })} %</span>
                                <span className="block whitespace-nowrap">{t("файлов")}: {sg.files.toLocaleString(numberLocale)}</span>
                              </span>
                            }
                          >
                            <span
                              data-testid="space-usage-seg"
                              onClick={sg.id && sg.id !== "other" ? () => toggleType(sg.id) : undefined}
                              className={cn("absolute inset-x-0 top-1/2 block h-4 -translate-y-1/2 rounded-[3px] transition-all duration-150 hover:z-10 hover:h-7 hover:brightness-125", sg.id !== "other" && "cursor-pointer")}
                              style={{ backgroundColor: sg.color, opacity: sg.muted ? 0.35 : 1 }}
                            />
                          </CustomTooltip>
                        );
                      })}
                      {freedPct > 0 && (
                        <div
                          id="space-usage-bar-freed"
                          className="pointer-events-none absolute inset-y-0 opacity-80"
                          style={{ left: `${Math.max(0, usagePct - freedPct)}%`, width: `${freedPct}%`, backgroundImage: "repeating-linear-gradient(135deg, var(--background) 0 4px, transparent 4px 8px)" }}
                        />
                      )}
                    </div>
                  );
                })()}
              </>
            ) : null}
          </div>
        )}
        {(scan || (scanning && browseKids.size > 0)) && (
          <div className="flex min-h-0 flex-1 flex-col gap-3">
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
                embedded ? "min-h-[18rem] flex-1" : "min-h-0 flex-1",
              )}
              id="space-tree"
              data-testid="space-tree"
            >
              {disk.kind === "network" && disk.accessLimited && (
                <div className="mb-2 flex items-start gap-2 rounded-lg border border-warning/40 bg-warning/10 px-3 py-2 text-[11px] leading-relaxed" data-testid="space-no-access">
                  <Info className="mt-0.5 h-3.5 w-3.5 shrink-0 text-warning" />
                  <span>{t("Диск доступен в режиме просмотра — учётные данные не заданы. Добавьте их в Настройки → Сеть и доступ → Доступ к сетевым дискам.")}</span>
                </div>
              )}
              <table className={cn("w-full table-fixed border-collapse text-sm", STICKY_HEAD_CLASS)}>
                {/* ширины колонок заданы здесь и не зависят от содержимого: «Файлов», «Размер» и
                    «Доля» всегда на своих местах, под глубину вложенности отдаётся только имя */}
                <colgroup>
                  <col />
                  <col style={{ width: "9.5rem" }} />
                  <col style={{ width: "5.5rem" }} />
                  <col style={{ width: "6.5rem" }} />
                  <col style={{ width: "11.5rem" }} />
                  <col style={{ width: "2rem" }} />
                </colgroup>
                <thead>
                  <tr>
                    {sortTh("n", t("Папка / файл"))}
                    {sortTh("m", t("Изменено"))}
                    {sortTh("f", t("Файлов"), "text-right")}
                    {sortTh("s", t("Размер"), "text-right")}
                    <Th>{t("Доля")}</Th>
                    <Th />
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row, idx) => {
                    // база для «Доли» живёт и во время скана: пока скана нет — берём полный объём диска
                    const pctBase = scan?.totalBytes ?? disk.totalBytes ?? 0;
                    const pct = pctBase > 0 && row.s != null ? Math.min(100, (row.s / pctBase) * 100) : 0;
                    const expandedNow = row.isDir && expanded.has(row.path);
                    const junk = row.isDir && !row.more ? junkKind(row.path) : null;
                    // прямая подпапка корня из списка защищённых — пометка «Система»
                    {/* всё внутри системных папок (Windows, Program Files и т.д.) — системное */}
                    const sysItem = !row.more && norm(row.path) !== rootPath && isProtectedPath(norm(row.path));
                    // подсветка типа: папка с совпадением в поддереве / файл нужного типа
                    const dirMark = row.isDir && !row.more && typeFilter && markedDirs?.has(norm(row.path)) ? (activeCat?.color ?? null) : null;
                    const fileMark = !row.isDir && !row.more && typeFilter
                      ? (() => {
                          const c = extCategory(row.name.includes(".") ? row.name.slice(row.name.lastIndexOf(".") + 1) : "");
                          return c && c.id === typeFilter ? c.color : null;
                        })()
                      : null;
                    return (
                      <tr
                        key={row.path}
                        data-testid="space-row"
                        data-selected={!row.more && rowSelected(row.path) || undefined}
                        onClick={() => clickRow(row)}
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
                                className="flex h-5 w-5 shrink-0 items-center justify-center rounded text-muted-foreground hover:text-foreground"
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
                                    <FolderOpen className="h-3.5 w-3.5 shrink-0 text-info" style={dirMark ? { color: dirMark, fill: dirMark } : undefined} />
                                  ) : (
                                    <Folder className="h-3.5 w-3.5 shrink-0 text-info/80" style={dirMark ? { color: dirMark, fill: dirMark } : undefined} />
                                  )
                                ) : (
                                  <FileText className="h-3.5 w-3.5 shrink-0 text-muted-foreground/70" style={fileMark ? { color: fileMark } : undefined} />
                                )}
                                {/* подсветка выделения — только именем: открытое синим, выделенное зелёным */}
                                <span
                                  onClick={(e) => clickName(row, idx, e)}
                                  className={cn(
                                  "min-w-0 flex-1 cursor-pointer truncate",
                                  row.isDir && "font-medium",
                                  row.isDir && expandedNow && "font-semibold text-info",
                                  // подсветка типа — имя папки в цвет категории (выделение имеет приоритет)
                                  dirMark && !(rowSelected(row.path) || (ctx && norm(ctx.path) === norm(row.path))) && "font-semibold",
                                  // выделение видно только цветом имени: жёлтый = выделено
                                  // или открытая на нём панель ПКМ
                                  (rowSelected(row.path) || (ctx && norm(ctx.path) === norm(row.path))) && "font-semibold text-warning",
                                )}
                                  style={dirMark && !(rowSelected(row.path) || (ctx && norm(ctx.path) === norm(row.path))) ? { color: dirMark } : undefined}
                                >
                                  {row.name}
                                </span>
                                {junk && (
                                  <span className={cn("shrink-0 text-xs font-medium", JUNK_TONES[junk] ?? "text-warning")}>
                                    {t(junk)}
                                  </span>
                                )}
                                {row.isDir && row.tag && (
                                  <span className={cn("shrink-0 text-xs font-medium", row.tag === "system" ? "text-info" : row.tag === "junk" ? "text-warning" : "text-muted-foreground")}>
                                    {row.tagCat || t(row.tag === "system" ? "Системные" : row.tag === "junk" ? "Мусор" : "Пользовательские")}
                                  </span>
                                )}
                                {sysItem && (
                                  <span className="shrink-0 text-xs font-medium text-muted-foreground">
                                    {t("Система")}
                                  </span>
                                )}
                              </>
                            )}
                            {loadingFiles.has(row.path) || browseLoading.has(row.path) ? <Spinner className="h-3 w-3 shrink-0 text-muted-foreground" /> : null}
                          </div>
                        </td>
                        <td className="whitespace-nowrap px-2 py-1.5 font-mono text-[11px] text-muted-foreground tabular-nums">{row.more ? "" : fmtDateTime(row.m)}</td>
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
