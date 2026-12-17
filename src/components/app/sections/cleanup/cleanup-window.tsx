"use client";

// Отдельное окно Windows «Очистка» (src-tauri/src/client_routes.rs → /api/app/cleanup).
// Папку правила пользователь задаёт сам: путём в поле ввода или выбором в
// проводнике (нативный диалог через /api/pick-folder). Дерева папок в окне нет —
// список файлов и рекомендации читаются напрямую по указанному пути
// (/api/space/list — один read_dir без обхода тома).

import { useCallback, useEffect, useState } from "react";
import { FolderOpen, Plus } from "lucide-react";

import { t } from "@/lib/i18n";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { fetchJson, fetchJsonOk, pickFolder } from "@/lib/client-api";

import { CustomSelect } from "../../custom-select";
import { Dialog, FormField, Panel, toneText, usageLevel } from "../../ui-kit";
import type { ArchiveRuleDTO, DiskDTO } from "@/lib/types";

interface SpaceEntry {
  n: string;
  d: boolean;
  s: number;
  /** время изменения файла (мс от эпохи) — для фильтра по возрасту */
  m?: number;
}

type Trigger = "schedule" | "usage" | "freespace" | "manual";

interface CleanupWindowProps {
  disk: DiskDTO;
  onWindowAction?: (action: "minimize" | "maximize" | "close" | "drag") => void;
}

/** Корень тома сохраняет завершающий слеш: по нему фильтруются правила архивации. */
const norm = (p: string) => {
  const q = p.replace(/\//g, "\\").trimEnd();
  return (q.replace(/\\+$/, "") + (/^[A-Za-z]:\\*$/.test(q) ? "\\" : "")).toLowerCase();
};

const WEEKDAYS = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];

