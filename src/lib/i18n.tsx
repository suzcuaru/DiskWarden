"use client";

// Локализация интерфейса. Источник строк — русский: ключом словаря служит сам
// русский текст, поэтому непереведённая строка всегда остаётся читаемой.
// Встроенные языки: ru (сами строки) и en (src/locales/en.json). Пользовательские —
// JSON-файлы в папке locales (ядро отдаёт их через /api/locales).
import { createContext, useCallback, useContext, useEffect, useMemo, useState } from "react";
import { setFormatLang } from "@/lib/format";
import { fetchJson, fetchJsonOk } from "@/lib/client-api";
import en from "@/locales/en.json";
import languageDefs from "@/locales/languages.json";

export type LocaleInfo = { code: string; name: string; builtIn: boolean };
type Dict = Record<string, string>;
type Vars = Record<string, string | number>;

export interface I18nState {
  /** фактический язык интерфейса ("ru", "en" или код пользовательского) */
  lang: string;
  /** язык из настроек: "system" или код */
  setting: string;
  locales: LocaleInfo[];
  loading: boolean;
  setLanguage: (code: string) => Promise<void>;
}

const SYSTEM = "system";
const BUILTIN: LocaleInfo[] = languageDefs.map((l) => ({ code: l.code, name: l.name, builtIn: true }));
const BUILTIN_DICTS: Record<string, Dict> = { en: en as Dict };
const FALLBACK = "ru";

// текущий словарь и локаль — модульные, чтобы t() работала вне React и без хука
let dict: Dict = {};
let currentLang = "ru";

/** Какой язык соответствует системной локали: "ru-RU" → "ru", если такой есть. */
export function resolveSystemLocale(list: LocaleInfo[], system: string): string {
  const tag = system.toLowerCase().replace("_", "-");
  const base = tag.split("-")[0];
  if (list.some((l) => l.code.toLowerCase() === base)) return base;
  const regional = list.find((l) => l.code.toLowerCase() === tag);
  if (regional) return regional.code;
  return FALLBACK;
}

function interpolate(text: string, vars?: Vars): string {
  if (!vars) return text;
  return text.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m));
}

/** Строки, которые остаются со строчной буквы: это вклеенные в предложение фрагменты
 *  (единицы, хвосты после двоеточия, части составных подписей). */
const LOWER: ReadonlySet<string> = new Set([
  "tmp/dmp/old, Thumbs.db, содержимое cache/tmp и логи 30+ дней",
  "tmp/dmp/old, кэш-папки, логи 30+ дней",
  "атрибутов", "дн", "замеров:", "записей", "из", "и ещё {n}", "лок.", "мс", "сек", "сет.", "своб.", "свободно", "событий:", "ч",
  "наработка {v1} ч", "не удалено {v1}", "сеть · {v1}", "свободно из", "от 100 МБ", "от 100 МБ — вне системных папок и игр", "старше",
  "занятость ≥ N%", "занятость ≥ {v1}%", "свободно < N МБ", "свободно < {v1}", "резерв {v1}%", "износ ячеек: {v1} %", "из панели", "по",
  "по данным SMART", "паспортный ресурс (TBW)", "смотрите консоль NAS или включите SMART на самом устройстве",
  "запустите приложение от имени администратора", "скорость зависит от канала", "применяется к каждому тому",
  "по умолчанию только системный диск — отметьте другие, чтобы проверить и их",
  "нагрузка сетевого тома не измеряется; доступна история занятости и задержки доступа",
  "открываются в Obsidian и совместимых редакторах — вся папка становится базой знаний архива.",
  "был на связи недавно", "дате создания", "дате перемещения", "включения питания", "без корректного завершения работы",
  "структура из даты создания", "структура из дня архивации", "при подключении {v1}", "например 15", "в архив копия, источник не трогается",
  "чтение", "запись", "нагрузка", "здоровье", "износ", "температура",
]);

/** Перевести строку; {имя} подставляется из vars. Самостоятельные подписи начинаются с заглавной. */
export function t(text: string, vars?: Vars): string {
  const out = interpolate(dict[text] ?? text, vars);
  // и кириллица, и латиница: ключей, начинающихся со строчной латинской буквы, в коде нет (кроме LOWER)
  // строка, начинающаяся с подстановки («{v1}% от общего»), остаётся как есть —
  // иначе заглавной становится середина фразы («25.3% От общего»)
  if (LOWER.has(text) || text.startsWith("{") || !/^[a-zа-яё]/i.test(out[0] ?? "")) return out;
  return out[0].toUpperCase() + out.slice(1);
}

