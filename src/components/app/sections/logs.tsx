"use client";

import { t, plural, numberLocale , lazy } from "@/lib/i18n";

import { Fragment, useCallback, useEffect, useMemo, useState } from "react";
import { Braces, CalendarDays, ChevronDown, FileDown, RefreshCw, ScrollText, Search, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { fmtBytes, fmtTime } from "@/lib/format";
import { fetchJson } from "@/lib/client-api";
import { CustomSelect, Segmented } from "../custom-select";
import { MonthHeatmapGrid, type MonthCell } from "./heatmap";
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
  "net-temp": (() => t("Временные папки ресурса")),
  "net-cache": (() => t("Кэш превью NAS")),
});

interface DetailRow {
  label: string;
  value: string;
  mono?: boolean;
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

/** Разобрать details в читаемые строки; не-JSON или пустой объект — null (показываем как есть). */
function parseDetails(details: string): DetailRow[] | null {
  let obj: unknown;
  try {
    obj = JSON.parse(details);
  } catch {
    return null;
  }
  if (obj === null || typeof obj !== "object" || Array.isArray(obj)) return null;
  const rows = Object.entries(obj as Record<string, unknown>).map(([k, v]) => humanRow(k, v));
  return rows.length ? rows : null;
}

function LogDetails({ details }: { details: string }) {
  const rows = useMemo(() => parseDetails(details), [details]);
  if (!rows) {
    return (
      <pre className="app-scroll max-h-52 overflow-auto whitespace-pre-wrap break-all rounded-lg bg-muted/50 p-3 font-mono text-[11px] leading-relaxed text-foreground/80">
        {details}
      </pre>
    );
  }
  return (
    <div className="flex flex-wrap items-stretch gap-2" data-testid="log-details-rows">
      {rows.map((r) => (
        <div key={r.label} className="max-w-full rounded-lg border border-border bg-muted/40 px-3 py-1.5 text-xs">
          <span className="text-muted-foreground">{r.label}:{" "}</span>
          <span className={cn("font-medium text-foreground", r.mono && "break-all font-mono text-[11px]")}>{r.value}</span>
        </div>
      ))}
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

export function LogsSection({ state, refresh }: LogsSectionProps) {
  const [logs, setLogs] = useState<LogDTO[] | null>(null);
  const [range, setRange] = useState<LogRange>("today");
  const [category, setCategory] = useState("all");
  const [severity, setSeverity] = useState("all");
  const [q, setQ] = useState("");
  const [qDebounced, setQDebounced] = useState("");
  const [expanded, setExpanded] = useState<string | null>(null);
  const [clearOpen, setClearOpen] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [updatedAt, setUpdatedAt] = useState<number>(Date.now());
  const [exporting, setExporting] = useState<string | null>(null);

  useEffect(() => {
    const t = setTimeout(() => setQDebounced(q), 350);
    return () => clearTimeout(t);
  }, [q]);

  const query = useMemo(() => {
    const p = new URLSearchParams();
    const rp = rangeParams(range);
    if (rp.from) p.set("from", rp.from);
    if (rp.to) p.set("to", rp.to);
    if (category !== "all") p.set("category", category);
    if (severity !== "all") p.set("severity", severity);
    if (qDebounced) p.set("q", qDebounced);
    p.set("limit", "300");
    return p.toString();
  }, [range, category, severity, qDebounced]);

  const load = useCallback(async () => {
    const data = await fetchJson<{ logs: LogDTO[] }>(`/api/logs?${query}`);
    if (data) {
      setLogs(data.logs);
      setUpdatedAt(Date.now());
    }
  }, [query]);

  useEffect(() => {
    load();
    const t = setInterval(load, 15000);
    return () => clearInterval(t);
  }, [load]);

  // месячная карта событий: отдельный запрос на 30 дней — не зависит от фильтров списка
  const [heatLogs, setHeatLogs] = useState<LogDTO[] | null>(null);
  const loadHeat = useCallback(async () => {
    const from = String(Date.now() - 29 * 86400000);
    const data = await fetchJson<{ logs: LogDTO[] }>(`/api/logs?from=${from}&limit=500`);
    if (data) setHeatLogs(data.logs);
  }, []);

  useEffect(() => {
    loadHeat();
    const t = setInterval(loadHeat, 15000);
    return () => clearInterval(t);
  }, [loadHeat]);

  const month = useMemo(() => {
    const nowMs = Date.now();
    const today = new Date();
    today.setHours(0, 0, 0, 0);
    const start0 = today.getTime() - 29 * 86400000; // первый из 30 дней (сегодня — последний)
    const buckets = new Map<number, { n: number; error: number; warning: number; success: number; info: number }>();
    for (const log of heatLogs ?? []) {
      if (log.createdAt < start0 || log.createdAt > nowMs) continue;
      const d = new Date(log.createdAt);
      const dayStart = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
      const b = buckets.get(dayStart) ?? { n: 0, error: 0, warning: 0, success: 0, info: 0 };
      b.n += 1;
      if (log.severity in b) (b as unknown as Record<string, number>)[log.severity] += 1;
      buckets.set(dayStart, b);
    }
    const max = Math.max(1, ...[...buckets.values()].map((b) => b.n));
    // сетка выравнивается по понедельнику, как карта контрибуций GitHub
    const dow = (new Date(start0).getDay() + 6) % 7;
    const gridStart = start0 - dow * 86400000;
    const weeks = Math.ceil((30 + dow) / 7);
    const cells: (MonthCell | null)[] = [];
    const monthLabels: (string | null)[] = Array.from({ length: weeks }, () => null);
    let lastMonth = -1;
    for (let i = 0; i < weeks * 7; i++) {
      const dayMs = gridStart + i * 86400000;
      const d = new Date(dayMs);
      if (dayMs >= start0 && d.getMonth() !== lastMonth) {
        monthLabels[Math.floor(i / 7)] = d.toLocaleDateString(numberLocale, { month: "short" });
        lastMonth = d.getMonth();
      }
      if (dayMs < start0 || dayMs > today.getTime()) { cells.push(null); continue; }
      const b = buckets.get(dayMs);
      const tone: MonthCell["tone"] = !b || b.n === 0 ? "muted" : b.error > 0 ? "danger" : b.warning > 0 ? "warning" : b.success > 0 ? "success" : "info";
      const when = d.toLocaleDateString(numberLocale);
      const label = !b || b.n === 0
        ? `${when} — ${t("Нет данных")}`
        : `${when} — ${t("событий:")} ${b.n}` + (b.error ? ` · ${t("Ошибка")}: ${b.error}` : "") + (b.warning ? ` · ${t("Внимание")}: ${b.warning}` : "");
      cells.push({ day: when, label, tone, intensity: b ? b.n / max : 0 });
    }
    return { cells, weeks, monthLabels };
  }, [heatLogs, numberLocale]);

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
            <Button id="btn-logs-export-md" variant="outline" size="sm" onClick={() => exportLogs("md")} className="gap-1.5">
              {exporting === "md" ? <Spinner className="h-3.5 w-3.5" /> : <FileDown className="h-3.5 w-3.5" />}
               MD </Button>
            <Button id="btn-logs-export-json" variant="outline" size="sm" onClick={() => exportLogs("json")} className="gap-1.5">
              {exporting === "json" ? <Spinner className="h-3.5 w-3.5" /> : <Braces className="h-3.5 w-3.5" />}
               JSON </Button>
            <Button id="btn-logs-clear" variant="outline" size="sm" className="gap-1.5 border-destructive/40 text-destructive hover:bg-destructive/10" onClick={() => setClearOpen(true)}>
              <Trash2 className="h-3.5 w-3.5" />
              {t("Очистить")}</Button>
          </>
        }
      />

      {/* панель фильтров */}
      <div className="flex flex-wrap items-center gap-2" id="logs-filters">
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
        <CustomSelect id="logs-category" value={category} onChange={setCategory} options={CATEGORY_OPTIONS} ariaLabel={t("Категория")} className="w-44" compact />
        <CustomSelect id="logs-severity" value={severity} onChange={setSeverity} options={SEVERITY_OPTIONS} ariaLabel={t("Уровень")} className="w-36" compact />
        <div className="relative min-w-44 flex-1 sm:max-w-xs">
          <Search className="absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
          <Input id="logs-search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("Поиск по тексту…")} className="h-8 pl-8 text-xs" aria-label={t("Поиск в журнале")} />
        </div>
        <Button id="btn-logs-refresh" variant="ghost" size="sm" onClick={load} aria-label={t("Обновить журнал")}>
          <RefreshCw className="h-3.5 w-3.5" />
        </Button>
        <span
          className="ml-auto shrink-0 tabular-nums text-[11px] text-muted-foreground"
          title={t("автообновление 15 с · ретенция {n} дн", { n: state.settings.logRetentionDays })}
        >
          {t("Показано")}{" "}{logs?.length ?? 0} {t("записей")}
        </span>
      </div>

      {/* карта событий: последний месяц по дням, тон — самый серьёзный уровень за день */}
      <Panel
        id="logs-heatmap"
        title={t("Карта событий")}
        hintId="hint-logs-heatmap"
        hint={t("События за последние 30 дней по дням. Цвет — самый серьёзный уровень за день, яркость — количество записей.")}
        icon={<CalendarDays className="h-4 w-4 text-info" />}
        bodyClassName="space-y-2"
      >
        <MonthHeatmapGrid id="logs-heatmap-grid" cells={month.cells} weeks={month.weeks} monthLabels={month.monthLabels} />
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[10px] text-muted-foreground">
          <span className="inline-flex items-center gap-1"><span className="h-2 w-2 rounded-[2px] bg-info" />{t("Сведения")}</span>
          <span className="inline-flex items-center gap-1"><span className="h-2 w-2 rounded-[2px] bg-success" />{t("Норма")}</span>
          <span className="inline-flex items-center gap-1"><span className="h-2 w-2 rounded-[2px] bg-warning" />{t("Внимание")}</span>
          <span className="inline-flex items-center gap-1"><span className="h-2 w-2 rounded-[2px] bg-destructive" />{t("Ошибка")}</span>
          <span className="inline-flex items-center gap-1"><span className="h-2 w-2 rounded-[2px] bg-muted" />{t("Нет данных")}</span>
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
                {logs.map((log) => (
                  <Fragment key={log.id}>
                    <tr
                      id={`log-row-${log.id}`}
                      data-testid="log-row"
                      onClick={() => setExpanded(expanded === log.id ? null : log.id)}
                      aria-expanded={expanded === log.id}
                      className={cn("cursor-pointer border-b border-border transition-colors hover:bg-accent/40", expanded === log.id && "bg-accent/30")}
                    >
                      <td
                        className="whitespace-nowrap px-3 py-2 pl-4 font-mono text-[11px] text-muted-foreground tabular-nums"
                        style={{ boxShadow: `inset 3px 0 0 ${SEV_STRIPE[log.severity] ?? "var(--muted)"}` }}
                       
                      >
                        {fmtTime(log.createdAt)}
                      </td>
                      <td className="truncate px-2 py-2 text-xs text-muted-foreground">
                        {CAT_META[log.category]?.label ?? log.category}
                      </td>
                      <td className="w-full max-w-0 px-3 py-2 text-xs">
                        <span className="block truncate">{log.message}</span>
                      </td>
                      <td className="px-2 py-2 text-muted-foreground">
                        {log.details && <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", expanded === log.id && "rotate-180")} />}
                      </td>
                    </tr>
                    {expanded === log.id && (
                      <tr id={`log-details-${log.id}`}>
                        <td colSpan={4} className="border-b border-border bg-muted/20 px-4 py-3">
                          {log.details ? (
                            <LogDetails details={log.details} />
                          ) : (
                            <div className="text-xs text-muted-foreground">{t("Дополнительных данных нет")}</div>
                          )}
                          <div className="mt-2 font-mono text-[10px] text-muted-foreground/60">
                            {new Date(log.createdAt).toLocaleString(numberLocale)}  · {log.category}  · {log.severity}
                          </div>
                        </td>
                      </tr>
                    )}
                  </Fragment>
                ))}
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
