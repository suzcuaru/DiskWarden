"use client";
// Индикатор очереди удаления в боковой панели: компактная иконка с кольцом
// прогресса, при наведении — всплывающая сводка, по клику — закреплённая
// панель с прогрессом, очередью и отменой. Живёт вне модалки анализа:
// удаление продолжается на сервере даже при закрытом окне.
import { useCallback, useEffect, useRef, useState } from "react";
import { Ban, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ProgressBar } from "./ui-kit";
import { cn } from "@/lib/utils";
import { fetchJson, fetchJsonOk } from "@/lib/client-api";
import { fmtBytes } from "@/lib/format";
import { t } from "@/lib/i18n";

interface ActiveState {
  jobId: number;
  diskId: string;
  mode: string;
  total: number;
  done: number;
  deleted: number;
  freedBytes: number;
  current?: string | null;
  failed: string[];
  cancelled: boolean;
}
interface PendingState { jobId: number; diskId: string; count: number; bytes: number; mode: string }
interface QueueState {
  active: ActiveState | null;
  pending: PendingState[];
  last: { jobId: number; mode: string; deleted: number; freedBytes: number; failed: string[]; cancelled: boolean } | null;
}

const POLL_MS = 1200;

/** Кольцо прогресса вокруг иконки (SVG). */
function Ring({ done, total }: { done: number; total: number }) {
  const r = 11;
  const c = 2 * Math.PI * r;
  const frac = total > 0 ? Math.min(1, done / total) : 0;
  return (
    <svg viewBox="0 0 28 28" className="h-7 w-7 -rotate-90" aria-hidden="true">
      <circle cx="14" cy="14" r={r} fill="none" strokeWidth="2.5" className="stroke-muted" />
      <circle
        cx="14" cy="14" r={r} fill="none" strokeWidth="2.5" strokeLinecap="round"
        className="stroke-info transition-[stroke-dashoffset] duration-300"
        strokeDasharray={c}
        strokeDashoffset={c * (1 - frac)}
      />
    </svg>
  );
}

