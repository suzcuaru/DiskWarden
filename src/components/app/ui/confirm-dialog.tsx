"use client";

import { Trash2 } from "lucide-react";

import { t } from "@/lib/i18n";
import { Button } from "@/components/ui/button";
import { AppDialog } from "./dialog";

interface ConfirmDialogProps {
  open: boolean;
  /** уникальный id: кнопки получают {id}-cancel и {id}-confirm (прежний контракт ConfirmOverlay) */
  id: string;
  title: string;
  body?: React.ReactNode;
  confirmLabel: string;
  cancelLabel?: string;
  /** подтвердить нельзя отменить — красная кнопка; false → обычная основная */
  destructive?: boolean;
  busy?: boolean;
  onCancel: () => void;
  onConfirm: () => void | Promise<void>;
}

/**
 * Единое подтверждение действия (docs/DESIGN.md §6): красная иконка, пояснение,
 * «Отмена» + подтверждение. Прежний ConfirmOverlay и подтверждение выхода трея — этот компонент.
 */
export function ConfirmDialog({ open, id, title, body, confirmLabel, cancelLabel, destructive = true, busy, onCancel, onConfirm }: ConfirmDialogProps) {
  return (
    <AppDialog
      open={open}
      onOpenChange={(o) => { if (!o) onCancel(); }}
      role="alertdialog"
      title={title}
      size="sm"
      busy={busy}
      id={id}
      testId={id}
      bodyClassName="pt-3 pb-1"
      footer={
        <div className="flex justify-end gap-2">
          <Button id={`${id}-cancel`} variant="outline" size="sm" onClick={onCancel}>
            {cancelLabel ?? t("Отмена")}
          </Button>
          <Button id={`${id}-confirm`} size="sm" variant={destructive ? "destructive" : "default"} onClick={() => void onConfirm()}>
            {confirmLabel}
          </Button>
        </div>
      }
    >
      <div className="flex items-start gap-3">
        <div className={destructive
          ? "flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-destructive/10"
          : "flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-primary/10"}
        >
          <Trash2 className={destructive ? "h-4 w-4 text-destructive" : "h-4 w-4 text-success"} />
        </div>
        <p className="text-xs leading-relaxed text-muted-foreground">{body}</p>
      </div>
    </AppDialog>
  );
}
