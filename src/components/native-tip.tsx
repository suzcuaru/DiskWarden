"use client";

// Глобальная замена нативных подсказок (правило проекта: нативных title-баблов
// быть не должно вообще, см. docs/DESIGN.md §9). Компонент монтируется один раз
// в окне (app-shell и окно трея), делегирует события на document: при наведении
// на элемент с title снимает атрибут ДО того, как браузер покажет свой бабл,
// и рисует кастомный в стиле MonthHeatmapGrid/IconBtn трея.

import { useEffect, useRef } from "react";

export function NativeTips() {
  const ref = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    let tipEl: Element | null = null;
    let tipText = "";
    let raf = 0;

    const show = (text: string, x: number, y: number) => {
      const el = ref.current;
      if (!el) return;
      el.textContent = text;
      el.style.opacity = "1";
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        const r = el.getBoundingClientRect();
        const left = Math.min(x + 12, window.innerWidth - r.width - 8);
        const top = Math.min(y + 16, window.innerHeight - r.height - 8);
        el.style.left = `${Math.max(8, left)}px`;
        el.style.top = `${Math.max(8, top)}px`;
      });
    };

    const hide = () => {
      const el = ref.current;
      if (el) el.style.opacity = "0";
    };

    const sync = (e: MouseEvent) => {
      const el = ref.current;
      if (!el) return;
      const t = (e.target as Element | null)?.closest?.("[title]") as Element | null;
      if (t) {
        const txt = t.getAttribute("title") || (t === tipEl ? tipText : "");
        if (!txt) return;
        if (t !== tipEl) {
          t.removeAttribute("title"); // нативный бабл не появится
          tipEl = t;
        }
        tipText = txt;
        show(txt, e.clientX, e.clientY);
      } else if (tipEl) {
        if (tipEl.contains(e.target as Node)) {
          show(tipText, e.clientX, e.clientY); // движение внутри — тянем бабл за курсором
        } else {
          tipEl = null;
          tipText = "";
          hide();
        }
      }
    };

    const leave = () => {
      tipEl = null;
      tipText = "";
      hide();
    };

    document.addEventListener("mouseover", sync, true);
    document.addEventListener("mousemove", sync, true);
    document.documentElement.addEventListener("mouseleave", leave);
    window.addEventListener("scroll", leave, true);
    window.addEventListener("blur", leave);
    return () => {
      cancelAnimationFrame(raf);
      document.removeEventListener("mouseover", sync, true);
      document.removeEventListener("mousemove", sync, true);
      document.documentElement.removeEventListener("mouseleave", leave);
      window.removeEventListener("scroll", leave, true);
      window.removeEventListener("blur", leave);
    };
  }, []);

  return (
    <div
      ref={ref}
      aria-hidden
      role="tooltip"
      className="pointer-events-none fixed left-0 top-0 z-[9999] max-w-xs rounded-md border border-border bg-popover px-2 py-1 text-xs leading-snug text-popover-foreground opacity-0 shadow-md transition-opacity duration-150"
    />
  );
}

/** Правый клик по всему приложению не открывает нативное меню WebView2
    («Назад/Вперёд/Обновить…») — меню просто не появляется. Монтируется один раз в окне. */
export function NoContextMenu() {
  useEffect(() => {
    const block = (e: MouseEvent) => e.preventDefault();
    document.addEventListener("contextmenu", block);
    return () => document.removeEventListener("contextmenu", block);
  }, []);
  return null;
}
