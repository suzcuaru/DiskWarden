"use client";

// Безопасный fetch: не роняет страницу при обрыве соединения / hot-reload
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
