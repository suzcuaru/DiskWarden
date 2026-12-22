"use client";

import * as DialogPrimitive from "@radix-ui/react-dialog";
import { Maximize2, Minus, Minimize2, Square, X } from "lucide-react";
import { useState } from "react";

import { t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

const SIZE_CLASS: Record<string, string> = {
  sm: "max-w-sm",
  md: "max-w-xl",
  lg: "max-w-2xl",
  xl: "max-w-4xl",
  "2xl": "max-w-6xl",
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
  /** действия справа в строке заголовка, прямо перед кнопкой разворота */
  headerActions?: React.ReactNode;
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
  /** встроить как содержимое отдельного окна: без оверлея, без модального фокуса,
      без мини-анимаций — занимает всё окно и выглядит как обычная страница приложения */
  embedded?: boolean;
  /** окно без рамки (Tauri): шапка становится строкой заголовка окна — тянется мышью
      и получает кнопки свернуть/развернуть/закрыть; крестик диалога при этом не нужен */
  onWindowAction?: (action: "minimize" | "maximize" | "close" | "drag") => void;
  /** кнопки свернуть/развернуть/закрыть в строке заголовка (по умолчанию есть);
      для окна без рамки их можно убрать — заголовок остаётся перетаскиваемым */
  captionButtons?: boolean;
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
  headerActions,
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
  embedded,
  onWindowAction,
  captionButtons = true,
}: AppDialogProps) {
  const [expanded, setExpanded] = useState(false);
  const effective = expandable && expanded ? "fullsize" : size;
  const blockDismiss = (e: Event) => {
    if (busy) e.preventDefault();
  };
  // строка заголовка окна: тянем из любого свободного места шапки, кроме кнопок и полей;
  // двойной клик по свободному месту — развернуть/восстановить (как в главном окне)
  const dragStart = (e: React.MouseEvent<HTMLElement>) => {
    const el = e.target as HTMLElement;
    if (e.button === 0 && !el.closest("button, a, input, select, textarea, [data-no-drag]")) onWindowAction?.("drag");
  };
  const dblClick = (e: React.MouseEvent<HTMLElement>) => {
    const el = e.target as HTMLElement;
    if (!el.closest("button, a, input, select, textarea, [data-no-drag]")) onWindowAction?.("maximize");
  };

  return (
    <DialogPrimitive.Root modal={!embedded} open={open} onOpenChange={(o) => { if (!busy) onOpenChange(o); }}>
      <DialogPrimitive.Portal>
        {!embedded && (
          <DialogPrimitive.Overlay
            className="dw-overlay-anim fixed inset-0 z-60 bg-black/50 backdrop-blur-sm"
          />
        )}
        <DialogPrimitive.Content
          id={id}
          role={role}
          data-testid={testId}
          data-overlay="true"
          onEscapeKeyDown={blockDismiss}
          onPointerDownOutside={blockDismiss}
          onInteractOutside={blockDismiss}
          // отдельное окно: без автофокуса на первой кнопке — иначе сразу после открытия
          // на «Отменить» висит фокус-кольцо, которого никто не просил
          onOpenAutoFocus={embedded ? (e) => e.preventDefault() : undefined}
          className={cn(
            embedded
              ? "fixed inset-0 z-auto flex h-screen w-screen flex-col overflow-hidden bg-background text-foreground"
              : "fixed left-1/2 top-1/2 z-60 flex max-h-[88vh] w-full max-w-[calc(100%-2rem)] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-xl border border-border bg-card shadow-xl duration-150",
            !embedded && "dw-dialog-anim",
            !embedded && SIZE_CLASS[effective],
            className,
          )}
        >
          {/* шапка; в отдельном окне без рамки — ещё и строка заголовка окна */}
          <div
            className={cn("flex items-center gap-2 pr-3", onWindowAction ? "min-h-14 py-2 pl-4" : "border-b border-border py-3 pl-4")}
            onMouseDown={onWindowAction ? dragStart : undefined}
            onDoubleClick={onWindowAction ? dblClick : undefined}
          >
            {icon}
            <div className="min-w-0 flex-1">
              <DialogPrimitive.Title className="flex min-w-0 flex-wrap items-center gap-2 text-sm font-semibold leading-tight">
                <span className={typeof title === "string" || typeof title === "number" ? "truncate" : "flex min-w-0 flex-1 items-center"}>{title}</span>
                {headerExtra}
              </DialogPrimitive.Title>
              {description && (
                <DialogPrimitive.Description className="mt-0.5 truncate text-[11px] text-muted-foreground">
                  {description}
                </DialogPrimitive.Description>
              )}
            </div>
            {onWindowAction && captionButtons && (
              <div className="-mr-2 flex shrink-0 items-center" data-no-drag>
                <button
                  type="button"
                  id={id ? `${id}-win-min` : undefined}
                  aria-label={t("Свернуть окно")}
                  className="flex h-8 w-10 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
                  onClick={() => onWindowAction("minimize")}
                >
                  <Minus className="h-4 w-4" />
                </button>
                <button
                  type="button"
                  id={id ? `${id}-win-max` : undefined}
                  aria-label={t("Развернуть или восстановить окно")}
                  className="flex h-8 w-10 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
                  onClick={() => onWindowAction("maximize")}
                >
                  <Square className="h-3.5 w-3.5" />
                </button>
                <button
                  type="button"
                  id={id ? `${id}-win-close` : undefined}
                  aria-label={closeLabel ?? t("Закрыть")}
                 
                  disabled={busy}
                  onClick={() => onOpenChange(false)}
                  className="flex h-8 w-10 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-red-500 hover:text-white disabled:opacity-40"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>
            )}
            {headerActions && (
              <div className="flex shrink-0 items-center gap-1" data-no-drag>{headerActions}</div>
            )}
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
            {!hideClose && !onWindowAction && (
              <button
                type="button"
                id={closeId}
                aria-label={closeLabel ?? t("Закрыть")}
               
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