export function DeleteQueueIndicator() {
  const [state, setState] = useState<QueueState | null>(null);
  const [pinned, setPinned] = useState(false);
  const busyRef = useRef(false);
  const aliveRef = useRef(true);

  const refresh = useCallback(async () => {
    try {
      const d = await fetchJson<QueueState>("/api/space/delete-state");
      if (aliveRef.current) setState(d ?? { active: null, pending: [], last: null });
      return !!(d?.active || (d?.pending && d.pending.length > 0));
    } catch {
      return false;
    }
  }, []);

  useEffect(() => {
    aliveRef.current = true;
    // Реакция на событие «задача добавлена в очередь» из модалки анализа.
    const onChange = () => { void refresh(); };
    window.addEventListener("dw:queue-changed", onChange);
    void refresh();
    return () => { aliveRef.current = false; window.removeEventListener("dw:queue-changed", onChange); };
  }, [refresh]);

  // Покой: лёгкий опрос, чтобы поймать очередь, запущенную из другого окна.
  useEffect(() => {
    const id = setInterval(() => {
      if (!busyRef.current) void refresh();
    }, 5000);
    return () => clearInterval(id);
  }, [refresh]);

  // Активная работа: частый опрос.
  const busy = !!(state?.active || (state?.pending && state.pending.length > 0));
  useEffect(() => {
    busyRef.current = busy;
    if (!busy) return;
    const id = setInterval(() => { void refresh(); }, POLL_MS);
    return () => clearInterval(id);
  }, [busy, refresh]);

  const cancel = async () => {
    try { await fetchJsonOk("/api/space/delete-cancel", { method: "POST" }); } catch { /* сервер недоступен */ }
    void refresh();
  };

  const active = state?.active ?? null;
  const pending = state?.pending ?? [];
  if (!busy) return null;

  const done = active?.done ?? 0;
  const total = active?.total ?? 0;
  const freed = active?.freedBytes ?? 0;
  const pendingCount = pending.reduce((n, p) => n + p.count, 0);

  return (
    <div className="group relative" data-testid="delete-queue-indicator">
      {/* Свёрнуто: иконка с кольцом прогресса */}
      <button
        id="delete-queue-toggle"
        type="button"
        onClick={() => setPinned((v) => !v)}
        aria-label={t("Очередь удаления")}
        className="relative grid h-10 w-10 place-items-center rounded-lg hover:bg-muted/60 transition-colors"
      >
        <Ring done={done} total={total} />
        <Trash2 className="absolute h-4 w-4 text-foreground/70" aria-hidden="true" />
        {pendingCount > 0 && (
          <span className="absolute -right-0.5 -top-0.5 grid h-4 min-w-4 place-items-center rounded-full bg-info px-1 text-[10px] font-semibold text-info-foreground">
            {pendingCount}
          </span>
        )}
      </button>

      {/* Наведение: всплывающая сводка */}
      {!pinned && (
        <div className="pointer-events-none absolute left-full bottom-0 z-50 ml-2 hidden w-64 rounded-xl border bg-card p-3 text-xs shadow-xl group-hover:block">
          <div className="mb-1.5 flex items-center gap-1.5 font-semibold">
            <Trash2 className="h-3.5 w-3.5 text-info" aria-hidden="true" />
            {t("Очередь удаления")}
          </div>
          {active ? (
            <>
              <div className="text-muted-foreground">
                {t("Удаляем {v1} из {v2}", { v1: String(done), v2: String(total) })}
                {freed > 0 && <> · {t("Освобождено")}: {fmtBytes(freed)}</>}
              </div>
              {active.current && (
                <div className="mt-1 truncate text-muted-foreground/80">{active.current}</div>
              )}
            </>
          ) : (
            <div className="text-muted-foreground">{t("Ожидание очереди…")}</div>
          )}
          {pendingCount > 0 && (
            <div className="mt-1 text-muted-foreground">{t("В очереди: {v1}", { v1: String(pendingCount) })}</div>
          )}
        </div>
      )}

      {/* Клик: закреплённая панель */}
      {pinned && (
        <div className="absolute left-full bottom-0 z-50 mb-0 w-80 rounded-xl border bg-card p-3 shadow-2xl" id="delete-queue-panel">
          <div className="mb-2 flex items-center justify-between">
            <div className="flex items-center gap-1.5 text-sm font-semibold">
              <Trash2 className="h-4 w-4 text-info" aria-hidden="true" />
              {t("Очередь удаления")}
            </div>
            <Button id="delete-queue-cancel" variant="ghost" size="sm" className="h-7 gap-1 px-2 text-xs" onClick={cancel}>
              <Ban className="h-3.5 w-3.5" aria-hidden="true" />
              {t("Отменить")}
            </Button>
          </div>
          {active && (
            <>
              <ProgressBar value={total > 0 ? Math.round((done / total) * 100) : 0} tone="info" className="h-2" />
              <div className="mt-2 flex items-baseline justify-between text-xs">
                <span className="text-muted-foreground">
                  {t("Удаляем {v1} из {v2}", { v1: String(done), v2: String(total) })}
                  {active.mode === "recycle" ? ` · ${t("в корзину")}` : ""}
                </span>
                <span className="font-medium text-success">{fmtBytes(freed)}</span>
              </div>
              {active.current && (
                <div className="mt-1.5 truncate rounded-md bg-muted/50 px-2 py-1 text-[11px] text-muted-foreground">
                  {active.current}
                </div>
              )}
            </>
          )}
          {pending.map((p) => (
            <div key={p.jobId} className="mt-2 flex items-center justify-between rounded-md border border-dashed px-2 py-1.5 text-xs text-muted-foreground">
              <span>{t("В очереди")} · {p.mode === "recycle" ? t("в корзину") : t("навсегда")}</span>
              <span className="tabular-nums">{p.count} · {fmtBytes(p.bytes)}</span>
            </div>
          ))}
          {state?.last && !active && pending.length === 0 && (
            <div className="mt-2 text-xs text-muted-foreground">
              {state.last.cancelled
                ? t("Удаление отменено")
                : t("Готово: {v1} · освобождено {v2}", { v1: String(state.last.deleted), v2: fmtBytes(state.last.freedBytes) })}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
