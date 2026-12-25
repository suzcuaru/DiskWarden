"use client";

// Индикатор обновления в строке состояния: когда доступна новая версия (или
// уже идёт установка) рядом с версией появляется значок загрузки; при наведении
// он раскрывается и показывает версию/прогресс. Скачивание и установка
// запускаются кликом — наведение ничего не запускает, чтобы обновление не
// началось случайно.

import { useEffect, useState } from "react";
import { ArrowUpCircle, Download } from "lucide-react";
import { t } from "@/lib/i18n";
import { toast } from "@/hooks/use-toast";
import { fetchJson } from "@/lib/client-api";
import { cn } from "@/lib/utils";

type Prog = { state: "idle" | "downloading" | "installing" | "error"; pct: number; error?: string };
type Status = { available: boolean; tag: string; progress: Prog };

const POLL_MS = 5 * 60_000;
const FAST_MS = 1500;

export function UpdatePill() {
  const [st, setSt] = useState<Status | null>(null);
  const [hover, setHover] = useState(false);

  useEffect(() => {
    let alive = true;
    let timer: ReturnType<typeof setTimeout>;
    const tick = async (fast: boolean) => {
      try {
        const r = await fetchJson<Status>("/api/update/status");
        if (alive && r) setSt(r);
      } catch {
        /* без сети индикатор просто молчит */
      }
      if (alive) timer = setTimeout(() => void tick(fast), fast ? FAST_MS : POLL_MS);
    };
    void tick(false);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, []);

  // пока идёт скачивание — опрашиваем чаще
  // прогресс может отсутствовать (старое ядро / мок-сервер) — считаем его idle
  const prog = st?.progress ?? { state: "idle" as const, pct: 0 };
  const busy = prog.state === "downloading" || prog.state === "installing";
  useEffect(() => {
    if (!busy) return;
    const id = setInterval(() => {
      void fetchJson<Status>("/api/update/status").then((r) => r && setSt(r)).catch(() => undefined);
    }, FAST_MS);
    return () => clearInterval(id);
  }, [busy]);

  if (!st) return null;
  const p = prog;
  if (!st.available && p.state === "idle") return null;

  const install = async () => {
    if (busy) return;
    if (p.state === "error") {
      toast({ title: t("Не удалось установить обновление"), description: p.error, variant: "destructive" });
      return;
    }
    await fetchJson("/api/update/install", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
    toast({ title: t("Обновление запущено"), description: t("Установщик закроет программу, установит новую версию и запустит её — это занимает пару минут") });
  };

  let text: string;
  if (p.state === "downloading") text = t("Скачиваем…") + ` ${p.pct}%`;
  else if (p.state === "installing") text = t("Устанавливаем…");
  else if (p.state === "error") text = t("Ошибка обновления");
  else text = t("Доступна {v1}", { v1: st.tag });

  return (
    <button
      type="button"
      id="footer-update"
      data-testid="footer-update"
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      onFocus={() => setHover(true)}
      onBlur={() => setHover(false)}
      onClick={() => void install()}
      aria-label={text}
     
      className={cn(
        "group flex h-5 items-center overflow-hidden rounded-md border px-1 text-[10px] transition-all duration-200",
        p.state === "downloading" || p.state === "installing"
          ? "border-info/40 bg-info/10 text-info"
          : p.state === "error"
            ? "border-destructive/40 bg-destructive/10 text-destructive"
            : "border-warning/40 bg-warning/10 text-warning",
        hover ? "max-w-64 gap-1.5 pr-2" : "max-w-6"
      )}
    >
      {p.state === "downloading" || p.state === "installing" ? <Download className="h-3 w-3 shrink-0 animate-pulse" /> : <ArrowUpCircle className="h-3 w-3 shrink-0" />}
      <span className="whitespace-nowrap tabular-nums">{text}</span>
    </button>
  );
}
