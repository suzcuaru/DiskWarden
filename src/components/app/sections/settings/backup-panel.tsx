"use client";

// Панель «Данные»: резервные копии базы и её размер (сжатие и суммаризация
// истории). Настройки сохраняются сразу, операции — кнопками через /api/maintenance.

import { useCallback, useEffect, useState } from "react";
import { Archive, Database, HardDriveDownload, RefreshCw, Trash2 } from "lucide-react";
import { t } from "@/lib/i18n";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { CustomSelect, Segmented } from "../../custom-select";
import { ConfirmOverlay, SettingSwitch, Spinner } from "../../ui-kit";
import { fetchJson } from "@/lib/client-api";
import { TruncateTooltipProvider } from "../../custom-tooltip";
import { fmtBytes } from "@/lib/format";
import { Section } from "./bits";
import type { MaintenanceDTO, SettingsDTO } from "@/lib/types";

const DAY_MS = 86_400_000;

const WEEKDAYS = () =>
  Array.from({ length: 7 }, (_, i) => {
    // 1970-01-05 — понедельник
    const d = new Date((4 + i) * DAY_MS);
    return d.toLocaleDateString(undefined, { weekday: "short" });
  });

export function BackupPanel({
  local,
  patch,
  savingKey,
}: {
  local: SettingsDTO;
  patch: (key: string, value: Record<string, unknown>) => Promise<void>;
  savingKey: string | null;
}) {
  const [info, setInfo] = useState<MaintenanceDTO | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [restoreName, setRestoreName] = useState<string | null>(null);
  const [deleteName, setDeleteName] = useState<string | null>(null);
  const [result, setResult] = useState<string | null>(null);
  const [draft, setDraft] = useState(local.backupTime);
  useEffect(() => setDraft(local.backupTime), [local.backupTime]);

  const load = useCallback(async () => {
    try {
      setInfo(await fetchJson<MaintenanceDTO>("/api/maintenance"));
    } catch {
      /* останутся прежние данные */
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const run = async (key: string, path: string, okTitle: string, okDesc?: (r: Record<string, unknown>) => string) => {
    setBusy(key);
    try {
      const r = await fetchJson<Record<string, unknown>>(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
      if (r?.ok === false) return;
      toast({ title: okTitle, description: okDesc?.(r ?? {}) });
      await load();
    } finally {
      setBusy(null);
    }
  };

  const createBackup = () => void run("backup", "/api/maintenance/backup", t("Резервная копия создана"));
  const compact = async () => {
    setBusy("compact");
    try {
      const r = await fetchJson<{ before: number; after: number }>("/api/maintenance/compact", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
      if (r) {
        setResult(t("База сжата: {v1} → {v2}", { v1: fmtBytes(r.before), v2: fmtBytes(r.after) }));
        toast({ title: t("База сжата") });
      }
      await load();
    } finally {
      setBusy(null);
    }
  };
  const summarize = async () => {
    setBusy("summarize");
    try {
      const r = await fetchJson<{ foldedHistory: number; foldedLogs: number }>("/api/maintenance/summarize", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
      if (r) {
        setResult(t("Свёрнуто записей истории: {v1}, журнала: {v2}", { v1: r.foldedHistory, v2: r.foldedLogs }));
        toast({ title: t("История свернута") });
      }
      await load();
    } finally {
      setBusy(null);
    }
  };
  const restore = async () => {
    const name = restoreName;
    setRestoreName(null);
    if (!name) return;
    setBusy("restore");
    try {
      await fetchJson("/api/maintenance/backup/restore", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ name }) });
      toast({ title: t("База восстановлена из копии"), description: t("Рекомендуется перезапустить программу") });
      window.location.reload();
    } finally {
      setBusy(null);
    }
  };
  const removeBackup = async () => {
    const name = deleteName;
    setDeleteName(null);
    if (!name) return;
    setBusy("delete");
    try {
      const r = await fetchJson<Record<string, unknown>>("/api/maintenance/backup/delete", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ name }) });
      if (r?.ok !== false) toast({ title: t("Копия удалена") });
      await load();
    } finally {
      setBusy(null);
    }
  };

  const fmtAt = (ms: number) => new Date(ms).toLocaleString();

  return (
    <>
      <Section id="settings-data-backups" title={t("Резервные копии")} className="md:col-span-2">
        <SettingSwitch
          id="setting-backup-auto"
          label={t("Создавать копию базы автоматически")}
          hint={t("Копия лежит в папке backups рядом с базой. Старые копии удаляются, когда их больше лимита.")}
          checked={local.backupAuto}
          busy={savingKey === "backupAuto"}
          onChange={(v) => void patch("backupAuto", { backupAuto: v })}
        />
        {local.backupAuto && (
          <div className="flex flex-wrap items-center gap-x-4 gap-y-2 pl-1" id="settings-backup-schedule">
            <Segmented<"daily" | "weekly">
              id="settings-backup-freq"
              ariaLabel={t("Периодичность копии")}
              value={local.backupFreq}
              onChange={(v) => void patch("backupFreq", { backupFreq: v })}
              options={[
                { value: "daily", label: t("Каждый день") },
                { value: "weekly", label: t("Раз в неделю") },
              ]}
            />
            {local.backupFreq === "weekly" && (
              <CustomSelect
                id="setting-backup-day"
                compact
                className="w-32"
                ariaLabel={t("День недели копии")}
                value={String(local.backupDay)}
                onChange={(v) => void patch("backupDay", { backupDay: Number(v) })}
                options={WEEKDAYS().map((label, i) => ({ value: String(i), label }))}
              />
            )}
            <Input
              id="setting-backup-time"
              type="time"
              value={local.backupTime}
              onChange={(e) => setDraft(e.target.value)}
              onBlur={() => void patch("backupTime", { backupTime: draft })}
              className="h-8 w-24 text-xs"
              aria-label={t("Время создания копии")}
            />
            <label className="flex items-center gap-2 text-xs text-muted-foreground">
              {t("Хранить копий")}
              <Input
                id="setting-backup-keep"
                type="number"
                min={1}
                max={60}
                value={local.backupKeep}
                onChange={(e) => void patch("backupKeep", { backupKeep: Number(e.target.value) })}
                className="h-8 w-20 text-xs"
                aria-label={t("Сколько копий хранить")}
              />
            </label>
          </div>
        )}
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="min-w-0 text-[11px] text-muted-foreground">
            {info?.lastBackupAt ? t("Последняя копия: {v1}", { v1: fmtAt(info.lastBackupAt) }) : t("Копий ещё не было")}
            {info && <span className="ml-2">{t("папка:")} <span className="font-mono">{info.backupDir}</span></span>}
          </div>
          <Button id="btn-backup-create" size="sm" className="gap-1.5" disabled={busy !== null} onClick={createBackup}>
            {busy === "backup" ? <Spinner className="h-3.5 w-3.5" /> : <HardDriveDownload className="h-3.5 w-3.5" />}
            {t("Создать копию")}
          </Button>
        </div>
        {info && info.backups.length > 0 && (
          <div className="divide-y divide-border rounded-lg border border-border" id="backup-list">
            {info.backups.map((b) => (
              <div key={b.name} className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-2.5 px-3 py-2 text-xs" data-testid="backup-row">
                <Archive className="h-3.5 w-3.5 shrink-0 text-info" />
                <div className="min-w-0">
                  <TruncateTooltipProvider>
                    <span className="block truncate font-mono text-[11px]">{b.name}</span>
                  </TruncateTooltipProvider>
                  <span className="mt-0.5 block whitespace-nowrap text-[10px] tabular-nums text-muted-foreground">{fmtBytes(b.size)} · {fmtAt(b.at)}</span>
                </div>
                <div className="flex shrink-0 items-center gap-1.5">
                  <Button id={`btn-backup-restore-${b.name}`} variant="outline" size="sm" className="h-7 whitespace-nowrap gap-1 px-2" disabled={busy !== null} onClick={() => setRestoreName(b.name)}>
                    <RefreshCw className="h-3 w-3" />{t("Восстановить")}
                  </Button>
                  <Button id={`btn-backup-delete-${b.name}`} variant="outline" size="sm" className="h-7 gap-1 px-2 border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive" disabled={busy !== null} onClick={() => setDeleteName(b.name)} aria-label={t("Удалить копию")}>
                    <Trash2 className="h-3 w-3" />
                  </Button>
                </div>
              </div>
            ))}
          </div>
        )}
      </Section>

      <Section id="settings-data-size" title={t("Размер базы")}>
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-1.5 text-xs text-muted-foreground"><Database className="h-3.5 w-3.5" />{t("База данных сейчас")}</div>
          <span id="setting-db-size" className="font-mono text-xs font-medium tabular-nums">{info ? fmtBytes(info.dbSizeBytes) : "…"}</span>
        </div>
        <div className="flex items-center justify-between gap-3">
          <label htmlFor="setting-history-days" className="text-xs text-muted-foreground">{t("Детальная история, дней")}</label>
          <div className="flex items-center gap-2">
            {savingKey === "historyDays" && <Spinner className="h-3 w-3" />}
            <Input
              id="setting-history-days"
              type="number"
              min={7}
              max={365}
              value={local.historyDays}
              onChange={(e) => void patch("historyDays", { historyDays: Number(e.target.value) })}
              className="h-8 w-20 text-xs"
            />
          </div>
        </div>
        <div className="text-[11px] text-muted-foreground">{t("Старше этого срока точки истории сворачиваются в дневные итоги — графики за месяц и год остаются, база не растёт бесконечно.")}</div>
        <SettingSwitch
          id="setting-db-compact-auto"
          label={t("Сжимать базу автоматически")}
          hint={t("Свернуть историю, очистить журнал и уплотнить файл базы, когда он станет больше порога.")}
          checked={local.dbCompactAuto}
          busy={savingKey === "dbCompactAuto"}
          onChange={(v) => void patch("dbCompactAuto", { dbCompactAuto: v })}
        />
        {local.dbCompactAuto && (
          <div className="flex items-center justify-between gap-3 pl-1">
            <label htmlFor="setting-db-compact-mb" className="text-xs text-muted-foreground">{t("Порог размера, МБ")}</label>
            <Input
              id="setting-db-compact-mb"
              type="number"
              min={10}
              max={1000000}
              value={local.dbCompactMb}
              onChange={(e) => void patch("dbCompactMb", { dbCompactMb: Number(e.target.value) })}
              className="h-8 w-24 text-xs"
            />
          </div>
        )}
        <div className="flex flex-wrap items-center gap-2">
          <Button id="btn-db-summarize" variant="outline" size="sm" onClick={() => void summarize()} disabled={busy !== null} className="gap-1.5">
            {busy === "summarize" ? <Spinner className="h-3.5 w-3.5" /> : <Archive className="h-3.5 w-3.5" />}
            {t("Свернуть историю")}
          </Button>
          <Button id="btn-db-compact" variant="outline" size="sm" onClick={() => void compact()} disabled={busy !== null} className="gap-1.5">
            {busy === "compact" ? <Spinner className="h-3.5 w-3.5" /> : <Database className="h-3.5 w-3.5" />}
            {t("Сжать базу")}
          </Button>
          {result && <span className="text-[11px] text-muted-foreground">{result}</span>}
        </div>
      </Section>

      {restoreName && (
        <ConfirmOverlay
          id="confirm-backup-restore"
          title={t("Восстановить базу из копии?")}
          body={t("Текущие данные будут заменены содержимым копии {v1}. Перед заменой создаётся страховочная копия текущего состояния.", { v1: restoreName })}
          confirmLabel={t("Восстановить")}
          onCancel={() => setRestoreName(null)}
          onConfirm={restore}
        />
      )}
      {deleteName && (
        <ConfirmOverlay
          id="confirm-backup-delete"
          title={t("Удалить копию?")}
          body={deleteName}
          confirmLabel={t("Удалить")}
          onCancel={() => setDeleteName(null)}
          onConfirm={removeBackup}
        />
      )}
    </>
  );
}
