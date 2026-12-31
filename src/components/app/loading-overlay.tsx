"use client";

import { useEffect, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { cn } from "@/lib/utils";
import { Spinner } from "./ui-kit";

interface LoadingOverlayProps {
  id?: string;
  testId?: string;
  caption?: ReactNode;
  children?: ReactNode;
  className?: string;
}

/**
 * Загрузочный экран без рамки модального окна: затемнённый размытый фон,
 * по центру колесо загрузки и подпись. Данные показываются модалкой поверх
 * уже после завершения загрузки.
 */
export function LoadingOverlay({ id, testId, caption, children, className }: LoadingOverlayProps) {
  const [mounted, setMounted] = useState(false);
  useEffect(() => setMounted(true), []);
  if (!mounted) return null;
  return createPortal(
    <div
      id={id}
      data-testid={testId}
      className={cn(
        "fixed inset-0 z-60 flex flex-col items-center justify-center gap-3 bg-background/50 px-4 backdrop-blur-md",
        className,
      )}
    >
      {children ?? <Spinner className="h-8 w-8 text-info" />}
      {caption && <div className="text-sm font-medium text-foreground">{caption}</div>}
    </div>,
    document.body,
  );
}
