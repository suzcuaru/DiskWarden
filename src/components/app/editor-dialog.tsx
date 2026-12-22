"use client";

// Единый каркас редакторов правил очистки и правил архивации:
// слева — содержимое выбранной вкладки (прокручивается внутри),
// справа — вертикальное меню вкладок и общие переключатели правила.

import type { ReactNode } from "react";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { t } from "@/lib/i18n";
import { Dialog } from "./ui-kit";

export interface EditorDialogTab {
  id: string;
  label: string;
  icon?: ReactNode;
  disabled?: boolean;
}

interface EditorDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  id: string;
  testId?: string;
  closeId?: string;
  busy?: boolean;
  /** имя правила в заголовке-поле ввода */
  name: string;
  onNameChange: (value: string) => void;
  namePlaceholder?: string;
  nameAriaLabel?: string;
  nameError?: boolean;
  /** id поля имени; по умолчанию `${id}-name-input` */
  nameInputId?: string;
  tabs: EditorDialogTab[];
  activeTab: string;
  onTabChange: (id: string) => void;
  /** общие настройки правила под меню вкладок */
  sidebar?: ReactNode;
  footer?: ReactNode;
  children?: ReactNode;
}

export function EditorDialog({
  open,
  onOpenChange,
  id,
  testId,
  closeId,
  busy,
  name,
  onNameChange,
  namePlaceholder,
  nameAriaLabel,
  nameError,
  nameInputId,
  tabs,
  activeTab,
  onTabChange,
  sidebar,
  footer,
  children,
}: EditorDialogProps) {
  const active = tabs.find((x) => x.id === activeTab) ?? tabs[0];
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      id={id}
      testId={testId ?? id}
      closeId={closeId}
      size="xl"
      busy={busy}
      bodyClassName="overflow-hidden p-0"
      title={
        <Input
          id={nameInputId ?? `${id}-name-input`}
          value={name}
          autoFocus
          aria-invalid={nameError}
          aria-label={nameAriaLabel ?? t("Название правила")}
          placeholder={namePlaceholder ?? t("Название правила")}
          onChange={(e) => onNameChange(e.target.value)}
          className={cn(
            "h-8 min-w-0 flex-1 max-w-[30rem] text-sm font-semibold",
            nameError && "border-destructive ring-1 ring-destructive",
          )}
        />
      }
      footer={footer}
    >
      <div className="flex h-[min(66vh,470px)] min-h-0" id={`${id}-editor`}>
        <div
          id={`${id}-tab-content`}
          role="tabpanel"
          aria-label={active ? t(active.label) : undefined}
          className="app-scroll min-h-0 min-w-0 flex-1 space-y-3 overflow-y-auto p-4"
        >
          {children}
        </div>
        <aside
          id={`${id}-sidebar`}
          className="flex w-36 shrink-0 flex-col border-l border-border bg-muted/25 sm:w-48"
        >
          <nav
            role="tablist"
            aria-orientation="vertical"
            aria-label={t("Разделы")}
            className="shrink-0 space-y-1 p-2.5"
            id={`${id}-tabs`}
            onKeyDown={(e) => {
              const list = tabs.filter((x) => !x.disabled);
              const idx = list.findIndex((x) => x.id === activeTab);
              if (idx < 0) return;
              let next = -1;
              if (e.key === "ArrowDown") next = (idx + 1) % list.length;
              else if (e.key === "ArrowUp") next = (idx - 1 + list.length) % list.length;
              else if (e.key === "Home") next = 0;
              else if (e.key === "End") next = list.length - 1;
              if (next >= 0) {
                e.preventDefault();
                onTabChange(list[next].id);
                requestAnimationFrame(() => {
                  const el = document.getElementById(`${id}-tab-${list[next].id}`);
                  (el as HTMLButtonElement | null)?.focus();
                });
              }
            }}
          >
            {tabs.map((tab) => {
              const on = tab.id === activeTab;
              return (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  id={`${id}-tab-${tab.id}`}
                  aria-selected={on}
                  aria-controls={`${id}-tab-content`}
                  disabled={tab.disabled}
                  onClick={() => onTabChange(tab.id)}
                  className={cn(
                    "flex w-full items-center gap-2 rounded-lg border px-2.5 py-2 text-left text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40",
                    on
                      ? "border-border bg-card text-foreground shadow-sm"
                      : "border-transparent text-muted-foreground hover:bg-accent/60 hover:text-foreground",
                  )}
                >
                  {tab.icon && <span className="shrink-0 [&>svg]:h-3.5 [&>svg]:w-3.5">{tab.icon}</span>}
                  <span className="min-w-0 flex-1 truncate">{t(tab.label)}</span>
                </button>
              );
            })}
          </nav>
          {sidebar && (
            <div
              id={`${id}-sidebar-globals`}
              className="app-scroll min-h-0 flex-1 space-y-2 overflow-y-auto border-t border-border p-2.5"
            >
              {sidebar}
            </div>
          )}
        </aside>
      </div>
    </Dialog>
  );
}
