import { HardDrive, Network, Smartphone, Usb } from "lucide-react";

import { cn } from "@/lib/utils";

/**
 * Единственная иконка типа диска: сеть — Network, MTP — Smartphone,
 * съёмный носитель — Usb, остальные — HardDrive.
 */
export function DiskIcon({ kind, driveType, className }: { kind: string; driveType?: string; className?: string }) {
  const isNet = kind === "network";
  const isPortable = kind === "portable";
  const isRemovable = !isNet && !isPortable && driveType === "removable";
  const Icon = isNet ? Network : isPortable ? Smartphone : isRemovable ? Usb : HardDrive;
  return <Icon className={cn("h-4 w-4 shrink-0", isNet ? "text-teal-500" : isPortable ? "text-info" : isRemovable ? "text-warning" : "text-success", className)} aria-hidden />;
}
