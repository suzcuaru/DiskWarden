import { cn } from "@/lib/utils";

interface DataTableProps {
  id?: string;
  testId?: string;
  /** <tr> с заголовочными <th> */
  head: React.ReactNode;
  /** строки <tr> */
  rows: React.ReactNode;
  /** максимальная высота области прокрутки */
  scrollClassName?: string;
  /** минимальная ширина таблицы (горизонтальный скролл на узких окнах) */
  minWidth?: string;
  className?: string;
}

/** Липкая шапка таблицы — на ячейках, с непрозрачным фоном и без blur. `position: sticky`
 *  на <thead> и `backdrop-filter` заставляют WebView2 перерисовывать шапку в каждом кадре
 *  скролла — она дёргается и подтормаживает. Класс вешается на <table>. */
export const STICKY_HEAD_CLASS =
  // фон шапки = цвет карточки (bg-card): в максимально чёрной теме bg-muted читался
  // как светлая полоса над таблицей («просвечивание» на скролле)
  "[&_thead_th]:sticky [&_thead_th]:top-0 [&_thead_th]:z-10 [&_thead_th]:transform-gpu [&_thead_th]:bg-card [&_thead_th]:shadow-[0_1px_0_0_var(--border)]";

/**
 * Единая таблица с липкой шапкой и скролл-контейнером (docs/DESIGN.md §6).
 * SMART-таблица, результаты поиска и список перемещённых файлов — один каркас вместо трёх.
 */
export function DataTable({ id, testId, head, rows, scrollClassName = "app-scroll max-h-96", minWidth = "min-w-[30rem]", className }: DataTableProps) {
  return (
    // dw-table-scroll: вертикальный скроллбар скрыт (правило в globals.css) — overlay-режим
    // удалён из Chromium 121+, а полоса съедала ~11px: фон липкой шапки не доходил до правой
    // границы карточки (просьба пользователя). Прокрутка колесом работает, горизонтальная не тронута.
    <div id={id} data-testid={testId} className={cn("dw-table-scroll overflow-auto rounded-lg border border-border", scrollClassName, className)}>
      <table className={cn("w-full border-collapse text-sm", STICKY_HEAD_CLASS, minWidth)}>
        <thead>{head}</thead>
        <tbody>{rows}</tbody>
      </table>
    </div>
  );
}

/** Заголовочная ячейка с единым стилем (12px uppercase). */
export function Th({ children, className, ...props }: React.ThHTMLAttributes<HTMLTableCellElement>) {
  return (
    <th className={cn("px-3 py-2 text-left text-xs font-semibold uppercase tracking-wide text-muted-foreground", className)} {...props}>
      {children}
    </th>
  );
}
