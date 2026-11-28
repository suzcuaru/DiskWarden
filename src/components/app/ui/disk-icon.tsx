import { HardDrive, Network } from "lucide-react";

import { cn } from "@/lib/utils";

/**
 * Единственная иконка типа диска: сеть — teal Network, локальный — success HardDrive.
 * Раньше копилась в четырёх местах (очистка, правила, индекс, диск).
 */
export function DiskIcon({ kind, className }: { kind: string; className?: string }) {
  const isNet = kind === "network";
  const Icon = isNet ? Network : HardDrive;
  return <Icon className={cn("h-4 w-4 shrink-0", isNet ? "text-teal-500" : "text-success", className)} aria-hidden />;
}
