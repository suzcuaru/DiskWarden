"use client";

// Безопасный fetch: не роняет страницу при обрыве соединения / hot-reload
/** Нативный диалог выбора папки на машине с ядром; null — пользователь закрыл окно.
    Обрыв связи с ядром/недоступный endpoint бросает исключение: «кнопка молча
    не работает» недопустима — вызывающий код показывает тост. */
export async function pickFolder(): Promise<string | null> {
  const r = await fetchJsonStrict<{ path: string | null }>("/api/pick-folder", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
  });
  return r?.path ?? null;
}

/** Нативный диалог выбора файла; null — пользователь закрыл окно. */
export async function pickFile(): Promise<string | null> {
  const r = await fetchJsonStrict<{ path: string | null }>("/api/pick-file", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
  });
  return r?.path ?? null;
}

/** Строгий fetch: ошибка сети или ответ не 2xx — исключение (для действий,
    где «молча не сработало» недопустимо). */
export async function fetchJsonStrict<T = unknown>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, init);
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const text = await res.text();
  return (text ? JSON.parse(text) : {}) as T;
}

/** Открыть внешнюю ссылку в браузере по умолчанию (ядро разрешает только GitHub проекта). */
export async function openUrl(url: string): Promise<boolean> {
  const r = await fetchJson<{ ok: boolean }>("/api/open-url", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ url }),
  });
  return r?.ok === true;
}

export async function fetchJson<T = unknown>(url: string, init?: RequestInit): Promise<T | null> {
  try {
    const res = await fetch(url, init);
    if (!res.ok) {
      // пробуем прочитать JSON-ошибку, но не падаем
      try {
        const body = await res.json();
        return body as T;
      } catch {
        return null;
      }
    }
    // тело может быть пустым (204) — не падаем на разборе
    const text = await res.text();
    return (text ? JSON.parse(text) : {}) as T;
  } catch {
    return null;
  }
}

/** То же, но строго по статусу: тело отдаётся только при res.ok, иначе null. */
export async function fetchJsonOk<T = unknown>(url: string, init?: RequestInit): Promise<T | null> {
  try {
    const res = await fetch(url, init);
    if (!res.ok) return null;
    const text = await res.text();
    return (text ? JSON.parse(text) : {}) as T;
  } catch {
    return null;
  }
}
