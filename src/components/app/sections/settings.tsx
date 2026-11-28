"use client";

import { useI18n, t } from "@/lib/i18n";

import { useEffect, useState, type ReactNode } from "react";
import { Download, Github, HardDrive, Minus, Monitor, Plus, RefreshCw, Star, Type, Wrench } from "lucide-react";
import { useTheme } from "next-themes";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { CustomSelect, Segmented } from "../custom-select";
import { Badge, PageHeader, Panel, SettingSwitch, Spinner } from "../ui-kit";
import { InfoHint } from "../custom-tooltip";
import { fetchJson, openUrl } from "@/lib/client-api";
import { ConfirmOverlay } from "../ui-kit";
import type { SettingsDTO, StateDTO } from "@/lib/types";

interface SettingsSectionProps {
  state: StateDTO;
  refresh: () => Promise<void>;
}

/** Подразделы настроек: переключатель в шапке вкладки. */
type SettingsView = "general" | "network" | "monitoring" | "data" | "about";

const GH_REPO_URL = "https://github.com/suzcuaru/DiskWarden";

/** Сравнение версий «2.6.0»: >0 — a новее b. */
function compareVer(a: string, b: string): number {
  const pa = a.split(".").map((x) => parseInt(x, 10) || 0);
  const pb = b.split(".").map((x) => parseInt(x, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

/** Результат проверки обновлений (последний релиз GitHub). */
type UpdState =
  | { state: "checking" }
  | { state: "latest" }
  | { state: "available"; tag: string; url: string }
  | { state: "error"; err: string };

/**
 * Лёгкая группа настроек: заголовок-ярлык и строки без панели-картона.
 * Панели оставлены только там, где списки/боксы действительно помогают восприятию.
 */
function Section({ id, title, children }: { id: string; title: string; children: ReactNode }) {
  return (
    <section className="space-y-3" id={id}>
      <h2 className="text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">{title}</h2>
      <div className="space-y-3.5">{children}</div>
    </section>
  );
}

export function SettingsSection({ state, refresh }: SettingsSectionProps) {
  const [local, setLocal] = useState<SettingsDTO>(state.settings);
  const [savingKey, setSavingKey] = useState<string | null>(null);
  const [resetOpen, setResetOpen] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [view, setView] = useState<SettingsView>("general");
  const [upd, setUpd] = useState<UpdState | null>(null);
  const [installing, setInstalling] = useState(false);
  const { setTheme } = useTheme();

  /** Скачать установщик из релиза и запустить в режиме обновления: ядро
   * скачивает Setup, установщик закрывает программу, ставит новую и запускает её. */
  const installUpdate = async () => {
    if (upd?.state !== "available") return;
    setInstalling(true);
    try {
      const r = await fetchJson<{ ok: boolean }>("/api/update/install", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
      if (r?.ok) {
        toast({ title: t("Обновление запущено"), description: t("Установщик закроет программу, установит новую версию и запустит её — это занимает пару минут") });
      }
    } finally {
      setInstalling(false);
    }
  };

  /** Последний релиз GitHub сравнивается с текущей версией ядра. */
  const checkUpdate = async () => {
    setUpd({ state: "checking" });
    try {
      const r = await fetch("https://api.github.com/repos/suzcuaru/DiskWarden/releases/latest", { headers: { Accept: "application/vnd.github+json" } });
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      const j = (await r.json()) as { tag_name?: string; html_url?: string };
      const tag = String(j.tag_name ?? "").trim();
      if (!tag) throw new Error("нет тега релиза");
      const url = String(j.html_url || `${GH_REPO_URL}/releases/latest`);
      if (compareVer(tag.replace(/^v/i, ""), state.version) > 0) setUpd({ state: "available", tag, url });
      else setUpd({ state: "latest" });
    } catch (e) {
      setUpd({ state: "error", err: e instanceof Error ? e.message : t("нет соединения") });
    }
  };

  const patch = async (key: string, value: Record<string, unknown>) => {
    setSavingKey(key);
    // пароль уходит только на сервер, в состоянии его не держим
    const { webPassword: _secret, ...rest } = value as Record<string, unknown> & { webPassword?: string };
    const next = { ...local, ...rest };
    setLocal(next);
    try {
      const saved = await fetchJson<SettingsDTO>("/api/settings", {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(value),
      });
      if (saved) {
        setLocal(saved);
        if (typeof value.theme === "string") setTheme(value.theme);
        await refresh();
      }
    } finally {
      setSavingKey(null);
    }
  };

  const resetDemo = async () => {
    setResetOpen(false);
    setResetting(true);
    try {
      const ok = await fetchJson("/api/admin/reset", { method: "POST" });
      if (ok) {
        toast({ title: t("Демо-данные пересозданы"), description: t("Диски, правила, журнал и история восстановлены") });
        await refresh();
        window.location.reload();
      }
    } finally {
      setResetting(false);
    }
  };

  const i18n = useI18n();
  const [portDraft, setPortDraft] = useState(String(local.webPort));
  const [pw, setPw] = useState("");
  const [showKey, setShowKey] = useState(false);
  useEffect(() => setPortDraft(String(local.webPort)), [local.webPort]);
  const copyText = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      toast({ title: t("Скопировано") });
    } catch {
      /* буфер недоступен — адрес можно выделить вручную */
    }
  };
  const savePort = async () => {
    const p = Number(portDraft);
    if (!Number.isFinite(p) || p < 1024 || p > 65535 || p === local.webPort) {
      setPortDraft(String(local.webPort));
      return;
    }
    await patch("webPort", { webPort: p });
  };
  const savePassword = async (value: string) => {
    await patch("webPassword", { webPassword: value });
    setPw("");
  };
  const regenKey = async () => {
    const r = await fetch("/api/access/apikey", { method: "POST" });
    if (r.ok) await refresh();
  };

  const s = local;

  return (
    <div className="space-y-5" data-testid="section-settings">
      <PageHeader
        id="settings-header"
        title={t("Настройки")}
        description={t("Разделы переключаются сверху, изменения сохраняются сразу.")}
        actions={
          <Segmented<SettingsView>
            id="settings-viewmode"
            ariaLabel={t("Раздел настроек")}
            value={view}
            onChange={setView}
            options={[
              { value: "general", label: t("Общие") },
              { value: "network", label: t("Сеть и доступ") },
              { value: "monitoring", label: t("Мониторинг") },
              { value: "data", label: t("Данные") },
              { value: "about", label: t("О программе") },
            ]}
          />
        }
      />

      {/* ── Общие: поведение, уведомления, оформление, язык ── */}
      {view === "general" && (
        <div className="mx-auto w-full max-w-4xl space-y-8" id="settings-tab-general">
          <Section id="settings-general-behavior" title={t("Поведение")}>
            <SettingSwitch
              id="setting-autostart"
              label={t("Запускать при входе в Windows")}
              hint={t("Задача планировщика срабатывает при входе любого пользователя — программа стартует в его сессии с наивысшими правами")}
              checked={s.autostart}
              busy={savingKey === "autostart"}
              onChange={(v) => patch("autostart", { autostart: v })}
            />
            <SettingSwitch
              id="setting-minimized"
              label={t("Стартовать свёрнутым в трей")}
              hint={t("Окно панели не открывается автоматически")}
              checked={s.startMinimized}
              busy={savingKey === "startMinimized"}
              onChange={(v) => patch("startMinimized", { startMinimized: v })}
            />
            <SettingSwitch
              id="setting-confirm"
              label={t("Подтверждать очистку")}
              hint={t("Показывать диалог подтверждения перед удалением")}
              checked={s.confirmCleanup}
              busy={savingKey === "confirmCleanup"}
              onChange={(v) => patch("confirmCleanup", { confirmCleanup: v })}
            />
            <SettingSwitch
              id="setting-pause"
              label={t("Пауза всех правил")}
              hint={t("Движок не выполняет правила до снятия паузы (как «Пауза правил» в трее)")}
              checked={s.rulesPaused}
              busy={savingKey === "rulesPaused"}
              onChange={(v) => patch("rulesPaused", { rulesPaused: v })}
            />
          </Section>

          <Section id="settings-general-notify" title={t("Уведомления")}>
            <SettingSwitch
              id="setting-notify-problems"
              label={t("Уведомления: проблемы дисков")}
              hint={t("Windows-уведомление при сбоях SMART или перегреве (с S/N диска)")}
              checked={s.notifyProblems}
              busy={savingKey === "notifyProblems"}
              onChange={(v) => patch("notifyProblems", { notifyProblems: v })}
            />
            <SettingSwitch
              id="setting-notify-free"
              label={t("Уведомления: мало места")}
              hint={t("Windows-уведомление, когда диск занят на 90 % и больше (с S/N диска)")}
              checked={s.notifyFreeSpace}
              busy={savingKey === "notifyFreeSpace"}
              onChange={(v) => patch("notifyFreeSpace", { notifyFreeSpace: v })}
            />
          </Section>

          <Section id="settings-general-theme" title={t("Оформление")}>
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <Monitor className="h-3.5 w-3.5" />
                {t("Тема интерфейса")}</div>
              <CustomSelect
                id="setting-theme"
                compact
                className="w-40"
                ariaLabel={t("Тема интерфейса")}
                value={s.theme}
                onChange={(v) => patch("theme", { theme: v as SettingsDTO["theme"] })}
                options={[
                  { value: "dark", label: t("Тёмная") },
                  { value: "light", label: t("Светлая") },
                  { value: "system", label: t("Как в системе") },
                ]}
              />
            </div>
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0">
                <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                  <Type className="h-3.5 w-3.5" />
                  {t("Размер текста")}{" "}{" "}<InfoHint id="hint-setting-textsize" content={t("Масштаб всего интерфейса: от −5 до +5 пикселей от базовых 16. Шаг — 1 пиксель. Применяется сразу ко всем вкладкам.")} />
                </div>
                <div className="mt-0.5 text-[11px] leading-snug text-muted-foreground/70">{t("Базовые 16 px · текущие")}{" "}{" "}{16 + s.textSizeDelta}  px </div>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                {savingKey === "textSizeDelta" && <Spinner className="h-3 w-3" />}
                <Button
                  id="btn-textsize-minus"
                  variant="outline"
                  size="icon"
                  className="h-8 w-8"
                  aria-label={t("Уменьшить текст на 1 пиксель")}
                  disabled={s.textSizeDelta <= -5 || savingKey === "textSizeDelta"}
                  onClick={() => patch("textSizeDelta", { textSizeDelta: Math.max(-5, s.textSizeDelta - 1) })}
                >
                  <Minus className="h-3.5 w-3.5" />
                </Button>
                <span className="w-12 text-center font-mono text-sm font-semibold tabular-nums" id="textsize-value" data-testid="textsize-value">
                  {s.textSizeDelta > 0 ? `+${s.textSizeDelta}` : s.textSizeDelta}
                </span>
                <Button
                  id="btn-textsize-plus"
                  variant="outline"
                  size="icon"
                  className="h-8 w-8"
                  aria-label={t("Увеличить текст на 1 пиксель")}
                  disabled={s.textSizeDelta >= 5 || savingKey === "textSizeDelta"}
                  onClick={() => patch("textSizeDelta", { textSizeDelta: Math.min(5, s.textSizeDelta + 1) })}
                >
                  <Plus className="h-3.5 w-3.5" />
                </Button>
              </div>
            </div>
            <div className="rounded-lg border border-dashed border-border px-3 py-2 text-sm" id="textsize-preview">
              {t("Пример текста интерфейса — Пример текста интерфейса")}</div>
          </Section>

          <Section id="settings-general-language" title={t("Язык")}>
            <div className="space-y-2">
              <CustomSelect
                id="setting-language"
                ariaLabel={t("Язык интерфейса")}
                value={i18n.setting}
                onChange={(v) => void i18n.setLanguage(v)}
                options={[
                  { value: "system", label: t("Как в системе") },
                  ...i18n.locales.map((l) => ({ value: l.code, label: l.name })),
                ]}
              />
              <p className="text-[11px] leading-relaxed text-muted-foreground">
                {t("Свой язык — файл-словарь (например de.json) в папке locales у программы или в %ProgramData%\\DiskWarden\\locales и перезапуск.")}
              </p>
            </div>
          </Section>
        </div>
      )}

      {/* ── Сеть и доступ: веб-доступ, API, диски ── */}
      {view === "network" && (
        <div className="mx-auto w-full max-w-4xl space-y-8" id="settings-tab-network">
          <Section id="settings-network-web" title={t("Веб-доступ")}>
            <SettingSwitch
              id="setting-lan-access"
              label={t("Доступ из локальной сети")}
              hint={t("Открытие интерфейса в браузере на телефоне или другом компьютере")}
              checked={s.lanAccess}
              busy={savingKey === "lanAccess"}
              onChange={(v) => patch("lanAccess", { lanAccess: v })}
            />
            <div className="space-y-1.5">
              <label htmlFor="setting-web-port" className="text-xs font-medium">{t("Порт")}</label>
              <Input
                id="setting-web-port"
                type="number"
                min={1024}
                max={65535}
                value={portDraft}
                onChange={(e) => setPortDraft(e.target.value)}
                onBlur={() => void savePort()}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void savePort();
                }}
                className="h-9 w-32"
              />
              {s.webPortActual > 0 && s.webPortActual !== s.webPort && (
                <p className="text-[11px] text-warning">{t("Сейчас программа работает на порту {port} — заданный порт занят или применится после перезапуска.", { port: s.webPortActual })}</p>
              )}
            </div>
            {s.lanUrls.length > 0 && (
              <div className="space-y-1.5">
                <div className="text-xs font-medium">{t("Адреса для браузера")}</div>
                {s.lanUrls.map((u) => (
                  <div key={u} className="flex items-center gap-2">
                    <code className="min-w-0 flex-1 truncate rounded-md border border-border bg-muted/50 px-2 py-1 font-mono text-[11px]">{u}</code>
                    <Button id={`btn-copy-url-${u.slice(-4)}`} size="sm" variant="outline" className="h-7 px-2 text-[11px]" onClick={() => copyText(u)}>
                      {t("Копировать")}
                    </Button>
                  </div>
                ))}
              </div>
            )}
            <div className="space-y-1.5 pt-1">
              <label htmlFor="setting-web-password" className="text-xs font-medium">{t("Пароль полного доступа")}</label>
              <p className="text-[11px] leading-relaxed text-muted-foreground">
                {s.webPasswordSet ? t("Пароль задан — без него из сети только просмотр.") : t("Без пароля из сети — только просмотр.")}
              </p>
              <div className="flex flex-wrap items-center gap-2">
                <Input id="setting-web-password" type="password" autoComplete="new-password" value={pw} onChange={(e) => setPw(e.target.value)} placeholder={t("Новый пароль")} className="h-9 w-44" />
                <Button id="btn-set-password" size="sm" disabled={pw.length < 4} onClick={() => void savePassword(pw)}>
                  {t("Сохранить")}
                </Button>
                {s.webPasswordSet && (
                  <Button id="btn-clear-password" size="sm" variant="outline" onClick={() => void savePassword("")}>
                    {t("Убрать пароль")}
                  </Button>
                )}
              </div>
            </div>
          </Section>

          <Section id="settings-network-api" title={t("API")}>
            <SettingSwitch
              id="setting-api-enabled"
              label={t("Включить API")}
              hint={t("Чтение дисков, SMART и журнала по ключу; мониторы (DWM) могут управлять очисткой")}
              checked={s.apiEnabled}
              busy={savingKey === "apiEnabled"}
              onChange={(v) => patch("apiEnabled", { apiEnabled: v })}
            />
            {s.apiEnabled && s.apiKey && (
              <div className="space-y-1.5">
                <div className="text-xs font-medium">{t("Ключ API")}</div>
                <div className="flex flex-wrap items-center gap-2">
                  <code data-testid="api-key" className="min-w-0 flex-1 truncate rounded-md border border-border bg-muted/50 px-2 py-1 font-mono text-[11px]">
                    {showKey ? s.apiKey : "•".repeat(24)}
                  </code>
                  <Button id="btn-api-key-show" size="sm" variant="outline" className="h-7 px-2 text-[11px]" onClick={() => setShowKey((v) => !v)}>
                    {showKey ? t("Скрыть") : t("Показать")}
                  </Button>
                  <Button id="btn-api-key-copy" size="sm" variant="outline" className="h-7 px-2 text-[11px]" onClick={() => copyText(s.apiKey)}>
                    {t("Копировать")}
                  </Button>
                  <Button id="btn-api-key-new" size="sm" variant="outline" className="h-7 px-2 text-[11px]" onClick={() => void regenKey()}>
                    {t("Создать заново")}
                  </Button>
                </div>
                <p className="text-[11px] leading-relaxed text-muted-foreground">{t("Описание методов — в файле docs/API.md в папке программы.")}</p>
              </div>
            )}
          </Section>

          <Section id="settings-network-disks" title={t("Сетевые и съёмные диски")}>
            <SettingSwitch
              id="setting-watch-network"
              label={t("Слежение за изменениями по умолчанию")}
              hint={t("Включать слежение для новых сетевых томов (по SMB — с задержкой)")}
              checked={s.watchNetworkChanges}
              busy={savingKey === "watchNetworkChanges"}
              onChange={(v) => patch("watchNetworkChanges", { watchNetworkChanges: v })}
            />
            <SettingSwitch
              id="setting-detect-removable"
              label={t("Определять съёмные носители")}
              hint={t("Флешки и внешние USB-диски появляются во всех вкладках вместе с постоянными — подключённый носитель виден через несколько секунд. По умолчанию включено.")}
              checked={s.detectRemovable}
              busy={savingKey === "detectRemovable"}
              onChange={(v) => patch("detectRemovable", { detectRemovable: v })}
            />
            <div className="rounded-lg border border-teal-500/30 bg-teal-500/5 px-3 py-2 text-[11px] leading-relaxed text-teal-700 dark:text-teal-400" id="settings-network-note">
              {t("Поддерживаются SMB, NFS v3/v4 и WebDAV. UNC-пути \\server\\share работают в правилах.")}</div>
          </Section>
        </div>
      )}

      {/* ── Мониторинг: частота проверки, мониторы DWM ── */}
      {view === "monitoring" && (
        <div className="mx-auto w-full max-w-4xl space-y-8" id="settings-tab-monitoring">
          <Section id="settings-monitoring-poll" title={t("Частота проверки")}>
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("Активность дисков")}{" "}{" "}<InfoHint id="hint-setting-poll-activity" content={t("Как часто измеряется скорость чтения и записи. Чаще — живее график, но выше нагрузка от WMI.")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "pollActivitySec" && <Spinner className="h-3 w-3" />}
                <Input
                  id="setting-poll-activity"
                  type="number"
                  min={5}
                  max={120}
                  value={s.pollActivitySec}
                  onChange={(e) => setLocal({ ...s, pollActivitySec: Number(e.target.value) })}
                  onBlur={() => patch("pollActivitySec", { pollActivitySec: s.pollActivitySec })}
                  className="h-8 w-20 text-xs"
                  aria-label={t("Период проверки активности, секунд")}
                />
                <span className="w-8 text-[11px] text-muted-foreground">{t("сек")}</span>
              </div>
            </div>
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("Температура и SMART")}{" "}{" "}<InfoHint id="hint-setting-poll-temp" content={t("Как часто опрашиваются датчики температуры и SMART. Чаще — свежее данные, но датчики нагружаются.")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "pollTempSec" && <Spinner className="h-3 w-3" />}
                <Input
                  id="setting-poll-temp"
                  type="number"
                  min={5}
                  max={600}
                  value={s.pollTempSec}
                  onChange={(e) => setLocal({ ...s, pollTempSec: Number(e.target.value) })}
                  onBlur={() => patch("pollTempSec", { pollTempSec: s.pollTempSec })}
                  className="h-8 w-20 text-xs"
                  aria-label={t("Период проверки температуры, секунд")}
                />
                <span className="w-8 text-[11px] text-muted-foreground">{t("сек")}</span>
              </div>
            </div>
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("Заполненность дисков")}{" "}{" "}<InfoHint id="hint-setting-poll-state" content={t("Как часто обновляются занятость, свободное место и весь интерфейс.")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "pollStateSec" && <Spinner className="h-3 w-3" />}
                <Input
                  id="setting-poll-state"
                  type="number"
                  min={5}
                  max={120}
                  value={s.pollStateSec}
                  onChange={(e) => setLocal({ ...s, pollStateSec: Number(e.target.value) })}
                  onBlur={() => patch("pollStateSec", { pollStateSec: s.pollStateSec })}
                  className="h-8 w-20 text-xs"
                  aria-label={t("Период проверки места, секунд")}
                />
                <span className="w-8 text-[11px] text-muted-foreground">{t("сек")}</span>
              </div>
            </div>
          </Section>

          <Section id="settings-monitoring-monitors" title={t("Мониторы")}>
            <MonitorsPanel />
          </Section>
        </div>
      )}

      {/* ── Данные: журнал и история, хранилище, опасная зона ── */}
      {view === "data" && (
        <div className="mx-auto w-full max-w-4xl space-y-8" id="settings-tab-data">
          <Section id="settings-data-logs" title={t("Журнал и история")}>
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("Хранить журнал, дней")}{" "}{" "}<InfoHint id="hint-setting-retention" content={t("Старше указанного срока записи удаляются автоматически раз в 10 минут.")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "logRetentionDays" && <Spinner className="h-3 w-3" />}
                <Input
                  id="setting-retention-input"
                  type="number"
                  min={1}
                  max={365}
                  value={s.logRetentionDays}
                  onChange={(e) => setLocal({ ...s, logRetentionDays: Number(e.target.value) })}
                  onBlur={() => patch("logRetentionDays", { logRetentionDays: s.logRetentionDays })}
                  className="h-8 w-20 text-xs"
                  aria-label={t("Дней хранения журнала")}
                />
              </div>
            </div>
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("Шаг записи истории занятости")}{" "}{" "}<InfoHint id="hint-setting-history" content={t("Как часто движок записывает точку истории диска (влияет на детальность графика).")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "historyIntervalMin" && <Spinner className="h-3 w-3" />}
                <CustomSelect
                  id="setting-history-interval"
                  compact
                  className="w-32"
                  ariaLabel={t("Интервал записи истории")}
                  value={String(s.historyIntervalMin)}
                  onChange={(v) => patch("historyIntervalMin", { historyIntervalMin: Number(v) })}
                  options={[
                    { value: "2", label: t("2 минуты"), hint: t("максимум деталей") },
                    { value: "5", label: t("5 минут"), hint: t("рекомендуется") },
                    { value: "15", label: t("15 минут") },
                    { value: "30", label: t("30 минут") },
                    { value: "60", label: t("1 час"), hint: t("минимум данных") },
                  ]}
                />
              </div>
            </div>
          </Section>

          <Section id="settings-data-storage" title={t("Хранилище")}>
            <PathChip id="setting-config-path" label={t("Конфигурация")} value="%ProgramData%\DiskWarden\data.db (таблица AppSetting)" />
            <PathChip id="setting-db-path" label={t("База данных")} value="%ProgramData%\DiskWarden\data.db" />
            <PathChip id="setting-index-path" label={t("Поисковый индекс")} value="%ProgramData%\DiskWarden\data.db (таблица IndexedFile)" />
          </Section>

          {/* опасное действие — визуально отделено боксом */}
          <Section id="settings-data-danger" title={t("Опасная зона")}>
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-destructive/30 bg-destructive/5 px-3 py-2.5" id="settings-danger-zone">
              <div className="min-w-0">
                <div className="flex items-center gap-1.5 text-xs font-medium text-destructive">
                  {t("Сброс данных")}{" "}{" "}<InfoHint id="hint-setting-reset" content={t("Очищает историю, правила, индекс и журнал. Диски определяются заново с системы.")} />
                </div>
                <div className="mt-0.5 text-[11px] text-muted-foreground">{t("Сброс удалит историю, правила, индекс и журнал — данные будут сгенерированы заново")}</div>
              </div>
              <Button id="btn-settings-reset" variant="outline" size="sm" onClick={() => setResetOpen(true)} disabled={resetting} className="border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive">
                {resetting ? <Spinner className="h-3.5 w-3.5" /> : <Wrench className="h-3.5 w-3.5" />}
                {t("Сбросить данные")}</Button>
            </div>
          </Section>
        </div>
      )}

      {/* ── О программе: версия, автор, лицензия, обновления, GitHub ── */}
      {view === "about" && (
        <div className="mx-auto w-full max-w-3xl space-y-8" id="settings-tab-about">
          <Section id="settings-about-program" title={t("Программа")}>
            <div className="flex flex-wrap items-center gap-3 rounded-xl border border-border bg-muted/25 px-4 py-3" id="settings-about-card">
              <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl bg-success/10">
                <HardDrive className="h-6 w-6 text-success" />
              </div>
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-semibold">DiskWarden</span>
                  <Badge variant="neutral" className="font-mono tabular-nums">{state.version}</Badge>
                  <Badge variant="success">Apache-2.0</Badge>
                </div>
                <div className="mt-0.5 text-[11px] text-muted-foreground">{t("Мониторинг дисков, очистка мусора, автоархивация и мгновенный поиск файлов.")}</div>
              </div>
            </div>
            <div className="flex items-center justify-between gap-3 rounded-xl border border-border bg-muted/25 px-3 py-2" id="settings-about-author">
              <span className="shrink-0 text-xs text-muted-foreground">{t("Автор")}</span>
              <span className="text-xs font-medium">suzcuaru</span>
            </div>
            <div className="flex items-center justify-between gap-3 rounded-xl border border-border bg-muted/25 px-3 py-2" id="settings-about-license">
              <span className="shrink-0 text-xs text-muted-foreground">{t("Лицензия")}</span>
              <span className="text-xs font-medium">Apache-2.0</span>
            </div>
            <div className="flex items-center justify-between gap-3 rounded-xl border border-border bg-muted/25 px-3 py-2" id="settings-about-source">
              <span className="shrink-0 text-xs text-muted-foreground">{t("Исходный код")}</span>
              <Button id="btn-settings-github" variant="outline" size="sm" className="gap-1.5" onClick={() => void openUrl(GH_REPO_URL)}>
                <Github className="h-3.5 w-3.5" />
                GitHub</Button>
            </div>
          </Section>

          <Section id="settings-about-update" title={t("Обновления")}>
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border bg-muted/25 px-3 py-2.5" id="settings-update-row">
              <div className="min-w-0">
                <div className="text-xs font-medium">{t("Проверка обновлений")}</div>
                <div className="mt-0.5 text-[11px] text-muted-foreground" id="settings-update-status">
                  {upd === null && t("Сверить установленную версию с последним релизом на GitHub")}
                  {upd?.state === "checking" && (
                    <span className="inline-flex items-center gap-1.5"><Spinner className="h-3 w-3" />{t("Проверяем…")}</span>
                  )}
                  {upd?.state === "latest" && <span className="font-medium text-success">{t("Установлена последняя версия")}</span>}
                  {upd?.state === "available" && (
                    <span className="font-medium text-warning">
                      {t("Доступна новая версия")}{" "}{upd.tag}
                      <button
                        id="btn-settings-update-open"
                        type="button"
                        className="ml-2 underline underline-offset-2 hover:text-foreground"
                        onClick={() => void openUrl(upd.url)}
                      >
                        {t("Открыть страницу релиза")}
                      </button>
                      <Button
                        id="btn-settings-update-install"
                        size="sm"
                        disabled={installing}
                        onClick={() => void installUpdate()}
                        className="ml-2 gap-1.5"
                      >
                        {installing ? <Spinner className="h-3.5 w-3.5" /> : <Download className="h-3.5 w-3.5" />}
                        {installing ? t("Скачиваем…") : t("Скачать и установить")}</Button>
                    </span>
                  )}
                  {upd?.state === "error" && <span className="text-destructive">{t("Не удалось проверить обновления")} — {upd.err}</span>}
                </div>
              </div>
              <Button id="btn-settings-check-update" variant="outline" size="sm" onClick={() => void checkUpdate()} disabled={upd?.state === "checking"} className="gap-1.5">
                {upd?.state === "checking" ? <Spinner className="h-3.5 w-3.5" /> : <RefreshCw className="h-3.5 w-3.5" />}
                {t("Проверить обновления")}</Button>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-success/25 bg-success/5 px-3 py-2.5" id="settings-star-row">
              <div className="min-w-0 text-[11px] text-muted-foreground">{t("Если программа понравилась — поставьте звезду на GitHub, это помогает проекту.")}</div>
              <Button
                id="btn-settings-star"
                variant="outline"
                size="sm"
                className="gap-1.5 border-warning/40 text-warning hover:bg-warning/10 hover:text-warning"
                onClick={() => void openUrl(`${GH_REPO_URL}/stargazers`)}
              >
                <Star className="h-3.5 w-3.5" />
                {t("Поставить звезду")}</Button>
            </div>
          </Section>
        </div>
      )}

      {resetOpen && (
        <ConfirmOverlay
          id="confirm-settings-reset"
          title={t("Пересоздать демо-данные?")}
          body={t("Все диски, история, правила, архивация, индексы и журнал будут сгенерированы заново. Текущие изменения будут потеряны.")}
          confirmLabel={t("Сбросить")}
          onCancel={() => setResetOpen(false)}
          onConfirm={resetDemo}
        />
      )}
    </div>
  );
}

function PathChip({ id, label, value }: { id: string; label: string; value: string }) {
  return (
    <div id={id} className="flex items-center justify-between gap-2 rounded-xl border border-border bg-muted/25 px-3 py-2">
      <span className="shrink-0 text-xs text-muted-foreground">{label}</span>
      <code className={cn("truncate font-mono text-[11px] text-foreground/80")} title={value}>{value}</code>
    </div>
  );
}

interface MonitorsData {
  monitors: { id: string; name: string; fingerprint: string; createdAt: number; lastSeenAt: number | null }[];
  pending: { id: string; name: string; fingerprint: string; createdAt: number }[];
  host: string;
  publicKey: string;
  fingerprint: string;
}

function MonitorsPanel() {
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
