import { HardDrive, Network, Smartphone } from "lucide-react";

import { cn } from "@/lib/utils";

/**
 * Единственная иконка типа диска: сеть — Network, MTP — Smartphone,
 * локальный — HardDrive. Раньше копилась в четырёх местах.
 */
export function DiskIcon({ kind, className }: { kind: string; className?: string }) {
  const isNet = kind === "network";
  const isPortable = kind === "portable";
  const Icon = isNet ? Network : isPortable ? Smartphone : HardDrive;
  return <Icon className={cn("h-4 w-4 shrink-0", isNet ? "text-teal-500" : isPortable ? "text-info" : "text-success", className)} aria-hidden />;
}
