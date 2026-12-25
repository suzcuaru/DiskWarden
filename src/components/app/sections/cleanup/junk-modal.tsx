"use client";

// Модалка «Очистка мусора» для одного диска (кнопка на вкладке диска, как «Анализ места»):
// скан мусора этого диска → корзины (крупное/старое/известное) и сетевые категории
// с размерами → выбор → удаление. Логика повторяет флоу вкладки «Очистка»
// (CleanupSection, флоу «disks»), но в компактной модалке без опций и дубликатов.

import { t, plural, numberLocale } from "@/lib/i18n";

import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown, Sparkles, Trash2 } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { fetchJson, fetchJsonOk } from "@/lib/client-api";
import { ConfirmOverlay, Dialog, ErrorState } from "../../ui-kit";
import { CleanRing } from "./clean-ring";
import type { DiskJunkDTO, JunkFileDTO, JunkScanResponse } from "./types";
import type { DiskDTO, JunkCategoryResult } from "@/lib/types";

interface JunkModalProps {
  disk: DiskDTO;
  open: boolean;
  onOpenChange: (o: boolean) => void;
  /** перезагрузить данные приложения после удаления (заполненность диска и т.п.) */
  onChanged?: () => void;
}

/** Модалка очистки мусора одного диска: скан запускается автоматически при открытии. */
export function JunkModal({ disk, open, onOpenChange, onChanged }: JunkModalProps) {
  const [scanning, setScanning] = useState(false);
  const [junk, setJunk] = useState<DiskJunkDTO | null>(null);
  const [netCats, setNetCats] = useState<JunkCategoryResult[]>([]);
  const [checked, setChecked] = useState<Record<string, boolean>>({});
  const [bucketSel, setBucketSel] = useState<Set<string>>(new Set());
  const [fileSel, setFileSel] = useState<Set<string>>(new Set());
  const [openBuckets, setOpenBuckets] = useState<Set<string>>(new Set());
  const [scanError, setScanError] = useState<string | null>(null);
  // живой процент скана — в центре кольца (опрос /api/cleanup/progress)
  const [progress, setProgress] = useState<{ percent: number; label: string; files: number } | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [confirm, setConfirm] = useState<"recycle" | "permanent" | null>(null);

  /** Опрос прогресса задачи; запросы не накладываются: пока предыдущий не вернулся, тик пропускается. */
  const pollProgress = (jobId: string) => {
    let inFlight = false;
    const poll = async () => {
      if (inFlight) return;
      inFlight = true;
      try {
        const p = await fetchJsonOk<{ step?: number; total?: number; files?: number; bytes?: number; label?: string }>(`/api/cleanup/progress?id=${jobId}`);
        if (p && typeof p.step === "number" && typeof p.total === "number" && p.total > 0) {
          setProgress({ percent: Math.min(99, Math.round((p.step / p.total) * 100)), label: p.label ?? "", files: p.files ?? 0 });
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

  const reset = () => {
    setJunk(null);
    setNetCats([]);
    setChecked({});
    setBucketSel(new Set());
    setFileSel(new Set());
    setOpenBuckets(new Set());
    setScanError(null);
  };

  const runScan = useCallback(async () => {
    reset();
    setScanning(true);
    setProgress({ percent: 0, label: "", files: 0 });
    let iv: ReturnType<typeof setInterval> | undefined;
    try {
      const jobId = crypto.randomUUID();
      iv = pollProgress(jobId);
      const j = await fetchJson<JunkScanResponse>("/api/cleanup/scan", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ diskIds: [disk.id], scope: "disks", jobId, localCategories: true }),
      });
      if (j) {
        setJunk(j.junk?.[0] ?? null);
        const net = j.categories ?? [];
        setNetCats(net);
        setChecked(Object.fromEntries(net.filter((c) => c.bytes > 0 && c.available).map((c) => [c.categoryId, true])));
      } else {
        setScanError(t("Движок не ответил — попробуйте ещё раз"));
      }
    } catch {
      setScanError(t("Движок не ответил — попробуйте ещё раз"));
    } finally {
      if (iv) clearInterval(iv);
      setProgress(null);
      setScanning(false);
    }
  }, [disk.id]);

  // скан запускается автоматически при каждом открытии модалки
  useEffect(() => {
    if (open) void runScan();
  }, [open, runScan]);

  // корзины умного поиска этого диска (крупное/старое/известное)
  const buckets = useMemo(() => {
    if (!junk) return [];
    const rows = [
      { id: "big", title: t("Крупные файлы"), hint: t("от 100 МБ — вне системных папок и игр"), files: junk.big, total: junk.bigBytes },
      { id: "old", title: t("Старые файлы"), hint: t("180+ дней без изменений, от 10 МБ"), files: junk.old, total: junk.oldBytes },
    ];
    // «Известный мусор» — системные пути (tmp/dmp/кэши/логи): только на системном диске
    if (disk.isSystem) {
      rows.push({ id: "known", title: t("Известный мусор"), hint: t("tmp/dmp/old, Thumbs.db, содержимое cache/tmp и логи 30+ дней"), files: junk.known, total: junk.knownBytes });
    }
    return rows;
  }, [junk, disk.isSystem]);

  const allBucketKeys = useMemo(() => buckets.filter((b) => b.files.length > 0).map((b) => `${disk.id}:${b.id}`), [buckets, disk.id]);

  /** Выбранные файлы и сетевые категории: количество и объём. */
  const selection = useMemo(() => {
    const seen = new Set<string>();
    let count = 0;
    let bytes = 0;
    for (const b of buckets) {
      const key = `${disk.id}:${b.id}`;
      if (bucketSel.has(key)) {
        // группа отмечена целиком
        b.files.forEach((f) => {
          if (seen.has(f.p)) return;
          seen.add(f.p);
          count += 1;
          bytes += f.s;
        });
      } else {
        // группа не отмечена — можно выбрать отдельные файлы
        b.files.forEach((f) => {
          if (!fileSel.has(f.p) || seen.has(f.p)) return;
          seen.add(f.p);
          count += 1;
          bytes += f.s;
        });
      }
    }
    const on = netCats.filter((c) => checked[c.categoryId]);
    return { paths: [...seen], count, bytes, catIds: on.map((c) => c.categoryId), catBytes: on.reduce((a, c) => a + c.bytes, 0) };
  }, [buckets, bucketSel, fileSel, disk.id, netCats, checked]);

  const nothingSelected = selection.count === 0 && selection.catIds.length === 0;
  const hasResults = junk !== null || netCats.length > 0;
  const busy = deleting || scanning;

  /** Удалить выбранный мусор: файлы — через /api/space/delete (корзина/навсегда),
      сетевые категории — через /api/cleanup/run (по SMB/NFS, без корзины). */
  const doDelete = async (permanent: boolean) => {
    setConfirm(null);
    setDeleting(true);
    try {
      let deleted = 0;
      let freed = 0;
      if (selection.paths.length > 0) {
        const res = await fetchJson<{ deleted?: number; freedBytes?: number }>("/api/space/delete", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskId: disk.id, paths: selection.paths, mode: permanent ? "permanent" : "recycle" }),
        });
        deleted += res?.deleted ?? 0;
        freed += res?.freedBytes ?? 0;
      }
      if (selection.catIds.length > 0) {
        const res = await fetchJson<{ freedBytes?: number; filesTotal?: number }>("/api/cleanup/run", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskIds: [disk.id], categories: selection.catIds }),
        });
        deleted += res?.filesTotal ?? 0;
        freed += res?.freedBytes ?? 0;
      }
      toast({ title: t("Удалено {v1} ({v2})", { v1: deleted.toLocaleString(numberLocale), v2: fmtBytes(freed) }), description: permanent ? t("Файлы удалены безвозвратно") : t("Файлы можно восстановить из корзины") });
      onOpenChange(false);
      onChanged?.();
    } finally {
      setDeleting(false);
    }
  };

  const listReady = open && !scanning && !scanError && hasResults;

  return (
    <>
      <Dialog
        open={open}
        onOpenChange={onOpenChange}
        busy={busy}
        id="junk-modal"
        testId="junk-modal"
        closeId="btn-junk-modal-close"
        size="lg"
        expandable
        icon={<Sparkles className="h-4 w-4 shrink-0 text-success" />}
        title={scanning ? t("Ищем мусор…") : t("Очистка мусора")}
        headerExtra={
          <span className="shrink-0 text-[11px] font-normal text-muted-foreground tabular-nums">
            {disk.code.toUpperCase()} · {disk.target}
          </span>
        }
        footer={
          listReady ? (
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg bg-muted/20 px-3 py-2.5" id="junk-modal-actions">
              <div className="text-xs text-muted-foreground tabular-nums" data-testid="junk-modal-selection">
                {t("Выделено: {n} ({v})", { n: (selection.count + selection.catIds.length).toLocaleString(numberLocale), v: fmtBytes(selection.bytes + selection.catBytes) })}
              </div>
              <div className="flex flex-wrap gap-2">
                {/* у сетевых дисков корзины нет — удаляем напрямую по SMB/NFS */}
                {disk.kind !== "network" && (
                  <Button
                    id="btn-junk-modal-recycle"
                    variant="outline"
                    size="sm"
                    className="border-warning/40 text-warning hover:bg-warning/10"
                    disabled={deleting || nothingSelected}
                    onClick={() => setConfirm("recycle")}
                  >
                    <Trash2 className="h-4 w-4" />
                    {t("Удалить в корзину")}
                  </Button>
                )}
                <Button id="btn-junk-modal-permanent" variant="destructive" size="sm" disabled={deleting || nothingSelected} onClick={() => setConfirm("permanent")}>
                  <Trash2 className="h-4 w-4" />
                  {t("Удалить навсегда")}
                </Button>
              </div>
            </div>
          ) : null
        }
      >
        {scanError ? (
          <ErrorState id="junk-modal-error" title={t("Не удалось проверить")} description={scanError} onRetry={() => void runScan()} retryId="btn-junk-modal-retry" />
        ) : scanning ? (
          <div className="flex flex-col items-center gap-3 py-8" data-testid="junk-modal-scan">
            <CleanRing running percent={progress?.percent} progressLabel={progress?.label} progressFiles={progress?.files} />
            <div className="text-sm font-medium">{t("Ищем мусор…")}</div>
          </div>
        ) : (
          <div className="space-y-4" data-testid="junk-modal-list">
            {/* «выбрать все группы» + «раскрыть все» — как на вкладке «Очистка» */}
            {allBucketKeys.length > 0 && (
              <div className="flex items-center justify-between px-1">
                <label className="flex cursor-pointer items-center gap-2 text-xs text-muted-foreground">
                  <Checkbox
                    id="junk-modal-buckets-select-all"
                    checked={allBucketKeys.every((k) => bucketSel.has(k))}
                    onCheckedChange={(v) => setBucketSel(v === true ? new Set(allBucketKeys) : new Set())}
                  />
                  {t("Выбрать все группы")}
                </label>
                <button
                  id="btn-junk-modal-expand"
                  type="button"
                  className="text-[11px] font-medium text-foreground underline-offset-2 hover:underline"
                  onClick={() => setOpenBuckets(allBucketKeys.every((k) => openBuckets.has(k)) ? new Set() : new Set(allBucketKeys))}
                >
                  {allBucketKeys.every((k) => openBuckets.has(k)) ? t("Свернуть все") : t("Раскрыть все")}
                </button>
              </div>
            )}

            {/* категории по диску: сетевые ресурсы и корзина этого диска */}
            {netCats.length > 0 && (
              <div className="space-y-1.5">
                <div className="px-1 text-xs font-semibold uppercase tracking-wide text-muted-foreground">{t("Категории очистки")}</div>
                {netCats.map((c) => (
                  <label
                    key={c.categoryId}
                    id={`junk-modal-row-${c.categoryId}`}
                    className={cn(
                      "flex cursor-pointer items-center gap-3 rounded-lg border border-border bg-card px-3 py-2 transition-colors hover:bg-accent/40",
                      c.bytes === 0 && "opacity-60",
                      checked[c.categoryId] && "border-success/40 bg-success/5",
                    )}
                  >
                    <Checkbox
                      id={`junk-modal-check-${c.categoryId}`}
                      checked={checked[c.categoryId] ?? false}
                      onCheckedChange={(v) => setChecked((prev) => ({ ...prev, [c.categoryId]: v === true }))}
                      disabled={c.bytes === 0}
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-baseline justify-between gap-x-3">
                        <span className="truncate text-sm font-medium">{t(c.label)}</span>
                        <span className={cn("shrink-0 font-mono text-xs tabular-nums", c.bytes > 0 ? "font-semibold text-foreground" : "text-muted-foreground")}>{fmtBytes(c.bytes)}</span>
                      </div>
                      <div className="truncate font-mono text-[11px] text-muted-foreground/80">{c.path}</div>
                    </div>
                  </label>
                ))}
              </div>
            )}

            {/* корзины умного поиска */}
            {buckets.every((b) => b.files.length === 0) && netCats.length === 0 && (
              <div className="rounded-lg border border-dashed border-border px-3 py-4 text-center text-xs text-muted-foreground" data-testid="junk-modal-empty">
                {t("Мусора на этом диске не найдено — большие файлы игр и системы не считаем мусором")}
              </div>
            )}
            {buckets.map((b) => {
              const bkey = `${disk.id}:${b.id}`;
              const on = bucketSel.has(bkey);
              const isOpen = openBuckets.has(bkey);
              if (b.files.length === 0) return null;
              return (
                <div key={bkey} id={`junk-modal-bucket-${bkey}`} className={cn("rounded-lg border px-3 py-2 transition-colors", on ? "border-success/40 bg-success/5" : "border-border bg-card")}>
                  <div className="flex items-center gap-3">
                    <Checkbox
                      id={`junk-modal-bucket-check-${bkey}`}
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
                      aria-label={isOpen ? t("Свернуть") : t("Раскрыть")}
                      onClick={() =>
                        setOpenBuckets((prev) => {
                          const next = new Set(prev);
                          if (next.has(bkey)) next.delete(bkey);
                          else next.add(bkey);
                          return next;
                        })
                      }
                    >
                      <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform", !isOpen && "-rotate-90")} />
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
                  {isOpen && (
                    <div className="app-scroll mt-2 max-h-44 space-y-0.5 overflow-auto rounded-md bg-muted/30 p-2">
                      {b.files.map((f: JunkFileDTO, fi: number) => (
                        <label key={f.p} className="flex cursor-pointer items-center gap-2 font-mono text-[11px] hover:bg-accent/40">
                          <Checkbox
                            id={`junk-modal-file-check-${fi}`}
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
                          <span className="min-w-0 truncate text-foreground/70">{f.p}</span>
                          <span className="shrink-0 text-muted-foreground tabular-nums">{fmtBytes(f.s)}</span>
                        </label>
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </Dialog>

      {confirm === "recycle" && (
        <ConfirmOverlay
          id="confirm-junk-modal-recycle"
          title={t("Переместить в корзину?")}
          body={t("Выбранные файлы ({v1}) будут перемещены в корзину — их можно восстановить.", { v1: selection.count })}
          confirmLabel={t("Удалить в корзину")}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void doDelete(false)}
        />
      )}
      {confirm === "permanent" && (
        <ConfirmOverlay
          id="confirm-junk-modal-permanent"
          title={t("Удалить навсегда?")}
          body={t("Файлы будут удалены безвозвратно, минуя корзину. Восстановить их нельзя.")}
          confirmLabel={t("Удалить навсегда")}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void doDelete(true)}
        />
      )}
    </>
  );
}
