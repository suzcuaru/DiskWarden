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
