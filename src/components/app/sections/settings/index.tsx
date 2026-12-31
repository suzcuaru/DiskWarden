"use client";

// Секция «Настройки»: все параметры на одной странице, сгруппированы по смыслу
// (программа → сеть и доступ → мониторинг и данные → служба → о программе),
// изменения сохраняются сразу; под шапкой — чип-навигация по разделам.

import { useI18n, t } from "@/lib/i18n";

import { useCallback, useEffect, useState } from "react";
import { Download, FolderOpen, Github, HardDrive, Minus, Monitor, Plus, RefreshCw, Star, Trash2, Type, Wrench } from "lucide-react";
import { useTheme } from "next-themes";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { CustomSelect, Segmented } from "../../custom-select";
import { Badge, PageHeader, SettingSwitch, Spinner } from "../../ui-kit";
import { InfoHint } from "../../custom-tooltip";
import { fetchJson, fetchJsonOk, openUrl, pickFolder } from "@/lib/client-api";
import { ConfirmOverlay } from "../../ui-kit";
import { BackgroundSection } from "./service-panel";
import { PathChip, Section } from "./bits";
import type { UpdState } from "./bits";
import { cn, isWebMode } from "@/lib/utils";
import { BackupPanel } from "./backup-panel";
import { PackPanel } from "./pack-panel";
import type { SettingsDTO, StateDTO } from "@/lib/types";

/** Подвкладки настроек: группа смысловых разделов, переключатель — в шапке вкладки. */
export type SettingsView = "general" | "network" | "monitoring" | "data" | "pack" | "about";

interface SettingsSectionProps {
  state: StateDTO;
  refresh: () => Promise<void>;
  /** внешний запрос на открытие раздела (например из карточки OCR на вкладке индексации) */
  settingsIntent?: { view: SettingsView; nonce: number } | null;
}

const GH_REPO_URL = "https://github.com/suzcuaru/DiskWarden";

