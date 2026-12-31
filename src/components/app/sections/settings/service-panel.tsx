"use client";
// Настройки службы DiskWarden: состояние (работает / остановлена / не установлена),
// запуск и перезапуск, фоновый сбор данных — пока приложение закрыто, служба
// работает в щадящем режиме и проверяет диски реже.
import { useCallback, useEffect, useState } from "react";
import { Play, RefreshCw } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { t } from "@/lib/i18n";
import { fetchJson } from "@/lib/client-api";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Badge, SettingSwitch, Spinner } from "../../ui-kit";
import { InfoHint } from "../../custom-tooltip";
import { Section } from "./bits";
import type { ServiceStatus, SettingsDTO } from "@/lib/types";

interface ServicePanelProps {
  settings: SettingsDTO;
  savingKey: string | null;
  patch: (key: string, value: Record<string, unknown>) => Promise<void>;
}

type BadgeTone = "success" | "warning" | "danger" | "info" | "neutral";

/** Каким цветом и какой подписью показать состояние службы. */
function stateBadge(st: ServiceStatus | null): { label: string; tone: BadgeTone } {
  if (!st) return { label: t("Состояние неизвестно"), tone: "neutral" };
  if (!st.installed) return { label: t("Не установлена"), tone: "danger" };
  if (st.running || st.state === "running") return { label: t("Работает"), tone: "success" };
  switch (st.state) {
    case "startPending":
      return { label: t("Запускается"), tone: "info" };
    case "stopPending":
      return { label: t("Останавливается"), tone: "warning" };
    case "paused":
      return { label: t("Приостановлена"), tone: "warning" };
    default:
      return { label: t("Остановлена"), tone: "danger" };
  }
}

function startTypeLabel(st: ServiceStatus | null): string {
  switch (st?.startType) {
    case "auto":
      return t("автоматически");
    case "manual":
      return t("вручную");
    case "disabled":
      return t("отключён");
    default:
      return "—";
  }
}

/** Числовая настройка щадящего режима: правка поля, сохранение при потере фокуса. */
function IdleField({ id, label, hintId, hint, ariaLabel, value, unit, min, max, saving, onChange, onSave }: {
  id: string;
  label: string;
  hintId: string;
  hint: string;
  ariaLabel: string;
  value: string;
  unit: string;
  min: number;
  max: number;
  saving: boolean;
  onChange: (text: string) => void;
  onSave: () => void;
}) {
  return (
    <div className="flex items-center justify-between gap-3">
      <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
        {label} <InfoHint id={hintId} content={hint} />
      </div>
      <div className="flex items-center gap-2">
        {saving && <Spinner className="h-3 w-3" />}
        <Input id={id} type="number" min={min} max={max} value={value} onChange={(e) => onChange(e.target.value)} onBlur={() => onSave()} className="h-8 w-20 text-xs" aria-label={ariaLabel} />
        <span className="w-8 text-[11px] text-muted-foreground">{unit}</span>
      </div>
    </div>
  );
}

