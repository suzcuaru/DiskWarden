"use client";

import * as DialogPrimitive from "@radix-ui/react-dialog";
import { Maximize2, Minimize2, X } from "lucide-react";
import { useState } from "react";

import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

const SIZE_CLASS: Record<string, string> = {
  sm: "max-w-sm",
  md: "max-w-xl",
  lg: "max-w-2xl",
  xl: "max-w-4xl",
  fullsize: "h-[90vh] w-[94vw] max-w-none",
};

interface AppDialogProps {
  open: boolean;
  /** закрытие по Escape/фону/крестику; при busy диалог не закрывается вовсе */
  onOpenChange: (open: boolean) => void;
  title: React.ReactNode;
  /** серая строка под заголовком (aria через Radix Description) */
  description?: React.ReactNode;
  icon?: React.ReactNode;
  /** доп. содержимое в шапке справа от заголовка (плашки, счётчики) */
  headerExtra?: React.ReactNode;
  children?: React.ReactNode;
  /** закреплённая нижняя панель действий */
  footer?: React.ReactNode;
  size?: keyof typeof SIZE_CLASS;
  /** показывать кнопку разворота на весь экран (для больших списков/превью) */
  expandable?: boolean;
  /** идёт операция — запретить закрытие */
  busy?: boolean;
  id?: string;
  testId?: string;
  /** id крестика (сохраняем прежние id кнопок закрытия) */
  closeId?: string;
  /** подпись крестика, когда закрытие что-то отменяет (например, остановка скана) */
  closeLabel?: string;
  /** для подтверждений: alertdialog */
  role?: "dialog" | "alertdialog";
  className?: string;
  bodyClassName?: string;
  /** без крестика и без закрытия по фону (кастомные кнопки в футере) */
  hideClose?: boolean;
}

/**
 * Единственное модальное окно приложения (docs/DESIGN.md §6) на Radix Dialog:
 * фокус-трап, Escape, aria — от примитива; шапка/тело/футер и z-слой — наши.
 * Прежние шесть самописных оверлеев (модалка очистки, редакторы правил/архива,
 * OverlayDialog, подтверждение выхода трея) — этот компонент.
 */
export function AppDialog({
  open,
  onOpenChange,
  title,
  description,
  icon,
  headerExtra,
  children,
  footer,
  size = "md",
  expandable,
  busy,
  id,
  testId,
  closeId,
  closeLabel,
  role = "dialog",
  className,
  bodyClassName,
  hideClose,
}: AppDialogProps) {
  const [expanded, setExpanded] = useState(false);
  const effective = expandable && expanded ? "fullsize" : size;
  const blockDismiss = (e: Event) => {
    if (busy) e.preventDefault();
  };
  return (
    <DialogPrimitive.Root open={open} onOpenChange={(o) => { if (!busy) onOpenChange(o); }}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay
          className="fixed inset-0 z-60 bg-black/50 backdrop-blur-sm duration-150 data-[state=open]:animate-in data-[state=open]:fade-in data-[state=closed]:animate-out data-[state=closed]:fade-out"
        />
        <DialogPrimitive.Content
          id={id}
          role={role}
          data-testid={testId}
          data-overlay="true"
          onEscapeKeyDown={blockDismiss}
          onPointerDownOutside={blockDismiss}
          onInteractOutside={blockDismiss}
          className={cn(
            "fixed left-1/2 top-1/2 z-60 flex max-h-[88vh] w-full max-w-[calc(100%-2rem)] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-xl border border-border bg-card shadow-xl duration-150",
            "data-[state=open]:animate-in data-[state=open]:fade-in data-[state=open]:zoom-in-95 data-[state=closed]:animate-out data-[state=closed]:fade-out data-[state=closed]:zoom-out-95",
            SIZE_CLASS[effective],
            className,
          )}
        >
          {/* шапка */}
          <div className="flex items-center gap-2 border-b border-border py-3 pl-4 pr-3">
            {icon}
            <div className="min-w-0 flex-1">
              <DialogPrimitive.Title className="flex min-w-0 flex-wrap items-center gap-2 text-sm font-semibold leading-tight">
                <span className="truncate">{title}</span>
                {headerExtra}
              </DialogPrimitive.Title>
              {description && (
                <DialogPrimitive.Description className="mt-0.5 truncate text-[11px] text-muted-foreground">
                  {description}
                </DialogPrimitive.Description>
              )}
            </div>
            {expandable && (
              <button
                type="button"
                id={id ? `${id}-expand` : undefined}
                aria-label={expanded ? t("Свернуть окно") : t("Развернуть на весь экран")}
                onClick={() => setExpanded((v) => !v)}
                className="rounded-md p-1.5 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
              >
                {expanded ? <Minimize2 className="h-4 w-4" /> : <Maximize2 className="h-4 w-4" />}
              </button>
            )}
            {!hideClose && (
              <button
                type="button"
                id={closeId}
                aria-label={closeLabel ?? t("Закрыть")}
                title={closeLabel}
                disabled={busy}
                onClick={() => onOpenChange(false)}
                className="rounded-md p-1.5 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-40"
              >
                <X className="h-4 w-4" />
              </button>
            )}
          </div>

          {/* тело — единственная прокручиваемая часть окна */}
          <div className={cn("app-scroll min-h-0 flex-1 overflow-y-auto p-4", bodyClassName)}>{children}</div>

          {/* футер — закреплён */}
          {footer && <div className="border-t border-border px-4 py-3">{footer}</div>}
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}
