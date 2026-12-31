"use client";

// Секция «Очистка»: выбор дисков, умный поиск мусора, дубликаты,
// окно результата с подтверждениями.

import { t, plural, numberLocale } from "@/lib/i18n";

import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown, Copy, EyeOff, Network, RotateCcw, Search, SlidersHorizontal, Sparkles, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { fmtBytes, fmtDateTime } from "@/lib/format";
import { fetchJson, fetchJsonOk } from "@/lib/client-api";
import { Badge, ConfirmOverlay, Dialog, DiskIcon, ErrorState, PageHeader, ProgressBar, Spinner, SwitchRow } from "../../ui-kit";
import { CleanRing } from "./clean-ring";
import { CustomTooltip } from "../../custom-tooltip";
import { LoadingOverlay } from "../../loading-overlay";
import type { CleanupCatResult, DiskJunkDTO, DupScanResponse, JunkFileDTO, JunkScanResponse, Phase, ScanResponse } from "./types";
import type { JunkCategoryResult } from "@/lib/types";
import type { StateDTO } from "@/lib/types";
/** Имя файла без каталога — для колонки «Название» в таблице. */
function baseName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || path;
}

interface CleanupSectionProps {
  state: StateDTO;
  refresh: () => Promise<void>;
  selectedDiskId: string | null;
}
export function CleanupSection({ state, refresh, selectedDiskId }: CleanupSectionProps) {
  const [disks, setDisks] = useState<string[]>([]);
  // дубликаты — дополнительная опция, по умолчанию выключены
  const [withDup, setWithDup] = useState(false);
  // алгоритмы поиска мусора на дисках (как у телефонных «чистильщиков»)
  const [junkBig, setJunkBig] = useState(true);
  const [junkOld, setJunkOld] = useState(true);
  const [junkKnown, setJunkKnown] = useState(true);
  const [dupMinMb, setDupMinMb] = useState(50);
  // панель параметров поиска: по умолчанию свёрнута, раскрывается по кнопке в шапке
  const [optsOpen, setOptsOpen] = useState(false);

  const [scan, setScan] = useState<ScanResponse | null>(null);
  const [checked, setChecked] = useState<Record<string, boolean>>({});
  const [dup, setDup] = useState<DupScanResponse | null>(null);
  const [dupChecked, setDupChecked] = useState<Record<string, boolean>>({});
  const [ignoredPaths, setIgnoredPaths] = useState<string[]>([]);

  const [scanning, setScanning] = useState(false);
  const [dupSearching, setDupSearching] = useState(false);
  const [phase, setPhase] = useState<Phase>("list");
  const [result, setResult] = useState<{ bytes: number; files: number; failed: number; target: number; cats: CleanupCatResult[] } | null>(null);
  const [confirm, setConfirm] = useState<"junk" | "junk-del" | "junk-del-permanent" | "dup" | null>(null);
  // умный поиск мусора на дисках: три корзины на диск
  const [junk, setJunk] = useState<DiskJunkDTO[] | null>(null);
  const [netCats, setNetCats] = useState<JunkCategoryResult[]>([]);
  const [bucketSel, setBucketSel] = useState<Set<string>>(new Set());
  const [fileSel, setFileSel] = useState<Set<string>>(new Set());
  const [openBuckets, setOpenBuckets] = useState<Set<string>>(new Set());
  const [deleting, setDeleting] = useState(false);
  // живой процент проверки/очистки — в центре кольца (опрос /api/cleanup/progress)
  const [scanError, setScanError] = useState<string | null>(null);
  const [progress, setProgress] = useState<{ percent: number; label: string; files: number } | null>(null);

  /** Опрос прогресса задачи; scale — доля пути, которую занимает этот этап (дубликаты ищутся параллельно).
      Запросы не накладываются: пока предыдущий не вернулся, тик пропускается. */
  const pollProgress = (jobId: string, scale = 1) => {
    let inFlight = false;
    const poll = async () => {
      if (inFlight) return;
      inFlight = true;
      try {
        const p = await fetchJsonOk<{ step?: number; total?: number; percent?: number; files?: number; bytes?: number; label?: string }>(`/api/cleanup/progress?id=${jobId}`);
        if (p && typeof p.step === "number" && typeof p.total === "number" && p.total > 0) {
          const raw = typeof p.percent === "number" ? p.percent : (p.step / p.total) * 100;
          const next = Math.min(99, Math.round(raw * scale));
          setProgress((prev) => ({ percent: Math.max(prev?.percent ?? 0, next), label: p.label ?? "", files: p.files ?? 0 }));
        }
      } catch {
        /* служба перезапускается — следующий тик догонит */
      } finally {
        inFlight = false;
      }
    };
    void poll();
    return setInterval(() => void poll(), 400);
  };

  // по умолчанию выбран только системный диск
  useEffect(() => {
    const sys = state.disks.find((d) => d.isSystem) ?? state.disks[0];
    const preset = selectedDiskId ?? sys?.id ?? "";
    if (preset) setDisks((prev) => (prev.length ? prev : [preset]));
  }, [state.disks, selectedDiskId]);

  const network = state.disks.filter((d) => d.kind === "network" && disks.includes(d.id));

  const resetModal = () => {
    setScan(null);
    setScanError(null);
    setChecked({});
    setDup(null);
    setDupChecked({});
    setJunk(null);
    setNetCats([]);
    setBucketSel(new Set());
    setFileSel(new Set());
    setOpenBuckets(new Set());
    setPhase("list");
    setResult(null);
    setConfirm(null);
  };

  const changeDisks = (v: string[]) => {
    setDisks(v);
    resetModal();
  };

  /** Файлы, помеченные «не удалять и не показывать в следующих сканах». */
  const loadIgnored = useCallback(async () => {
    const r = await fetchJsonOk<{ paths?: string[] }>("/api/duplicates/ignored");
    setIgnoredPaths(r?.paths ?? []);
  }, []);

  const ignoreDuplicate = async (path: string) => {
    const r = await fetchJson<{ ok?: boolean }>("/api/duplicates/ignore", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ paths: [path] }),
    });
    if (!r) return;
    setIgnoredPaths((prev) => [...prev, path]);
    setDupChecked((prev) => {
      const next = { ...prev };
      delete next[path];
      return next;
    });
    setDup((prev) => {
      if (!prev) return prev;
      const groups = prev.groups
        .map((g) => {
          const files = g.files.filter((f) => f.path !== path);
          const wasted = Math.max(0, files.reduce((a, f) => a + f.size, 0) - Math.max(0, ...files.map((f) => f.size)));
          return { ...g, files, wastedBytes: wasted };
        })
        .filter((g) => g.files.length >= 2);
      return { ...prev, groups, totalWasted: groups.reduce((a, g) => a + g.wastedBytes, 0) };
    });
    toast({ title: t("Файл исключён из сканирования") });
  };

  const unignoreDuplicate = async (path: string) => {
    const r = await fetchJson<{ ok?: boolean }>("/api/duplicates/unignore", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ paths: [path] }),
    });
    if (!r) return;
    setIgnoredPaths((prev) => prev.filter((p) => p !== path));
  };

  /** Проверка выбранных дисков: умный поиск мусора на томах + дубликаты по желанию. */
  const proceedDisks = useCallback(
    async (ids?: string[]) => {
      const target = ids && ids.length ? ids : disks;
      if (target.length === 0) return;
      resetModal();
      setScanning(true);
      setProgress({ percent: 0, label: "", files: 0 });
      if (withDup) setDupSearching(true);
      let iv: ReturnType<typeof setInterval> | undefined;
      let dupCreep: ReturnType<typeof setInterval> | undefined;
      let ok = false;
      try {
        const jobId = crypto.randomUUID();
        // при включённых дубликатах поиск мусора — примерно 70% общего пути
        iv = pollProgress(jobId, withDup ? 0.7 : 1);
        const junkJob = fetchJson<JunkScanResponse>("/api/cleanup/scan", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskIds: target, scope: "disks", jobId }),
        });
        const dupJob = withDup
          ? fetchJson<DupScanResponse>("/api/duplicates/scan", {
              method: "POST",
              headers: { "Content-Type": "application/json" },
              body: JSON.stringify({ diskIds: target, minSizeMb: dupMinMb, path: "" }),
            })
          : Promise.resolve(null);
        const j = await junkJob;
        if (j) {
          ok = true;
          setJunk(j.junk ?? []);
          const net = j.categories ?? [];
          setNetCats(net);
          setChecked(Object.fromEntries(net.filter((c) => c.bytes > 0 && c.available).map((c) => [c.categoryId, true])));
        }
        // пока идёт поиск дубликатов, плавно добиваем 70 → 99 %, чтобы кольцо не замирало
        if (withDup) {
          const dupStart = Date.now();
          dupCreep = setInterval(() => {
            const k = Math.min(1, (Date.now() - dupStart) / 30000);
            const target = Math.min(99, Math.round(70 + 29 * (1 - Math.pow(1 - k, 3))));
            setProgress((prev) => (prev ? { ...prev, percent: Math.max(prev.percent, target) } : prev));
          }, 400);
        }
        const d = await dupJob;
        if (dupCreep) clearInterval(dupCreep);
        if (d && d.groups) {
          setDup(d);
          // по умолчанию помечаем все копии, кроме самой свежей в группе
          const initial: Record<string, boolean> = {};
          for (const g of d.groups) {
            const newest = Math.max(...g.files.map((f) => f.modifiedAt));
            for (const f of g.files) initial[f.path] = f.modifiedAt !== newest;
          }
          setDupChecked(initial);
        }
        void loadIgnored();
      } finally {
        if (iv) clearInterval(iv);
        if (dupCreep) clearInterval(dupCreep);
        if (ok) {
          setProgress({ percent: 100, label: "", files: 0 });
          await new Promise((r) => setTimeout(r, 650));
        }
        setProgress(null);
        setScanning(false);
        setDupSearching(false);
      }
    },
    [disks, withDup, dupMinMb, loadIgnored],
  );

  /** Системный мусор: отдельная проверка, диски не участвуют. */
  const proceedSystem = useCallback(async () => {
    resetModal();
    const started = Date.now();
    setScanning(true);
    setProgress({ percent: 0, label: "", files: 0 });
    let iv: ReturnType<typeof setInterval> | undefined;
    let ok = false;
    try {
      const jobId = crypto.randomUUID();
      iv = pollProgress(jobId);
      const j = await fetchJson<ScanResponse & { error?: string }>("/api/cleanup/scan", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ scope: "system", jobId }),
      });
      if (j?.error) {
        setScanError(j.error);
      } else if (j && Array.isArray(j.categories)) {
        ok = true;
        setScan(j);
        setChecked(Object.fromEntries(j.categories.filter((c) => c.bytes > 0 && c.available).map((c) => [c.categoryId, true])));
      } else {
        setScanError(t("Движок не ответил — попробуйте ещё раз"));
      }
    } catch {
      setScanError(t("Движок не ответил — попробуйте ещё раз"));
    } finally {
      // на 100 % короткая задержка, чтобы кольцо успело дойти до конца, затем результат
      if (iv) clearInterval(iv);
      if (ok) {
        setProgress({ percent: 100, label: "", files: 0 });
        await new Promise((r) => setTimeout(r, Math.max(650, 700 - (Date.now() - started))));
      }
      setProgress(null);
      setScanning(false);
    }
  }, []);

  const totalScannedBytes = scan?.categories.reduce((a, c) => a + (checked[c.categoryId] ? c.bytes : 0), 0) ?? 0;
  const maxBytes = Math.max(0, ...(scan?.categories.map((c) => c.bytes) ?? [0]));

  const dupSelected = useMemo(() => {
    if (!dup) return { paths: [] as string[], bytes: 0 };
    const paths: string[] = [];
    let bytes = 0;
    for (const g of dup.groups) {
      for (const f of g.files) {
        if (dupChecked[f.path]) {
          paths.push(f.path);
          bytes += f.size;
        }
      }
    }
    return { paths, bytes };
  }, [dup, dupChecked]);

  /** Выбранные корзины мусора: пути по дискам и объём. */
  const junkSelection = useMemo(() => {
    const byDisk = new Map<string, string[]>();
    const seen = new Set<string>();
    let count = 0;
    let bytes = 0;
    const add = (diskId: string, f: JunkFileDTO) => {
      if (seen.has(f.p)) return;
      seen.add(f.p);
      const list = byDisk.get(diskId) ?? [];
      list.push(f.p);
      byDisk.set(diskId, list);
      count += 1;
      bytes += f.s;
    };
    for (const j of junk ?? []) {
      const buckets: [string, JunkFileDTO[]][] = [
        ...(junkBig ? [["big", j.big] as [string, JunkFileDTO[]]] : []),
        ...(junkOld ? [["old", j.old] as [string, JunkFileDTO[]]] : []),
        ...(junkKnown ? [["known", j.known] as [string, JunkFileDTO[]]] : []),
      ];
      for (const [bucket, files] of buckets) {
        const key = `${j.diskId}:${bucket}`;
        if (bucketSel.has(key)) {
          files.forEach((f) => add(j.diskId, f));
        } else {
          // группа не отмечена целиком — можно выбрать отдельные файлы
          files.forEach((f) => { if (fileSel.has(f.p)) add(j.diskId, f); });
        }
      }
    }
    return { paths: [...seen], byDisk, count, bytes };
  }, [junk, bucketSel, fileSel, junkBig, junkOld, junkKnown]);

  /** Все корзины умного поиска — для «выбрать все группы» и раскрытия. */
  const allBucketKeys = useMemo(() => {
    const keys: string[] = [];
    for (const j of junk ?? []) {
      if (junkBig && j.big.length) keys.push(`${j.diskId}:big`);
      if (junkOld && j.old.length) keys.push(`${j.diskId}:old`);
      if (junkKnown && j.known.length) keys.push(`${j.diskId}:known`);
    }
    return keys;
  }, [junk, junkBig, junkOld, junkKnown]);

  const netCatSel = useMemo(() => {
    const on = netCats.filter((c) => checked[c.categoryId]);
    return { ids: on.map((c) => c.categoryId), bytes: on.reduce((a, c) => a + c.bytes, 0) };
  }, [netCats, checked]);

  /** Удалить выбранный мусор с дисков: всегда в корзину — восстановимо. */
  const deleteJunk = async (permanent = false) => {
    setConfirm(null);
    setDeleting(true);
    try {
      let deleted = 0;
      let freed = 0;
      // удаление идёт по дискам на клиенте — процент считаем локально
      const totalSteps = junkSelection.byDisk.size + (netCatSel.ids.length ? 1 : 0);
      let step = 0;
      for (const [diskId, paths] of junkSelection.byDisk) {
        const res = await fetchJson<{ deleted?: number; freedBytes?: number }>("/api/space/delete", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskId, paths, mode: permanent ? "permanent" : "recycle" }),
        });
        deleted += res?.deleted ?? 0;
        freed += res?.freedBytes ?? 0;
        step += 1;
        setProgress({ percent: Math.min(99, Math.round((step / totalSteps) * 100)), label: state.disks.find((d) => d.id === diskId)?.code?.toUpperCase() ?? "", files: 0 });
      }
      if (netCatSel.ids.length) {
        const netDiskIds = state.disks.filter((d) => d.kind === "network").map((d) => d.id);
        const res = await fetchJson<{ freedBytes?: number; filesTotal?: number }>("/api/cleanup/run", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskIds: netDiskIds, categories: netCatSel.ids }),
        });
        deleted += res?.filesTotal ?? 0;
        freed += res?.freedBytes ?? 0;
        step += 1;
        setProgress({ percent: Math.min(99, Math.round((step / totalSteps) * 100)), label: t("Сетевые ресурсы"), files: 0 });
      }
      toast({ title: t("Удалено {v1} ({v2})", { v1: deleted.toLocaleString(numberLocale), v2: fmtBytes(freed) }), description: permanent ? t("Файлы удалены безвозвратно") : t("Файлы можно восстановить из корзины") });
      resetModal();
      await refresh();
    } finally {
      setProgress(null);
      setDeleting(false);
    }
  };

  const runCleanup = async () => {
    const cats = Object.entries(checked).filter(([, v]) => v).map(([k]) => k);
    if (cats.length === 0) return;
    setConfirm(null);
    setPhase("cleaning");
    setProgress({ percent: 0, label: "", files: 0 });
    let iv: ReturnType<typeof setInterval> | undefined;
    try {
      const jobId = crypto.randomUUID();
      iv = pollProgress(jobId);
      const data = await fetchJson<{
        freedBytes: number;
        filesTotal: number;
        filesFailed?: number;
        categories?: { id: string; label: string; bytes: number; files: number; filesFailed?: number }[];
      }>("/api/cleanup/run", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ diskIds: disks, categories: cats, jobId }),
      });
      if (data) {
        setResult({
          bytes: data.freedBytes,
          files: data.filesTotal,
          failed: data.filesFailed ?? 0,
          target: totalScannedBytes,
          cats: (data.categories ?? []).map((c) => ({ label: c.label, bytes: c.bytes, files: c.files, filesFailed: c.filesFailed ?? 0 })),
        });
        if (iv) clearInterval(iv);
        setProgress({ percent: 100, label: "", files: 0 });
        await new Promise((r) => setTimeout(r, 650));
        setPhase("cleaned");
        await refresh();
      } else {
        setPhase("list");
      }
    } catch {
      setPhase("list");
    } finally {
      if (iv) clearInterval(iv);
      setProgress(null);
    }
  };

  const deleteDuplicates = async () => {
    setConfirm(null);
    setPhase("dupdeleting");
    setProgress({ percent: 0, label: "", files: 0 });
    let iv: ReturnType<typeof setInterval> | undefined;
    try {
      const jobId = crypto.randomUUID();
      iv = pollProgress(jobId);
      const data = await fetchJson<{ freedBytes: number; deleted: number }>("/api/duplicates/delete", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ diskIds: disks, paths: dupSelected.paths, bytes: dupSelected.bytes, jobId }),
      });
      if (data) {
        setResult({ bytes: data.freedBytes, files: data.deleted, failed: 0, target: dupSelected.bytes, cats: [] });
        if (iv) clearInterval(iv);
        setProgress({ percent: 100, label: "", files: 0 });
        await new Promise((r) => setTimeout(r, 650));
        setPhase("dupdeleted");
        await refresh();
      } else {
        setPhase("list");
      }
    } catch {
      setPhase("list");
    } finally {
      if (iv) clearInterval(iv);
      setProgress(null);
    }
  };

  const finishResult = () => {
    resetModal();
    if (scan) setScan(null);
  };

  const modalOpen = scan !== null || junk !== null || scanError !== null || scanning || dup !== null;
  const loadingInitial = !scan && !dup && !scanError && (scanning || dupSearching);
  const busy = phase === "cleaning" || phase === "dupdeleting" || deleting;
  return (
    <div className="space-y-4" data-testid="section-cleanup">
      <PageHeader
        id="cleanup-header"
        title={t("Очистка")}
        description={t("Проверьте диски: программа найдёт мусор (корзина, временные файлы, кэши), а по желанию — и дубликаты. Перед удалением всегда показывается подтверждение.")}
        actions={
          <>
            <Button
              id="btn-junk-scan-system"
              variant="bare"
              size="sm"
              className="gap-1.5"
              onClick={() => void proceedSystem()}
              disabled={scanning}
              aria-label={t("Системный мусор: временные файлы, кэши, старые загрузки и корзина — один на весь компьютер, диски не участвуют")}
            >
              {scanning ? <Spinner className="h-3.5 w-3.5" /> : <Sparkles className="h-3.5 w-3.5" />}
              {t("Системный мусор")}
            </Button>
            <Button
              id="btn-junk-scan"
              variant="bare"
              size="sm"
              className="gap-1.5"
              onClick={() => void proceedDisks()}
              disabled={scanning || disks.length === 0}
              aria-label={t("Умный поиск мусора на выбранных дисках: крупные файлы, старые файлы и известный мусор. Игры, система и Program Files не трогаются. Дубликаты — отдельной опцией ниже.")}
            >
              {scanning ? <Spinner className="h-3.5 w-3.5" /> : <Search className="h-3.5 w-3.5" />}
              {scanning ? t("Проверяем…") : t("Проверить диски")}
            </Button>
          </>
        }
      />

      {/* панель-обёртка убрана по просьбе пользователя; кнопка сканирования переехала в статус-бар */}
      <div className="space-y-3">
          {/* параметры поиска: сворачиваемая панель с двумя смысловыми блоками —
              что искать (алгоритмы мусора) и дубликаты; в шапке краткая сводка */}
          <div className="overflow-hidden rounded-xl border border-border bg-card" id="dup-options">
            <button
              type="button"
              id="dup-options-toggle"
              aria-expanded={optsOpen}
              onClick={() => setOptsOpen((v) => !v)}
              className="flex w-full items-center gap-3 bg-gradient-to-r from-info/[0.07] via-transparent to-transparent px-3.5 py-3 text-left transition-colors hover:bg-accent/30"
            >
              <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-info/20 bg-info/10">
                <SlidersHorizontal className="h-4 w-4 text-info" />
              </span>
              <span className="min-w-0 flex-1">
                <span className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-semibold">{t("Параметры поиска")}</span>
                  <span className="rounded-full border border-border bg-background/60 px-2 py-0.5 text-[10px] font-medium text-muted-foreground tabular-nums">
                    {[junkBig, junkOld, junkKnown, withDup].filter(Boolean).length} / 4
                  </span>
                </span>
                <span className="mt-0.5 block truncate text-[11px] text-muted-foreground" id="dup-options-summary">
                  {[junkBig && t("Большие файлы"), junkOld && t("Старые файлы"), junkKnown && t("Известный мусор")].filter(Boolean).join(" · ") || t("Только дубликаты")}
                  {withDup ? ` · ${t("Дубликаты")} ≥ ${dupMinMb} ${t("МБ")}` : ""}
                </span>
              </span>
              <ChevronDown className={cn("h-4 w-4 shrink-0 text-muted-foreground transition-transform duration-150", optsOpen && "rotate-180")} />
            </button>
            {optsOpen && (
              <div className="border-t border-border bg-background/30 p-3.5 sm:p-4" id="dup-options-body">
                <div className="grid gap-3 lg:grid-cols-[minmax(0,1.35fr)_minmax(0,1fr)]">
                  <section className="rounded-xl border border-border bg-card/70 p-3" id="junk-algos">
                    <div className="mb-2.5 flex items-start justify-between gap-2">
                      <div>
                        <div className="text-xs font-semibold">{t("Алгоритмы поиска мусора")}</div>
                        <div className="text-[11px] text-muted-foreground">{t("Категории, которые включаются в проверку")}</div>
                      </div>
                      <span className="rounded-md bg-muted px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground tabular-nums">
                        {[junkBig, junkOld, junkKnown].filter(Boolean).length} / 3
                      </span>
                    </div>
                    <div className="grid gap-2 sm:grid-cols-3">
                      {[
                        { id: "big", label: t("Большие файлы"), note: t("от 100 МБ"), on: junkBig, set: setJunkBig },
                        { id: "old", label: t("Старые файлы"), note: t("180+ дней, от 10 МБ"), on: junkOld, set: setJunkOld },
                        { id: "known", label: t("Известный мусор"), note: t("tmp/dmp/old, кэш-папки, логи 30+ дней"), on: junkKnown, set: setJunkKnown },
                      ].map((a) => (
                        <label
                          key={a.id}
                          id={`junk-algo-${a.id}-label`}
                          className={cn(
                            "flex cursor-pointer flex-col gap-2 rounded-lg border p-2.5 text-xs transition-colors",
                            a.on ? "border-info/35 bg-info/[0.08]" : "border-border bg-muted/20 hover:bg-accent/40",
                          )}
                        >
                          <span className="flex items-center justify-between gap-2">
                            <span className="flex min-w-0 items-center gap-1.5 font-medium">
                              <span className={cn("h-1.5 w-1.5 shrink-0 rounded-full", a.on ? "bg-info" : "bg-muted-foreground/40")} />
                              <span className="truncate">{a.label}</span>
                            </span>
                            <Switch id={`junk-algo-${a.id}`} checked={a.on} onCheckedChange={a.set} aria-label={a.label} />
                          </span>
                          <span className="block text-[11px] leading-relaxed text-muted-foreground">{a.note}</span>
                        </label>
                      ))}
                    </div>
                  </section>
                  <section className="flex flex-col rounded-xl border border-border bg-card/70 p-3" id="dup-block">
                    <div className="mb-2 flex items-center justify-between gap-2">
                      <div className="flex items-center gap-1.5 text-xs font-semibold">
                        <Sparkles className="h-3.5 w-3.5 text-info" />
                        {t("Дубликаты")}
                      </div>
                      <span className={cn(
                        "rounded-md px-1.5 py-0.5 text-[10px] font-medium",
                        withDup ? "bg-info/15 text-info" : "bg-muted text-muted-foreground",
                      )}>
                        {withDup ? t("Включены") : t("Выключены")}
                      </span>
                    </div>
                    <SwitchRow
                      id="dup-toggle"
                      label={t("Также искать дубликаты")}
                      hint={t("Одинаковые по содержимому файлы на выбранных дисках. Самая свежая копия остаётся. Занимает заметно больше времени, чем поиск мусора.")}
                      checked={withDup}
                      onChange={setWithDup}
                    />
                    {withDup && (
                      <div className="mt-2.5 rounded-lg border border-border/70 bg-muted/20 p-2.5" id="dup-minsize-block">
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-[11px] text-muted-foreground">{t("Мин. размер файла")}</span>
                          <span className="rounded-md bg-background px-1.5 py-0.5 font-mono text-[11px] font-medium tabular-nums">{dupMinMb} {t("МБ")}</span>
                        </div>
                        <Slider id="dup-minsize-slider" value={[dupMinMb]} min={1} max={500} step={1} onValueChange={(v) => setDupMinMb(v[0] ?? 50)} className="mt-2 w-full" aria-label={t("Минимальный размер файла")} />
                      </div>
                    )}
                  </section>
                </div>
                <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-border/70 pt-2.5">
                  <span className="text-[11px] text-muted-foreground">
                    {t("Настройки применяются к следующему запуску проверки.")}
                  </span>
                  <Button
                    id="dup-options-reset"
                    size="sm"
                    variant="ghost"
                    className="h-7 px-2 text-[11px]"
                    disabled={junkBig && junkOld && junkKnown && !withDup && dupMinMb === 50}
                    onClick={() => {
                      setJunkBig(true);
                      setJunkOld(true);
                      setJunkKnown(true);
                      setWithDup(false);
                      setDupMinMb(50);
                    }}
                  >
                    <RotateCcw className="h-3.5 w-3.5" />
                    {t("Сбросить")}
                  </Button>
                </div>
              </div>
            )}
          </div>
          {/* список дисков: строка на диск с собственной кнопкой «Проверить»;
              в очистке — только локальные диски: флешки/MTP/сетевые и прочие съёмные не показываем */}
          <div className="space-y-1.5" id="disk-rows" role="group" aria-label={t("Диски")}>
            {state.disks.filter((d) => d.kind === "local" && !d.hidden && d.connected !== false).map((d) => {
              const on = disks.includes(d.id);
              const isNet = d.kind === "network";
              return (
                <div
                  key={d.id}
                  id={`disk-row-${d.code}`}
                  data-testid="disk-row"
                  onClick={() => changeDisks(on ? disks.filter((x) => x !== d.id) : [...disks, d.id])}
                  className={cn(
                    "flex cursor-pointer items-center gap-3 rounded-lg border px-3 py-2 transition-all hover:bg-accent/40",
                    on ? "border-success/40 bg-success/5" : "border-border bg-card"
                  )}
                >
                  <Checkbox
                    checked={on}
                    onCheckedChange={(v) => changeDisks(v === true ? [...disks, d.id] : disks.filter((x) => x !== d.id))}
                    onClick={(e) => e.stopPropagation()}
                    aria-label={d.name}
                    className="shrink-0"
                  />
                  <DiskIcon kind={d.kind} driveType={d.driveType} virtual={d.virtualDisk} className="h-4 w-4 shrink-0" />
                  <span className="font-mono text-xs font-semibold">{d.code.toUpperCase()}</span>
                  <span className="min-w-0 flex-1 truncate text-sm">{d.name}</span>
                  <span className="hidden shrink-0 text-[11px] text-muted-foreground tabular-nums sm:inline">{fmtBytes(d.freeBytes, 0)} {t("свободно из")} {fmtBytes(d.totalBytes, 0)}</span>
                </div>
              );
            })}
          </div>

          {network.length > 0 && (
            <div className="flex items-start gap-2 rounded-lg border border-teal-500/30 bg-teal-500/5 px-3 py-2 text-xs text-teal-700 dark:text-teal-400" id="junk-network-note">
              <Network className="h-3.5 w-3.5 shrink-0" />
              <span>
                {t("Сетевые ресурсы")}: {network.map((d) => d.target).join(", ")} — {t("скорость зависит от канала")}
              </span>
            </div>
          )}

          <p className="text-[11px] text-muted-foreground" id="disk-rows-hint">
            {t("Выбрано: {n}", { n: disks.length })}
            {disks.length === 1 && state.disks.filter((d) => d.kind === "local" && !d.hidden && d.connected !== false).length > 1 ? " · " + t("по умолчанию только системный диск — отметьте другие, чтобы проверить и их") : ""}
          </p>
      </div>

      {loadingInitial && modalOpen && (
        <LoadingOverlay testId="scan-progress" caption={dupSearching ? t("Проверяем диски…") : t("Ищем мусор…")}>
          <CleanRing running percent={progress?.percent} />
        </LoadingOverlay>
      )}
      {/* ── окно результата: AppDialog дизайн-системы (Escape/фокус — от Radix) ── */}
      <Dialog
        open={modalOpen && !loadingInitial}
        onOpenChange={(o) => { if (!o) resetModal(); }}
        busy={busy || scanning}
        id="cleanup-modal"
        testId="cleanup-modal"
        closeId="btn-modal-close"
        size="2xl"
        icon={<Sparkles className="h-4 w-4 shrink-0 text-success" />}
        title={phase === "cleaned" || phase === "dupdeleted" ? t("Готово") : scanning ? t("Проверяем диски…") : t("Результат проверки")}
        headerExtra={scan && phase === "list" && (
          <span className="shrink-0 text-[11px] font-normal text-muted-foreground tabular-nums">
            {disks.map((id) => state.disks.find((d) => d.id === id)?.code.toUpperCase()).filter(Boolean).join(", ")}
          </span>
        )}
        footer={
          phase === "list" && junk ? (
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg bg-muted/20 px-3 py-2.5" id="junk-disk-actions">
              <div className="text-xs text-muted-foreground tabular-nums" data-testid="junk-selection">
                {t("Выделено: {n} ({v})", { n: (junkSelection.count + netCatSel.ids.length).toLocaleString(numberLocale), v: fmtBytes(junkSelection.bytes + netCatSel.bytes) })}
              </div>
              <div className="flex flex-wrap gap-2">
                {dup && dupSelected.paths.length > 0 && (
                  <Button
                    id="btn-dup-delete-junk"
                    variant="outline"
                    size="sm"
                    className="border-warning/40 text-warning hover:bg-warning/10"
                    disabled={deleting}
                    onClick={() => setConfirm("dup")}
                  >
                    <Copy className="h-4 w-4" />
                    {t("Удалить дубликаты")}
                  </Button>
                )}
                <Button
                  id="btn-junk-delete"
                  variant="outline"
                  size="sm"
                  className="border-warning/40 text-warning hover:bg-warning/10"
                  disabled={deleting || (junkSelection.count === 0 && netCatSel.ids.length === 0)}
                  onClick={() => setConfirm("junk-del")}
                >
                  <Trash2 className="h-4 w-4" />
                  {t("Удалить в корзину")}
                </Button>
                <Button
                  id="btn-junk-delete-permanent"
                  variant="destructive"
                  size="sm"
                  disabled={deleting || (junkSelection.count === 0 && netCatSel.ids.length === 0)}
                  onClick={() => setConfirm("junk-del-permanent")}
                >
                  <Trash2 className="h-4 w-4" />
                  {t("Удалить навсегда")}
                </Button>
              </div>
            </div>
          ) : phase === "list" && scan ? (
          <div className="flex flex-wrap items-center justify-between gap-3 bg-muted/20 rounded-lg px-3 py-2.5 -mx-1" id="cleanup-actions">
            <div>
              <div className="text-[11px] uppercase tracking-wide text-muted-foreground">{t("Можно очистить")}</div>
              <div className="text-lg font-bold tabular-nums text-success">
                {fmtBytes(totalScannedBytes + dupSelected.bytes)}
                {dupSelected.bytes > 0 && <span className="ml-1.5 text-[11px] font-medium text-warning">+ {fmtBytes(dupSelected.bytes)} {t("дубликаты")}</span>}
              </div>
            </div>
            <div className="flex flex-wrap gap-2">
              <Button id="btn-junk-run" onClick={() => setConfirm("junk")} disabled={scanning || totalScannedBytes === 0} className="min-w-44">
                <Trash2 className="h-4 w-4" />
                {t("Очистить мусор")}
              </Button>
              {withDup && (
                <Button
                  id="btn-dup-delete"
                  variant="outline"
                  className="min-w-44 border-warning/40 text-warning hover:bg-warning/10"
                  disabled={dupSelected.paths.length === 0}
                  onClick={() => setConfirm("dup")}
                >
                  <Copy className="h-4 w-4" />
                  {t("Удалить дубликаты")}
                </Button>
              )}
            </div>
          </div>
          )
        : null}
      >
              {phase === "cleaning" || phase === "dupdeleting" ? (
                <div className="flex flex-col items-center gap-3 py-6" data-testid="clean-progress">
                  <CleanRing running percent={progress?.percent} />
                  <div className="text-sm font-medium">{phase === "cleaning" ? t("Идёт очистка…") : t("Удаляем дубликаты…")}</div>
                  <div className="text-[11px] text-muted-foreground">{t("Файлы удаляются безвозвратно, мимо корзины")}</div>
                </div>
              ) : phase === "cleaned" || phase === "dupdeleted" ? (
                <div className="flex flex-col items-center gap-3 py-6" data-testid="clean-result">
                  {/* кольцо — индикатор «готово»: всегда полный круг, доля freed/planned
                      сбивала с толку (полупустое кольцо выглядело как ошибка) */}
                  <CleanRing fraction={result && result.bytes > 0 ? 1 : 0} label={fmtBytes(result?.bytes ?? 0)} sub={result ? `${result.files.toLocaleString(numberLocale)} ${plural(result.files, "файл", "файла", "файлов")}` : ""} />
                  {result && result.target > 0 && (
                    <div className="text-[11px] text-muted-foreground tabular-nums">
                      {t("Найдено при проверке: {v1}", { v1: fmtBytes(result.target) })}
                    </div>
                  )}
                  {/* разбивка по категориям из ответа API (дублировать итог кольца не нужно) */}
                  {result && result.cats.length > 0 && (
                    <div className="w-full max-w-md space-y-1" data-testid="clean-breakdown">
                      <div className="px-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">{t("Освобождено по категориям")}</div>
                      {[...result.cats].sort((a, b) => b.bytes - a.bytes).map((c) => (
                        <div key={c.label} className="flex items-center justify-between gap-x-3 rounded-md px-2 py-1 text-xs">
                          <span className="min-w-0 truncate text-muted-foreground">{c.label}</span>
                          <span className="shrink-0 font-mono font-medium tabular-nums">
                            {fmtBytes(c.bytes)}
                            <span className="text-muted-foreground/70"> · {c.files.toLocaleString(numberLocale)} {plural(c.files, "файл", "файла", "файлов")}</span>
                            {c.filesFailed > 0 && <span className="text-warning"> · {t("{v1} не удалено", { v1: c.filesFailed.toLocaleString(numberLocale) })}</span>}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                  {(result?.failed ?? 0) > 0 && (
                    <div className="max-w-md text-center text-xs text-warning" data-testid="clean-failed-note">
                      {t("Не удалось удалить {v1} {v2} — заняты другими программами или нет доступа", { v1: (result?.failed ?? 0).toLocaleString(numberLocale), v2: plural(result?.failed ?? 0, "файл", "файла", "файлов") })}
                    </div>
                  )}
                  <Button id="btn-result-ok" onClick={finishResult} className="min-w-32">
                    OK
                  </Button>
                </div>
              ) : (
                <div className="space-y-4">
                  {scanError && (
                    <ErrorState
                      id="junk-scan-error"
                      title={t("Не удалось проверить")}
                      description={scanError}
                      onRetry={() => void proceedSystem()}
                      retryId="btn-junk-scan-retry"
                    />
                  )}
                  {!scan && !dup && !scanError && (scanning || dupSearching) && (
                    <div className="flex flex-col items-center gap-3 py-8" data-testid="scan-progress">
                      <CleanRing running percent={progress?.percent} />
                      <div className="text-sm font-medium">{dupSearching ? t("Проверяем диски…") : t("Ищем мусор…")}</div>
                    </div>
                  )}
                  {scan && (
                    <div className="space-y-1.5" id="junk-list">
                      <div className="flex items-center justify-between px-1" id="junk-summary">
                        <span className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">{t("Мусор")}</span>
                        <button id="btn-junk-select-all" className="text-[11px] font-medium text-foreground underline-offset-2 hover:underline" onClick={() => setChecked(Object.fromEntries(scan.categories.map((c) => [c.categoryId, c.bytes > 0])))}>
                          {t("Выбрать всё")}
                        </button>
                      </div>
                      {scan.categories.filter((c) => c.bytes > 0).length === 0 && (
                        <div className="rounded-lg border border-dashed border-border px-3 py-4 text-center text-xs text-muted-foreground" data-testid="junk-system-empty">
                          {t("Системный мусор не найден — всё уже чисто")}
                        </div>
                      )}
                      {scan.categories.filter((c) => c.bytes > 0).length > 0 && (
                        <div className="overflow-hidden rounded-lg border border-border bg-card">
                          <table className="w-full table-fixed text-xs">
                            <thead className="bg-muted/50 text-[11px] text-muted-foreground">
                              <tr>
                                <th className="w-9 px-2 py-1.5 text-left font-medium" aria-label={t("Выбор")} />
                                <th className="w-52 px-2 py-1.5 text-left font-medium">{t("Название")}</th>
                                <th className="px-2 py-1.5 text-left font-medium">{t("Путь")}</th>
                                <th className="w-28 px-2 py-1.5 text-right font-medium">{t("Вес")}</th>
                              </tr>
                            </thead>
                            <tbody>
                              {scan.categories.filter((c) => c.bytes > 0).map((c) => (
                                <tr
                                  key={c.categoryId}
                                  id={`junk-row-${c.categoryId}`}
                                  className={cn(
                                    "border-t border-border/50 transition-colors hover:bg-accent/40",
                                    c.bytes === 0 && "opacity-60",
                                    checked[c.categoryId] && "bg-success/5"
                                  )}
                                >
                                  <td className="px-2 py-2 align-middle">
                                    <Checkbox id={`junk-check-${c.categoryId}`} checked={checked[c.categoryId] ?? false} onCheckedChange={(v) => setChecked((prev) => ({ ...prev, [c.categoryId]: v === true }))} disabled={c.bytes === 0} />
                                  </td>
                                  <td className="px-2 py-2">
                                    <div className="truncate text-sm font-medium">{t(c.label)}</div>
                                    {c.note && <div className="truncate text-[11px] text-muted-foreground">{c.note}</div>}
                                  </td>
                                  <td className="px-2 py-2">
                                    <CustomTooltip content={<span className="block break-all font-mono text-[11px]">{c.path}</span>}>
                                      <span className="block truncate font-mono text-[11px] text-muted-foreground/80">{c.path}</span>
                                    </CustomTooltip>
                                    <ProgressBar className="mt-1 hidden sm:block" size="h-1" value={maxBytes > 0 ? Math.max(2, (c.bytes / maxBytes) * 100) : 0} fillClassName="bg-success/70" ariaLabel={c.label} />
                                  </td>
                                  <td className="px-2 py-2 text-right align-middle">
                                    <div className={cn("whitespace-nowrap font-mono text-xs tabular-nums", c.bytes > 0 ? "font-semibold text-foreground" : "text-muted-foreground")}>{fmtBytes(c.bytes)}</div>
                                    <div className="whitespace-nowrap text-[10px] text-muted-foreground tabular-nums">~ {c.filesFound.toLocaleString(numberLocale)} {plural(c.filesFound, "файл", "файла", "файлов")}</div>
                                  </td>
                                </tr>
                              ))}
                            </tbody>
                          </table>
                        </div>
                      )}
                    </div>
                  )}

                  {/* умный мусор на выбранных дисках: корзины по томам */}
                  {junk && (
                    <div className="space-y-4" id="junk-disk-list" data-testid="junk-disk-list">
                      <div className="flex items-center justify-between px-1" id="junk-disk-summary">
                        <label className="flex cursor-pointer items-center gap-2 text-xs text-muted-foreground">
                          <Checkbox
                            id="junk-buckets-select-all"
                            checked={allBucketKeys.length > 0 && allBucketKeys.every((k) => bucketSel.has(k))}
                            onCheckedChange={(v) => setBucketSel(v === true ? new Set(allBucketKeys) : new Set())}
                          />
                          {t("Выбрать все группы")}
                        </label>
                        <button
                          id="btn-buckets-expand"
                          type="button"
                          className="text-[11px] font-medium text-foreground underline-offset-2 hover:underline"
                          onClick={() => setOpenBuckets(allBucketKeys.length > 0 && allBucketKeys.every((k) => openBuckets.has(k)) ? new Set() : new Set(allBucketKeys))}
                        >
                          {allBucketKeys.length > 0 && allBucketKeys.every((k) => openBuckets.has(k)) ? t("Свернуть все") : t("Раскрыть все")}
                        </button>
                      </div>
                      {netCats.filter((c) => c.bytes > 0 || c.available).length > 0 && (
                        <div className="space-y-1.5">
                          <div className="px-1 text-xs font-semibold uppercase tracking-wide text-muted-foreground">{t("Сетевые ресурсы")}</div>
                          <div className="overflow-hidden rounded-lg border border-border bg-card">
                            <table className="w-full table-fixed text-xs">
                              <thead className="bg-muted/50 text-[11px] text-muted-foreground">
                                <tr>
                                  <th className="w-9 px-2 py-1.5 text-left font-medium" aria-label={t("Выбор")} />
                                  <th className="w-52 px-2 py-1.5 text-left font-medium">{t("Название")}</th>
                                  <th className="px-2 py-1.5 text-left font-medium">{t("Путь")}</th>
                                  <th className="w-24 px-2 py-1.5 text-right font-medium">{t("Вес")}</th>
                                </tr>
                              </thead>
                              <tbody>
                                {netCats.map((c) => (
                                  <tr
                                    key={c.categoryId}
                                    id={`junk-row-${c.categoryId}`}
                                    className={cn(
                                      "border-t border-border/50 transition-colors hover:bg-accent/40",
                                      c.bytes === 0 && "opacity-60",
                                      checked[c.categoryId] && "bg-success/5",
                                    )}
                                  >
                                    <td className="px-2 py-2 align-middle">
                                      <Checkbox
                                        id={`junk-check-${c.categoryId}`}
                                        checked={checked[c.categoryId] ?? false}
                                        onCheckedChange={(v) => setChecked((prev) => ({ ...prev, [c.categoryId]: v === true }))}
                                        disabled={c.bytes === 0}
                                      />
                                    </td>
                                    <td className="truncate px-2 py-2 text-sm font-medium">{t(c.label)}</td>
                                    <td className="px-2 py-2">
                                      <CustomTooltip content={<span className="block break-all font-mono text-[11px]">{c.path}</span>}>
                                        <span className="block truncate font-mono text-[11px] text-muted-foreground/80">{c.path}</span>
                                      </CustomTooltip>
                                    </td>
                                    <td className={cn("whitespace-nowrap px-2 py-2 text-right font-mono text-xs tabular-nums", c.bytes > 0 ? "font-semibold text-foreground" : "text-muted-foreground")}>{fmtBytes(c.bytes)}</td>
                                  </tr>
                                ))}
                              </tbody>
                            </table>
                          </div>
                        </div>
                      )}
                      {junk.map((j) => {
                        const buckets: { id: string; title: string; hint: string; files: JunkFileDTO[]; total: number }[] = [
                          ...(junkBig ? [{ id: "big", title: t("Крупные файлы"), hint: t("от 100 МБ — вне системных папок и игр"), files: j.big, total: j.bigBytes }] : []),
                          ...(junkOld ? [{ id: "old", title: t("Старые файлы"), hint: t("180+ дней без изменений, от 10 МБ"), files: j.old, total: j.oldBytes }] : []),
                          ...(junkKnown ? [{ id: "known", title: t("Известный мусор"), hint: t("tmp/dmp/old, Thumbs.db, содержимое cache/tmp и логи 30+ дней"), files: j.known, total: j.knownBytes }] : []),
                        ];
                        const anyBucket = buckets.some((b) => b.files.length > 0);
                        return (
                          <div key={j.diskId} className="space-y-1.5">
                            <div className="px-1 text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                              {j.code.toUpperCase()} · {j.target}
                            </div>
                            {!anyBucket && (
                              <div className="rounded-lg border border-dashed border-border px-3 py-3 text-xs text-muted-foreground">
                                {junkBig || junkOld || junkKnown
                                  ? t("Мусора на этом диске не найдено — большие файлы игр и системы не считаем мусором")
                                  : t("Все алгоритмы поиска выключены в опциях")}
                              </div>
                            )}
                            {buckets.map((b) => {
                              const bkey = `${j.diskId}:${b.id}`;
                              const on = bucketSel.has(bkey);
                              const open = openBuckets.has(bkey);
                              if (b.files.length === 0) return null;
                              return (
                                <div key={bkey} id={`junk-bucket-${bkey}`} className={cn("rounded-lg border px-3 py-2 transition-colors", on ? "border-success/40 bg-success/5" : "border-border bg-card")}>
                                  <div className="flex items-center gap-3">
                                    <Checkbox
                                      id={`junk-bucket-check-${bkey}`}
                                      checked={on}
                                      onCheckedChange={(v) =>
                                        setBucketSel((prev) => {
                                          const next = new Set(prev);
                                          if (v === true) next.add(bkey);
                                          else next.delete(bkey);
                                          return next;
                                        })
                                      }
                                    />
                                    <button
                                      type="button"
                                      className="shrink-0 rounded p-0.5"
                                      aria-label={open ? t("Свернуть") : t("Раскрыть")}
                                      onClick={() =>
                                        setOpenBuckets((prev) => {
                                          const next = new Set(prev);
                                          if (next.has(bkey)) next.delete(bkey);
                                          else next.add(bkey);
                                          return next;
                                        })
                                      }
                                    >
                                      <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform", !open && "-rotate-90")} />
                                    </button>
                                    <button
                                      type="button"
                                      className="flex min-w-0 flex-1 items-center text-left"
                                      onClick={() =>
                                        setBucketSel((prev) => {
                                          const next = new Set(prev);
                                          if (next.has(bkey)) next.delete(bkey);
                                          else next.add(bkey);
                                          return next;
                                        })
                                      }
                                    >
                                      <span className="min-w-0">
                                        <span className="block truncate text-sm font-medium">{b.title}</span>
                                        <span className="block truncate text-[11px] text-muted-foreground">{b.hint}</span>
                                      </span>
                                    </button>
                                    <span className="shrink-0 font-mono text-xs text-muted-foreground tabular-nums">
                                      {b.files.length} {plural(b.files.length, "файл", "файла", "файлов")}
                                    </span>
                                    <span className="shrink-0 font-mono text-xs font-semibold tabular-nums">{fmtBytes(b.total)}</span>
                                  </div>
                                  {open && (
                                    <div className="app-scroll mt-2 max-h-64 overflow-auto rounded-md border border-border/50 bg-muted/20">
                                      <table className="w-full table-fixed text-xs">
                                        <thead className="sticky top-0 z-10 bg-muted text-[11px] text-muted-foreground">
                                          <tr>
                                            <th className="w-9 px-2 py-1.5 text-left font-medium" aria-label={t("Выбор")} />
                                            <th className="w-44 px-2 py-1.5 text-left font-medium">{t("Название")}</th>
                                            <th className="px-2 py-1.5 text-left font-medium">{t("Путь")}</th>
                                            <th className="w-24 px-2 py-1.5 text-right font-medium">{t("Вес")}</th>
                                          </tr>
                                        </thead>
                                        <tbody>
                                          {b.files.map((f, fi) => (
                                            <tr key={f.p} className="border-t border-border/40 hover:bg-accent/40">
                                              <td className="px-2 py-1 align-middle">
                                                <Checkbox
                                                  id={`junk-file-check-${fi}`}
                                                  checked={bucketSel.has(bkey) || fileSel.has(f.p)}
                                                  onCheckedChange={(v) =>
                                                    setFileSel((prev) => {
                                                      const next = new Set(prev);
                                                      if (v === true) next.add(f.p);
                                                      else next.delete(f.p);
                                                      return next;
                                                    })
                                                  }
                                                />
                                              </td>
                                              <td className="truncate px-2 py-1 font-medium text-foreground/90">{baseName(f.p)}</td>
                                              <td className="px-2 py-1">
                                                <CustomTooltip content={<span className="block break-all font-mono text-[11px]">{f.p}</span>}>
                                                  <span className="block truncate font-mono text-[11px] text-muted-foreground/80">{f.p}</span>
                                                </CustomTooltip>
                                              </td>
                                              <td className="whitespace-nowrap px-2 py-1 text-right font-mono text-[11px] text-muted-foreground tabular-nums">{fmtBytes(f.s)}</td>
                                            </tr>
                                          ))}
                                        </tbody>
                                      </table>
                                    </div>
                                  )}
                                </div>
                              );
                            })}
                          </div>
                        );
                      })}
                    </div>
                  )}

                  {withDup && (
                    <div className="space-y-1.5" id="dup-list">
                      <div className="flex items-center justify-between px-1" id="dup-summary">
                        <span className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">{t("Дубликаты")}</span>
                        <span className="text-[11px] text-muted-foreground tabular-nums">
                          {dup
                            ? t("{v1} групп · впустую {v2}", { v1: dup.groups.length, v2: fmtBytes(dup.totalWasted) })
                            : t("Ищем дубликаты…")}
                        </span>
                      </div>
                      {!dup && (
                        <div className="flex items-center gap-2 rounded-lg border border-dashed border-border px-3 py-4 text-xs text-muted-foreground">
                          <Spinner className="h-3.5 w-3.5" />
                          {t("Файлы сравниваются по содержимому — это может занять несколько минут. Можно уже очищать мусор, дубликаты появятся здесь.")}
                        </div>
                      )}
                      {dup && dup.groups.length === 0 && (
                        <div className="rounded-lg border border-dashed border-border px-3 py-4 text-xs text-muted-foreground">
                          {t("Дубликаты не найдены")} {dupMinMb > 1 ? t("(файлы меньше {v1} МБ не учитывались)", { v1: dupMinMb }) : ""}
                        </div>
                      )}
                      {dup?.groups.map((g) => {
                        const newest = Math.max(...g.files.map((f) => f.modifiedAt));
                        return (
                          <div key={g.id} className="rounded-lg border border-border p-2.5" id={`dup-group-${g.id}`}>
                            <div className="flex items-center justify-between gap-2">
                              <span className="truncate text-sm font-medium">{g.fileName}</span>
                              <span className="shrink-0 text-xs font-medium text-warning tabular-nums">{g.files.length} {plural(g.files.length, "копия", "копии", "копий")} · {fmtBytes(g.wastedBytes)}</span>
                            </div>
                            <div className="mt-1.5 space-y-0.5">
                              {g.files.map((f, fi) => (
                                <label key={`${g.id}-${fi}`} className="flex cursor-pointer items-center gap-2 rounded-md px-1 py-1 text-xs hover:bg-accent/40">
                                  <Checkbox id={`dup-check-${g.id}-${fi}`} checked={dupChecked[f.path] ?? false} onCheckedChange={(v) => setDupChecked((prev) => ({ ...prev, [f.path]: v === true }))} />
                                  <button
                                    type="button"
                                    id={`dup-ignore-${g.id}-${fi}`}
                                   
                                    aria-label={t("Не удалять и пропускать при следующем скане")}
                                    className="shrink-0 rounded p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground"
                                    onClick={() => void ignoreDuplicate(f.path)}
                                  >
                                    <EyeOff className="h-3.5 w-3.5" />
                                  </button>
                                  <span className="min-w-0 flex-1 truncate font-mono">{f.path}</span>
                                  <span className="hidden shrink-0 text-muted-foreground/70 sm:inline">{fmtDateTime(f.modifiedAt)}</span>
                                  <span className="shrink-0 font-mono text-muted-foreground tabular-nums">{fmtBytes(f.size)}</span>
                                  {f.modifiedAt === newest && <Badge variant="success" className="shrink-0 px-1.5 py-0.5 text-[10px]">{t("новейшая")}</Badge>}
                                </label>
                              ))}
                            </div>
                          </div>
                        );
                      })}
                      {ignoredPaths.length > 0 && (
                        <div className="space-y-1 rounded-lg border border-dashed border-border px-3 py-2" id="dup-ignored-list">
                          <div className="text-xs font-medium text-muted-foreground">{t("Игнорируемые файлы ({v1})", { v1: ignoredPaths.length })}</div>
                          {ignoredPaths.map((p) => (
                            <div key={p} className="flex items-center gap-2 text-[11px]">
                              <span className="min-w-0 flex-1 truncate font-mono text-muted-foreground/70">{p}</span>
                              <button
                                type="button"
                                id={`dup-unignore-${ignoredPaths.indexOf(p)}`}
                                className="inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-muted-foreground hover:bg-accent hover:text-foreground"
                                onClick={() => void unignoreDuplicate(p)}
                              >
                                <RotateCcw className="h-3 w-3" />{t("Вернуть")}
                              </button>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                </div>
              )}
      </Dialog>

      {confirm === "junk" && scan && (
        <ConfirmOverlay
          id="confirm-junk-dialog"
          title={t("Выполнить очистку?")}
          body={t("С выбранных категорий будет удалено файлов на {v1}. Действие необратимо, файлы не перемещаются в корзину.", { v1: fmtBytes(totalScannedBytes) })}
          confirmLabel={t("Очистить")}
          onCancel={() => setConfirm(null)}
          onConfirm={runCleanup}
        />
      )}
      {confirm === "junk-del" && (
        <ConfirmOverlay
          id="confirm-junk-del-dialog"
          title={t("Переместить в корзину?")}
          body={t("Выбранные файлы ({v1}) будут перемещены в корзину — их можно восстановить.", { v1: junkSelection.count })}
          confirmLabel={t("Удалить в корзину")}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void deleteJunk(false)}
        />
      )}
      {confirm === "junk-del-permanent" && (
        <ConfirmOverlay
          id="confirm-junk-del-permanent-dialog"
          title={t("Удалить навсегда?")}
          body={t("Файлы будут удалены безвозвратно, минуя корзину. Восстановить их нельзя.")}
          confirmLabel={t("Удалить навсегда")}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void deleteJunk(true)}
        />
      )}
      {confirm === "dup" && (
        <ConfirmOverlay
          id="confirm-dup-dialog"
          title={t("Удалить дубликаты?")}
          body={t("{v1} {v2} будет удалено безвозвратно. Освободится {v3}.", { v1: dupSelected.paths.length, v2: plural(dupSelected.paths.length, "файл", "файла", "файлов"), v3: fmtBytes(dupSelected.bytes) })}
          confirmLabel={t("Удалить")}
          onCancel={() => setConfirm(null)}
          onConfirm={deleteDuplicates}
        />
      )}
    </div>
  );
}
