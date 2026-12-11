"use client";

// Панель сопряжения мониторов DWM: заявки, подтверждение, отзыв доступа.

import { t } from "@/lib/i18n";

import { useEffect, useState } from "react";
import { Monitor } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Panel } from "../../ui-kit";
import { fetchJson } from "@/lib/client-api";
interface MonitorsData {
  monitors: { id: string; name: string; fingerprint: string; createdAt: number; lastSeenAt: number | null }[];
  pending: { id: string; name: string; fingerprint: string; createdAt: number }[];
  host: string;
  publicKey: string;
  fingerprint: string;
}

export function MonitorsPanel() {
  const [data, setData] = useState<MonitorsData | null>(null);
  const [busy, setBusy] = useState(false);

  const load = async () => {
    try {
      const d = await fetchJson<MonitorsData>("/api/monitors");
      if (d) setData(d);
    } catch {
      /* нет полного доступа — панель просто пустая */
    }
  };
  useEffect(() => {
    void load();
    const iv = setInterval(() => void load(), 5000); // новые заявки подтягиваются сами
    return () => clearInterval(iv);
  }, []);

  const approve = async (id: string, name: string) => {
    setBusy(true);
    try {
      const ok = await fetchJson(`/api/monitors/${id}/approve`, { method: "POST" });
      if (ok) {
        toast({ title: t("Монитор сопряжён"), description: t("Теперь {name} может читать данные и управлять правилами по подписанным запросам.", { name }) });
        await load();
      }
    } finally {
      setBusy(false);
    }
  };
  const revoke = async (id: string, name: string) => {
    setBusy(true);
    try {
      const ok = await fetchJson(`/api/monitors/${id}`, { method: "DELETE" });
      if (ok) {
        toast({ title: t("Доступ отозван"), description: name });
        await load();
      }
    } finally {
      setBusy(false);
    }
  };

  if (!data) return null;
  return (
    <Panel
      id="settings-monitors"
      className="flex min-h-0 flex-col overflow-hidden"
      bodyClassName="min-h-0 flex-1 space-y-3.5 overflow-y-auto app-scroll"
      icon={<Monitor className="h-4 w-4 text-info" />}
      title={t("Мониторы")}
    >
      <p className="text-[11px] leading-relaxed text-muted-foreground">
        {t("Подключение DiskWardenMonitor с других компьютеров. Отпечаток этого ПК:")}
        <code className="ml-1 rounded bg-muted px-1 font-mono text-[10px]">{data.fingerprint}</code>
      </p>
      {data.pending.length > 0 && (
        <div className="space-y-2 border-t border-border pt-3">
          <div className="text-xs font-medium text-warning">{t("Ожидают подтверждения")}</div>
          {data.pending.map((p) => (
            <div key={p.id} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-warning/40 bg-warning/5 px-3 py-2">
              <div className="min-w-0">
                <div className="truncate text-xs font-medium">{p.name}</div>
                <div className="font-mono text-[10px] text-muted-foreground">{p.fingerprint}</div>
              </div>
              <div className="flex gap-2">
                <Button id={`btn-mon-approve-${p.id.slice(0, 6)}`} size="sm" disabled={busy} onClick={() => void approve(p.id, p.name)}>
                  {t("Разрешить")}
                </Button>
                <Button id={`btn-mon-reject-${p.id.slice(0, 6)}`} size="sm" variant="outline" disabled={busy} onClick={() => void revoke(p.id, p.name)}>
                  {t("Отклонить")}
                </Button>
              </div>
            </div>
          ))}
        </div>
      )}
      {data.monitors.length > 0 && (
        <div className="space-y-2 border-t border-border pt-3">
          <div className="text-xs font-medium">{t("Сопряжённые мониторы")}</div>
          {data.monitors.map((m) => (
            <div key={m.id} className="flex items-center justify-between gap-2 rounded-lg border border-border bg-muted/30 px-3 py-2">
              <div className="min-w-0">
                <div className="truncate text-xs font-medium">{m.name}</div>
                <div className="font-mono text-[10px] text-muted-foreground">
                  {m.fingerprint}
                  {m.lastSeenAt ? ` · ${t("был на связи недавно")}` : ""}
                </div>
              </div>
              <Button id={`btn-mon-revoke-${m.id.slice(0, 6)}`} size="sm" variant="outline" disabled={busy} onClick={() => void revoke(m.id, m.name)}>
                {t("Отозвать")}
              </Button>
            </div>
          ))}
        </div>
      )}
      {data.pending.length === 0 && data.monitors.length === 0 && (
        <p className="text-[11px] text-muted-foreground">{t("Пока нет мониторов — запустите DWM на другом компьютере, он запросит доступ здесь.")}</p>
      )}
    </Panel>
  );
}
