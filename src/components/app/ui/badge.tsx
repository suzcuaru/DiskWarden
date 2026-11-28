import { cva, type VariantProps } from "class-variance-authority";

import { cn } from "@/lib/utils";

/**
 * Единственный чип приложения (docs/DESIGN.md §6): пилюля 11px с точкой/иконкой по желанию.
 * Все прежние инлайн-чипы (здоровье, температура, тип диска, статусы правил…) — варианты этого компонента.
 */
const badgeVariants = cva(
  "inline-flex items-center gap-1 whitespace-nowrap rounded-full border px-2 py-0.5 text-[11px] font-medium",
  {
    variants: {
      variant: {
        /** нейтральный: строки в списках, «Системный», служебные пометки */
        neutral: "border-border bg-muted text-muted-foreground",
        /** прозрачный контурный — для мест, где фон подложки важнее чипа */
        outline: "border-border bg-transparent text-foreground/80",
        /** фирменный изумрудный акцент */
        accent: "border-success/30 bg-success/10 text-success",
        /** норма/здоровье/успех */
        success: "border-success/30 bg-success/10 text-success",
        /** внимание: занятость ≥85%, тёплый диск, пауза правил */
        warning: "border-warning/30 bg-warning/10 text-warning",
        /** критично/разрушающее действие */
        danger: "border-destructive/30 bg-destructive/10 text-destructive",
        /** справочная информация */
        info: "border-info/30 bg-info/10 text-info",
        /** сетевые диски (категорийный цвет, см. DESIGN.md §3) */
        teal: "border-teal-500/30 bg-teal-500/10 text-teal-600 dark:text-teal-400",
      },
    },
    defaultVariants: { variant: "neutral" },
  },
);

export interface BadgeProps extends React.HTMLAttributes<HTMLSpanElement>, VariantProps<typeof badgeVariants> {
  /** цветная точка статуса слева */
  dot?: boolean;
  /** иконка слева (вместо точки) */
  icon?: React.ReactNode;
  testId?: string;
}

export function Badge({ className, variant, dot, icon, children, testId, ...props }: BadgeProps) {
  return (
    <span className={cn(badgeVariants({ variant }), className)} data-testid={testId} {...props}>
      {dot && <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-current" aria-hidden />}
      {icon}
      {children}
    </span>
  );
}

export { badgeVariants };
