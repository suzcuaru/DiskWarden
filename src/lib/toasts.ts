"use client";

// ─────────────────── Общие тосты действий ───────────────────

import { toast } from "@/hooks/use-toast";
import { t, plural } from "@/lib/i18n";
import { fmtBytes } from "@/lib/format";

/** Тост после ручного запуска правила очистки (секции «Правила» и «Диск»). */
export function ruleRunToast(name: string, filesDeleted: number, freedBytes: number) {
  toast({
    title: t("«{v1}» выполнено", { v1: name }),
    description: t("Удалено {v1} {v2} · освобождено {v3}", {
      v1: filesDeleted,
      v2: plural(filesDeleted, "файл", "файла", "файлов"),
      v3: fmtBytes(freedBytes),
    }),
  });
}
