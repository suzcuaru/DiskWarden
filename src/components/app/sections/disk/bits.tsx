"use client";

// Мелкие вспомогательные элементы вкладки диска.

import { cn } from "@/lib/utils";
import { CopyableText } from "../../copyable-text";
// ─────────────── Факт в шапке диска ───────────────

/** Факт: подпись сверху, значение снизу — ровные колонки в сетке сведений.
 *  `copy` — значение копируется по клику (модель, серийный номер). */
export function Fact({ label, value, mono, wrap, copy, className }: { label: string; value: string; mono?: boolean; wrap?: boolean; copy?: boolean; className?: string }) {
  return (
    <div className={cn("min-w-0", className)}>
      <div className="text-[10px] uppercase tracking-wide text-muted-foreground/70">{label}</div>
      {copy && value !== "—" ? (
        <CopyableText
          text={value}
          wrap={wrap}
          className={cn("mt-0.5 text-xs text-foreground/90", wrap ? "break-all" : "max-w-full", mono && "font-mono tabular-nums")}
        >
          {value}
        </CopyableText>
      ) : (
        <div className={cn("mt-0.5 text-xs text-foreground/90", wrap ? "break-all" : "truncate", mono && "font-mono tabular-nums")}>{value}</div>
      )}
    </div>
  );
}
