"use client";

// Копируемый по клику текст: модель диска, серийный номер и т.п.
// Клик не всплывает к родительской карточке/строке (чтобы не открыть диск).

import { useState } from "react";
import { Check, Copy } from "lucide-react";
import { t } from "@/lib/i18n";
import { toast } from "@/hooks/use-toast";
import { cn } from "@/lib/utils";

/** Копирование в буфер с запасным способом для окружений без Clipboard API. */
export async function copyToClipboard(text: string): Promise<boolean> {
  const value = text.trim();
  if (!value) return false;
  try {
    await navigator.clipboard.writeText(value);
    return true;
  } catch {
    try {
      const ta = document.createElement("textarea");
      ta.value = value;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      const ok = document.execCommand("copy");
      ta.remove();
      return ok;
    } catch {
      return false;
    }
  }
}

export function CopyableText({
  text,
  children,
  className,
  wrap,
  iconClassName,
}: {
  text: string;
  children?: React.ReactNode;
  className?: string;
  /** Длинные значения (серийник) переносить, а не обрезать */
  wrap?: boolean;
  /** Скрыть иконку-подсказку (например, в тесной строке трея) */
  iconClassName?: string;
}) {
  const [copied, setCopied] = useState(false);
  const value = text.trim();
  if (!value || value === "—") {
    return <span className={className}>{children ?? text}</span>;
  }
  const onCopy = async (e: React.MouseEvent | React.KeyboardEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const ok = await copyToClipboard(value);
    if (!ok) return;
    setCopied(true);
    toast({ title: t("Скопировано"), description: value });
    setTimeout(() => setCopied(false), 1400);
  };
  return (
    <span
      role="button"
      tabIndex={0}
      aria-label={`${t("Копировать")}: ${value}`}
      data-copyable={value}
      onClick={onCopy}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") void onCopy(e);
      }}
      className={cn(
        "group/copy max-w-full cursor-pointer rounded-sm text-left underline-offset-2 transition-colors hover:text-primary focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
        "inline-flex min-w-0 items-center gap-1 align-baseline",
        className,
      )}
    >
      <span className={cn("min-w-0", wrap ? "break-all whitespace-normal" : "truncate")}>{children ?? text}</span>
      {copied ? (
        <Check className={cn("h-3 w-3 shrink-0 text-success", iconClassName)} aria-hidden />
      ) : (
        <Copy className={cn("h-3 w-3 shrink-0 opacity-0 transition-opacity group-hover/copy:opacity-60", iconClassName)} aria-hidden />
      )}
    </span>
  );
}
