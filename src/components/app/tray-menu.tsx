"use client";

import { t } from "@/lib/i18n";

import { useEffect, useRef, useState } from "react";
import { ChevronsLeft, ChevronsRight, Clock, LayoutDashboard, Power, ScrollText, Settings, Sparkles, HardDrive } from "lucide-react";
import { Spinner } from "./ui-kit";
import { cn } from "@/lib/utils";
import type { SectionId } from "./sections";
import type { DiskDTO, SettingsDTO } from "@/lib/types";

interface TrayMenuProps {
  /** режим логотипа в шапке: весь блок (иконка+название+подзаголовок) — триггер меню */
  asLogo?: boolean;
  settings: SettingsDTO;
  disks: DiskDTO[];
  /** версия движка из /api/state (раньше была захардкожена — единый источник теперь один) */
  version?: string | null;
  onNavigate: (s: SectionId) => void;
  onQuickClean: () => Promise<void>;
  onTogglePause: () => Promise<void>;
  cleaning: boolean;
  /** состояние и переключатель боковой панели (пункт меню вместо кнопки в самой панели) */
  navWide?: boolean;
  onToggleNav?: () => void;
}

/**
 * Меню логотипа DiskWarden в шапке (и компактная иконка для других мест).
 * Состав кнопок и содержимое подсказки при наведении настраиваются во вкладке «Настройки».
 */
export function TrayMenu({ asLogo, settings, disks, onNavigate, onQuickClean, onTogglePause, cleaning, navWide, onToggleNav }: TrayMenuProps) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);

  type TrayItem = { id: string; icon: React.ReactNode; label: string; hint?: string; action: () => void };
  const candidates: { item: TrayItem; enabled: boolean }[] = [
    { enabled: settings.trayItemOpen, item: { id: "tray-open", icon: <LayoutDashboard className="h-4 w-4" />, label: t("Открыть панель"), action: () => onNavigate("overview") } },
    { enabled: settings.trayItemQuick, item: { id: "tray-quick", icon: cleaning ? <Spinner className="h-4 w-4" /> : <Sparkles className="h-4 w-4" />, label: cleaning ? t("Очистка…") : t("Быстрая очистка"), hint: t("корзина, temp, кэш"), action: () => onQuickClean() } },
    { enabled: settings.trayItemPause, item: { id: "tray-pause", icon: <Clock className="h-4 w-4" />, label: settings.rulesPaused ? t("Возобновить правила") : t("Пауза правил"), hint: settings.rulesPaused ? t("правила остановлены") : t("правила активны"), action: () => onTogglePause() } },
    { enabled: settings.trayItemLogs, item: { id: "tray-logs", icon: <ScrollText className="h-4 w-4" />, label: t("Журнал событий"), action: () => onNavigate("logs") } },
    { enabled: settings.trayItemSettings, item: { id: "tray-settings", icon: <Settings className="h-4 w-4" />, label: t("Настройки"), action: () => onNavigate("settings") } },
    { enabled: settings.trayItemExit, item: { id: "tray-exit", icon: <Power className="h-4 w-4" />, label: t("Свернуть в трей"), hint: t("движок продолжит работу"), action: () => onNavigate("overview") } },
  ];
  const items = candidates.filter((c) => c.enabled).map((c) => c.item);

  return (
    <div ref={rootRef} className="relative" id="tray-root" data-testid="tray-root">
      {/* тултип при наведении убран по просьбе пользователя — загромождал интерфейс */}
      <button
          type="button"
          id={asLogo ? "app-logo" : "tray-btn"}
          aria-label={t("Меню DiskWarden")}
          aria-expanded={open}
          aria-haspopup="menu"
          onClick={() => setOpen((o) => !o)}
          className={
            asLogo
              ? cn(
                  "flex shrink-0 items-center gap-2.5 rounded-xl pl-1 pr-1.5 py-1 transition-colors hover:bg-accent/60",
                  open && "bg-accent/60"
                )
              : cn(
                  "relative flex h-9 w-9 items-center justify-center rounded-lg border border-border bg-card text-foreground shadow-sm transition-all hover:bg-accent hover:shadow",
                  open && "bg-accent ring-1 ring-ring/50"
                )
          }
        >
          {asLogo ? (
            <>
              {/* по просьбе пользователя: у логотипа нет точки статуса, версии и подзаголовка — только иконка и имя */}
              <span className="flex h-10 w-10 items-center justify-center rounded-xl bg-success/10">
                <HardDrive className={cn("h-5 w-5 text-success", cleaning && "animate-pulse")} />
              </span>
              <span className="min-w-0 text-left">
                <span className="flex items-center truncate text-lg font-bold tracking-tight">DiskWarden</span>
              </span>
            </>
          ) : (
            <>
              <HardDrive className="h-4 w-4 text-success" />
              <span className={cn("absolute -right-0.5 -top-0.5 h-2 w-2 rounded-full ring-2 ring-background", settings.rulesPaused ? "bg-warning" : "bg-success")} />
            </>
          )}
        </button>

      {open && (
        <div
          id="tray-menu"
          role="menu"
          aria-label={t("Меню трея DiskWarden")}
          data-overlay="true"
          className="absolute left-0 z-50 mt-2 w-64 overflow-hidden rounded-xl border border-border bg-popover p-1.5 shadow-2xl animate-in fade-in zoom-in-95 duration-150"
        >
          {items.length === 0 ? (
            <div className="px-2.5 py-3 text-xs text-muted-foreground">{t("Все пункты меню отключены в настройках")}</div>
          ) : (
            <>
            {items.map((item) => (
              <button
                key={item.id}
                type="button"
                role="menuitem"
                id={item.id}
                onClick={() => {
                  setOpen(false);
                  item.action();
                }}
                className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-sm transition-colors hover:bg-accent"
              >
                <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-md border border-border bg-muted/50 text-muted-foreground">{item.icon}</span>
                <span className="flex min-w-0 flex-col">
                  <span className="truncate">{item.label}</span>
                  {item.hint && <span className="truncate text-[11px] text-muted-foreground">{item.hint}</span>}
                </span>
              </button>
            ))}
            {/* сворачивание боковой панели — теперь здесь, а не кнопкой в самой панели */}
            {onToggleNav && (
              <button
                type="button"
                role="menuitem"
                id="tray-nav-toggle"
                onClick={() => {
                  setOpen(false);
                  onToggleNav();
                }}
                className="mt-1 flex w-full items-center gap-2.5 rounded-lg border-t border-border px-2.5 pt-2 text-left text-sm transition-colors hover:bg-accent"
              >
                <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-md border border-border bg-muted/50 text-muted-foreground">
                  {navWide ? <ChevronsLeft className="h-4 w-4" /> : <ChevronsRight className="h-4 w-4" />}
                </span>
                <span className="flex min-w-0 flex-col">
                  <span className="truncate">{navWide ? t("Свернуть боковую панель") : t("Развернуть боковую панель")}</span>
                </span>
              </button>
            )}
            </>
          )}
        </div>
      )}
    </div>
  );
}
