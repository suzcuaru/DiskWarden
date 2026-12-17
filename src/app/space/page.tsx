"use client";

import { useCallback, useEffect, useState } from "react";

import { SpaceAnalyzerDialog } from "@/components/app/sections/space-analyzer";
import { TruncateTooltipProvider } from "@/components/app/custom-tooltip";
import { NoContextMenu } from "@/components/native-tip";
import { Spinner } from "@/components/app/ui-kit";
import { fetchJsonOk } from "@/lib/client-api";
import { I18nProvider, t, useI18n } from "@/lib/i18n";
import type { DiskDTO } from "@/lib/types";

/**
 * Отдельное окно Windows «Анализ места» (src-tauri/src/client_routes.rs → /api/app/space).
 * Открывается в одном экземпляре: повторное нажатие кнопки просто выводит окно на передний план.
 * Модального оверлея здесь нет — анализатор занимает всё окно (embedded).
 * В веб-режиме (headless) ядро отвечает ошибкой, и та же страница открывается вкладкой.
 */

/** Оставляем только буквы и цифры: ядро передаёт «C», а code диска — «C:». */
const diskKey = (s: string) => s.toUpperCase().replace(/[^A-Z0-9]/g, "");

function SpaceWindow() {
  const [disk, setDisk] = useState<DiskDTO | null>(null);
  const [missing, setMissing] = useState(false);

  useEffect(() => {
    const key = diskKey(new URLSearchParams(window.location.search).get("disk") ?? "");
    void fetchJsonOk<{ disks: DiskDTO[] }>("/api/state").then((state) => {
      const found = state?.disks?.find((d) => !!key && (diskKey(d.code) === key || diskKey(d.id) === key || diskKey(d.target) === key));
      if (found) setDisk(found);
      else setMissing(true);
    });
  }, []);

  // Команды рамки окна — через ядро. Без «window» команда ушлась бы ГЛАВНОМУ окну,
  // поэтому всегда указываем подпись «space». Кнопки рамки показываем только внутри Tauri:
  // в обычной вкладке браузера ядро отвечает ошибкой, а рамкой управляет сам браузер.
  const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
  const windowAction = useCallback(
    (action: "minimize" | "maximize" | "close" | "drag") => {
      void fetchJsonOk("/api/app/window", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ action, window: "space" }),
      }).then((r) => {
        // ядра рядом нет (веб-режим): закрыть вкладку средствами браузера
        if (r === null && action === "close") window.close();
      });
    },
    [],
  );

  if (!disk) {
    return (
      <div className="flex h-screen flex-col items-center justify-center gap-3 bg-background text-foreground">
        {missing ? (
          <div className="text-sm text-muted-foreground">{t("Диск не найден")}</div>
        ) : (
          <>
            <Spinner className="h-6 w-6 text-info" />
            <div className="text-sm text-muted-foreground">{t("Загружаем диск…")}</div>
          </>
        )}
      </div>
    );
  }

  return (
    <SpaceAnalyzerDialog
      disk={disk}
      open
      embedded
      onOpenChange={(o) => {
        if (!o) windowAction("close");
      }}
      onWindowAction={windowAction}
    />
  );
}

// При смене языка содержимое пересоздаётся (key) — обычная функция t() перерисовывает строки.
function Bridge() {
  const { lang } = useI18n();
  return (
    <TruncateTooltipProvider>
      <NoContextMenu />
      <SpaceWindow key={lang} />
    </TruncateTooltipProvider>
  );
}

export default function SpacePage() {
  return (
    <I18nProvider>
      <Bridge />
    </I18nProvider>
  );
}
