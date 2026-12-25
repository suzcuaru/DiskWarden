"use client";

import { useCallback, useEffect, useState } from "react";

import { CleanupWindow } from "@/components/app/sections/cleanup/cleanup-window";
import { TruncateTooltipProvider } from "@/components/app/custom-tooltip";
import { NoContextMenu } from "@/components/native-tip";
import { Dialog, DiskIcon, Spinner } from "@/components/app/ui-kit";
import { fetchJsonOk } from "@/lib/client-api";
import { I18nProvider, t, useI18n } from "@/lib/i18n";
import type { DiskDTO, StateDTO } from "@/lib/types";

/**
 * Отдельное окно Windows «Очистка» (src-tauri/src/client_routes.rs → /api/app/cleanup).
 * При запуске без диска показывается выбор диска; после выбора адрес окна
 * заменяется на /cleanup.html?disk=<буква> — как у окна «Анализ места».
 */

const diskKey = (s: string) => s.toUpperCase().replace(/[^A-Z0-9]/g, "");

function CleanupPageView() {
  const [state, setState] = useState<StateDTO | null>(null);
  const [disk, setDisk] = useState<DiskDTO | null>(null);

  useEffect(() => {
    void fetchJsonOk<StateDTO>("/api/state").then((s) => {
      if (!s) return;
      setState(s);
      const key = diskKey(new URLSearchParams(window.location.search).get("disk") ?? "");
      const found = s.disks?.find((d) => !!key && (diskKey(d.code) === key || diskKey(d.id) === key || diskKey(d.target) === key));
      if (found) setDisk(found);
    });
  }, []);

  // Команды рамки окна — через ядро с подписью «cleanup», иначе команда уйдёт главному окну.
  const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
  const windowAction = useCallback((action: "minimize" | "maximize" | "close" | "drag") => {
    void fetchJsonOk("/api/app/window", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ action, window: "cleanup" }),
    }).then((r) => {
      if (r === null && action === "close") window.close();
    });
  }, []);

  const pickDisk = (d: DiskDTO) => {
    const url = new URL(window.location.href);
    url.searchParams.set("disk", diskKey(d.code));
    window.location.replace(url.toString());
  };

  if (!state) {
    return (
      <div className="flex h-screen flex-col items-center justify-center gap-3 bg-background text-foreground">
        <Spinner className="h-6 w-6 text-info" />
        <span className="text-sm text-muted-foreground">{t("Загружаем диски…")}</span>
      </div>
    );
  }

  if (!disk) {
    return (
      <Dialog
        open
        embedded
        onOpenChange={(o) => { if (!o) windowAction("close"); }}
        id="cleanup-pick-disk"
        title={t("Выберите диск для очистки")}
        description={t("Окно очистки работает с одним диском; другой можно выбрать заново.")}
        size="lg"
        onWindowAction={windowAction}
        bodyClassName="p-3"
      >
        <div className="grid gap-2 sm:grid-cols-2">
          {state.disks.map((d) => (
            <button
              key={d.id}
              type="button"
              id={`cleanup-pick-${diskKey(d.code)}`}
              className="flex items-center gap-3 rounded-lg border border-border px-3 py-2.5 text-left transition-colors hover:border-success hover:bg-success/10"
              onClick={() => pickDisk(d)}
            >
              <DiskIcon kind={d.kind} driveType={d.driveType} virtual={d.virtualDisk} className="h-5 w-5 shrink-0" />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium">{d.name || d.code}</span>
                <span className="block truncate text-xs text-muted-foreground">{d.code} · {d.target}</span>
              </span>
            </button>
          ))}
        </div>
      </Dialog>
    );
  }

  return <CleanupWindow disk={disk} onWindowAction={windowAction} />;
}

function Bridge() {
  const { lang } = useI18n();
  return (
    <TruncateTooltipProvider>
      <NoContextMenu />
      <CleanupPageView key={lang} />
    </TruncateTooltipProvider>
  );
}

export default function CleanupPage() {
  return (
    <I18nProvider>
      <Bridge />
    </I18nProvider>
  );
}
