"use client";

import { t, plural, lazy } from "@/lib/i18n";

import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, Clock, LogOut, ScrollText, Settings, Sparkles } from "lucide-react";
import { fmtBytes, fmtIn } from "@/lib/format";
import { usageLevel, setUsageThresholds, tempLevelTone, toneText, toneFill } from "@/lib/levels";
import { Badge, DiskIcon, OsIcon, ProgressBar, Spinner, TRIGGER_META, detectOs } from "../app/ui-kit";
import { cn } from "@/lib/utils";
import type { CleanupRuleDTO, DiskDTO, StateDTO } from "@/lib/types";
import { fetchJson, fetchJsonOk } from "@/lib/client-api";
import { NativeTips, NoContextMenu } from "../native-tip";
import { CopyableText } from "../app/copyable-text";

async function post(path: string, body?: unknown) {
  try {
    await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  } catch {
    /* окно могло уже закрыться */
  }
}

/** Фон окна прозрачный — видна только карточка. */
function useTransparentBody() {
  useEffect(() => {
    const html = document.documentElement;
    const body = document.body;
    const prevHtml = html.style.background;
    const prevBody = body.style.background;
    html.style.background = "transparent";
    body.style.background = "transparent";
    return () => {
      html.style.background = prevHtml;
      body.style.background = prevBody;
    };
  }, []);
}

const TRIGGER_LABEL: Record<string, string> = lazy({
  schedule: (() => t("по расписанию")),
  usage: (() => t("при заполнении")),
  freespace: (() => t("при нехватке места")),
  manual: (() => t("вручную")),
});

function DiskRow({ disk, onOpen }: { disk: DiskDTO; onOpen: () => void }) {
  const life = disk.driveLife?.lifeLeftPercent ?? null;
  const usageTone = usageLevel(disk.usagePercent);
  const tempTone = disk.temperatureC !== null ? tempLevelTone(disk.temperatureC) : null;
  const serial = disk.serialNumber?.trim() ?? "";
  // у сетевых дисков бэкенд пишет «Сеть: имя (X:)» — буква дублируется с иконкой; чистим
  const isNet = disk.kind === "network";
  const cleanName = isNet ? disk.name.replace(/^(Сеть|Network):\s*/i, "").replace(/\s*\([A-Za-zА-Яа-я]:\)$/, "") : disk.name;
  const iconTone = isNet || disk.kind === "portable" ? "text-info" : disk.driveType === "removable" ? "text-warning" : "text-muted-foreground";
  return (
    <button type="button" id={`tray-disk-${disk.code}`} onClick={onOpen} className="w-full rounded-lg px-2 py-1.5 text-left transition-colors hover:bg-accent/50">
      {/* шапка строки: иконка типа · имя · занято */}
      <span className="flex w-full items-center gap-2 text-xs">
        <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md bg-muted">
          <DiskIcon kind={disk.kind} driveType={disk.driveType} virtual={disk.virtualDisk} className={cn("h-3.5 w-3.5", iconTone)} />
        </span>
        <span className="flex min-w-0 items-center gap-1.5">
          <span className="truncate text-foreground">{cleanName}</span>
          {/* системный диск: значок ОС рядом с именем */}
          {disk.isSystem && <OsIcon os={detectOs()} className="h-3.5 w-3.5 text-muted-foreground" />}
        </span>
        <span className={"ml-auto shrink-0 " + toneText[usageTone] + " font-mono font-semibold tabular-nums"}>{Math.round(disk.usagePercent)} % </span>
      </span>
      {/* прогресс на всю ширину панели */}
      <ProgressBar className="mt-1.5" size="h-1.5" value={disk.usagePercent} fillClassName={toneFill[usageTone]} ariaLabel={disk.name} />
      {/* факты: свободно · температура · ресурс */}
      <span className="mt-1 flex w-full items-center gap-2 text-[11px] text-muted-foreground">
        <span className="truncate">
          {t("свободно")}{" "}{" "}{fmtBytes(disk.freeBytes, 1)} {t("из")}{" "}{" "}{fmtBytes(disk.totalBytes, 0)}
          {disk.temperatureC !== null && (
            <>
              {" · "}
              <span className={tempTone === "danger" ? toneText.danger : tempTone === "warning" ? toneText.warning : ""}>{disk.temperatureC}  °C </span>
            </>
          )}
          {life !== null && <> {t("· ресурс")}{" "}{" "}{life} % </>}
        </span>
      </span>
      {/* модель и серийный номер */}
      {(disk.model || serial) && (
        <span className="mt-0.5 flex w-full items-center gap-1.5 font-mono text-[10px] text-muted-foreground/70">
          <span className="flex min-w-0 items-center gap-1.5">
            {disk.model && <CopyableText text={disk.model} className="truncate">{disk.model}</CopyableText>}
            {serial && (
              <>
                {disk.model && <span aria-hidden className="shrink-0">·</span>}
                <span className="shrink-0">S/N</span>
                <CopyableText text={serial} className="truncate">{serial}</CopyableText>
              </>
            )}
          </span>
        </span>
      )}
    </button>
  );
}

