import { clsx, type ClassValue } from "clsx"
import { twMerge } from "tailwind-merge"

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs))
}

/** Первую букву подписи делаем заглавной: мелкие пояснения читаются как предложения.
 *  Пропускаем только НЕ-буквы ([^\p{L}]): вариант с \W не годится — для JS кириллица
 *  не входит в \w, и жадный пропуск съедал слово целиком, поднимая последнюю букву. */
export function capFirst(s: string): string {
  const m = s.match(/^([^\p{L}]*)(\p{L})/u);
  return m ? m[1] + m[2].toLocaleUpperCase() + s.slice(m[0].length) : s;
}

/** Страница открыта как веб (браузер/LAN), а не в окне Tauri: в этом режиме
 *  скрываем управление окном, сворачивание в трей и настройки автозапуска окна. */
export function isWebMode(): boolean {
  return typeof window !== "undefined" && !("__TAURI_INTERNALS__" in window);
}
