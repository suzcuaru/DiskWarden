"use client";

// Контекстное меню деревьев (анализ места, окно очистки): выделить/снять
// выделение, удалить в корзину, удалить навсегда. Закрывается по клику вне,
// Escape и скроллу. Никаких нативных меню браузера — правый клик перехвачен.

import { useEffect } from "react";
import { ArchiveRestore, Hand, Trash2 } from "lucide-react";
import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export interface TreeMenuState {
  x: number;
  y: number;
  path: string;
  name: string;
  isDir: boolean;
  selected: boolean;
}

interface TreeMenuProps {
  menu: TreeMenuState | null;
  onClose: () => void;
  onToggle: (path: string, isDir: boolean) => void;
  onDelete: (path: string, mode: "recycle" | "permanent") => void;
  /** false — пункты удаления не показываются (окно правил: дерево только для выбора папок) */
  canDelete?: boolean;
}

const item = "flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-xs transition-colors hover:bg-accent/60 disabled:opacity-50";

export function TreeMenu({ menu, onClose, onToggle, onDelete, canDelete = true }: TreeMenuProps) {
  useEffect(() => {
    if (!menu) return;
    const close = () => onClose();
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") onClose(); };
    window.addEventListener("click", close);
    window.addEventListener("resize", close);
    window.addEventListener("scroll", close, true);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("click", close);
      window.removeEventListener("resize", close);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("keydown", key);
    };
  }, [menu, onClose]);

  if (!menu) return null;
  // меню не вылезает за края окна
  const W = 220;
  const x = Math.max(8, Math.min(menu.x, window.innerWidth - W - 8));
  const y = Math.max(8, Math.min(menu.y, window.innerHeight - 130));
  return (
    <div
      id="tree-context-menu"
      role="menu"
      className="fixed z-70 w-56 rounded-xl border border-border bg-popover p-1 shadow-lg"
      style={{ left: x, top: y }}
    >
      <button type="button" role="menuitem" className={item} onClick={() => { onToggle(menu.path, menu.isDir); onClose(); }}>
        <Hand className="h-3.5 w-3.5" />
        {menu.selected ? t("Снять выделение") : t("Выделить")}
      </button>
      {canDelete && (
        <>
          <button type="button" role="menuitem" className={cn(item, "text-warning hover:bg-warning/10")} onClick={() => { onDelete(menu.path, "recycle"); onClose(); }}>
            <ArchiveRestore className="h-3.5 w-3.5" />
            {t("Удалить в корзину")}
          </button>
          <button type="button" role="menuitem" className={cn(item, "text-destructive hover:bg-destructive/10")} onClick={() => { onDelete(menu.path, "permanent"); onClose(); }}>
            <Trash2 className="h-3.5 w-3.5" />
            {t("Удалить навсегда")}
          </button>
        </>
      )}
    </div>
  );
}