function RuleRow({ rule }: { rule: CleanupRuleDTO }) {
  const next = rule.nextRunAt && rule.nextRunAt > Date.now() ? rule.nextRunAt : null;
  const icon = TRIGGER_META[rule.triggerType]?.icon ?? TRIGGER_META.manual.icon;
  return (
    <div className="grid grid-cols-[1.25rem_1fr_auto] items-center gap-2 rounded-lg px-2 py-1.5 text-xs hover:bg-accent/50">
      <span className="text-muted-foreground">{icon}</span>
      <span className="truncate text-foreground">{rule.name}</span>
      <span className="text-[11px] text-muted-foreground">{next ? fmtIn(next - Date.now()) : (TRIGGER_LABEL[rule.triggerType] ?? "")}</span>
    </div>
  );
}

function IconBtn({ id, label, onClick, disabled, danger, children }: { id: string; label: string; onClick: () => void; disabled?: boolean; danger?: boolean; children: React.ReactNode }) {
  return (
    <span className="group/tip relative flex shrink-0">
      <button
        type="button"
        id={id}
        aria-label={label}
        onClick={onClick}
        disabled={disabled}
        className={
          "flex h-9 w-9 items-center justify-center rounded-lg bg-muted/50 text-muted-foreground transition-colors hover:bg-accent disabled:opacity-50 " +
          (danger ? "border border-destructive/50 bg-destructive/20 text-destructive" : "")
        }
      >
        {children}
      </button>
      {/* своя подсказка: нативный title в WebviewWindow тормозит и безобразничает; CSS-only — мгновенный */}
      <span role="tooltip" className="pointer-events-none absolute -top-1 left-1/2 z-30 -translate-x-1/2 -translate-y-full whitespace-nowrap rounded-md border border-border bg-popover px-2 py-1 text-[11px] font-medium text-popover-foreground opacity-0 shadow-md transition-opacity duration-150 group-hover/tip:opacity-100">
        {label}
      </span>
    </span>
  );
}

