"use client";

// Безопасный fetch: не роняет страницу при обрыве соединения / hot-reload
/** Нативный диалог выбора папки на машине с ядром; null — пользователь закрыл окно. */
export async function pickFolder(): Promise<string | null> {
  const r = await fetchJson<{ path: string | null }>("/api/pick-folder", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
  });
  return r?.path ?? null;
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
    return (await res.json()) as T;
  } catch {
    return null;
  }
}
