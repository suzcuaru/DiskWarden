"use client";

import { t } from "@/lib/i18n";

import { useEffect, useRef, useState } from "react";
import { ChevronsLeft, ChevronsRight, Clock, MoreHorizontal, Power, Sparkles } from "lucide-react";
import { Spinner } from "./ui-kit";
import { cn, isWebMode } from "@/lib/utils";
import type { SettingsDTO } from "@/lib/types";

interface TrayMenuProps {
  /** свёрнутая панель: кнопка — квадрат 44×44 без подписи; развёрнутая — строка с подписью */
  compact?: boolean;
  settings: SettingsDTO;
  onQuickClean: () => Promise<void>;
  onTogglePause: () => Promise<void>;
  cleaning: boolean;
  /** свернуть окно в трей — программа продолжит работу */
  onCollapse: () => void;
  /** состояние и переключатель боковой панели (пункт меню вместо кнопки в самой панели) */
  navWide?: boolean;
  onToggleNav?: () => void;
}

/**
 * Кнопка «Ещё» в нижней группе сайдбара (раньше — меню логотипа в шапке):
 * быстрая очистка, пауза правил, свернуть в трей, свернуть боковую панель.
 * Состав кнопок настраивается во вкладке «Настройки».
 * Меню открывается справа от кнопки через fixed-позиционирование —
 * прокрутка сайдбара (overflow) его не обрезает.
 */
export function TrayMenu({ compact, settings, onQuickClean, onTogglePause, cleaning, onCollapse, navWide, onToggleNav }: TrayMenuProps) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const trigRef = useRef<HTMLButtonElement>(null);
  // позиция меню: правее кнопки, низ меню — по низу кнопки (px от низа вьюпорта)
  const [menuPos, setMenuPos] = useState<{ left: number; bottom: number } | null>(null);

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);

  const toggle = () => {
    if (!open) {
      const r = trigRef.current?.getBoundingClientRect();
      if (r) setMenuPos({ left: r.right + 8, bottom: window.innerHeight - r.bottom });
    }
    setOpen((o) => !o);
  };

  type TrayItem = { id: string; icon: React.ReactNode; label: string; hint?: string; action: () => void };
  // по просьбе пользователя убраны «Открыть панель», «Журнал событий» и «Настройки»
  const candidates: { item: TrayItem; enabled: boolean }[] = [
    { enabled: settings.trayItemQuick, item: { id: "tray-quick", icon: cleaning ? <Spinner className="h-4 w-4" /> : <Sparkles className="h-4 w-4" />, label: cleaning ? t("Очистка…") : t("Быстрая очистка"), hint: t("корзина, temp, кэш"), action: () => onQuickClean() } },
    { enabled: settings.trayItemPause, item: { id: "tray-pause", icon: <Clock className="h-4 w-4" />, label: settings.rulesPaused ? t("Возобновить правила") : t("Пауза правил"), hint: settings.rulesPaused ? t("правила остановлены") : t("правила активны"), action: () => onTogglePause() } },
    { enabled: settings.trayItemExit && !isWebMode(), item: { id: "tray-exit", icon: <Power className="h-4 w-4" />, label: t("Свернуть в трей"), hint: t("движок продолжит работу"), action: onCollapse } },
  ];
  const items = candidates.filter((c) => c.enabled).map((c) => c.item);

  return (
    <div ref={rootRef} className={cn("relative", !compact && "w-full")} id="tray-root" data-testid="tray-root">
      <button
        type="button"
        ref={trigRef}
        id="btn-more"
        aria-label={t("Меню DiskWarden")}
        aria-expanded={open}
        aria-haspopup="menu"
        onClick={toggle}
        className={cn(
          // как кнопки навигации сайдбара: без фона и обводки, активный пункт — зелёный
          "group relative flex items-center rounded-lg text-sm font-medium transition-colors",
          compact ? "h-11 w-11 justify-center" : "w-full gap-3 px-3 py-2.5",
          open ? "text-success" : "text-muted-foreground hover:text-foreground",
        )}
      >
        <MoreHorizontal className="h-5 w-5" />
        {!compact && <span className="truncate leading-tight">{t("Ещё")}</span>}
      </button>

      {open && menuPos && (
        <div
          id="tray-menu"
          role="menu"
          aria-label={t("Меню трея DiskWarden")}
          data-overlay="true"
          style={{ position: "fixed", left: menuPos.left, bottom: menuPos.bottom }}
          className="z-50 w-72 overflow-hidden rounded-xl border border-border bg-popover p-1.5 shadow-2xl animate-in fade-in zoom-in-95 duration-150"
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
                className="flex w-full items-center gap-3 rounded-lg px-3 py-2.5 text-left text-sm transition-colors hover:bg-accent"
              >
                {/* по просьбе пользователя: у иконок нет фоновых боксов — только сама иконка */}
                <span className="flex h-9 w-9 shrink-0 items-center justify-center text-muted-foreground">{item.icon}</span>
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
                className="mt-1 flex w-full items-center gap-3 rounded-lg border-t border-border px-3 py-2.5 text-left text-sm transition-colors hover:bg-accent"
              >
                <span className="flex h-9 w-9 shrink-0 items-center justify-center text-muted-foreground">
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
