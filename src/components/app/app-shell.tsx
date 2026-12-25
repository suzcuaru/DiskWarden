"use client";

import { useAccess, useReadOnly } from "@/components/app/access";
import { t, numberLocale , lazy } from "@/lib/i18n";
import { CustomTooltip } from "./custom-tooltip";

import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import { Activity, Archive, Brush, Database, DatabaseZap, HardDrive, LayoutDashboard, MonitorSmartphone, ScrollText, Settings, Minus, Square, X, Lock } from "lucide-react";
import { toast } from "@/hooks/use-toast";
import { Button } from "@/components/ui/button";
import { cn, isWebMode } from "@/lib/utils";
import { fmtBytes } from "@/lib/format";
import { setUsageThresholds } from "@/lib/levels";
import { fetchJson } from "@/lib/client-api";
import { TrayMenu } from "./tray-menu";
import { UpdatePill } from "./update-pill";
import { BarSep, ErrorState, Spinner } from "./ui-kit";
import { NativeTips, NoContextMenu } from "../native-tip";
import { type SectionId, OverviewSection, DiskSection, CleanupSection, RulesSection, ArchiveSection, IndexSection, LogsSection, SettingsSection } from "./sections";
// (import RuleEditorDialog убран: кнопка «Создать правило» на вкладке диска удалена)
import type { StateDTO } from "@/lib/types";

const NAV: { id: SectionId; label: string; desc: string; icon: React.ReactNode }[] = lazy([
  { id: "overview", label: (() => t("Обзор")), desc: (() => t("Состояние всех дисков")), icon: <LayoutDashboard className="h-6 w-6 transition-transform duration-150 group-hover:scale-110" /> },
  { id: "cleanup", label: (() => t("Очистка")), desc: (() => t("Мусор и дубликаты")), icon: <Brush className="h-6 w-6 transition-transform duration-150 group-hover:scale-110" /> },
  { id: "rules", label: (() => t("Правила")), desc: (() => t("Автоочистка по условию")), icon: <Activity className="h-6 w-6 transition-transform duration-150 group-hover:scale-110" /> },
  { id: "archive", label: (() => t("Архив")), desc: (() => t("Раскладка файлов по датам")), icon: <Archive className="h-6 w-6 transition-transform duration-150 group-hover:scale-110" /> },
  { id: "index", label: (() => t("Индекс")), desc: (() => t("Мгновенный поиск файлов")), icon: <Database className="h-6 w-6 transition-transform duration-150 group-hover:scale-110" /> },
  { id: "logs", label: (() => t("Журнал")), desc: (() => t("Что происходило")), icon: <ScrollText className="h-6 w-6 transition-transform duration-150 group-hover:scale-110" /> },
  { id: "settings", label: (() => t("Настройки")), desc: (() => t("Поведение и оформление")), icon: <Settings className="h-6 w-6 transition-transform duration-150 group-hover:scale-110" /> },
]);

/** Управление окном через ядро: рамки у окна нет, шапка — его строка заголовка. */
function postWindow(action: "minimize" | "maximize" | "close" | "drag") {
  void fetchJson("/api/app/window", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ action }) });
}

// вкладки нижней группы боковой панели
const NAV_BOTTOM_IDS = new Set<string>(["logs", "settings"]);

interface QuickCleanResult {
  freedBytes: number;
  tasks: { label: string; bytes: number }[];
}

/**
 * Каркас приложения: фиксированная высота окна.
 * Шапка (логотип-меню + хлебные крошки) → сайдбар + контент → статус-бар внизу.
 * Статус-бар всегда прижат к низу окна, скролл только у main (никаких двойных прокруток).
 */