export function SettingsSection({ state, refresh, settingsIntent }: SettingsSectionProps) {
  const [local, setLocal] = useState<SettingsDTO>(state.settings);
  const [savingKey, setSavingKey] = useState<string | null>(null);
  const [resetOpen, setResetOpen] = useState(false);
  const [resetting, setResetting] = useState(false);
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

  /** Проверка через бэкенд (зеркала GitHub + кэш): последний релиз против версии ядра. */
  const checkUpdate = async () => {
    setUpd({ state: "checking" });
    try {
      const r = await fetchJson<{ available: boolean; tag: string; url: string; source?: string }>("/api/update/check");
      if (r?.available) setUpd({ state: "available", tag: r.tag, url: r.url, source: r.source });
      else setUpd({ state: "latest" });
    } catch (e) {
      setUpd({ state: "error", err: e instanceof Error ? e.message : t("нет соединения") });
    }
  };
  // авто-режим: сверяем версию с GitHub один раз при открытии вкладки
  useEffect(() => {
    void checkUpdate();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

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
  const [loginDraft, setLoginDraft] = useState(local.webLogin || "admin");
  const [wlDraft, setWlDraft] = useState("");
  // политика EnableLinkedConnections: видны ли net use диски в диалогах выбора папки
  const [linkedOn, setLinkedOn] = useState(false);
  const [linkedBusy, setLinkedBusy] = useState(false);
  // учётные данные для доступа службы к сетевым папкам от имени пользователя
  const [netCreds, setNetCreds] = useState<{ host: string; user: string; matched?: string[] }[]>([]);
  const [ncUser, setNcUser] = useState("");
  const [ncPass, setNcPass] = useState("");
  const [ncBusy, setNcBusy] = useState(false);

  const loadCreds = useCallback(async () => {
    try {
      const d = await fetchJson<{ list?: { host: string; user: string }[] } | { host: string; user: string }[]>("/api/net/creds");
      const arr = Array.isArray(d) ? d : Array.isArray(d?.list) ? d.list : [];
      setNetCreds(arr);
    } catch {
      /* панель без данных — не критично */
    }
  }, []);
  useEffect(() => {
    void loadCreds();
  }, [loadCreds]);

  const saveCred = async () => {
    if (!ncUser.trim() || !ncPass) {
      toast({ title: t("Указаны не все поля"), description: t("Укажите логин и пароль учётной записи.") });
      return;
    }
    setNcBusy(true);
    try {
      const r = await fetchJsonOk<{ ok?: boolean; warning?: string }>("/api/net/creds", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ host: "", user: ncUser, password: ncPass, test: true }),
      });
      toast({ title: t("Учётные данные сохранены"), description: r?.warning || t("Служба будет подключаться к сетевым папкам от имени этой учётной записи.") });
      setNcUser("");
      setNcPass("");
      void loadCreds();
    } catch (e) {
      toast({ title: t("Не удалось проверить доступ"), description: e instanceof Error ? e.message : undefined });
    } finally {
      setNcBusy(false);
    }
  };

  const delCred = async (host: string) => {
    try {
      await fetchJsonOk("/api/net/creds", {
        method: "DELETE",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ host }),
      });
      void loadCreds();
    } catch {
      /* игнорируем */
    }
  };
  useEffect(() => {
    fetchJson<{ enabled: boolean }>("/api/net/linked")
      .then((r) => {
        if (r && typeof r.enabled === "boolean") setLinkedOn(r.enabled);
      })
      .catch(() => {});
  }, []);
  const saveLinked = async (v: boolean) => {
    setLinkedBusy(true);
    try {
      const r = await fetchJson<{ ok?: boolean; error?: string }>("/api/net/linked", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ enabled: v }),
      });
      if (r && typeof r.error === "string" && r.error) {
        toast({ title: t("Не удалось изменить"), description: r.error });
      } else {
        setLinkedOn(v);
        toast({
          title: v ? t("Политика включена") : t("Политика выключена"),
          description: v ? t("Сетевые диски появятся в диалогах после перезапуска программы") : undefined,
        });
      }
    } catch {
      toast({ title: t("Не удалось изменить"), description: t("Требуется запуск от администратора") });
    } finally {
      setLinkedBusy(false);
    }
  };
  const [view, setView] = useState<SettingsView>("general");
  // внешний запрос навигации (dw:navigate из других вкладок) — открываем раздел
  useEffect(() => {
    if (settingsIntent) setView(settingsIntent.view);
  }, [settingsIntent]);
  useEffect(() => setPortDraft(String(local.webPort)), [local.webPort]);
  // мгновенно применяем переключатель анимаций, не дожидаясь обновления состояния
  useEffect(() => {
    document.documentElement.classList.toggle("dw-no-anim", local.animationsEnabled === false);
  }, [local.animationsEnabled]);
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
  const s = local;

  const saveLogin = async () => {
    const v = loginDraft.trim();
    if (!v) return;
    await patch("webLogin", { webLogin: v });
    setLoginDraft(v);
  };
  const savePassword = async (value: string) => {
    await patch("webPassword", { webPassword: value });
    setPw("");
  };
  const saveWebCreds = async () => {
    const v = loginDraft.trim();
    if (v && v !== s.webLogin) await patch("webLogin", { webLogin: v });
    if (pw.length >= 4) await savePassword(pw);
  };
  const webCredsDirty = (loginDraft.trim() !== "" && loginDraft.trim() !== s.webLogin) || pw.length >= 4;

  const saveWhitelist = async (list: string[]) => {
    await patch("webWhitelist", { webWhitelist: list });
  };
  const addWhitelist = async () => {
    const v = wlDraft.trim();
    if (!v || s.webWhitelist.includes(v)) {
      setWlDraft("");
      return;
    }
    setWlDraft("");
    await saveWhitelist([...s.webWhitelist, v]);
  };

  return (
    <div className="space-y-5" data-testid="section-settings">
      <PageHeader
        id="settings-header"
        title={t("Настройки")}
        description={t("Параметры сгруппированы по разделам; изменения сохраняются сразу.")}
        actions={
          <Segmented<SettingsView>
            id="settings-view"
            ariaLabel={t("Разделы настроек")}
            value={view}
            onChange={setView}
            options={[
              { value: "general", label: t("Общие") },
              { value: "network", label: t("Сеть и доступ") },
              { value: "monitoring", label: t("Мониторинг") },
              { value: "data", label: t("Данные") },
                      { value: "pack", label: t("Пак") },
              { value: "about", label: t("О программе") },
            ]}
          />
        }
      />

      <div className="grid w-full items-start gap-5 md:grid-cols-2">
        {view === "general" && (
          <>
        {/* ── Программа: поведение, уведомления, права, оформление и язык ── */}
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
            <SettingSwitch
              id="setting-animations"
              label={t("Анимации интерфейса")}
              hint={t("Плавные переходы вкладок, окон, панелей и графиков. Выключите для экономии ресурсов на слабых ПК.")}
              checked={s.animationsEnabled !== false}
              busy={savingKey === "animationsEnabled"}
              onChange={(v) => patch("animationsEnabled", { animationsEnabled: v })}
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
          <SettingSwitch
            id="setting-notify-rules"
            label={t("О запуске правил")}
            hint={t("Уведомление, когда правило очистки или архивации отработало.")}
            checked={s.notifyRules}
            busy={savingKey === "notifyRules"}
            onChange={(v) => patch("notifyRules", { notifyRules: v })}
          />
          <SettingSwitch
            id="setting-notify-crittemp"
            label={t("Критическая температура накопителя")}
            hint={t("Отдельное уведомление при перегреве диска (от 60 °C), даже если уведомления о проблемах выключены.")}
            checked={s.notifyCritTemp}
            busy={savingKey === "notifyCritTemp"}
            onChange={(v) => patch("notifyCritTemp", { notifyCritTemp: v })}
          />
          </Section>

          <Section id="settings-general-admin" title={t("Права администратора")}>
            <SettingSwitch
              id="setting-run-as-admin"
              label={t("Запуск от имени администратора")}
              hint={t("При включении программа запрашивает права админа при старте. Выключение позволит запускать программу без UAC запроса, но будут видны только локальные диски")}
              checked={s.runAsAdmin}
              busy={savingKey === "run_as_admin"}
              onChange={(v) => patch("runAsAdmin", { runAsAdmin: v })}
            />
          </Section>

          <Section id="settings-general-theme" title={t("Оформление и язык")}>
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
            <div className="space-y-2 pt-1">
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

          </>
        )}

        {view === "network" && (
          <>
        {/* ── Сеть и доступ: веб-интерфейс, локальный API, MCP, приватный API, DWM, сетевые диски ── */}
          <Section id="settings-network-web" title={t("Веб-интерфейс")} className="md:col-span-2">
            <div className="flex flex-wrap items-center gap-2 rounded-lg border border-border bg-muted/40 px-3 py-2 text-xs" id="settings-web-cred-status">
              <span className="text-muted-foreground">{t("Вход в веб-панель")}</span>
              <span className="font-medium">{s.webLogin || t("admin")}</span>
              {s.webPasswordSet ? (
                <Badge variant="success">{t("Пароль задан")}</Badge>
              ) : (
                <Badge variant="warning">{t("Пароль не задан")}</Badge>
              )}
              <span className="text-muted-foreground">{t("Заводской доступ: admin / admin — смените пароль после первого входа.")}</span>
            </div>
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
            <div id="settings-web-creds-block" className="space-y-2.5 rounded-xl border p-3.5">
              <div className="min-w-0">
                <div className="flex flex-wrap items-center gap-2">
                  <p className="text-sm font-medium">{t("Логин и пароль веб-панели")}</p>
                  {s.webPasswordSet ? (
                    <span className="text-[11px] text-success">{t("Пароль задан.")}</span>
                  ) : (
                    <span className="text-[11px] text-warning">{t("Пароль не задан.")}</span>
                  )}
                </div>
                <p className="mt-0.5 text-[11px] text-muted-foreground">
                  {t("Для страницы авторизации. Заводской доступ: admin / admin — смените пароль.")}
                </p>
              </div>
              <div className="grid gap-2 sm:grid-cols-2">
                <Input id="setting-web-login" className="w-full" value={loginDraft} onChange={(e) => setLoginDraft(e.target.value)} placeholder={s.webLogin} />
                <Input id="setting-web-password" type="password" className="w-full" value={pw} onChange={(e) => setPw(e.target.value)} placeholder={t("Новый пароль")} />
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Button id="btn-save-web-creds" disabled={!webCredsDirty} onClick={() => void saveWebCreds()}>{t("Сохранить")}</Button>
                {s.webPasswordSet && (
                  <Button id="btn-clear-password" variant="outline" onClick={() => void savePassword("admin")}>{t("Сбросить пароль")}</Button>
                )}
              </div>
              <p className="text-[11px] leading-relaxed text-muted-foreground">
                {t("Соединение защищено HTTPS с самоподписанным сертификатом. После 5 неудачных попыток входа доступ блокируется на 5 часов; перезапуск службы сбрасывает блокировку.")}
              </p>
            </div>
            <div className="space-y-1.5 pt-1">
              <div className="flex items-center gap-1.5 text-xs font-medium">
                {t("Белый список IP")}
                <InfoHint id="hint-setting-whitelist" content={t("Доступ из сети разрешён только перечисленным адресам: IP или IP/префикс, например 192.168.1.0/24. Пустой список — доступ с любого адреса; 127.0.0.1 не ограничивается никогда.")} />
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Input
                  id="setting-web-whitelist"
                  value={wlDraft}
                  onChange={(e) => setWlDraft(e.target.value)}
                  placeholder={t("IP или IP/префикс")}
                  className="h-9 w-56 font-mono text-[11px]"
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void addWhitelist();
                  }}
                />
                <Button id="btn-whitelist-add" size="sm" disabled={!wlDraft.trim()} onClick={() => void addWhitelist()}>
                  <Plus className="h-3.5 w-3.5" />
                  {t("Добавить")}
                </Button>
              </div>
              {s.webWhitelist.length === 0 ? (
                <p className="text-[11px] leading-relaxed text-muted-foreground">
                  {t("Список пуст — доступ с любого адреса (из сети по-прежнему требуется пароль).")}
                </p>
              ) : (
                <div className="space-y-1.5">
                  {s.webWhitelist.map((ip) => (
                    <div key={ip} className="flex items-center gap-2">
                      <code className="min-w-0 flex-1 truncate rounded-md border border-border bg-muted/50 px-2 py-1 font-mono text-[11px]">{ip}</code>
                      <Button
                        id={`btn-whitelist-del-${ip}`}
                        size="sm"
                        variant="outline"
                        className="h-7 px-2 text-[11px]"
                        onClick={() => void saveWhitelist(s.webWhitelist.filter((x) => x !== ip))}
                      >
                        {t("Убрать")}
                      </Button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </Section>

          {/* Совместимость с DWM/внешними интеграциями: вход в веб-панель теперь всегда по логину и паролю */}
          <Section id="settings-network-local" title={t("Локальный API (совместимость)")}>
            <SettingSwitch
              id="setting-local-api"
              label={t("Разрешить локальный API")}
              hint={t("Оставлено для совместимости с DWM и внешними интеграциями. На вход в веб-панель не влияет: логин и пароль требуются всегда, в том числе на localhost.")}
              checked={s.localApiEnabled}
              busy={savingKey === "localApiEnabled"}
              onChange={(v) => patch("localApiEnabled", { localApiEnabled: v })}
            />
          </Section>

          {/* Сетевые диски в диалогах: политика EnableLinkedConnections (HKLM) —
              повышенный клиент без неё не видит net use диски пользователя */}
          <Section id="settings-network-linked" title={t("Сетевые диски в диалогах")}>
            <SettingSwitch
              id="setting-linked-connections"
              label={t("Видеть сетевые диски в диалогах выбора папки")}
              hint={t("Без этой политики Windows не показывает ваши сетевые диски (net use) в диалогах выбора папки программы. Включение записывает политику EnableLinkedConnections в реестр — нужен запуск от администратора, действует после перезапуска программы.")}
              checked={linkedOn}
              busy={linkedBusy}
              onChange={(v) => void saveLinked(v)}
            />
          </Section>

          {/* Доступ к сетевым дискам: служба подключается к шарам от имени учётной записи */}
          <Section id="settings-network-creds" title={t("Доступ к сетевым дискам")} className="md:col-span-2">
            <div className="space-y-2.5">
              <p className="text-[11px] leading-relaxed text-muted-foreground">
                {t("Можно сохранить несколько учётных записей — по одной на сервер (NAS, доменная шара и т.д.). Служба сама подберёт подходящую запись к сетевому диску или папке, а если имя и IP различаются — переберёт варианты и запомнит, какая подошла. Анализ места, правила и архивация работают и без открытого приложения.")}
              </p>
              {netCreds.length === 0 && (
                <p className="rounded-md border border-border bg-muted/40 px-2.5 py-2 text-[11px] leading-relaxed text-muted-foreground">
                  {t("Записей пока нет — доступ к папкам с авторизацией идёт от имени системы и может не работать.")}
                </p>
              )}
              {netCreds.length > 0 && (
                <div className="space-y-1.5">
                  {netCreds.map((c) => (
                    <div key={c.host} className="flex items-center gap-2">
                      <span className="min-w-0 flex-1 rounded-md border border-border bg-muted/50 px-2 py-1 font-mono text-[11px]">
                        <span className="block truncate">
                          {c.user}
                          {c.host ? <span className="ml-1.5 font-sans text-[10px] text-muted-foreground">{c.host}</span> : null}
                        </span>
                        {c.matched && c.matched.length > 0 && (
                          <span className="block truncate font-sans text-[10px] text-muted-foreground">
                            {t("Запомнено для")}: {c.matched.join(", ")}
                          </span>
                        )}
                      </span>
                      <Button id={`btn-net-cred-del-${c.host}`} size="sm" variant="outline" className="h-7 shrink-0 px-2 text-[11px]" onClick={() => void delCred(c.host)}>
                        <Trash2 className="h-3.5 w-3.5" />
                        <span className="hidden sm:inline">{t("Убрать")}</span>
                      </Button>
                    </div>
                  ))}
                </div>
              )}
              <div className="flex flex-wrap items-center gap-2">
                <div className="grid min-w-0 flex-1 grid-cols-2 gap-2">
                  <Input id="setting-net-cred-user" placeholder={t("Логин")} value={ncUser} onChange={(e) => setNcUser(e.target.value)} />
                  <Input id="setting-net-cred-pass" type="password" placeholder={t("Пароль")} value={ncPass} onChange={(e) => setNcPass(e.target.value)} />
                </div>
                <Button id="btn-net-cred-add" size="sm" className="shrink-0" disabled={ncBusy} onClick={() => void saveCred()}>
                  <Plus className="h-3.5 w-3.5" />
                  {t("Сохранить")}
                </Button>
              </div>
              <p className="text-[11px] leading-relaxed text-muted-foreground">
                {t("Пароль хранится в зашифрованном виде (DPAPI) и не показывается. При добавлении подключение проверяется автоматически.")}
              </p>
            </div>
          </Section>

          {/* MCP-сервер (п.3.3): отдельный ручной переключатель, только localhost */}
          <Section id="settings-network-mcp" title={t("MCP-сервер")}>
            <SettingSwitch
              id="setting-mcp"
              label={t("Включить MCP-сервер")}
              hint={t("Инструменты для ИИ-агентов (JSON-RPC): статус, диски, настройки, журнал, правила, OCR-пак. Работает только с этого компьютера; ключи и пароли агентам не отдаются.")}
              checked={s.mcpEnabled}
              busy={savingKey === "mcpEnabled"}
              onChange={(v) => patch("mcpEnabled", { mcpEnabled: v })}
            />
                  <SettingSwitch
                    id="setting-mcp-readonly"
                    label={t("Только чтение (по умолчанию)")}
                    hint={t("Агенты могут читать статус, диски, журнал и правила, но не могут удалять или изменять данные. Даже с полными правами системные файлы и ресурсы защищены от удаления, а пароли и ключи не отдаются.")}
                    checked={s.mcpReadOnly}
                    busy={savingKey === "mcpReadOnly"}
                    onChange={(v) => patch("mcpReadOnly", { mcpReadOnly: v })}
                  />
            {s.mcpEnabled && (
              <div className="space-y-1.5">
                <div className="text-xs font-medium">{t("Адрес для агента")}</div>
                <div className="flex flex-wrap items-center gap-2">
                  <code data-testid="mcp-url" className="min-w-0 flex-1 truncate rounded-md border border-border bg-muted/50 px-2 py-1 font-mono text-[11px]">
                    {`http://127.0.0.1:${s.webPortActual > 0 ? s.webPortActual : s.webPort}/api/mcp`}
                  </code>
                  <Button
                    id="btn-mcp-copy"
                    size="sm"
                    variant="outline"
                    className="h-7 px-2 text-[11px]"
                    onClick={() => copyText(`http://127.0.0.1:${s.webPortActual > 0 ? s.webPortActual : s.webPort}/api/mcp`)}
                  >
                    {t("Копировать")}
                  </Button>
                </div>
                <p className="text-[11px] leading-relaxed text-muted-foreground">{t("Подключение — JSON-RPC по HTTP (POST): initialize, tools/list, tools/call.")}</p>
              </div>
            )}
          </Section>

          <Section id="settings-monitoring-monitors" title={t("Сервер DWM")}>
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex min-w-0 flex-1 items-center gap-1.5 text-xs text-muted-foreground">
                {t("IP-адрес сервера DWM (или host:port)")}
                <InfoHint id="hint-setting-dwm" content={t("Служба сама подключается к серверу DWM и передаёт ему данные и команды управления — даже когда приложение закрыто. Здесь указывается только адрес.")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "dwmServer" && <Spinner className="h-3 w-3" />}
                <Input
                  id="setting-dwm-server"
                  value={s.dwmServer}
                  onChange={(e) => setLocal({ ...s, dwmServer: e.target.value })}
                  onBlur={() => patch("dwmServer", { dwmServer: s.dwmServer })}
                  placeholder={t("например, 192.168.1.10:8477")}
                  className="h-8 w-52 text-xs"
                  aria-label={t("IP-адрес сервера DWM")}
                />
              </div>
            </div>
            <div className="flex items-center justify-between gap-3 text-xs">
              <span className="text-muted-foreground">{t("Связь с DWM")}</span>
              <span className="flex items-center gap-1.5" data-testid="dwm-status">
                <span
                  aria-hidden="true"
                  className={cn(
                    "h-1.5 w-1.5 shrink-0 rounded-full",
                    s.dwmStatus === "connected" ? "bg-success" : s.dwmServer.trim() ? "bg-warning" : "bg-muted-foreground/40",
                  )}
                />
                {s.dwmStatus === "connected"
                  ? t("Подключено")
                  : s.dwmStatus.startsWith("error")
                    ? `${t("Нет связи")}${s.dwmStatus.length > 6 ? ` — ${s.dwmStatus.slice(7)}` : ""}`
                    : s.dwmServer.trim()
                      ? t("Подключение…")
                      : t("Сервер не указан")}
              </span>
            </div>
          </Section>

          <Section id="settings-network-disks" title={t("Сетевые и съёмные диски")} className="md:col-span-2">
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

          </>
        )}

        {view === "monitoring" && (
          <>
        {/* ── Мониторинг: частота проверки, пороги занятости ── */}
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
                  min={1}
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

          <Section id="settings-monitoring-auto-analysis" title={t("Автоанализ места")}>
            <SettingSwitch
              id="setting-auto-analysis"
              label={t("Фоновый анализ места")}
              hint={t("Диски анализируются по очереди в фоне — по одному, в медленном режиме, чтобы не мешать работе.")}
              checked={s.autoAnalysisEnabled}
              busy={savingKey === "autoAnalysisEnabled"}
              onChange={(v) => patch("autoAnalysisEnabled", { autoAnalysisEnabled: v })}
            />
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("Запускать при изменении объёма на")}{" "}<InfoHint id="hint-setting-auto-analysis-change" content={t("Насколько сильно должен измениться объём данных на диске, чтобы запустить автоанализ.")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "autoAnalysisMinChangeGb" && <Spinner className="h-3 w-3" />}
                <Input
                  id="setting-auto-analysis-change"
                  type="number"
                  min={1}
                  max={1000}
                  value={s.autoAnalysisMinChangeGb}
                  onChange={(e) => setLocal({ ...s, autoAnalysisMinChangeGb: Number(e.target.value) })}
                  onBlur={() => patch("autoAnalysisMinChangeGb", { autoAnalysisMinChangeGb: s.autoAnalysisMinChangeGb })}
                  className="h-8 w-20 text-xs"
                  aria-label={t("Порог изменения объёма, гигабайты")}
                />
                <span className="w-8 text-[11px] text-muted-foreground">{t("ГБ")}</span>
              </div>
            </div>
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("Предел нагрузки")}{" "}<InfoHint id="hint-setting-auto-analysis-load" content={t("Максимальная доля процессора для фонового анализа (в практике ниже: анализ идёт одним потоком с паузами).")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "autoAnalysisMaxLoadPercent" && <Spinner className="h-3 w-3" />}
                <Input
                  id="setting-auto-analysis-load"
                  type="number"
                  min={2}
                  max={50}
                  value={s.autoAnalysisMaxLoadPercent}
                  onChange={(e) => setLocal({ ...s, autoAnalysisMaxLoadPercent: Number(e.target.value) })}
                  onBlur={() => patch("autoAnalysisMaxLoadPercent", { autoAnalysisMaxLoadPercent: s.autoAnalysisMaxLoadPercent })}
                  className="h-8 w-20 text-xs"
                  aria-label={t("Предел нагрузки фонового анализа, проценты")}
                />
                <span className="w-8 text-[11px] text-muted-foreground">{t("%")}</span>
              </div>
            </div>
          </Section>
              <BackgroundSection settings={s} savingKey={savingKey} patch={patch} />
          <Section id="settings-monitoring-thresholds" title={t("Пороги занятости")} className="md:col-span-2">
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("Жёлтый — «внимание»")}{" "}{" "}<InfoHint id="hint-setting-usage-warn" content={t("Занятость выше порога считается «вниманием»: жёлтые бейджи, бары и кольца. Дефолт 70 %.")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "usageWarnPercent" && <Spinner className="h-3 w-3" />}
                <Input
                  id="setting-usage-warn"
                  type="number"
                  min={5}
                  max={95}
                  value={s.usageWarnPercent}
                  onChange={(e) => setLocal({ ...s, usageWarnPercent: Number(e.target.value) })}
                  onBlur={() => patch("usageWarnPercent", { usageWarnPercent: s.usageWarnPercent })}
                  className="h-8 w-20 text-xs"
                  aria-label={t("Порог занятости «внимание», проценты")}
                />
                <span className="w-8 text-[11px] text-muted-foreground">{t("%")}</span>
              </div>
            </div>
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("Красный — «тревога»")}{" "}{" "}<InfoHint id="hint-setting-usage-crit" content={t("Занятость от этого порога считается «тревогой»: красные бейджи, бары и кольца. Должен быть выше жёлтого. Дефолт 85 %.")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "usageCritPercent" && <Spinner className="h-3 w-3" />}
                <Input
                  id="setting-usage-crit"
                  type="number"
                  min={6}
                  max={100}
                  value={s.usageCritPercent}
                  onChange={(e) => setLocal({ ...s, usageCritPercent: Number(e.target.value) })}
                  onBlur={() => patch("usageCritPercent", { usageCritPercent: s.usageCritPercent })}
                  className="h-8 w-20 text-xs"
                  aria-label={t("Порог занятости «тревога», проценты")}
                />
                <span className="w-8 text-[11px] text-muted-foreground">{t("%")}</span>
              </div>
            </div>
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("Диски в панели трея")}{" "}{" "}<InfoHint id="hint-setting-tray-disks" content={t("Какие диски показывать в панели трея: все подряд или только системный и проблемные.")} />
              </div>
              <div className="flex items-center gap-2">
                {savingKey === "trayDisksMode" && <Spinner className="h-3 w-3" />}
                <Segmented
                  id="setting-tray-disks-mode"
                  value={s.trayDisksMode}
                  onChange={(v) => patch("trayDisksMode", { trayDisksMode: v })}
                  ariaLabel={t("Состав дисков панели трея")}
                  options={[
                    { value: "all", label: t("Все диски") },
                    { value: "issues", label: t("Системный и проблемные") },
                  ]}
                />
              </div>
            </div>
          </Section>

          </>
        )}

        {view === "data" && (
          <>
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
            <SettingSwitch
              id="setting-keep-previous-year"
              label={t("Хранить прошлый год истории и журнала")}
              hint={t("Дневная история занятости и журнал событий хранятся за прошлый и текущий календарный год; карты позволяют переключать год. Если выключить, останется только текущий год.")}
              checked={s.keepPreviousYear}
              busy={savingKey === "keepPreviousYear"}
              onChange={(v) => patch("keepPreviousYear", { keepPreviousYear: v })}
            />
          </Section>

          <Section id="settings-data-storage" title={t("Хранилище")}>
            <PathChip id="setting-config-path" label={t("Конфигурация")} value="%ProgramData%\DiskWarden\data.db (таблица AppSetting)" />
            <PathChip id="setting-db-path" label={t("База данных")} value="%ProgramData%\DiskWarden\data.db" />
            <PathChip id="setting-index-path" label={t("Поисковый индекс")} value="%ProgramData%\DiskWarden\data.db (таблица IndexedFile)" />
          </Section>

          <BackupPanel local={local} patch={patch} savingKey={savingKey} />

          {/* опасное действие — визуально отделено боксом */}
          <HiddenDisksSection />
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

          </>
        )}

        {view === "pack" && <PackPanel refresh={refresh} />}

        {view === "about" && (
          <>
        {/* ── О программе: версия, автор, лицензия, обновления, GitHub ── */}
          <Section id="settings-about-program" title={t("Программа")} className="md:col-span-2">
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
            <div className="flex items-center justify-between gap-3">
              <span className="shrink-0 text-xs text-muted-foreground">{t("Автор")}</span>
              <span className="text-xs font-medium" id="settings-about-author-name">SuzucaRU</span>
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

          <Section id="settings-about-update" title={t("Обновления")} className="md:col-span-2">
            <div className="flex flex-wrap items-start justify-between gap-3 rounded-xl border border-border bg-muted/25 px-3.5 py-3" id="settings-update-row">
              <div className="min-w-0 flex-1">
                <div className="text-xs font-semibold">{t("Проверка обновлений")}</div>
                <div className="mt-1 text-[11px] leading-relaxed text-muted-foreground" id="settings-update-status">
                  {upd === null && t("Сверить установленную версию с последним релизом на GitHub")}
                  {upd?.state === "checking" && (
                    <span className="inline-flex items-center gap-1.5"><Spinner className="h-3 w-3" />{t("Проверяем…")}</span>
                  )}
                  {upd?.state === "latest" && <span className="font-medium text-success">{t("Установлена последняя версия")}</span>}
                  {upd?.state === "available" && (
                    <span className="inline-flex flex-wrap items-center gap-x-2 gap-y-1">
                      <span className="font-medium text-warning">
                        {t("Доступна новая версия")}{" "}{upd.tag}
                      </span>
                      {upd.source === "local" ? (
                        <Badge variant="success">{t("Локальный установщик")}</Badge>
                      ) : (
                        <button
                          id="btn-settings-update-open"
                          type="button"
                          className="underline underline-offset-2 hover:text-foreground"
                          onClick={() => void openUrl(upd.url)}
                        >
                          {t("Открыть страницу релиза")}
                        </button>
                      )}
                    </span>
                  )}
                  {upd?.state === "error" && <span className="text-destructive">{t("Не удалось проверить обновления")} — {upd.err}</span>}
                </div>
              </div>
              <div className="flex shrink-0 flex-wrap items-center gap-2">
                {upd?.state === "available" && (
                  <Button
                    id="btn-settings-update-install"
                    size="sm"
                    disabled={installing}
                    onClick={() => void installUpdate()}
                    className="gap-1.5 whitespace-nowrap"
                  >
                    {installing ? <Spinner className="h-3.5 w-3.5" /> : <Download className="h-3.5 w-3.5" />}
                    {installing ? t("Скачиваем…") : t("Скачать и установить")}
                  </Button>
                )}
                <Button id="btn-settings-check-update" variant="outline" size="sm" onClick={() => void checkUpdate()} disabled={upd?.state === "checking"} className="gap-1.5 whitespace-nowrap">
                  {upd?.state === "checking" ? <Spinner className="h-3.5 w-3.5" /> : <RefreshCw className="h-3.5 w-3.5" />}
                  {t("Проверить обновления")}
                </Button>
              </div>
            </div>
            <SettingSwitch
              id="setting-auto-update-check"
              label={t("Проверять обновления автоматически")}
              hint={t("Раз в час. Если вышла новая версия, в строке состояния появится значок загрузки. При указанной папке обновлений установщики из неё ставятся автоматически.")}
              checked={local.autoUpdateCheck}
              busy={savingKey === "autoUpdateCheck"}
              onChange={(v) => void patch("autoUpdateCheck", { autoUpdateCheck: v })}
            />
            <div className="space-y-2 rounded-xl border border-border bg-muted/20 p-3.5" id="settings-update-folder-block">
              <div className="text-xs font-medium">{t("Локальная папка обновлений")}</div>
              <p className="text-[11px] leading-relaxed text-muted-foreground">
                {t("Укажите папку с установщиками DiskWarden-Setup-<версия>.exe. Программа следит за ней и сама ставит более новые версии без запроса прав администратора.")}
              </p>
              <div className="flex flex-wrap items-center gap-2">
                <Input
                  id="setting-update-folder"
                  className="min-w-0 flex-1 font-mono text-xs"
                  placeholder={t("Папка с установщиками обновлений")}
                  value={local.updateFolder ?? ""}
                  onChange={(e) => setLocal((x) => ({ ...x, updateFolder: e.target.value }))}
                  onBlur={(e) => {
                    const v = e.target.value.trim();
                    if (v !== (state.settings.updateFolder ?? "")) void patch("updateFolder", { updateFolder: v });
                  }}
                />
                <Button
                  id="btn-update-folder-pick"
                  variant="outline"
                  size="sm"
                  className="shrink-0 gap-1.5 whitespace-nowrap"
                  onClick={async () => {
                    const p = await pickFolder();
                    if (p) await patch("updateFolder", { updateFolder: p });
                  }}
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                  {t("Выбрать папку")}
                </Button>
                <Button
                  id="btn-update-folder-save"
                  variant="outline"
                  size="sm"
                  className="shrink-0 whitespace-nowrap"
                  disabled={savingKey === "updateFolder"}
                  onClick={() => void patch("updateFolder", { updateFolder: (local.updateFolder ?? "").trim() })}
                >
                  {t("Сохранить")}
                </Button>
              </div>
            </div>
            <div className="grid gap-3 sm:grid-cols-2" id="settings-support-banners">
              <div className="flex flex-col items-start gap-2 rounded-xl border border-warning/25 bg-warning/5 p-3" id="settings-banner-star">
                <div className="flex items-center gap-1.5 text-xs font-medium"><Star className="h-3.5 w-3.5 text-warning" />{t("Поддержать проект")}</div>
                <div className="text-[11px] text-muted-foreground">{t("Поставьте звезду на GitHub — это помогает проекту.")}</div>
                <Button
                  id="btn-settings-star"
                  variant="outline"
                  size="sm"
                  className="mt-auto gap-1.5 border-warning/40 text-warning hover:bg-warning/10 hover:text-warning"
                  onClick={() => void openUrl(GH_REPO_URL)}
                >
                  <Star className="h-3.5 w-3.5" />
                  {t("Поставить звезду")}</Button>
              </div>
            </div>
          </Section>
          </>
        )}
      </div>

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
// Скрытые и отключённые устройства: список запомненных носителей с удалением.
// Идентификация носителя — файл-маркер в корне (DiskWarden.diskid), серийник,
// модель+ФС+объём: смена буквы диска не создаёт новое устройство.
type HiddenDiskInfo = { id: string; name: string; target: string; kind: string; hidden?: boolean; connected?: boolean };

