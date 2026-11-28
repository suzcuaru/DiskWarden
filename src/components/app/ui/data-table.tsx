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

/**
 * Единая таблица с липкой шапкой и скролл-контейнером (docs/DESIGN.md §6).
 * SMART-таблица, результаты поиска и список перемещённых файлов — один каркас вместо трёх.
 */
export function DataTable({ id, testId, head, rows, scrollClassName = "app-scroll max-h-96", minWidth = "min-w-[30rem]", className }: DataTableProps) {
  return (
    <div id={id} data-testid={testId} className={cn("overflow-auto rounded-lg border border-border", scrollClassName, className)}>
      <table className={cn("w-full border-collapse text-sm", minWidth)}>
        <thead className="sticky top-0 z-10 bg-muted/90 backdrop-blur">{head}</thead>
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