export function AppShell() {
  // портал заголовка вкладки живёт в шапке, но React-события из портала не доходят
  // до обработчиков шапки — связываем их через события окна
  useEffect(() => {
    const drag = () => postWindow("drag");
    const dbl = () => postWindow("maximize");
    window.addEventListener("dw-drag", drag);
    window.addEventListener("dw-dbl", dbl);
    return () => {
      window.removeEventListener("dw-drag", drag);
      window.removeEventListener("dw-dbl", dbl);
    };
  }, []);
  const [state, setState] = useState<StateDTO | null>(null);
  const [loadFailed, setLoadFailed] = useState(false);
  // служба замолчала уже после загрузки интерфейса — показываем плашку, а не тишина
  const [serviceIssue, setServiceIssue] = useState<string | null>(null);
  const [section, setSection] = useState<SectionId>("overview");
  // счётчик: после сохранения правила из модалки перезагрузить блок правил на вкладке диска
  const [rulesReload, setRulesReload] = useState(0);
  void setRulesReload;
  const [selectedDiskId, setSelectedDiskId] = useState<string | null>(null);
  const [cleaning, setCleaning] = useState(false);
  // внешняя навигация внутрь настроек (dw:navigate {section:"settings", view}) —
  // nonce гарантирует срабатывание даже при повторном запросе того же раздела
  const [settingsIntent, setSettingsIntent] = useState<{ view: "general" | "network" | "monitoring" | "data" | "service" | "pack" | "about"; nonce: number } | null>(null);
  useEffect(() => {
    const onNav = (e: Event) => {
      const d = (e as CustomEvent).detail as { section?: string; view?: string } | undefined;
      if (d?.section === "settings" && d.view) {
        setSettingsIntent({ view: d.view as "general" | "network" | "monitoring" | "data" | "service" | "pack" | "about", nonce: Date.now() });
        setSection("settings");
      }
    };
    window.addEventListener("dw:navigate", onNav);
    return () => window.removeEventListener("dw:navigate", onNav);
  }, []);
  const mainRef = useRef<HTMLElement>(null);
  // скролл наверх ПОСЛЕ подмены секции, а не до: сброс до монтирования новой
  // вкладки прыгал старой секцией к началу на кадре — «дослистывание», моргание
  // и кривая анимация появления. Новая секция стартует с opacity:0 (dw-enter),
  // поэтому мгновенный скролл сразу после коммита незаметен.
  useEffect(() => {
    mainRef.current?.scrollTo({ top: 0, behavior: "instant" as ScrollBehavior });
  }, [section]);
  // боковая панель: развёрнутая/свёрнутая (запоминается; на узких окнах всегда иконки)
  const [navWide, setNavWide] = useState<boolean>(() => {
    try {
      return localStorage.getItem("dw-nav-wide") !== "0";
    } catch {
      return true;
    }
  });
  const toggleNav = () => {
    setNavWide((v) => {
      try {
        localStorage.setItem("dw-nav-wide", v ? "0" : "1");
      } catch {
        /* приватный режим */
      }
      return !v;
    });
  };
  // свёрнутый вид панели: выключатель пользователя ИЛИ узкое окно (< lg)
  const [isLg, setIsLg] = useState(true);
  useEffect(() => {
    const mq = window.matchMedia("(min-width: 1024px)");
    const upd = () => setIsLg(mq.matches);
    upd();
    mq.addEventListener("change", upd);
    return () => mq.removeEventListener("change", upd);
  }, []);
  const rail = !navWide || !isLg;

  // двухфазная смена вкладки: короткий dw-exit на старом контенте, затем смена
  // (shown) и dw-enter на новом; направление — по порядку пунктов навигации.
  // При выключенных анимациях (настройка) переключаем мгновенно.
  const [shown, setShown] = useState(section);
  const [fade, setFade] = useState(false);
  const [dir, setDir] = useState<"fwd" | "back">("fwd");
  useEffect(() => {
    if (section === shown) return;
    const order = ["overview", "disk", "cleanup", "rules", "archive", "index", "logs", "settings"];
    setDir(order.indexOf(section) >= order.indexOf(shown) ? "fwd" : "back");
    if (typeof document !== "undefined" && document.documentElement.classList.contains("dw-no-anim")) {
      setShown(section);
      setFade(false);
      return;
    }
    setFade(true);
    const t = setTimeout(() => {
      setShown(section);
      setFade(false);
    }, 100);
    return () => clearTimeout(t);
  }, [section, shown]);

  // настройка «Анимации интерфейса»: класс на <html> гасит все переходы и анимации
  useEffect(() => {
    const off = state?.settings?.animationsEnabled === false;
    document.documentElement.classList.toggle("dw-no-anim", off);
  }, [state?.settings?.animationsEnabled]);

  // журнал и настройки живут в нижней группе панели
  const navButton = (item: (typeof NAV)[number]) => {
    const active = section === item.id;
    const btn = (
      <button
        type="button"
        id={`nav-${item.id}`}
        onClick={() => navigate(item.id)}
        aria-current={active ? "page" : undefined}
        className={cn(
          "group relative flex items-center rounded-lg text-sm font-medium transition-all duration-150 hover:scale-[1.04] active:scale-95",
          // свёрнуто — квадрат 44×44 (крупная иконка); развёрнуто — строка с подписью
          rail ? "h-11 w-11 justify-center" : "w-full gap-3 px-3 py-2.5",
          // по просьбе пользователя: без фона и обводки — виден только текст,
          // активный пункт отличается цветом (зелёная иконка и подпись)
          active ? "text-success" : "text-muted-foreground hover:text-foreground",
        )}
      >
        {item.icon}
        {!rail && (
          // без items-start: span-ы растягиваются на ширину колонки, и truncate
          // обрезает описание ровно по границе кнопки; text-left — явное выравнивание
          // подписей влево (наверху по цепочке наследуется center, из-за него текст стоял по центру)
          <span className="dw-enter flex min-w-0 flex-1 flex-col text-left">
            <span className="truncate leading-tight">{item.label}</span>
          </span>
        )}
      </button>
    );
    // подсказки при наведении убраны по просьбе пользователя — подписи видны в панели
    return <Fragment key={item.id}>{btn}</Fragment>;
  };

  const refresh = useCallback(async () => {
    const data = await fetchJson<StateDTO>("/api/state");
    if (data && data.disks) {
      // старый бэкенд может не отдавать новые поля настроек — подставляем значения по умолчанию,
      // чтобы вкладки (например «Сеть и доступ») не падали на undefined.map/undefined.length
      if (data.settings) {
        const s = data.settings as unknown as Record<string, unknown>;
        for (const key of ["lanUrls", "webWhitelist"]) if (!Array.isArray(s[key])) s[key] = [];
        for (const key of ["dwmServer", "apiKey"]) if (typeof s[key] !== "string") s[key] = "";
        for (const key of ["dwmStatus"]) if (typeof s[key] !== "string") s[key] = "not_configured";
        for (const key of ["webPortActual", "textSizeDelta", "pollStateSec", "usageWarnPercent", "usageCritPercent", "dwmPort", "logRetentionDays", "historyIntervalMin", "pollActivitySec", "pollTempSec", "serviceIdleActivitySec", "serviceIdleHistoryMin"]) if (typeof s[key] !== "number") s[key] = 0;
      }
      setState(data);
      setLoadFailed(false);
      setServiceIssue(null);
    } else {
      setLoadFailed(true);
      const err = data as { error?: unknown } | null;
      setServiceIssue(data && typeof err?.error === "string" ? err.error : t("Движок DiskWarden не отвечает"));
    }
  }, []);

  // период опроса — из настроек (pollStateSec): занятость/место обновляются с выбранной частотой
  const pollStateMs = (state?.settings?.pollStateSec ?? 15) * 1000;
  useEffect(() => {
    refresh();
    const t = setInterval(refresh, pollStateMs);
    return () => clearInterval(t);
  }, [refresh, pollStateMs]);

  // сервер DWM (исходящая связь службы) — статус приходит в настройках /api/state
  const dwmServer = state?.settings?.dwmServer?.trim() ?? "";
  const dwmStatus = state?.settings?.dwmStatus ?? "not_configured";

  // масштаб текста: 16 ± 5 px, шаг 1 px (настройка «Размер текста»)
  useEffect(() => {
    const delta = state?.settings.textSizeDelta ?? 0;
    document.documentElement.style.fontSize = `${16 + delta}px`;
    return () => {
      document.documentElement.style.fontSize = "";
    };
  }, [state?.settings.textSizeDelta]);

  // пороги занятости из настроек — живая шкала жёлтого/красного (levels.ts)
  useEffect(() => {
    setUsageThresholds(state?.settings?.usageWarnPercent ?? 70, state?.settings?.usageCritPercent ?? 85);
  }, [state?.settings?.usageWarnPercent, state?.settings?.usageCritPercent]);


  const quickClean = useCallback(async () => {
    setCleaning(true);
    try {
      const data = await fetchJson<QuickCleanResult>("/api/cleanup/quick", { method: "POST" });
      if (data) {
        toast({ title: t("Быстрая очистка выполнена"), description: data.tasks.map((t) => `${t.label}: ${fmtBytes(t.bytes)}`).join(" · ") });
        await refresh();
      }
    } finally {
      setCleaning(false);
    }
  }, [toast, refresh]);

  const togglePause = useCallback(async () => {
    if (!state) return;
    await fetchJson("/api/settings", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ rulesPaused: !state.settings.rulesPaused }),
    });
    toast({ title: state.settings.rulesPaused ? t("Правила возобновлены") : t("Правила на паузе"), description: state.settings.rulesPaused ? t("Планировщик снова выполняет правила") : t("Запуск правил приостановлен") });
    await refresh();
  }, [state, refresh, toast]);

  const navigate = useCallback((s: SectionId) => {
    setSection(s);
  }, []);

  // клик по карточке диска в обзоре → вкладка диска
  const openDisk = useCallback((diskId: string) => {
    setSelectedDiskId(diskId);
    setSection("disk");
  }, []);

  const selectedDisk = state?.disks.find((d) => d.id === selectedDiskId) ?? null;

  // мост для ядра (панель трея → окно): открыть вкладку/карточку диска независимо
  // от того, что сейчас отрисовано. Раньше show_window_for кликал DOM-элементы
  // (nav-*, disk-card-*), и клик терялся, если вкладка ещё не отрисована или была
  // открыта вкладка другого диска — карточки в DOM просто не было.
  useEffect(() => {
    const w = window as unknown as { __dwOpen?: (section: string, diskCode?: string) => void };
    w.__dwOpen = (section, diskCode) => {
      if (diskCode) {
        const d = state?.disks.find((x) => x.code === diskCode);
        if (d) {
          setSelectedDiskId(d.id);
          setSection("disk");
          return;
        }
      }
      setSection((section as SectionId) || "overview");
    };
    return () => {
      delete w.__dwOpen;
    };
  }, [state]);

  // режим просмотра (сеть без пароля)
  const { login } = useAccess();
  const readonly = useReadOnly();
  const [pw, setPw] = useState("");
  const [loginErr, setLoginErr] = useState(false);
  const doLogin = async () => {
    const ok = await login(pw);
    setLoginErr(!ok);
    if (ok) setPw("");
  };

  return (
    <div className="flex h-screen flex-col overflow-hidden bg-background" id="app-root">
      {readonly && (
        <div id="readonly-banner" className="flex flex-wrap items-center gap-2 border-b border-warning/30 bg-warning/10 px-4 py-2 text-xs text-warning">
          <Lock className="h-3.5 w-3.5" />
          <span>{t("Только просмотр — введите пароль для полного доступа")}</span>
          <input
            type="password"
            value={pw}
            onChange={(e) => {
              setPw(e.target.value);
              setLoginErr(false);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") void doLogin();
            }}
            placeholder={t("Пароль")}
            aria-label={t("Пароль")}
            className="h-7 w-40 rounded-md border border-input bg-background px-2 text-xs text-foreground outline-none"
          />
          <button type="button" onClick={() => void doLogin()} className="rounded-md bg-primary px-2.5 py-1 text-xs font-medium text-primary-foreground">
            {t("Войти")}
          </button>
          {loginErr && <span className="text-red-600 dark:text-red-400">{t("Неверный пароль")}</span>}
        </div>
      )}
      {/* шапка = строка заголовка окна: рамки у окна нет, здесь перетаскивание,
          логотип-меню, хлебные крошки, статус движка и кнопки окна */}
      {/* без фона и окантовок — панель только держит элементы управления окном */}
      <header className="z-40 shrink-0" id="app-header">
        <div
          className="flex min-h-14 w-full select-none items-center gap-2 pl-2 pr-3 sm:gap-3 sm:pr-4"
          onMouseDown={(e) => {
            // тянем из любого свободного места шапки, кроме кнопок/полей/подсказок
            const el = e.target as HTMLElement;
            if (e.button === 0 && !el.closest("button, a, input, select, textarea, [role='switch'], [data-no-drag]")) postWindow("drag");
          }}
          onDoubleClick={(e) => {
            const el = e.target as HTMLElement;
            if (!el.closest("button, a, input, select, textarea, [role='switch'], [data-no-drag]")) postWindow("maximize");
          }}
        >
          {/* навигация из трея/ядра идёт через window.__dwOpen (см. эффект выше) */}

          {/* название приложения в шапке; свободное поле рядом — за него тянется окно */}
          <div
            id="bar-title"
            className="flex min-h-14 min-w-0 flex-1 items-center gap-3 px-2 py-1"
            onMouseDown={(e) => {
              if (e.button === 0) postWindow("drag");
            }}
            onDoubleClick={() => postWindow("maximize")}
          >
            <span id="app-logo" className="truncate text-lg font-bold tracking-tight">DiskWarden</span>
            {/* веб-версия: справа от названия — имя ПК */}
            {isWebMode() && (
              <span id="app-pc-name" className="flex shrink-0 items-center gap-1.5 rounded-md border border-border/70 bg-muted/40 px-2 py-0.5 font-mono text-[11px] text-muted-foreground">
                <MonitorSmartphone className="h-3 w-3 shrink-0" aria-hidden="true" />
                {state?.hostName || "—"}
              </span>
            )}
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {/* пилюлю статуса движка в шапке убрали по просьбе пользователя — статус виден в статус-баре */}
            {/* оконные кнопки — только десктоп (окно Tauri); в веб-версии шапка без оконных элементов */}
            {!isWebMode() && (
              <div className="ml-1 hidden items-center pl-2 sm:flex" id="window-controls">
              <button type="button" id="btn-win-min" aria-label={t("Свернуть окно")} className="flex h-8 w-10 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground" onClick={() => postWindow("minimize")}>
                <Minus className="h-4 w-4" />
              </button>
              <button type="button" id="btn-win-max" aria-label={t("Развернуть или восстановить окно")} className="flex h-8 w-10 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground" onClick={() => postWindow("maximize")}>
                <Square className="h-3.5 w-3.5" />
              </button>
              <button type="button" id="btn-win-close" aria-label={t("Закрыть окно — программа останется в трее")} className="flex h-8 w-10 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-red-500 hover:text-white" onClick={() => postWindow("close")}>
                <X className="h-4 w-4" />
              </button>
              </div>
            )}
          </div>
        </div>
      </header>

      {/* рабочая область: сайдбар (всегда слева) + содержимое */}
      <div className="flex min-h-0 w-full flex-1">
        {/* боковая навигация. Свёрнутая: ряд кнопок 40×40 (как иконка приложения),
            отцентрованных по одной с ней вертикали; окантовки справа нет — вкладки
            не отделяются от панели. Подсказки — только в свёрнутом виде, кастомные. */}
        <aside
          className={cn(
            "app-scroll flex shrink-0 flex-col overflow-y-auto overflow-x-hidden bg-transparent py-3 transition-[width] duration-300 ease-[cubic-bezier(0.22,0.61,0.36,1)]",
            rail ? "w-16" : "w-44",
          )}
          id="app-sidebar"
          aria-label={t("Основная навигация")}
          data-collapsed={rail}
        >
          <nav className={cn("flex flex-col gap-1 px-2", rail && "items-center")}>
            {NAV.filter((i) => !NAV_BOTTOM_IDS.has(i.id) && !(readonly && i.id === "settings")).map(navButton)}
          </nav>
          {/* «Ещё» (меню быстрых действий) и журнал с настройками — прижаты к низу панели */}
          <nav className={cn("mt-auto flex flex-col gap-1 px-2 pt-3", rail && "items-center")}>
            {state && (
              <TrayMenu
                compact={rail}
                settings={state.settings}
                onQuickClean={quickClean}
                onTogglePause={togglePause}
                cleaning={cleaning}
                onCollapse={() => postWindow("close")}
                navWide={navWide}
                // на узком окне панель всегда свёрнута — кнопка ничего не изменит, не показываем её
                onToggleNav={isLg ? toggleNav : undefined}
              />
            )}
            {NAV.filter((i) => NAV_BOTTOM_IDS.has(i.id) && !(readonly && i.id === "settings")).map(navButton)}
          </nav>
        </aside>

        {/* контент + статус-бар — колонка справа от сайдбара */}
        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          <main
          ref={mainRef}
          className={cn(
            "app-scroll min-h-0 min-w-0 flex-1 overflow-y-auto overflow-x-hidden py-4 pr-3 sm:pr-4",
            // в свёрнутой панели зазор до контента компактнее: иконка 40px + отступ 8px
            rail ? "pl-1.5" : "pl-3 sm:pl-4",
          )}
          id="app-main"
        >
          {state !== null && loadFailed && serviceIssue && (
            <div className="mb-4 flex flex-wrap items-center justify-between gap-3 rounded-xl border border-destructive/30 bg-destructive/5 px-4 py-2.5 text-xs" id="app-service-issue" role="alert">
              <span className="text-muted-foreground">
                <span className="font-medium text-foreground">{serviceIssue}</span> · {t("показанные данные могли устареть")}
              </span>
              <Button
                id="btn-service-retry"
                size="sm"
                variant="outline"
                onClick={() => {
                  setLoadFailed(false);
                  void refresh();
                }}
              >
                {t("Повторить")}
              </Button>
            </div>
          )}
          {state === null ? (
            loadFailed ? (
              <div className="mx-auto max-w-xl pt-10" id="app-load-error">
                <ErrorState
                  id="app-load-error-state"
                 
                  description={t("Данные приходят от локальной службы. Убедитесь, что движок запущен, и повторите попытку.")}
                  onRetry={() => {
                    setLoadFailed(false);
                    refresh();
                  }}
                  retryId="btn-app-retry"
                />
              </div>
            ) : (
              <div className="flex h-64 flex-col items-center justify-center gap-3" id="app-loading">
                <Spinner className="h-6 w-6 text-success" />
                <div className="text-sm text-muted-foreground">{t("Запуск движка DiskWarden…")}</div>
              </div>
            )
          ) : (
            <>
            {/* Появление вкладки: короткий compositor-only фейд (opacity+transform),
                без animate-in из tw-animate-css — тот давал лаг первого открытия
                и чёрный артефакт при ресайзе панели (см. globals.css .dw-enter).
                Смена вкладки двухфазная: короткий .dw-exit, затем контент и .dw-enter. */}
            <div key={shown} data-dir={dir} className={cn("dw-enter mx-auto max-w-[110rem]", (shown === "logs" || shown === "index") && "flex h-full flex-col", fade && "dw-exit")}>
              {shown === "overview" && <OverviewSection state={state} onOpenDisk={openDisk} />}
              {shown === "disk" && selectedDiskId && (
                <DiskSection
                  key={selectedDiskId}
                  state={state}
                  diskId={selectedDiskId}
                  onBack={() => navigate("overview")}
                  refresh={refresh}
                  rulesReload={rulesReload}
                />
              )}
              {shown === "cleanup" && <CleanupSection state={state} refresh={refresh} selectedDiskId={selectedDiskId} />}
              {shown === "rules" && <RulesSection state={state} refresh={refresh} />}
              {shown === "archive" && <ArchiveSection state={state} refresh={refresh} />}
              {shown === "index" && <IndexSection refresh={refresh} />}
              {shown === "logs" && <LogsSection state={state} refresh={refresh} />}
              {/* в режиме просмотра настройки недоступны вовсе */}
              {shown === "settings" && (readonly ? <OverviewSection state={state} onOpenDisk={openDisk} /> : <SettingsSection state={state} refresh={refresh} settingsIntent={settingsIntent} />)}
            </div>
            </>
          )}
        </main>
        {/* глобальный хост кастомных подсказок: нативных title в UI быть не должно */}
        <NativeTips />
      <NoContextMenu />

        {/* статус-бар: упирается в боковую панель; сайдбар тянется до нижнего края экрана */}
        {/* без фона и окантовок — только выровненные элементы статус-бара */}
        <footer className="z-30 shrink-0 select-none" id="app-footer">
        <div className="flex w-full items-center gap-1 px-3 py-1.5 text-[11px] text-muted-foreground">
          <div className="ml-auto flex items-center gap-1">
            {/* сюда вкладки порталы своих действий (например, «Проверить выбранные» очистки) */}
            <div id="statusbar-actions" className="mr-1 flex items-center" />
            {state && (
              <>
                <span className="flex items-center gap-1" id="footer-disks">
                  <HardDrive className="h-3 w-3" />
                  {t("{n} дисков", { n: state.stats.disks })}
                  {state.stats.networkDisks > 0 && <span className="text-muted-foreground/70">({state.stats.networkDisks} {t("сет.")})</span>}
                </span>
                {/* сервер DWM: служба сама держит связь; точка — статус */}
                {dwmServer && (
                  <>
                    <BarSep />
                    <span className="flex items-center gap-1.5" id="footer-dwm" aria-label={t("Сервер DWM: {server}", { server: dwmServer })}>
                      <MonitorSmartphone className="h-3 w-3" />
                      <span aria-hidden="true" className={cn("h-1.5 w-1.5 shrink-0 rounded-full", dwmStatus === "connected" ? "bg-success" : dwmStatus.startsWith("error") ? "bg-destructive" : "bg-warning")} />
                      DWM
                    </span>
                  </>
                )}
                {/* правила и индекс показываем только когда они есть — меньше шума */}
                {state.stats.activeRules > 0 && (
                  <>
                    <BarSep />
                    <span className="flex items-center gap-1" id="footer-rules">
                      <Activity className="h-3 w-3" />
                      {state.stats.activeRules} {t("Актив.")}
                    </span>
                  </>
                )}
                {state.stats.indexedFiles > 0 && (
                  <>
                    <BarSep />
                    <span className="flex items-center gap-1" id="footer-index">
                      <Database className="h-3 w-3" />
                      {state.stats.indexedFiles.toLocaleString(numberLocale)} {t("В индексе")}
                    </span>
                  </>
                )}
                <BarSep />
                <CustomTooltip side="top" align="end" content={t("Размер базы данных DiskWarden (диски, правила, журнал, индекс)")}>
                  <span className="hidden items-center gap-1 lg:flex" id="footer-db" aria-label={t("Размер базы данных DiskWarden (диски, правила, журнал, индекс)")}>
                    <DatabaseZap className="h-3 w-3" />
                    {fmtBytes(state.stats.dbSizeBytes, 1)}
                  </span>
                </CustomTooltip>
              </>
            )}
            {/* версия — в крайнем правом углу статус-бара; слева — значок обновления, если оно доступно */}
            <div className="ml-auto flex items-center gap-2">
              <UpdatePill />
              <span className="flex items-center font-mono text-[10px] font-normal text-muted-foreground">{state?.version ?? ""}</span>
            </div>
          </div>
        </div>
      </footer>
        </div>
      </div>
    </div>
  );
}