export function CleanupWindow({ disk, onWindowAction }: CleanupWindowProps) {
  // ── папка правила: путь вводом или выбором в проводнике ────────────────────
  const [folder, setFolder] = useState(`${disk.target}\\`);
  const [picking, setPicking] = useState(false);
  const pickInExplorer = async () => {
    setPicking(true);
    try {
      const p = await pickFolder();
      if (p) setFolder(p);
    } catch {
      toast({ title: t("Не удалось открыть диалог выбора папки"), variant: "destructive" });
    } finally {
      setPicking(false);
    }
  };

  // ── рекомендации по типам файлов (быстрый список файлов указанной папки) ───
  const [suggestions, setSuggestions] = useState<string[]>([]);

  useEffect(() => {
    const dir = folder.trim();
    if (!dir || !/^[A-Za-z]:[\\/]/.test(dir.replace(/^"/, ""))) { setSuggestions([]); return; }
    let alive = true;
    void fetchJsonOk<{ entries?: SpaceEntry[] }>(`/api/space/list?diskId=${encodeURIComponent(disk.id)}&path=${encodeURIComponent(dir)}`)
      .then((r) => (r?.entries ?? []).filter((e) => !e.d))
      .then((files) => {
        if (!alive) return;
        const counts = new Map<string, number>();
        for (const e of files) {
          if (!e.n.includes(".")) continue; // файлы без расширения в рекомендации не попадают
          const ext = e.n.slice(e.n.lastIndexOf(".") + 1).toLowerCase();
          if (!/^[a-z0-9]{1,8}$/.test(ext)) continue;
          counts.set(ext, (counts.get(ext) ?? 0) + e.s);
        }
        setSuggestions([...counts.entries()].sort((a, b) => b[1] - a[1]).slice(0, 10).map(([ext]) => ext));
      })
      .catch(() => { if (alive) setSuggestions([]); });
    return () => { alive = false; };
  }, [folder, disk.id]);

  const [ruleName, setRuleName] = useState("");
  const [olderDays, setOlderDays] = useState("");
  const [fileTypes, setFileTypes] = useState("");
  const [includeSub, setIncludeSub] = useState(true);
  const [delEmpty, setDelEmpty] = useState(false);
  const [archiveRules, setArchiveRules] = useState<ArchiveRuleDTO[]>([]);
  const [archiveId, setArchiveId] = useState("");
  const [quick, setQuick] = useState<{ name: string; source: string; target: string; types: string } | null>(null);
  const [estimate, setEstimate] = useState(0);

  useEffect(() => {
    void fetchJsonOk<ArchiveRuleDTO[]>("/api/archive-rules").then((v) => setArchiveRules(Array.isArray(v) ? v : []));
  }, []);

  const addType = (ext: string) => setFileTypes((prev) => {
    const parts = prev.split(",").map((x) => x.trim()).filter(Boolean);
    if (!parts.includes(ext)) parts.push(ext);
    return parts.join(", ");
  });

  // оценка: эффект должен идти ПОСЛЕ объявления fileTypes/olderDays (иначе TDZ в deps)
  useEffect(() => {
    const dir = folder.trim();
    if (!dir || !/^[A-Za-z]:[\\/]/.test(dir.replace(/^"/, ""))) { setEstimate(0); return; }
    const types = fileTypes.split(",").map((x) => x.trim().toLowerCase().replace(/^\*\.?/, "")).filter(Boolean);
    const allTypes = types.length === 0 || types.includes("*");
    const minM = olderDays === "" ? 0 : Date.now() - Number(olderDays) * 86400000;
    let alive = true;
    void fetchJsonOk<{ entries?: SpaceEntry[] }>(`/api/space/list?diskId=${encodeURIComponent(disk.id)}&path=${encodeURIComponent(dir)}`)
      .then((r) => (r?.entries ?? []).filter((e) => !e.d).reduce((sum, e) => {
        const ext = e.n.includes(".") ? e.n.slice(e.n.lastIndexOf(".") + 1).toLowerCase() : "";
        if (!allTypes && !types.includes(ext)) return sum;
        if (minM > 0 && (!e.m || e.m < minM)) return sum;
        return sum + e.s;
      }, 0))
      .then((sum) => { if (alive) setEstimate(sum); })
      .catch(() => { if (alive) setEstimate(0); });
    return () => { alive = false; };
  }, [folder, fileTypes, olderDays, disk.id]);

  // ── условия срабатывания: разные для типов дисков ──────────────────────────
  const diskType = disk.kind === "network" ? "network"
    : disk.kind === "portable" ? "phone"
    : disk.driveType === "removable" ? "flash" : "local";
  const triggerOptions: { value: Trigger; label: string }[] = diskType === "local"
    ? [
        { value: "schedule", label: t("По расписанию") },
        { value: "usage", label: t("При занятости") },
        { value: "freespace", label: t("При нехватке места") },
        { value: "manual", label: t("Вручную") },
      ]
    : [
        { value: "schedule", label: t("По расписанию") },
        { value: "manual", label: t("Вручную") },
      ];
  const [trigger, setTrigger] = useState<{ type: Trigger; intervalHours: string; usagePercent: string; freeSpaceMb: string; days: number[]; time: string }>({
    type: "schedule", intervalHours: "24", usagePercent: "85", freeSpaceMb: "20480", days: [], time: "",
  });
  useEffect(() => {
    setTrigger((prev) => ({ ...prev, type: triggerOptions.some((o) => o.value === prev.type) ? prev.type : "manual" }));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [diskType]);

  // ── сохранение правила ─────────────────────────────────────────────────────
  const [busy, setBusy] = useState(false);

  /** Типы файлов пользователь вводит без точки и звёздочки («docx, log») — нормализуем при сохранении. */
  const normTypes = () => fileTypes
    .split(",").map((x) => x.trim()).filter(Boolean)
    .map((x) => (x === "*" ? "*" : x.startsWith("*.") ? x : `*.${x.replace(/^\./, "")}`))
    .join(",");

  const rulePayload = () => ({
    name: ruleName.trim() || t("Правило очистки"),
    kind: "files",
    diskId: disk.id,
    path: folder.trim(),
    fileTypes: normTypes() || "*",
    olderThanDays: olderDays === "" ? null : Number(olderDays),
    triggerType: trigger.type,
    intervalHours: trigger.type === "schedule" && !trigger.time ? Number(trigger.intervalHours) || null : null,
    usagePercent: trigger.type === "usage" ? Number(trigger.usagePercent) || null : null,
    freeSpaceMb: trigger.type === "freespace" ? Number(trigger.freeSpaceMb) || null : null,
    scheduleDays: trigger.type === "schedule" ? trigger.days : [],
    scheduleTime: trigger.type === "schedule" ? trigger.time : "",
    includeSubfolders: includeSub,
    deleteEmptyFolders: delEmpty,
    enabled: true,
    archiveRuleId: archiveId || null,
  });

  /** Сохранить настройки как правило очистки (без запуска). */
  const saveRule = async () => {
    if (!folder.trim()) {
      toast({ title: t("Укажите папку правила"), variant: "destructive" });
      return;
    }
    setBusy(true);
    try {
      const r = await fetchJson<{ id?: string; error?: string }>("/api/rules", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(rulePayload()),
      });
      if (r?.error) toast({ title: r.error, variant: "destructive" });
      else toast({ title: t("Правило очистки создано") });
    } finally {
      setBusy(false);
    }
  };

  const createArchive = async () => {
    if (!quick) return;
    if (!quick.name.trim() || !quick.source.trim() || !quick.target.trim()) {
      toast({ title: t("Заполните имя, источник и назначение"), variant: "destructive" }); return;
    }
    const r = await fetchJson<{ ok?: boolean; id?: string; error?: string }>("/api/archive-rules", {
      method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        name: quick.name.trim(), sourcePath: quick.source.trim(), targetPath: quick.target.trim(),
        fileTypes: quick.types.trim() || "*", deviceKey: disk.id, enabled: true,
      }),
    });
    if (!r?.ok || !r.id) { toast({ title: r?.error ?? t("Ошибка создания правила архивации"), variant: "destructive" }); return; }
    setArchiveRules((prev) => [...prev, { ...quick, id: r.id, name: quick.name.trim() } as unknown as ArchiveRuleDTO]);
    setArchiveId(r.id);
    setQuick(null);
    toast({ title: t("Правило архивации создано") });
  };

  const usage = usageLevel(disk.usagePercent);
  // доля тома, которую реально освободит оценка — правый конец занятой зоны
  const freedPct = disk.totalBytes > 0 ? Math.max(0, Math.min(disk.usagePercent, (estimate / disk.totalBytes) * 100)) : 0;
  const freeAfter = Math.min(disk.totalBytes, disk.freeBytes + estimate);

  return (
    <Dialog
      open
      onOpenChange={(o) => { if (!o) onWindowAction?.("close"); }}
      id="cleanup-window"
      testId="cleanup-window"
      // на всю площадь окна, как «Анализ места»: без контейнера и затемнения
      embedded
      title={t("Правило — {disk}", { disk: disk.name || disk.code })}
      onWindowAction={onWindowAction}
      bodyClassName="flex min-h-0 flex-col p-0"
      footer={
        <div className="flex items-center justify-end gap-2">
          <Button id="cleanup-save-rule" size="sm" disabled={busy || !folder.trim()} onClick={() => void saveRule()}>{t("Сохранить")}</Button>
        </div>
      }
    >
      <div className="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_minmax(0,20rem)]">
        {/* левая колонка — параметры правила */}
        <section id="cleanup-options" className="app-scroll min-h-0 space-y-4 overflow-auto p-4">
          <div className="rounded-xl border border-border bg-card p-4">
            {/* папка правила: путь вводом или выбор в проводнике */}
            <FormField id="cleanup-path" label={t("Папка правила")} hint={t("Путь к папке или выбор в проводнике")}>
              <div className="flex gap-2">
                <Input
                  id="cleanup-path"
                  className="min-w-0 flex-1 font-mono text-xs"
                  value={folder}
                  onChange={(e) => setFolder(e.target.value)}
                  placeholder="C:\\Users\\Suzuc\\Downloads"
                  aria-label={t("Папка правила")}
                  spellCheck={false}
                />
                <Button id="cleanup-path-browse" variant="outline" size="icon" className="shrink-0" disabled={picking} aria-label={t("Выбрать папку")} onClick={() => void pickInExplorer()}>
                  <FolderOpen className="h-4 w-4" />
                </Button>
              </div>
            </FormField>
            <div className="mt-3 mb-3 text-xs font-semibold border-t border-border pt-3">{t("Параметры очистки")}</div>
            {/* форма в один столбец: поля друг под другом, без сетки */}
            <div className="space-y-3">
              <FormField id="cleanup-rule-name" label={t("Название правила")}>
                <Input id="cleanup-rule-name" value={ruleName} onChange={(e) => setRuleName(e.target.value)} placeholder={t("Правило очистки")} />
              </FormField>
              <FormField id="cleanup-older-days" label={t("Возраст файлов (дней)")} hint={t("Пусто — без ограничения")}>
                <Input id="cleanup-older-days" type="number" min={0} value={olderDays} onChange={(e) => setOlderDays(e.target.value)} />
              </FormField>
              {/* типы вводятся без точки и звёздочки: «docx, log»; пусто = все файлы */}
              <FormField id="cleanup-file-types" label={t("Типы файлов")} hint={t("Без точки и звёздочки, через запятую. Пусто — все файлы")}>
                <Input id="cleanup-file-types" value={fileTypes} onChange={(e) => setFileTypes(e.target.value)} placeholder="docx, log" />
              </FormField>
            </div>
            {suggestions.length > 0 && (
              <div className="mt-3 border-t border-border pt-3">
                <div className="mb-1.5 text-[11px] text-muted-foreground">{t("Рекомендации по типам файлов")}</div>
                <div className="flex flex-wrap gap-1.5">
                  {suggestions.map((ext) => (
                    <button key={ext} type="button" id={`cleanup-type-${ext}`} className="rounded-full border border-border px-2 py-0.5 text-[11px] hover:border-success hover:text-success" onClick={() => addType(ext)}>{ext}</button>
                  ))}
                </div>
              </div>
            )}
            <div className="mt-3 flex flex-wrap gap-4 border-t border-border pt-3 text-xs">
              <label className="flex cursor-pointer items-center gap-2"><Checkbox checked={includeSub} onCheckedChange={(v) => setIncludeSub(v === true)} aria-label={t("Включая вложенные папки")} />{t("Включая вложенные папки")}</label>
              <label className="flex cursor-pointer items-center gap-2"><Checkbox checked={delEmpty} onCheckedChange={(v) => setDelEmpty(v === true)} aria-label={t("Удалять пустые папки")} />{t("Удалять пустые папки")}</label>
            </div>
          </div>

          <div className="rounded-xl border border-border bg-card p-3">
            <FormField id="cleanup-archive-select" label={t("Архивация перед очисткой")} hint={t("Перед удалением файлы сначала переносятся по выбранному правилу архивации. Список — правила этого диска.")}>
              <div className="flex gap-2">
                <CustomSelect
                  id="cleanup-archive-select"
                  className="min-w-0 flex-1"
                  value={archiveId}
                  onChange={setArchiveId}
                  options={[
                    { value: "", label: t("(без архивации)") },
                    ...archiveRules.filter((r) => r.deviceKey === disk.id || norm(r.sourcePath).startsWith(norm(disk.target))).map((r) => ({ value: r.id, label: r.name })),
                  ]}
                />
                <Button id="cleanup-archive-add" variant="outline" size="icon" className="shrink-0" aria-label={t("Добавить правило архивации")} onClick={() => setQuick({ name: "", source: folder.trim() || `${disk.target}\\`, target: "", types: "" })}>
                  <Plus className="h-4 w-4" />
                </Button>
              </div>
            </FormField>
          </div>
        </section>

        {/* справа — диск и УСЛОВИЯ СРАБАТЫВАНИЯ */}
        <aside id="cleanup-disk-panel" className="app-scroll min-h-0 space-y-4 overflow-auto p-4">
          {/* одна карточка: занятость + оценка освобождаемого (по просьбе пользователя объединены) */}
          <div className={cn("rounded-2xl border border-border bg-gradient-to-br from-info/10 via-transparent to-success/10 p-4")}>
            <div className="flex items-baseline gap-2">
              <span className={cn("text-3xl font-semibold tracking-tight tabular-nums", toneText[usage])}>{Math.round(disk.usagePercent)} %</span>
              <span className="min-w-0 truncate text-sm font-medium">{disk.name || disk.code}</span>
            </div>
            {/* бар: зелёная полоса — занятое место; штрих справа налево — величина предполагаемой очистки */}
            <div id="cleanup-disk-bar" className="relative mt-3 h-4 overflow-hidden rounded-full bg-muted">
              <div className="absolute inset-y-0 left-0 bg-success" style={{ width: `${Math.min(100, disk.usagePercent)}%` }} />
              <div
                id="cleanup-disk-bar-freed"
                className="absolute inset-y-0 transition-all duration-500"
                style={{
                  left: `${Math.max(0, disk.usagePercent - freedPct)}%`,
                  width: `${freedPct}%`,
                  backgroundImage: "repeating-linear-gradient(135deg, var(--background) 0 4px, transparent 4px 8px)",
                }}
              />
            </div>
            <div className="mt-3 space-y-1 text-xs">
              <div className="flex justify-between"><span>{t("Удалось бы освободить")}</span><span className="font-semibold tabular-nums text-success">{fmtBytes(estimate)}</span></div>
              <div className="flex justify-between"><span>{t("Свободно после очистки")}</span><span className="tabular-nums">{fmtBytes(freeAfter)}</span></div>
              <div className="flex justify-between"><span>{t("Временно в архиве")}</span><span className="tabular-nums">{archiveRules.find((r) => r.id === archiveId) ? fmtBytes(estimate) : t("без архивации")}</span></div>
            </div>
          </div>

          {/* «как панель»: та же карточка, что и у остальных секций приложения */}
          <Panel id="cleanup-trigger-conditions" title={t("Условия срабатывания")} className="border-border/70">
            <div className="space-y-3">
            <div className="flex items-center justify-end">
              <span className="rounded-full bg-muted px-2 py-0.5 text-[10px] uppercase tracking-wide text-muted-foreground">
                {diskType === "network" ? t("сеть") : diskType === "phone" ? t("телефон") : diskType === "flash" ? t("флешка") : t("диск")}
              </span>
            </div>
            <FormField id="cleanup-trigger-select" label={t("Когда запускать")}>
              <CustomSelect id="cleanup-trigger-select" value={trigger.type} options={triggerOptions} onChange={(v) => setTrigger((p) => ({ ...p, type: v as Trigger }))} />
            </FormField>

            {trigger.type === "schedule" && (
              <>
                <FormField id="cleanup-trigger-days" label={t("Дни недели")} hint={t("Пусто — каждый день")}>
                  <div className="flex flex-wrap gap-1">
                    {WEEKDAYS.map((d, i) => (
                      <button key={d} type="button" id={`cleanup-trigger-day-${i}`} aria-pressed={trigger.days.includes(i)}
                        className={cn("rounded-md border px-2 py-1 text-[11px]", trigger.days.includes(i) ? "border-success bg-success/10 text-success" : "border-border text-muted-foreground")}
                        onClick={() => setTrigger((p) => ({ ...p, days: p.days.includes(i) ? p.days.filter((x) => x !== i) : [...p.days, i] }))}>{t(d)}</button>
                    ))}
                  </div>
                </FormField>
                <FormField id="cleanup-trigger-time" label={t("Время (ЧЧ:ММ)")} hint={t("Пусто — каждые N часов")}>
                  <Input id="cleanup-trigger-time" value={trigger.time} onChange={(e) => setTrigger((p) => ({ ...p, time: e.target.value }))} placeholder="03:00" />
                </FormField>
                {!trigger.time && (
                  <FormField id="cleanup-trigger-interval" label={t("Интервал (часов)")}>
                    <Input id="cleanup-trigger-interval" type="number" min={1} value={trigger.intervalHours} onChange={(e) => setTrigger((p) => ({ ...p, intervalHours: e.target.value }))} />
                  </FormField>
                )}
              </>
            )}
            {trigger.type === "usage" && (
              <FormField id="cleanup-trigger-usage" label={t("Порог занятости (%)")} hint={t("Правило сработает, когда диск заполнен больше указанного процента")}>
                <Input id="cleanup-trigger-usage" type="number" min={1} max={100} value={trigger.usagePercent} onChange={(e) => setTrigger((p) => ({ ...p, usagePercent: e.target.value }))} />
              </FormField>
            )}
            {trigger.type === "freespace" && (
              <FormField id="cleanup-trigger-freespace" label={t("Порог свободного места (МБ)")} hint={t("Правило сработает, когда свободно меньше указанного объёма")}>
                <Input id="cleanup-trigger-freespace" type="number" min={1} value={trigger.freeSpaceMb} onChange={(e) => setTrigger((p) => ({ ...p, freeSpaceMb: e.target.value }))} />
              </FormField>
            )}
            {trigger.type === "manual" && (
              <p className="rounded-lg border border-dashed border-border p-2 text-[11px] text-muted-foreground">
                {diskType === "local" ? t("Правило запускается только вручную — из списка правил или сейчас.") : t("Для этого типа диска правило запускается вручную или по расписанию, пока устройство подключено.")}
              </p>
            )}
            </div>
          </Panel>
        </aside>
      </div>

      <Dialog
        open={!!quick}
        onOpenChange={(o) => { if (!o) setQuick(null); }}
        id="cleanup-quick-archive"
        title={t("Новое правило архивации")}
        description={t("Правило создаётся для этого диска; остальные настройки — во вкладке «Архивация».")}
        size="lg"
        footer={<div className="flex justify-end gap-2">
          <Button variant="ghost" size="sm" onClick={() => setQuick(null)}>{t("Отмена")}</Button>
          <Button id="cleanup-quick-save" size="sm" disabled={busy} onClick={() => void createArchive()}>{t("Создать")}</Button>
        </div>}
      >
        <div className="space-y-3">
          <FormField id="cleanup-quick-name" label={t("Название")}>
            <Input id="cleanup-quick-name" value={quick?.name ?? ""} onChange={(e) => setQuick((q) => q && { ...q, name: e.target.value })} />
          </FormField>
          <FormField id="cleanup-quick-src" label={t("Откуда архивировать")}>
            <Input id="cleanup-quick-src" value={quick?.source ?? ""} onChange={(e) => setQuick((q) => q && { ...q, source: e.target.value })} />
          </FormField>
          <FormField id="cleanup-quick-dst" label={t("Куда архивировать")}>
            <Input id="cleanup-quick-dst" value={quick?.target ?? ""} onChange={(e) => setQuick((q) => q && { ...q, target: e.target.value })} />
          </FormField>
          <FormField id="cleanup-quick-types" label={t("Типы файлов")}>
            <Input id="cleanup-quick-types" value={quick?.types ?? ""} onChange={(e) => setQuick((q) => q && { ...q, types: e.target.value })} placeholder="*.docx, *.xlsx" />
          </FormField>
        </div>
      </Dialog>
    </Dialog>
  );
}
