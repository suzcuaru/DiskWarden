"use client";

import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Spinner } from "./spinner";

interface SwitchRowProps {
  id: string;
  label: string;
  hint?: string;
  checked: boolean;
  busy?: boolean;
  disabled?: boolean;
  onChange: (v: boolean) => void;
  /** приглушённый лейбл (второстепенные опции) */
  mutedLabel?: boolean;
  className?: string;
  testId?: string;
}

/**
 * Единая строка «название + описание → переключатель» (docs/DESIGN.md §6).
 * Пять прежних вариантов (SettingSwitch, SwitchRow правил, инлайн-строки архива/индекса/очистки) — этот компонент.
 */
export function SwitchRow({ id, label, hint, checked, busy, disabled, onChange, mutedLabel, className, testId }: SwitchRowProps) {
  return (
    <div className={className} id={id} data-testid={testId}>
      <div className="flex items-center justify-between gap-3">
        <div className="min-w-0">
          <Label htmlFor={`${id}-switch`} className={mutedLabel ? "text-xs text-muted-foreground" : "text-xs font-medium"}>{label}</Label>
          {hint && <div className="mt-0.5 text-[11px] leading-snug text-muted-foreground">{hint}</div>}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {busy && <Spinner className="h-3 w-3" />}
          <Switch id={`${id}-switch`} checked={checked} onCheckedChange={onChange} disabled={disabled} aria-label={label} />
        </div>
      </div>
    </div>
  );
}
