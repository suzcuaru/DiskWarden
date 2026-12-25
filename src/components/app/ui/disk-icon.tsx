import { HardDrive, Layers, Network, Smartphone, Usb } from "lucide-react";

import { cn } from "@/lib/utils";

/**
 * Единственная иконка типа диска: сеть — Network, MTP/съёмное — Smartphone/Usb,
 * виртуальный — Layers (гипервизор обычно не передаёт SMART), остальные — HardDrive.
 */
export function DiskIcon({ kind, driveType, virtual, className }: { kind: string; driveType?: string; virtual?: boolean; className?: string }) {
  const isNet = kind === "network";
  const isPortable = kind === "portable";
  const isRemovable = !isNet && !isPortable && driveType === "removable";
  const isVirtual = !isNet && !isPortable && !isRemovable && virtual === true;
  const Icon = isNet ? Network : isPortable ? Smartphone : isRemovable ? Usb : isVirtual ? Layers : HardDrive;
  return <Icon className={cn("h-4 w-4 shrink-0", isNet ? "text-teal-500" : isPortable ? "text-info" : isRemovable ? "text-warning" : isVirtual ? "text-violet-500" : "text-success", className)} aria-hidden />;
}
