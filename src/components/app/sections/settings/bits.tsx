"use client";

// Мелкие строительные блоки настроек: лёгкая секция, чип пути,
// сравнение версий и состояние проверки обновлений.

import { cn } from "@/lib/utils";
import type { ReactNode } from "react";
/** Сравнение версий «2.6.0»: >0 — a новее b. */
export function compareVer(a: string, b: string): number {
  const pa = a.split(".").map((x) => parseInt(x, 10) || 0);
  const pb = b.split(".").map((x) => parseInt(x, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

/** Результат проверки обновлений (последний релиз GitHub). */
export type UpdState =
  | { state: "checking" }
  | { state: "latest" }
  | { state: "available"; tag: string; url: string; source?: string }
  | { state: "error"; err: string };
/**
 * Лёгкая группа настроек: заголовок-ярлык и строки без панели-картона.
 * Панели оставлены только там, где списки/боксы действительно помогают восприятию.
 */
export function Section({ id, title, children, className }: { id: string; title: string; children: ReactNode; className?: string }) {
  return (
    <section className={cn("min-w-0 self-start rounded-2xl border border-border/70 bg-card/60 p-4 shadow-sm sm:p-5", className)} id={id}>
      <h2 className="mb-4 flex items-center gap-2 text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
        <span aria-hidden="true" className="h-3.5 w-1 rounded-full bg-primary/80" />
        {title}
      </h2>
      <div className="space-y-4">{children}</div>
    </section>
  );
}
export function PathChip({ id, label, value }: { id: string; label: string; value: string }) {
  return (
    <div id={id} className="flex items-center justify-between gap-2 rounded-xl border border-border bg-muted/25 px-3 py-2">
      <span className="shrink-0 text-xs text-muted-foreground">{label}</span>
      <code className={cn("truncate font-mono text-[11px] text-foreground/80")}>{value}</code>
    </div>
  );
}
