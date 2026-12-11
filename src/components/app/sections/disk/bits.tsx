"use client";

// Мелкие вспомогательные элементы вкладки диска.

import { cn } from "@/lib/utils";
// ─────────────── Факт в шапке диска ───────────────

export function Fact({ label, value, mono, title, wrap, className }: { label: string; value: string; mono?: boolean; title?: string; wrap?: boolean; className?: string }) {
  return (
    <div className={cn("min-w-0", className)}>
      <div className="text-[10px] uppercase tracking-wide text-muted-foreground/70">{label}</div>
      <div className={cn("text-xs text-foreground/90", wrap ? "break-all" : "truncate", mono && "font-mono tabular-nums")} title={title ?? value}>{value}</div>
    </div>
  );
}
