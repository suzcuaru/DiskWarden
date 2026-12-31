"use client";

// Уровень доступа к этому интерфейсу. С другого устройства без пароля
// разрешён только просмотр: элементы управления отключаются, а ядро отклоняет
// изменяющие запросы (403). Вход по паролю даёт полный доступ.
import { createContext, useCallback, useContext, useEffect, useState } from "react";
import { fetchJsonOk } from "@/lib/client-api";

export interface AccessInfo {
  access: "full" | "readonly";
  local: boolean;
  lanUrls: string[];
  port: number;
  lanAccess: boolean;
}

interface AccessCtx {
  info: AccessInfo | null;
  refresh: () => Promise<AccessInfo | null>;
  login: (login: string, password: string) => Promise<boolean>;
  logout: () => Promise<void>;
}

const Ctx = createContext<AccessCtx | null>(null);

export function AccessProvider({ children }: { children: React.ReactNode }) {
  const [info, setInfo] = useState<AccessInfo | null>(null);

  const refresh = useCallback(async () => {
    const d = await fetchJsonOk<AccessInfo>("/api/access");
    if (d) setInfo(d);
    return d;
  }, []);

  useEffect(() => {
    refresh();
  }, [refresh]);

  const login = useCallback(
    async (login: string, password: string) => {
      const r = await fetchJsonOk("/api/auth/login", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ login, password }) });
      if (r === null) return false;
      await refresh();
      return true;
    },
    [refresh],
  );

  const logout = useCallback(async () => {
    await fetchJsonOk("/api/auth/logout", { method: "POST" });
    await refresh();
  }, [refresh]);

  return <Ctx.Provider value={{ info, refresh, login, logout }}>{children}</Ctx.Provider>;
}

/** true, пока у запроса нет полного доступа (интерфейс в режиме просмотра). */
export function useReadOnly(): boolean {
  const ctx = useContext(Ctx);
  return ctx?.info?.access === "readonly";
}

export function useAccess(): AccessCtx {
  const ctx = useContext(Ctx);
  if (!ctx) throw new Error("useAccess вне AccessProvider");
  return ctx;
}
