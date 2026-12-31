"use client";

import { t, plural, numberLocale , lazy } from "@/lib/i18n";

import { Fragment, useCallback, useEffect, useMemo, useState } from "react";
import { Braces, CalendarDays, ChevronDown, FileDown, ScrollText, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { fmtBytes, fmtDateTime, fmtTime } from "@/lib/format";
import { fetchJson } from "@/lib/client-api";
import { CustomSelect, Segmented } from "../custom-select";
import { CustomTooltip, InfoHint } from "../custom-tooltip";
import { YearHeatmapGrid, type MonthCell } from "./heatmap";
import { CAT_META, ConfirmOverlay, DataTable, EmptyState, PageHeader, Panel, Spinner, Th } from "../ui-kit";
import type { SelectOption } from "../custom-select";
import type { LogDTO, StateDTO } from "@/lib/types";

type LogRange = "today" | "week" | "month" | "all";

/** Уровень показываем полоской слева у строки, а не отдельным столбцом —
 *  таблица уже и не «прыгает» при смене периода. */
const SEV_STRIPE: Record<string, string> = {
  success: "var(--success)",
  info: "var(--muted-foreground)",
  warning: "var(--warning)",
  error: "var(--destructive)",
};

// ─────────────── Подробности записи: JSON → человеческие строки ───────────────

/** Подписи категорий мусора (id из ядра CATEGORIES). */
const JUNK_LABELS: Record<string, string> = lazy({
  "win-temp": (() => t("Временные файлы Windows")),
  "user-temp": (() => t("Временные файлы пользователя")),
  "browser-cache": (() => t("Кэш браузеров")),
  "recycle-bin": (() => t("Корзина")),
  "thumbnails": (() => t("Кэш эскизов проводника")),
  "updates": (() => t("Остатки обновлений Windows")),
  "store-cache": (() => t("Кэш Microsoft Store")),
  "dump-logs": (() => t("Дампы памяти и отчёты")),
  "downloads": (() => t("Старые загрузки (30+ дней)")),
  "shader-cache": (() => t("Кэш шейдеров и графики")),
  "app-cache": (() => t("Кэш приложений")),
  "inet-cache": (() => t("Кэш Интернета Windows")),
  "dev-caches": (() => t("Кэш пакетных менеджеров")),
  "windows-logs": (() => t("Логи и отчёты Windows")),
  "net-temp": (() => t("Временные папки ресурса")),
  "net-cache": (() => t("Кэш превью NAS")),
});

interface DetailRow {
  label: string;
  value: string;
  mono?: boolean;
}

/** Удалённый файл из деталей события очистки (deletedFiles: [{name, size}]). */
interface DeletedFile {
  name: string;
  size: number;
}

interface ParsedDetails {
  rows: DetailRow[];
  deletedFiles: DeletedFile[];
  /** Старый формат: samples — только имена, без размеров (таблица из одной колонки). */
  samples: string[];
  /** Полное число удалённых файлов (поле files), если событие его сообщило. */
  totalFiles: number | null;
  /** Освобождено всего (freedBytes), если событие сообщило — для «Итого» в samples-таблице. */
  freedBytes: number | null;
  /** Список урезан до 200 записей (deletedTruncated). */
  truncated: boolean;
}

function humanRow(key: string, v: unknown): DetailRow {
  switch (key) {
    case "disks": {
      if (!Array.isArray(v)) return { label: t("Диски"), value: String(v) };
      // новый формат разбивки: [{code, files, bytes, failed}]; старый: ["c","d"]
      const objs = v.filter((x) => x && typeof x === "object");
      if (objs.length) {
        return {
          label: t("Диски"),
          value: objs
            .map((o) => {
              const d = o as { code?: string; files?: number; bytes?: number; failed?: number };
              const parts = [fmtBytes(Number(d.bytes) || 0)];
              const n = Number(d.files) || 0;
              if (n > 0) parts.push(`${n.toLocaleString(numberLocale)} ${plural(n, "файл", "файла", "файлов")}`);
              if (Number(d.failed) > 0) parts.push(t("не удалено {v1}", { v1: (Number(d.failed) || 0).toLocaleString(numberLocale) }));
              return `${String(d.code ?? "?").toUpperCase()}: ${parts.join(" · ")}`;
            })
            .join(", "),
        };
      }
      return { label: t("Диски"), value: v.map((x) => `${String(x).toUpperCase()}:`).join(", ") };
    }
    case "categories": {
      if (Array.isArray(v)) {
        const objs = v.filter((x) => x && typeof x === "object");
        if (objs.length) {
          return {
            label: t("Категории"),
            value: objs
              .map((o) => {
                const c = o as { id?: string; label?: string; bytes?: number };
                const name = typeof c.label === "string" && c.label ? c.label : (JUNK_LABELS[String(c.id)] ?? String(c.id));
                return `${name} — ${fmtBytes(Number(c.bytes) || 0)}`;
              })
              .join(", "),
          };
        }
        return { label: t("Категории"), value: v.map((c) => JUNK_LABELS[String(c)] ?? String(c)).join(", ") };
      }
      return { label: t("Категории"), value: String(v) };
    }
    case "samples":
      return { label: t("Примеры файлов"), value: Array.isArray(v) ? v.map(String).join(", ") : String(v) };
    case "freedBytes":
      return { label: t("Освобождено"), value: fmtBytes(Number(v) || 0) };
    case "movedBytes":
      return { label: t("Перемещено"), value: fmtBytes(Number(v) || 0) };
    case "files":
      return { label: t("Файлов"), value: (Number(v) || 0).toLocaleString(numberLocale) };
    case "failed":
      return { label: t("Не удалось"), value: String(v) };
    case "source":
      return { label: t("Источник"), value: String(v), mono: true };
    case "target":
      return { label: t("Приёмник"), value: String(v), mono: true };
    case "fromPath":
      return { label: t("Откуда"), value: String(v), mono: true };
    case "toPath":
      return { label: t("Куда"), value: String(v), mono: true };
    default:
      return {
        label: key,
        value: typeof v === "object" ? JSON.stringify(v) : String(v),
        mono: typeof v !== "string",
      };
  }
}

/** Разобрать details в читаемые строки + таблицу удалённых файлов;
 *  не-JSON или пустой объект — null (показываем как есть). */
function parseDetails(details: string): ParsedDetails | null {
  let obj: unknown;
  try {
    obj = JSON.parse(details);
  } catch {
    return null;
  }
  if (obj === null || typeof obj !== "object" || Array.isArray(obj)) return null;
  const rec = { ...(obj as Record<string, unknown>) };
  const rawFiles = rec.deletedFiles;
  const truncated = rec.deletedTruncated === true;
  const totalFiles = typeof rec.files === "number" ? rec.files : null;
  const freedBytes = typeof rec.freedBytes === "number" ? rec.freedBytes : null;
  const rawSamples = rec.samples;
  delete rec.deletedFiles;
  delete rec.deletedTruncated;
  delete rec.samples;
  const deletedFiles: DeletedFile[] = Array.isArray(rawFiles)
    ? rawFiles
        .filter((x): x is Record<string, unknown> => !!x && typeof x === "object" && typeof (x as Record<string, unknown>).name === "string")
        .map((x) => ({ name: String(x.name), size: Number(x.size) || 0 }))
    : [];
  // старые события: samples — только имена файлов, без размеров
  const samples = Array.isArray(rawSamples) ? rawSamples.filter((x): x is string => typeof x === "string") : [];
  const rows = Object.entries(rec).map(([k, v]) => humanRow(k, v));
  if (!rows.length && !deletedFiles.length && !samples.length) return null;
  return { rows, deletedFiles, samples, totalFiles, freedBytes, truncated };
}

/** Таблица удалённых файлов: «Имя файла / Размер», последняя строка — «Итого». */
function DeletedFilesTable({ files, totalFiles, truncated }: { files: DeletedFile[]; totalFiles: number | null; truncated: boolean }) {
  const listedBytes = files.reduce((s, f) => s + f.size, 0);
  const count = truncated && totalFiles !== null ? totalFiles : files.length;
  return (
    <div className="overflow-hidden rounded-lg border border-border" data-testid="log-deleted-files">
      <table className="w-full table-fixed border-collapse text-xs">
        <thead>
          <tr className="border-b border-border bg-muted/40 text-left text-muted-foreground">
            <th className="px-3 py-1.5 font-medium">{t("Имя файла")}</th>
            <th className="w-28 px-3 py-1.5 text-right font-medium">{t("Размер")}</th>
          </tr>
        </thead>
        <tbody>
          {files.map((f, i) => (
            <tr key={`${f.name}-${i}`} className="border-b border-border/60 last:border-b-0">
              <td className="break-all px-3 py-1 font-mono text-[11px] text-foreground/90">{f.name}</td>
              <td className="px-3 py-1 text-right tabular-nums text-muted-foreground">{fmtBytes(f.size)}</td>
            </tr>
          ))}
        </tbody>
        <tfoot>
          <tr className="border-t border-border bg-muted/40 font-medium">
            <td className="px-3 py-1.5 text-foreground">{t("Итого")}</td>
            <td className="px-3 py-1.5 text-right tabular-nums text-foreground">
              {fmtBytes(listedBytes)}
              {count > 0 && (
                <span className="ml-1 text-muted-foreground">
                  · {count.toLocaleString(numberLocale)} {plural(count, "файл", "файла", "файлов")}
                </span>
              )}
            </td>
          </tr>
        </tfoot>
      </table>
      {truncated && (
        <div className="border-t border-border/60 px-3 py-1.5 text-[11px] text-muted-foreground">
          {t("Показаны первые {v1} записей — полный список сокращён", { v1: files.length.toLocaleString(numberLocale) })}
        </div>
      )}
    </div>
  );
}

/** Таблица старого формата (samples): имена файлов; размеры для старых записей не
 *  сохранялись — в колонке «Размер» честный прочерк (данных нет). */
function SamplesTable({ names, freedBytes }: { names: string[]; freedBytes: number | null }) {
  return (
    <div className="overflow-hidden rounded-lg border border-border" data-testid="log-sample-files">
      <table className="w-full table-fixed border-collapse text-xs">
        <thead>
          <tr className="border-b border-border bg-muted/40 text-left text-muted-foreground">
            <th className="px-3 py-1.5 font-medium">{t("Имя файла")}</th>
            <th className="w-28 px-3 py-1.5 text-right font-medium">{t("Размер")}</th>
          </tr>
        </thead>
        <tbody>
          {names.map((n, i) => (
            <tr key={`${n}-${i}`} className="border-b border-border/60 last:border-b-0">
              <td className="break-all px-3 py-1 font-mono text-[11px] text-foreground/90">{n}</td>
              <td className="px-3 py-1 text-right text-muted-foreground">—</td>
            </tr>
          ))}
        </tbody>
        <tfoot>
          <tr className="border-t border-border bg-muted/40 font-medium">
            <td className="px-3 py-1.5 text-foreground">{t("Итого")}</td>
            <td className="px-3 py-1.5 text-right tabular-nums text-foreground">
              {names.length.toLocaleString(numberLocale)} {plural(names.length, "файл", "файла", "файлов")}
              {freedBytes !== null && <> · {fmtBytes(freedBytes)}</>}
            </td>
          </tr>
        </tfoot>
      </table>
    </div>
  );
}

function LogDetails({ details }: { details: string }) {
  const parsed = useMemo(() => parseDetails(details), [details]);
  if (!parsed) {
    return (
      <pre className="app-scroll max-h-52 overflow-auto whitespace-pre-wrap break-all rounded-lg bg-muted/50 p-3 font-mono text-[11px] leading-relaxed text-foreground/80">
        {details}
      </pre>
    );
  }
  return (
    <div className="flex flex-col gap-2">
      {parsed.rows.length > 0 && (
        <div className="flex flex-wrap items-stretch gap-2" data-testid="log-details-rows">
          {parsed.rows.map((r) => (
            <div key={r.label} className="max-w-full rounded-lg border border-border bg-muted/40 px-3 py-1.5 text-xs">
              <span className="text-muted-foreground">{r.label}:{" "}</span>
              <span className={cn("font-medium text-foreground", r.mono && "break-all font-mono text-[11px]")}>{r.value}</span>
            </div>
          ))}
        </div>
      )}
      {parsed.deletedFiles.length > 0 && (
        <DeletedFilesTable files={parsed.deletedFiles} totalFiles={parsed.totalFiles} truncated={parsed.truncated} />
      )}
      {parsed.samples.length > 0 && <SamplesTable names={parsed.samples} freedBytes={parsed.freedBytes} />}
    </div>
  );
}

interface LogsSectionProps {
  state: StateDTO;
  refresh: () => Promise<void>;
}

const CATEGORY_OPTIONS: SelectOption[] = lazy([
  { value: "all", label: (() => t("Все категории")) },
  ...Object.entries(CAT_META).map(([value, m]) => ({ value, label: m.label, icon: m.icon })),
]);

const SEVERITY_OPTIONS: SelectOption[] = lazy([
  { value: "all", label: (() => t("Все уровни")) },
  { value: "success", label: (() => t("Успех")) },
  { value: "info", label: (() => t("Инфо")) },
  { value: "warning", label: (() => t("Внимание")) },
  { value: "error", label: (() => t("Ошибка")) },
]);

function rangeParams(range: LogRange): { from?: string; to?: string } {
  const now = Date.now();
  if (range === "today") {
    const d = new Date();
    d.setHours(0, 0, 0, 0);
    return { from: String(d.getTime()), to: String(now) };
  }
  if (range === "week") return { from: String(now - 7 * 86_400_000), to: String(now) };
  if (range === "month") return { from: String(now - 30 * 86_400_000), to: String(now) };
  return {};
}

// (@906) границы дня (мс) из строки ячейки карты; локаль ru "dd.mm.yyyy" / en "m/d/yyyy"
function dayBounds(day: string): [number, number] | null {
  const m = day.split(/[.\/-]/).map((x) => Number(x));
  if (m.length !== 3 || m.some((n) => !Number.isFinite(n))) return null;
  let y = 0;
  for (const n of m) if (n >= 2000) y = n;
  const rest = m.filter((n) => n < 2000);
  if (!y || rest.length !== 2) return null;
  const [a, b] = rest;
  let d = a;
  let mo = b;
  if (a > 12) {
    d = a;
    mo = b;
  } else if (b > 12) {
    mo = a;
    d = b;
  }
  const t = new Date(y, mo - 1, d).getTime();
  return Number.isFinite(t) ? [t, t + 86400000 - 1] : null;
}

export function LogsSection({ state, refresh }: LogsSectionProps) {
  const [logs, setLogs] = useState<LogDTO[] | null>(null);
  const [range, setRange] = useState<LogRange>("month");
  // (@906) фильтр по дате из клика по карте года; null — обычный диапазон
  const [selDay, setSelDay] = useState<string | null>(null);
  const [category, setCategory] = useState("all");
  const [severity, setSeverity] = useState("all");
  const [expanded, setExpanded] = useState<string | null>(null);
  const [clearOpen, setClearOpen] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [updatedAt, setUpdatedAt] = useState<number>(Date.now());
  const [exporting, setExporting] = useState<string | null>(null);

  const query = useMemo(() => {
    const p = new URLSearchParams();
    if (selDay) {
      const b = dayBounds(selDay);
      if (b) {
        p.set("from", String(b[0]));
        p.set("to", String(b[1]));
      }
    } else {
      const rp = rangeParams(range);
      if (rp.from) p.set("from", rp.from);
      if (rp.to) p.set("to", rp.to);
    }
    if (category !== "all") p.set("category", category);
    if (severity !== "all") p.set("severity", severity);
    p.set("limit", "300");
    return p.toString();
  }, [range, category, severity, selDay]);

  const load = useCallback(async () => {
    const data = await fetchJson<{ logs: LogDTO[] }>(`/api/logs?${query}`);
    if (data) {
      setLogs(data.logs);
      setUpdatedAt(Date.now());
    }
  }, [query]);

  useEffect(() => {
    setSelDay(null); // (@906) смена фильтра дней снимает выбор ячейки
    load();
    const t = setInterval(load, 15000);
    return () => clearInterval(t);
  }, [load]);

  // годовая карта событий (7×53): дневные сводки за текущий и (если включено)
  // прошлый календарный год; будущие дни — пустые ячейки
  const [heatLogs, setHeatLogs] = useState<LogDTO[] | null>(null);
  const loadHeat = useCallback(async () => {
    const now = new Date();
    const from = String(new Date(now.getFullYear(), 0, 1).getTime());
    const data = await fetchJson<{ logs: LogDTO[] }>(`/api/logs?from=${from}&limit=2000`);
    if (data) setHeatLogs(data.logs);
  }, []);

  useEffect(() => {
    loadHeat();
    const t = setInterval(loadHeat, 15000);
    return () => clearInterval(t);
  }, [loadHeat]);

  type LogDayAgg = { day: number; info: number; success: number; warning: number; error: number; total: number };
  const currentYear = new Date().getFullYear();
  const keepPreviousYear = state.settings.keepPreviousYear !== false;
  const [dayCache, setDayCache] = useState<Record<number, LogDayAgg[]>>({});
  const [mapYear, setMapYear] = useState(currentYear);
  const loadDaily = useCallback(async () => {
    const years = keepPreviousYear ? [currentYear, currentYear - 1] : [currentYear];
    const results = await Promise.all(
      years.map(async (y) => {
        try {
          const data = await fetchJson<{ year?: number; days?: LogDayAgg[] }>(`/api/logs/daily?year=${y}`);
          return [y, Array.isArray(data?.days) ? data.days : []] as const;
        } catch {
          return [y, [] as LogDayAgg[]] as const;
        }
      }),
    );
    setDayCache(Object.fromEntries(results) as Record<number, LogDayAgg[]>);
  }, [currentYear, keepPreviousYear]);

  useEffect(() => {
    void loadDaily();
    const t = setInterval(() => void loadDaily(), 15000);
    return () => clearInterval(t);
  }, [loadDaily]);
  useEffect(() => {
    if (!keepPreviousYear) setMapYear(currentYear);
  }, [keepPreviousYear, currentYear]);
  const yearOptions = useMemo(() => {
    const opts: number[] = [];
    if (keepPreviousYear && (dayCache[currentYear - 1]?.length ?? 0) > 0) opts.push(currentYear - 1);
    opts.push(currentYear);
    return opts;
  }, [dayCache, currentYear, keepPreviousYear]);

  const year = useMemo(() => {
    const nowMs = Date.now();
    const today = new Date();
    today.setHours(0, 0, 0, 0);
    const yearNum = mapYear;
    const jan1 = new Date(yearNum, 0, 1).getTime();
    const dec31 = new Date(yearNum, 11, 31).getTime();
    const buckets = new Map<number, { n: number; error: number; warning: number; success: number; info: number }>();
    for (const dAgg of dayCache[yearNum] ?? []) {
      if (!dAgg.total) continue;
      // ключ дня с бэкенда — локальная дата, нормализованная к полуночи UTC
      const u = new Date(dAgg.day);
      const dayStart = new Date(u.getUTCFullYear(), u.getUTCMonth(), u.getUTCDate()).getTime();
      if (dayStart < jan1 || dayStart > dec31) continue;
      buckets.set(dayStart, { n: dAgg.total, error: dAgg.error, warning: dAgg.warning, success: dAgg.success, info: dAgg.info });
    }
    const max = Math.max(1, ...[...buckets.values()].map((b) => b.n));
    // сетка 7×53 по выбранному году: выравнивание по понедельнику, будущие дни — пустые ячейки
    const dow = (new Date(jan1).getDay() + 6) % 7;
    const gridStart = jan1 - dow * 86400000;
    const weeks = Math.ceil((Math.round((dec31 - gridStart) / 86400000) + 1) / 7);
    const cells: (MonthCell | null)[] = [];
    const monthLabels: (string | null)[] = Array.from({ length: weeks }, () => null);
    let lastMonth = -1;
    const wdName = (d: Date) => d.toLocaleDateString(numberLocale, { weekday: "long" });
    const dateStr = (d: Date) => d.toLocaleDateString(numberLocale);
    for (let i = 0; i < weeks * 7; i++) {
      const dayMs = gridStart + i * 86400000;
      const d = new Date(dayMs);
      if (dayMs <= dec31 && d.getMonth() !== lastMonth) {
        monthLabels[Math.floor(i / 7)] = d.toLocaleDateString(numberLocale, { month: "short" });
        lastMonth = d.getMonth();
      }
      if (dayMs < jan1 || dayMs > dec31) { cells.push(null); continue; }
      if (dayMs > today.getTime()) {
        // будущие дни года: пустая ячейка с обводкой
        cells.push({ day: dateStr(d), label: `${wdName(d)}, ${dateStr(d)}\n${t("данные появятся позже")}`, tone: "empty" });
        continue;
      }
      const b = buckets.get(dayMs);
      // пустые дни (0 событий): без подсказки — ячейка «empty» гасит data-tip (просьба пользователя)
      if (!b || b.n === 0) {
        cells.push({ day: dateStr(d), label: "", tone: "empty", dayNum: d.getDate() });
        continue;
      }
      const tone: MonthCell["tone"] = b.error > 0 ? "danger" : b.warning > 0 ? "warning" : b.success > 0 ? "success" : "info";
      const wd = wdName(d);
      const parts: string[] = [`${wd.charAt(0).toUpperCase() + wd.slice(1)}, ${dateStr(d)}`];
      parts.push(`${t("Событий:")} ${b.n}`);
      if (b.error > 0) parts.push(`${t("Ошибка")}: ${b.error}`);
      if (b.warning > 0) parts.push(`${t("Внимание")}: ${b.warning}`);
      if (b.success > 0) parts.push(`${t("Успех")}: ${b.success}`);
      if (b.info > 0) parts.push(`${t("Сведения")}: ${b.info}`);
      // 3 уровня яркости в зависимости от количества событий за день (третьи от максимума)
      const level = b ? (b.n <= max / 3 ? 0.25 : b.n <= (2 * max) / 3 ? 0.55 : 0.9) : 0;
      cells.push({ day: dateStr(d), label: parts.join("\n"), tone, intensity: level, dayNum: d.getDate(), count: b?.n });
    }
    // сводка по месяцам для подсказок над метками месяцев
    const monthAgg = new Map<number, { n: number; error: number; warning: number; success: number; info: number }>();
    for (const [dayStart, b] of buckets) {
      const m = new Date(dayStart).getMonth();
      const a = monthAgg.get(m) ?? { n: 0, error: 0, warning: 0, success: 0, info: 0 };
      a.n += b.n;
      a.error += b.error;
      a.warning += b.warning;
      a.success += b.success;
      a.info += b.info;
      monthAgg.set(m, a);
    }
    const monthTips: (string | null)[] = monthLabels.map((label, w) => {
      if (!label) return null;
      // месяц метки: первый день той же недели сетки
      const wDay = gridStart + w * 7 * 86400000;
      const m = new Date(wDay).getMonth();
      const a = monthAgg.get(m);
      if (!a || a.n === 0) return `${label}\n${t("Событий:")} 0`;
      const lines = [`${label}\n${t("Событий:")} ${a.n.toLocaleString(numberLocale)}`];
      if (a.error > 0) lines.push(`${t("Ошибка")}: ${a.error}`);
      if (a.warning > 0) lines.push(`${t("Внимание")}: ${a.warning}`);
      if (a.success > 0) lines.push(`${t("Успех")}: ${a.success}`);
      if (a.info > 0) lines.push(`${t("Сведения")}: ${a.info}`);
      return lines.join("\n");
    });
    return { cells, weeks, monthLabels, monthTips };
  }, [dayCache, mapYear, numberLocale]);

  /** Одинаковые записи (например, повторные запуски/очистки) сворачиваются в одну строку
      со счётчиком — журнал показывает суть происходящего, а не деревья повторов. */
  const grouped = useMemo(() => {
    interface Group { key: string; log: LogDTO; count: number; firstAt: number; lastAt: number }
    const map = new Map<string, Group>();
    for (const log of logs ?? []) {
      const key = `${log.category}|${log.severity}|${log.message}|${log.createdAt}`;
      const g = map.get(key);
      if (g) {
        g.count += 1;
        g.firstAt = Math.min(g.firstAt, log.createdAt);
        g.lastAt = Math.max(g.lastAt, log.createdAt);
      } else {
        map.set(key, { key, log, count: 1, firstAt: log.createdAt, lastAt: log.createdAt });
      }
    }
    return [...map.values()];
  }, [logs]);

  // сводка стабильна: считается по ПОЛНОМУ набору за период ретенции, а не по фильтру таблицы
  const stats = useMemo(() => {
    const list = heatLogs ?? [];
    const uniq = new Set<string>();
    let errors = 0;
    let warnings = 0;
    for (const l of list) {
      if (l.severity === "error") errors += 1;
      if (l.severity === "warning") warnings += 1;
      uniq.add(l.category + "|" + l.severity + "|" + l.message);
    }
    return { total: list.length, errors, warnings, unique: uniq.size };
  }, [heatLogs]);

  const clearLogs = async () => {
    setClearing(true);
    setClearOpen(false);
    try {
      const ok = await fetchJson("/api/logs", { method: "DELETE" });
      if (ok) {
        toast({ title: t("Журнал очищен"), description: t("Все записи удалены (кроме отметки об очистке)") });
        await load();
        await refresh();
      }
    } finally {
      setClearing(false);
    }
  };

  const exportLogs = async (format: "md" | "json") => {
    setExporting(format);
    try {
      const params = new URLSearchParams();
      const rp = rangeParams(range);
      if (rp.from) params.set("from", rp.from);
      if (rp.to) params.set("to", rp.to);
      params.set("format", format);
      window.open(`/api/logs/export?${params.toString()}`, "_blank");
      toast({ title: t("Экспорт {v1} готов", { v1: (format.toUpperCase()) }), description: t("Файл журнала открывается в новой вкладке") });
    } finally {
      setTimeout(() => setExporting(null), 800);
    }
  };

  return (
    // журнал растягивается на всю вкладку: фильтры сверху, список прокручивается внутри карточки
    <div className="flex h-full min-h-0 flex-col gap-4" data-testid="section-logs">
      <PageHeader
        id="logs-header"
        title={t("Журнал событий")}
        description={t("Что делал движок: очистки, архивация, индексация и ошибки. Записи хранятся ограниченный срок и выгружаются в файл.")}
        hint={t("Записи хранятся {v1} дн (настраивается в «Настройках»). Экспорт доступен в Markdown и JSON.", { v1: (state.settings.logRetentionDays) })}
        hintId="hint-logs-retention"
        actions={
          <>
            <Button id="btn-logs-export-md" variant="bare" size="sm" onClick={() => exportLogs("md")} className="gap-1.5">
              {exporting === "md" ? <Spinner className="h-3.5 w-3.5" /> : <FileDown className="h-3.5 w-3.5" />}
               MD </Button>
            <Button id="btn-logs-export-json" variant="bare" size="sm" onClick={() => exportLogs("json")} className="gap-1.5">
              {exporting === "json" ? <Spinner className="h-3.5 w-3.5" /> : <Braces className="h-3.5 w-3.5" />}
               JSON </Button>
            <Button id="btn-logs-clear" variant="bare" size="sm" className="gap-1.5 text-destructive hover:bg-destructive/10" onClick={() => setClearOpen(true)}>
              <Trash2 className="h-3.5 w-3.5" />
              {t("Очистить")}</Button>
          </>
        }
      />

      {/* панель фильтров */}
      <div className="flex flex-wrap items-center gap-2" id="logs-filters">
        <div className="flex items-center gap-1.5">
          <Segmented<LogRange>
            id="logs-range"
            ariaLabel={t("Период журнала")}
            value={range}
            onChange={setRange}
            options={[
              { value: "today", label: t("Сегодня") },
              { value: "week", label: t("7 дней") },
              { value: "month", label: t("30 дней") },
              { value: "all", label: t("Всё") },
            ]}
          />
          <InfoHint id="hint-logs-range" content={t("Период влияет только на таблицу событий; карта всегда показывает весь год.")} />
        </div>
        <CustomSelect id="logs-category" value={category} onChange={setCategory} options={CATEGORY_OPTIONS} ariaLabel={t("Категория")} className="w-44" compact />
        <CustomSelect id="logs-severity" value={severity} onChange={setSeverity} options={SEVERITY_OPTIONS} ariaLabel={t("Уровень")} className="w-36" compact />
      </div>

      {/* карта событий: год сразу, 7×53, тон — самый серьёзный уровень за день */}
      <Panel
        id="logs-heatmap"
        title={t("Карта событий")}
        hintId="hint-logs-heatmap"
        hint={t("События за год по дням. Цвет — самый серьёзный уровень за день, яркость — количество записей. Подробности — в подсказке при наведении.")}
        icon={<CalendarDays className="h-4 w-4 text-info" />}
        actions={yearOptions.length > 1 ? (
          <Segmented<string>
            id="logs-year-tab"
            ariaLabel={t("Год карты")}
            value={String(mapYear)}
            onChange={(v) => setMapYear(Number(v))}
            options={yearOptions.map((y) => ({ value: String(y), label: String(y) }))}
          />
        ) : undefined}
        bodyClassName="space-y-1.5 py-2.5"
      >
        <YearHeatmapGrid id="logs-heatmap-grid" cells={year.cells} weeks={year.weeks} monthLabels={year.monthLabels} monthTips={year.monthTips} onCellClick={(d) => setSelDay((prev) => (prev === d ? null : d))} activeDay={selDay} />
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 text-[10px] text-muted-foreground">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className="inline-flex items-center gap-1"><span className="h-2 w-2 rounded-[2px] bg-info" />{t("Сведения")}</span>
            <span className="inline-flex items-center gap-1"><span className="h-2 w-2 rounded-[2px] bg-success" />{t("Норма")}</span>
            <span className="inline-flex items-center gap-1"><span className="h-2 w-2 rounded-[2px] bg-warning" />{t("Внимание")}</span>
            <span className="inline-flex items-center gap-1"><span className="h-2 w-2 rounded-[2px] bg-destructive" />{t("Ошибка")}</span>
            <span className="inline-flex items-center gap-1"><span className="h-2 w-2 rounded-[2px] bg-muted" />{t("Нет данных")}</span>
          </div>
          <div id="logs-summary" className="flex flex-wrap items-center gap-x-3 gap-y-1 tabular-nums">
            <span>{t("Событий")}: <span className="font-semibold text-foreground">{stats.total}</span></span>
            <span>{t("Ошибок")}: <span className="font-semibold text-destructive">{stats.errors}</span></span>
            <span>{t("Предупреждений")}: <span className="font-semibold text-warning">{stats.warnings}</span></span>
            <span>{t("Уникальных")}: <span className="font-semibold text-foreground">{stats.unique}</span></span>
          </div>
        </div>
      </Panel>

      {/* список — занимает всё пространство до нижнего статус-бара */}
      <Panel id="logs-list" testId="logs-list" className="flex min-h-0 flex-1 flex-col" bodyClassName="flex min-h-0 flex-1 flex-col p-0">
        {logs === null ? (
          <div className="flex items-center justify-center py-16">
            <Spinner className="h-5 w-5 text-muted-foreground" />
          </div>
        ) : logs.length === 0 ? (
          <EmptyState
            id="logs-empty"
            icon={<ScrollText className="h-5 w-5" />}
            title={t("Записей за выбранный период нет")}
            description={t("Попробуйте расширить период (кнопка «Всё») или снять фильтры категории и уровня.")}
            className="m-4 border-none py-8"
          />
        ) : (
          <DataTable
            id="logs-table"
            testId="logs-table"
            scrollClassName="app-scroll h-full"
            minWidth="min-w-[40rem]"
            head={
              <tr>
                <Th className="w-16">{t("Время")}</Th>
                <Th className="w-28">{t("Категория")}</Th>
                <Th>{t("Событие")}</Th>
                <Th className="w-8" />
              </tr>
            }
            rows={
              <>
                {grouped.map((g) => {
                  const log = g.log;
                  const on = expanded === g.key;
                  return (
                    <Fragment key={g.key}>
                      <tr
                        id={`log-row-${log.id}`}
                        data-testid="log-row"
                        onClick={() => {
                          // без деталей и без повторов разворачивать нечего (просьба пользователя)
                          if (!log.details) return; // (@906) без деталей строка не раскрывается
                          setExpanded(on ? null : g.key);
                        }}
                        aria-expanded={on}
                        className={cn(
                          "border-b border-border transition-colors",
                          log.details && "cursor-pointer hover:bg-accent/40",
                          on && "bg-accent/30",
                        )}
                      >
                        <td
                          className="whitespace-nowrap px-3 py-2 pl-4 font-mono text-[11px] text-muted-foreground tabular-nums"
                          style={{ boxShadow: `inset 3px 0 0 ${SEV_STRIPE[log.severity] ?? "var(--muted)"}` }}
                        >
                          <div>{fmtTime(log.createdAt)}</div>
                          <div className="text-[10px] leading-none text-muted-foreground/70 tabular-nums">
                            {new Date(log.createdAt).toLocaleDateString(numberLocale, { day: "2-digit", month: "2-digit" })}
                          </div>
                        </td>
                        <td className="truncate px-2 py-2 text-xs text-muted-foreground">
                          {CAT_META[log.category]?.label ?? log.category}
                        </td>
                        <td className="w-full max-w-0 px-3 py-2 text-xs">
                          <span className="flex items-center gap-1.5">
                            <span className="block truncate">{log.message}</span>
                            {g.count > 1 && (
                              <span
                                id={`log-count-${log.id}`}
                                className="shrink-0 rounded-full bg-muted px-1.5 py-0.5 text-[10px] font-medium leading-none tabular-nums text-muted-foreground"
                              >
                                ×{g.count}
                              </span>
                            )}
                          </span>
                        </td>
                        <td className="px-2 py-2 text-muted-foreground">
                          {log.details && <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", on && "rotate-180")} />}
                        </td>
                      </tr>
                      {on && (
                        <tr id={`log-details-${log.id}`}>
                          <td colSpan={4} className="border-b border-border bg-muted/20 px-4 py-3">
                            {g.count > 1 && (
                              <div className="mb-2 text-[11px] text-muted-foreground" id={`log-repeat-${log.id}`}>
                                {t("Повторов")}: <span className="font-semibold text-foreground">{g.count}</span> · {fmtDateTime(g.firstAt)} — {fmtDateTime(g.lastAt)}
                              </div>
                            )}
                            {log.details && <LogDetails details={log.details} />}
                            <div className="mt-2 font-mono text-[10px] text-muted-foreground/60">
                              {new Date(log.createdAt).toLocaleString(numberLocale)}  · {log.category}  · {log.severity}
                            </div>
                          </td>
                        </tr>
                      )}
                    </Fragment>
                  );
                })}
              </>
            }
          />
        )}
      </Panel>

      {clearOpen && (
        <ConfirmOverlay
          id="confirm-logs-clear"
          title={t("Очистить журнал?")}
          body={t("Будут удалены все записи, включая историю за прошлые дни. Действие необратимо — перед очисткой при необходимости сделайте экспорт MD/JSON.")}
          confirmLabel={t("Очистить")}
          onCancel={() => setClearOpen(false)}
          onConfirm={clearLogs}
        />
      )}
    </div>
  );
}
