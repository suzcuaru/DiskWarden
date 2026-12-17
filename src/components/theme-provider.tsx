"use client";

import { useEffect } from "react";
import { ThemeProvider as NextThemesProvider } from "next-themes";
import { fetchJsonOk } from "@/lib/client-api";

/** Сообщает клиенту (окну Tauri), какая тема реально показана: подложка окна красится
 *  в цвет фона интерфейса, иначе при изменении размера окна открытый край белеет.
 *  В обычном браузере маршрут недоступен — запрос уходит вхолостую и игнорируется. */
function WindowBackgroundSync() {
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    const send = () => {
      void fetchJsonOk("/api/app/theme", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ dark: document.documentElement.classList.contains("dark") }),
      });
    };
    send();
    // тема меняется классом на <html> (настройки, системная тема) — следим за ним
    const observer = new MutationObserver(send);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
    return () => observer.disconnect();
  }, []);
  return null;
}

export function ThemeProvider({ children, ...props }: React.ComponentProps<typeof NextThemesProvider>) {
  return (
    <NextThemesProvider {...props}>
      <WindowBackgroundSync />
      {children}
    </NextThemesProvider>
  );
}
