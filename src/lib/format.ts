// ─────────────────────────── Форматирование ───────────────────────────
// Язык и словарь задаются ядром локализации (setFormatLang); по умолчанию — русский.
// Строки и единицы измерения переводятся по тому же словарю, что и интерфейс.

let lang = "ru";
let dict: Record<string, string> = {};

/** Вызывается ядром локализации при смене языка. */
export function setFormatLang(nextLang: string, nextDict: Record<string, string>) {
  lang = nextLang;
  dict = nextDict || {};
}

const tr = (s: string, vars?: Record<string, string | number>): string =>
  (dict[s] ?? s).replace(/\{(\w+)\}/g, (m, k: string) => (vars && k in vars ? String(vars[k]) : m));
const loc = (fallback = "ru-RU") => (lang === "ru" ? fallback : lang);

export function fmtBytes(bytes: number, digits = 1): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return `0 ${tr("Б")}`;
  const units = ["Б", "КБ", "МБ", "ГБ", "ТБ", "ПБ"].map((u) => tr(u));
  const i = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  const v = bytes / Math.pow(1024, i);
  return `${v.toFixed(i === 0 ? 0 : v >= 100 ? 0 : digits)} ${units[i]}`;
}

export function fmtPercent(p: number, digits = 1): string {
  return `${p.toFixed(digits)}%`;
}

export function fmtDateTime(ts: number | null | undefined): string {
  if (!ts) return "—";
  return new Date(ts).toLocaleString(loc(), {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function fmtTime(ts: number | null | undefined): string {
  if (!ts) return "—";
  return new Date(ts).toLocaleTimeString(loc(), { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

export function fmtDate(ts: number | null | undefined): string {
  if (!ts) return "—";
  return new Date(ts).toLocaleDateString(loc(), { day: "2-digit", month: "long", year: "numeric" });
}

export function fmtDurationSec(sec: number): string {
  if (sec < 1) return `${Math.round(sec * 1000)} ${tr("мс")}`;
  if (sec < 60) return `${sec.toFixed(1)} ${tr("сек")}`;
  const m = Math.floor(sec / 60);
  const s = Math.round(sec % 60);
  return lang === "en" ? `${m} min ${s} s` : `${m} ${tr("мин")} ${s} ${tr("сек")}`;
}

export function fmtAgo(ts: number | null | undefined): string {
  if (!ts) return tr("никогда");
  const diff = Date.now() - ts;
  if (diff < 60_000) return tr("только что");
  if (diff < 3_600_000) return tr("{n} мин назад", { n: Math.floor(diff / 60_000) });
  if (diff < 86_400_000) return tr("{n} ч назад", { n: Math.floor(diff / 3_600_000) });
  return tr("{n} дн назад", { n: Math.floor(diff / 86_400_000) });
}

export function fmtIn(ms: number | null): string {
  if (ms === null) return "—";
  if (ms <= 0) return tr("сейчас");
  const min = Math.floor(ms / 60_000);
  if (min < 60) return tr("через {n} мин", { n: min });
  const h = Math.floor(min / 60);
  if (h < 48) return tr("через {n} ч", { n: h });
  return tr("через {n} дн", { n: Math.floor(h / 24) });
}

const MONTHS = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
const MONTHS_RU = [
  "Январь", "Февраль", "Март", "Апрель", "Май", "Июнь",
  "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь",
];

/** Название месяца в именительном падеже. */
export function monthNameRu(m1: number): string {
  const i = Math.max(0, Math.min(11, m1));
  return lang === "en" ? MONTHS[i][0].toUpperCase() + MONTHS[i].slice(1) : tr(MONTHS_RU[i]);
}
