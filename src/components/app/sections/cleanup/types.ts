// Типы ответов API и локальных состояний секции «Очистка».

import type { DuplicateGroup, JunkCategoryResult } from "@/lib/types";
export interface ScanResponse {
  diskId: string;
  diskKind: string;
  scannedAt: number;
  durationMs: number;
  latencyMs: number;
  categories: JunkCategoryResult[];
}

export interface JunkFileDTO {
  p: string;
  s: number;
  m: number;
}

export interface DiskJunkDTO {
  diskId: string;
  code: string;
  target: string;
  big: JunkFileDTO[];
  bigBytes: number;
  old: JunkFileDTO[];
  oldBytes: number;
  known: JunkFileDTO[];
  knownBytes: number;
}

export interface JunkScanResponse {
  scope: "disks";
  junk: DiskJunkDTO[];
  categories: JunkCategoryResult[];
  diskIds: string[];
  durationMs: number;
}

export interface DupScanResponse {
  diskId: string;
  diskKind: string;
  scannedFiles: number;
  durationMs: number;
  groups: DuplicateGroup[];
  totalWasted: number;
  note?: string;
}
export type Phase = "list" | "cleaning" | "cleaned" | "dupdeleting" | "dupdeleted";

/** Итог по одной категории из ответа /api/cleanup/run — для разбивки на экране результата. */
export interface CleanupCatResult {
  label: string;
  bytes: number;
  files: number;
  filesFailed: number;
}