export function ServicePanel({ settings: s, savingKey, patch }: ServicePanelProps) {
  const [status, setStatus] = useState<ServiceStatus | null>(null);
  const [busy, setBusy] = useState<"start" | "restart" | null>(null);
  // набираемый текст полей: пока печатаешь — черновик, ушёл из поля — сохранили
  const [draft, setDraft] = useState<{ activity?: string; history?: string }>({});

  const load = useCallback(async () => {
    const d = await fetchJson<ServiceStatus>("/api/service/status");
    setStatus(d && typeof d.installed === "boolean" ? d : null);
  }, []);

  // служба меняет состояние и без нас (перезапуск после сбоя): пока раздел открыт — следим
  useEffect(() => {
    void load();
    const iv = setInterval(() => void load(), 5000);
    return () => clearInterval(iv);
  }, [load]);

  const control = async (kind: "start" | "restart") => {
    setBusy(kind);
    try {
      const r = await fetchJson<{ ok?: boolean; error?: string }>(`/api/service/${kind}`, { method: "POST" });
      if (r?.ok) toast({ title: kind === "start" ? t("Служба запущена") : t("Служба перезапущена") });
      else toast({ title: t("Не удалось запустить службу"), description: r?.error ?? undefined, variant: "destructive" });
      await load();
    } finally {
      setBusy(null);
    }
  };

  const stopped = status?.installed === true && !status.running;
  const badge = stateBadge(status);
  return (
    <>
      <Section id="settings-service-status" title={t("Состояние службы")}>
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border bg-muted/25 px-3 py-2.5">
          <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
            <Badge variant={badge.tone} dot testId="service-state">
              {badge.label}
            </Badge>
            {status?.installed && (
              <span>
                {t("Запуск")}: {startTypeLabel(status)}
                {stopped && status.exitCode !== 0 && (
                  <>
                    {" "}
                    · {t("код завершения")}: {status.exitCode}
                  </>
                )}
              </span>
            )}
          </div>
          <div className="flex items-center gap-2">
            {stopped && (
              <Button id="btn-service-start" size="sm" variant="outline" className="gap-1.5" disabled={busy !== null} onClick={() => void control("start")}>
                {busy === "start" ? <Spinner className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
                {t("Запустить")}
              </Button>
            )}
            {status?.installed && (
              <Button id="btn-service-restart" size="sm" variant="outline" className="gap-1.5" disabled={busy !== null} onClick={() => void control("restart")}>
                {busy === "restart" ? <Spinner className="h-3.5 w-3.5" /> : <RefreshCw className="h-3.5 w-3.5" />}
                {t("Перезапустить")}
              </Button>
            )}
          </div>
        </div>
        {!status?.installed && (
          <p className="text-xs text-muted-foreground">{t("Служба ставится вместе с программой. Переустановите DiskWarden, чтобы вернуть фоновый сбор данных.")}</p>
        )}
      </Section>

    </>
  );
}


// Фоновый сбор данных — рендерится во вкладке «Мониторинг» (@871)
export function BackgroundSection({ settings: s, savingKey, patch }: ServicePanelProps) {
  const [draft, setDraft] = useState<{ activity?: string; history?: string }>({});
  return (
      <Section id="settings-service-background" title={t("Фоновый сбор данных")}>
        <p className="text-xs text-muted-foreground">
          {t("Пока программа закрыта, служба собирает данные реже, чтобы не нагружать систему. При открытом приложении действуют частоты из раздела «Мониторинг».")}
        </p>
        <SettingSwitch
          id="setting-service-background"
          label={t("Собирать данные при закрытом приложении")}
          hint={t("Служба продолжает работать в фоне и записывает историю дисков. Если выключить, она останавливается через несколько минут после выхода из программы.")}
          checked={s.serviceBackground}
          busy={savingKey === "serviceBackground"}
          onChange={(v) => void patch("serviceBackground", { serviceBackground: v })}
        />
        <IdleField
          id="setting-service-idle-activity"
          label={t("Активность дисков в фоне")}
          hintId="hint-service-idle-activity"
          hint={t("Как часто измеряется скорость чтения и записи, пока программа закрыта.")}
          ariaLabel={t("Период проверки активности в фоне, секунд")}
          value={draft.activity ?? String(s.serviceIdleActivitySec)}
          unit={t("сек")}
          min={5}
          max={900}
          saving={savingKey === "serviceIdleActivitySec"}
          onChange={(text) => setDraft((d) => ({ ...d, activity: text }))}
          onSave={() => {
            const v = Number(draft.activity ?? s.serviceIdleActivitySec);
            setDraft((d) => ({ ...d, activity: undefined }));
            if (Number.isFinite(v) && v !== s.serviceIdleActivitySec) void patch("serviceIdleActivitySec", { serviceIdleActivitySec: v });
          }}
        />
        <IdleField
          id="setting-service-idle-history"
          label={t("Заполненность дисков в фоне")}
          hintId="hint-service-idle-history"
          hint={t("Как часто записывается занятость дисков в историю, пока программа закрыта.")}
          ariaLabel={t("Период записи занятости в фоне, минут")}
          value={draft.history ?? String(s.serviceIdleHistoryMin)}
          unit={t("мин")}
          min={5}
          max={180}
          saving={savingKey === "serviceIdleHistoryMin"}
          onChange={(text) => setDraft((d) => ({ ...d, history: text }))}
          onSave={() => {
            const v = Number(draft.history ?? s.serviceIdleHistoryMin);
            setDraft((d) => ({ ...d, history: undefined }));
            if (Number.isFinite(v) && v !== s.serviceIdleHistoryMin) void patch("serviceIdleHistoryMin", { serviceIdleHistoryMin: v });
          }}
        />
      </Section>
  );
}