function HiddenDisksSection() {
  const [disks, setDisks] = useState<HiddenDiskInfo[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const load = useCallback(async () => {
    try {
      const r = await fetchJson<HiddenDiskInfo[]>("/api/disks");
      if (Array.isArray(r)) setDisks(r);
    } catch { /* панель молчит без данных */ }
  }, []);
  useEffect(() => { void load(); }, [load]);
  const hidden = disks.filter((d) => d.hidden || d.connected === false);
  if (hidden.length === 0) return null;
  const del = async (id: string) => {
    setBusy(id);
    try {
      await fetchJsonOk("/api/disks/remembered", {
        method: "DELETE",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ id }),
      });
      toast({ title: t("Устройство удалено из списка") });
      await load();
    } catch (e) {
      toast({ title: t("Не удалось удалить"), description: (e as Error).message });
    } finally {
      setBusy(null);
    }
  };
  return (
    <Section id="settings-data-hidden" title={t("Скрытые и отключённые устройства")}>
      <p className="text-[11px] text-muted-foreground">
        {t("Скрытые разделы и отключённые устройства. Носитель узнаётся по файлу-маркеру в корне, серийнику и модели — смена буквы диска не создаёт новое устройство.")}
      </p>
      <div className="space-y-1.5">
        {hidden.map((d) => (
          <div key={d.id} className="flex items-center gap-2 rounded-lg border px-2.5 py-1.5 text-xs">
            <span className="min-w-0 flex-1 truncate">
              {d.name} <span className="text-muted-foreground">· {d.target}</span>
            </span>
            <Button id={`btn-hidden-del-${d.id}`} variant="outline" size="sm" disabled={busy === d.id} onClick={() => void del(d.id)}>
              <Trash2 className="h-3.5 w-3.5" />
              {t("Удалить")}
            </Button>
          </div>
        ))}
      </div>
    </Section>
  );
}