const REACT_KEYS = new Set(["icon", "children", "render", "type", "element"]);

/**
 * «Ленивый» объект: строки уровня модуля, зависящие от языка, хранятся функциями
 * (() => t("…")) и вычисляются при чтении — уже после загрузки словаря.
 */
// тип значения объявляется как обычно: внутри — функции, снаружи — готовые строки
export function lazy<T>(value: unknown): T {
  const resolve = (v: unknown): unknown => {
    if (v && typeof v === "object" && !Array.isArray(v)) {
      const o = v as Record<string, unknown>;
      if (Object.keys(o).some((k) => typeof o[k] === "function" && !REACT_KEYS.has(k))) {
        const out: Record<string, unknown> = {};
        for (const k of Object.keys(o)) out[k] = typeof o[k] === "function" && !REACT_KEYS.has(k) ? (o[k] as () => unknown)() : o[k];
        return out;
      }
    }
    return v;
  };
  return new Proxy(value as object, {
    get(target, prop, receiver) {
      let v = Reflect.get(target, prop, receiver);
      // функция-значение на верхнем уровне («ленивая строка») — вычисляем при чтении;
      // проверка own-свойства не даёт вызвать унаследованные методы массивов (map и пр.)
      if (typeof v === "function" && typeof prop === "string" && Object.prototype.hasOwnProperty.call(target, prop) && !REACT_KEYS.has(prop)) {
        v = (v as () => unknown)();
      }
      return resolve(v);
    },
  }) as unknown as T;
}

/** Форма слова по числу: plural(n, "файл", "файла", "файлов"). */
export function plural(n: number, one: string, few: string, many: string): string {
  // без словаря (русский — исходный язык) нужны ВСЕ ТРИ формы: «2 файла», а не «2 файлов»
  const forms = (dict[`${one}|${few}|${many}`] ?? `${one}|${few}|${many}`).split("|");
  const abs = Math.abs(Math.trunc(n)) % 100;
  const last = abs % 10;
  const idx = currentLang.startsWith("ru") ? (abs > 10 && abs < 20 ? 2 : last === 1 ? 0 : last >= 2 && last <= 4 ? 1 : 2) : n === 1 ? 0 : 1;
  return forms[Math.min(idx, forms.length - 1)] ?? many;
}

/** Тег локали для toLocaleString под текущий язык. */
export let numberLocale = "ru-RU";

const I18nContext = createContext<I18nState | null>(null);

export function I18nProvider({ children }: { children: React.ReactNode }) {
  const [setting, setSetting] = useState(SYSTEM);
  const [system, setSystem] = useState("ru");
  const [locales, setLocales] = useState<LocaleInfo[]>(BUILTIN);
  const [loading, setLoading] = useState(true);

  const lang = setting === SYSTEM ? resolveSystemLocale(locales, system) : setting;

  // начальная загрузка: настройка языка и список языков
  useEffect(() => {
    let alive = true;
    (async () => {
      try {
        const d = await fetchJsonOk<{ locales?: typeof BUILTIN; language?: string }>("/api/locales");
        if (d) {
          if (!alive) return;
          setLocales(d.locales ?? BUILTIN);
          setSetting(d.language ?? SYSTEM);
          setSystem(navigator.language || "ru");
        }
      } catch {
        /* без ядра — русский */
      } finally {
        if (alive) setLoading(false);
      }
    })();
    return () => {
      alive = false;
    };
  }, []);

  // смена языка → новый словарь
  useEffect(() => {
    let alive = true;
    (async () => {
      let next: Dict = {};
      if (lang !== "ru") {
        next = BUILTIN_DICTS[lang] ?? {};
        if (!BUILTIN_DICTS[lang]) {
          try {
            next = (await fetchJsonOk<Dict>(`/api/locales/${encodeURIComponent(lang)}`)) ?? {};
          } catch {
            /* файл недоступен — остаётся исходный текст */
          }
        }
      }
      if (!alive) return;
      dict = next;
      currentLang = lang;
      numberLocale = lang === "ru" ? "ru-RU" : lang === "en" ? "en-US" : lang;
      setFormatLang(lang, dict);
      document.documentElement.lang = lang;
    })();
    return () => {
      alive = false;
    };
  }, [lang]);

  const setLanguage = useCallback(async (code: string) => {
    await fetchJson("/api/settings", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ language: code }) });
    setSetting(code);
  }, []);

  const value = useMemo<I18nState>(() => ({ lang, setting, locales, loading, setLanguage }), [lang, setting, locales, loading, setLanguage]);
  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nState {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error("useI18n вне I18nProvider");
  return ctx;
}