function PanelView() {
  const [state, setState] = useState<StateDTO | null>(null);
  const [rules, setRules] = useState<CleanupRuleDTO[] | null>(null);
  const [busy, setBusy] = useState<"clean" | "pause" | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [confirmExit, setConfirmExit] = useState(false);
  useTransparentBody();

  const load = useCallback(async () => {
    try {
      const [s1, all] = await Promise.all([
        fetchJsonOk<StateDTO>("/api/state"),
        fetchJsonOk<CleanupRuleDTO[]>("/api/rules"),
      ]);
      if (s1) setState(s1);
      if (all) setRules(all.filter((r) => r.enabled));
    } catch {
      /* панель скрыта или сервер ещё не готов */
    }
  }, []);

  useEffect(() => {
    load();
    // панель видима — обновляем каждые 2 с; скрыта — раз в 10 с: смена состава
    // дисков в настройках становится заметна в панели сразу, а не через 10 с
    let timer: ReturnType<typeof setInterval> | undefined;
    const setup = () => {
      if (timer) clearInterval(timer);
      timer = setInterval(load, document.visibilityState === "visible" ? 2000 : 10000);
    };
    const onVis = () => {
      setup();
      if (document.visibilityState === "visible") void load();
    };
    setup();
    document.addEventListener("visibilitychange", onVis);
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      if (timer) clearInterval(timer);
    };
  }, [load]);

  // исчезание панели: короткий .dw-exit, затем команда скрыть (compositor-only, reduced-motion гасит)
  const [hiding, setHiding] = useState(false);
  const hideWithFade = useCallback(() => {
    if (hiding) return;
    setHiding(true);
    setTimeout(() => post("/api/tray/hide"), 100);
  }, [hiding]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (confirmExit) setConfirmExit(false);
        else hideWithFade();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [confirmExit, hideWithFade]);

  // настраиваемые пороги занятости: панель — отдельное окно со своей копией levels.ts
  const warnPct = state?.settings.usageWarnPercent;
  const critPct = state?.settings.usageCritPercent;
  useEffect(() => {
    if (warnPct !== undefined && critPct !== undefined) setUsageThresholds(warnPct, critPct);
  }, [warnPct, critPct]);


  const flash = useCallback((msg: string) => {
    setNote(msg);
    setTimeout(() => setNote(null), 4000);
  }, []);

  const quickClean = useCallback(async () => {
    setBusy("clean");
    try {
      const d = await fetchJsonOk<{ freedBytes: number }>("/api/cleanup/quick", { method: "POST" });
      if (d) {
        flash(t("Освобождено {v1}", { v1: (fmtBytes(d.freedBytes)) }));
        await load();
      }
    } finally {
      setBusy(null);
    }
  }, [flash, load]);

  const togglePause = useCallback(async () => {
    if (!state) return;
    setBusy("pause");
    try {
      await fetchJson("/api/settings", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ rulesPaused: !state.settings.rulesPaused }) });
      await load();
    } finally {
      setBusy(null);
    }
  }, [state, load]);

  // в панели трея только реально подключённые диски: запомненные, но отсутствующие (connected=false) скрываем
  const sorted = (state?.disks ?? [])
    .filter((d) => d.connected !== false)
    .slice()
    .sort((a, b) => Number(b.isSystem) - Number(a.isSystem) || b.usagePercent - a.usagePercent);
  // режим панели: все диски или только системный + проблемные (настройка трея)
  const disks = (state?.settings.trayDisksMode ?? "all") === "issues"
    ? sorted.filter((d) => d.isSystem || d.health === "warning" || d.health === "critical" || usageLevel(d.usagePercent) !== "success")
    : sorted;
  const warnings = disks.filter((d) => d.health === "warning" || d.health === "critical");
  const freeTotal = disks.reduce((a, d) => a + d.freeBytes, 0);
  const paused = state?.settings.rulesPaused ?? false;

  return (
    // панель трея всегда тёмная: локальная область видимости .dark поверх системной темы
    <div className="dark h-screen w-screen p-1" id="tray-panel" role="dialog" aria-label={t("Быстрая панель DiskWarden")}>
      <div className={cn("dw-enter relative flex h-full flex-col overflow-hidden rounded-2xl border border-border bg-card text-foreground shadow-overlay", hiding && "dw-exit")}>
        {/* кастомные подсказки вместо нативных title (окно трея — отдельный документ) */}
        <NativeTips />
      <NoContextMenu />
      {confirmExit && (
        <div id="tray-exit-confirm" className="absolute inset-0 z-20 flex items-center justify-center rounded-xl bg-black/60 p-5 backdrop-blur-sm animate-in fade-in duration-150" role="alertdialog" aria-modal="true" aria-label={t("Выйти из DiskWarden?")} data-overlay="true">
          <div className="w-full max-w-xs rounded-xl border border-border bg-card p-4 shadow-overlay animate-in zoom-in-95 duration-150">
            <div className="flex items-start gap-3">
              <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-destructive/10">
                <LogOut className="h-4 w-4 text-destructive" />
              </div>
              <div className="min-w-0">
                <div className="text-sm font-semibold">{t("Выйти из DiskWarden?")}</div>
                <div className="mt-0.5 text-[11px] leading-relaxed text-muted-foreground">{t("Правила очистки остановятся до следующего запуска программы.")}</div>
              </div>
            </div>
            <div className="mt-3.5 flex justify-end gap-2">
              <button type="button" id="tray-exit-cancel" className="rounded-md border border-border px-3 py-1.5 text-xs font-medium transition-colors hover:bg-accent" onClick={() => setConfirmExit(false)}>
                {t("Отмена")}
              </button>
              <button type="button" id="tray-exit-yes" className="rounded-md bg-destructive px-3 py-1.5 text-xs font-semibold text-white transition-colors hover:bg-destructive/90" onClick={() => void post("/api/app/exit")}>
                {t("Выйти")}
              </button>
            </div>
          </div>
        </div>
      )}
        <div className="flex items-center gap-2.5 border-b border-border bg-muted/20 px-4 py-3">
          <div className="min-w-0 flex-1">
            <div className="text-sm font-semibold leading-tight">DiskWarden</div>
            <div className="text-[11px] text-muted-foreground">
              {(state?.settings.trayDisksMode ?? "all") === "issues" ? `${t("Системный и проблемные")} · ` : `${t("Все диски")} · `}
              {disks.length} {plural(disks.length, "диск", "диска", "дисков")} {t("· свободно")}{" "}{fmtBytes(freeTotal, 1)}
            </div>
          </div>
          <Badge variant={paused || warnings.length ? "warning" : "success"}>
            {paused ? t("правила на паузе") : warnings.length ? t("есть предупреждения") : t("всё в порядке")}
          </Badge>
        </div>

        <div className="app-scroll flex-1 space-y-3 px-2 py-3">
        <div>
        <div className="px-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">{t("Диски")}</div>
        <div className="mt-1 space-y-0.5">
          {disks.length === 0 ? (
            <div className="rounded-lg px-2 py-1.5 text-xs text-muted-foreground">{t("Загрузка…")}</div>
          ) : (
            disks.map((d) => <DiskRow key={d.id} disk={d} onOpen={() => post("/api/app/open", { section: "overview", diskCode: d.code })} />)
          )}
        </div>

        </div>
        <div>
        <div className="px-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">{t("Правила")}</div>
        <div className="mt-1 space-y-0.5">
          {rules === null ? (
            <div className="rounded-lg px-2 py-1.5 text-xs text-muted-foreground">{t("Загрузка…")}</div>
          ) : rules.length === 0 ? (
            <div className="rounded-lg px-2 py-1.5 text-xs text-muted-foreground">{t("Активных правил нет")}</div>
          ) : (
            rules.slice(0, 3).map((r) => <RuleRow key={r.id} rule={r} />)
          )}
          {rules !== null && rules.length > 3 && <div className="px-2 text-[11px] text-muted-foreground">{t("и ещё")}{" "}{" "}{rules.length - 3}</div>}
        </div>
        </div>
        </div>

        <div className="border-t border-border bg-muted/20 px-4 py-3">
          {warnings.length > 0 && (
            <button
              type="button"
              onClick={() => post("/api/app/open", { section: "overview", diskCode: warnings[0].code })}
              className="mb-2 flex w-full items-center gap-2 rounded-lg bg-warning/10 px-2.5 py-1.5 text-left text-[11px] text-warning hover:bg-warning/15"
            >
              <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">{t("Требует внимания:")}{warnings.map((w) => w.name).join(", ")}</span>
            </button>
          )}
          {note && <div className="mb-2 rounded-lg bg-success/10 px-2.5 py-1.5 text-center text-[11px] text-success">{note}</div>}
          <div className="flex items-center gap-2">
            <button
              type="button"
              id="tray-panel-open"
              onClick={() => post("/api/app/open", { section: "overview" })}
              className="flex h-9 flex-1 items-center justify-center gap-2 whitespace-nowrap rounded-lg bg-info text-sm font-semibold text-info-foreground transition-colors hover:bg-info/90"
            >
              {t("Открыть DiskWarden")}</button>
            <IconBtn id="tray-panel-pause" label={paused ? t("Возобновить правила") : t("Пауза правил")} onClick={togglePause} disabled={busy !== null}>
              {busy === "pause" ? <Spinner className="h-4 w-4" /> : <Clock className="h-4 w-4" />}
            </IconBtn>
            <IconBtn id="tray-panel-clean" label={t("Быстрая очистка")} onClick={quickClean} disabled={busy !== null}>
              {busy === "clean" ? <Spinner className="h-4 w-4" /> : <Sparkles className="h-4 w-4" />}
            </IconBtn>
            <IconBtn id="tray-panel-logs" label={t("Журнал событий")} onClick={() => post("/api/app/open", { section: "logs" })}>
              <ScrollText className="h-4 w-4" />
            </IconBtn>
            <IconBtn id="tray-panel-settings" label={t("Настройки")} onClick={() => post("/api/app/open", { section: "settings" })}>
              <Settings className="h-4 w-4" />
            </IconBtn>
            <IconBtn id="tray-panel-exit" label={t("Выход")} onClick={() => setConfirmExit(true)} danger>
              <LogOut className="h-4 w-4" />
            </IconBtn>
          </div>
        </div>
      </div>
    </div>
  );
}

export function TrayView() {
  const [ready, setReady] = useState(false);
  useEffect(() => setReady(true), []);
  // рендер только после монтирования: панель прозрачная и не должна мигать пустым фоном
  if (!ready) return <div className="h-screen w-screen" />;
  return <PanelView />;
}
