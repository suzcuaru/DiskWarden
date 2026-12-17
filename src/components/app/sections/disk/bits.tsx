"use client";

// Мелкие вспомогательные элементы вкладки диска.

import { cn } from "@/lib/utils";
// ─────────────── Факт в шапке диска ───────────────

export function Fact({ label, value, mono, wrap, className }: { label: string; value: string; mono?: boolean; wrap?: boolean; className?: string }) {
  return (
    <div className={cn("flex min-w-0 items-baseline gap-1.5", className)}>
      <div className="shrink-0 text-[10px] uppercase tracking-wide text-muted-foreground/70">{label}</div>
      <div className={cn("min-w-0 text-xs text-foreground/90", wrap ? "break-all" : "truncate", mono && "font-mono tabular-nums")}>{value}</div>
    </div>
  );
}
