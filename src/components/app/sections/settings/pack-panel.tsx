"use client";

// Вкладка «Пак» в настройках: дополнительные компоненты программы.
// Пак единый: OCR-модель (распознавание текста) + RustyRAR (сжатие архивов)
// одним ZIP из релиза GitHub. Установка идёт прямо из приложения; «Установить
// из ZIP» — запасной способ для тех, у кого доступ к GitHub ограничен.

import { useCallback, useEffect, useRef, useState } from "react";
import { CheckCircle2, CloudDownload, Package, Trash2, XCircle } from "lucide-react";
import { Button } from "@/components/ui/button";
import { toast } from "@/hooks/use-toast";
import { Input } from "@/components/ui/input";
import { Badge, Spinner } from "../../ui-kit";
import { PathChip, Section } from "./bits";
import { fetchJson, fetchJsonOk } from "@/lib/client-api";
import { t } from "@/lib/i18n";
import type { OcrPackDTO } from "@/lib/types";

/** GET /api/archive/engine — статус CLI-движка сжатия RustyRar. */
interface EngineDTO {
  found: boolean;
  path: string | null;
  version: string | null;
}

/** GET /api/pack/install-status — состояние фоновой установки пака. */
type PackJobState = "idle" | "downloading" | "installing" | "done" | "error";
interface PackJobDTO {
  state: PackJobState;
  msg: string;
}

const JOB_BUSY: PackJobState[] = ["downloading", "installing"];

export function PackPanel({ refresh }: { refresh: () => Promise<void> }) {
  const [pack, setPack] = useState<OcrPackDTO | null>(null);
  const [engine, setEngine] = useState<EngineDTO | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [zipPathDraft, setZipPathDraft] = useState("");
  const [confirmRemove, setConfirmRemove] = useState(false);
  // фоновая установка пака (из GitHub или из ZIP): состояние опрашивается
  const [job, setJob] = useState<PackJobDTO>({ state: "idle", msg: "" });
  const jobActive = useRef(false);

  const load = useCallback(async () => {
    setPack(await fetchJsonOk<OcrPackDTO>("/api/index/ocr-pack").catch(() => null));
    setEngine(await fetchJsonOk<EngineDTO>("/api/archive/engine").catch(() => null));
  }, []);

  useEffect(() => {
    void load();
    // если установка уже идёт (страница открыли посреди процесса) — подхватить статус
    void fetchJsonOk<PackJobDTO>("/api/pack/install-status").then((s) => {
      if (s && JOB_BUSY.includes(s.state)) {
        jobActive.current = true;
        setJob(s);
      }
    }).catch(() => undefined);
  }, [load]);

  const checkJob = useCallback(async () => {
    const s = await fetchJsonOk<PackJobDTO>("/api/pack/install-status").catch(() => null);
    if (!s) return;
    setJob(s);
    if (s.state === "done") {
      jobActive.current = false;
      toast({ title: t("Пак установлен"), description: s.msg || undefined });
      await load();
      await refresh();
    } else if (s.state === "error") {
      jobActive.current = false;
    } else if (s.state === "idle") {
      jobActive.current = false;
    }
  }, [load, refresh]);

  // поллинг статуса установки, пока идёт downloading/installing
  useEffect(() => {
    if (!jobActive.current) return;
    const iv = setInterval(() => void checkJob(), 2000);
    return () => clearInterval(iv);
  });

  const startJob = async (endpoint: string) => {
    if (jobActive.current) return;
    setBusy(endpoint);
    try {
      const r = await fetchJson<{ ok?: boolean; error?: string }>(endpoint, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: "{}",
      });
      if (r?.ok) {
        jobActive.current = true;
        setJob({ state: "downloading", msg: "" });
      } else {
        toast({ title: t("Не удалось установить пак"), description: r?.error || undefined });
      }
    } finally {
      setBusy(null);
    }
  };

  const installGitHub = () => startJob("/api/pack/install-github");

  const installByPath = async (zip: string) => {
    if (!zip) return;
    setBusy("zip");
    try {
      const r = await fetchJson<{ ok?: boolean; error?: string }>("/api/pack/install", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ zipPath: zip }),
      });
      if (r?.ok) {
        jobActive.current = true;
        setJob({ state: "installing", msg: "" });
      } else {
        toast({ title: t("Не удалось установить пак"), description: r?.error || undefined });
      }
    } finally {
      setBusy(null);
    }
  };

  const installZip = async () => {
    const pick = await fetchJson<{ path: string | null }>("/api/pick-file", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: "{}",
    });
    const zip = pick?.path;
    if (!zip) return;
    await installByPath(zip);
  };

  const removePack = async () => {
    if (!confirmRemove) {
      setConfirmRemove(true);
      return;
    }
    setConfirmRemove(false);
    setBusy("remove");
    try {
      const r = await fetchJson<{ ok?: boolean }>("/api/index/ocr-pack/remove", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: "{}",
      });
      if (r?.ok) {
        toast({ title: t("Пак удалён") });
        await load();
        await refresh();
      }
    } finally {
      setBusy(null);
    }
  };

  const jobBusy = JOB_BUSY.includes(job.state);

  return (
    <>
      {/* ── Пак компонентов: OCR-модель + RustyRAR одним ZIP ── */}
      <Section id="settings-pack-main" title={t("Пак компонентов")}>
        <p className="text-[11px] leading-relaxed text-muted-foreground">
          {t("Пак — это дополнения к программе одним архивом: модель распознавания текста (OCR) и RustyRAR для сжатия архивов. Установка скачивает ZIP из последнего релиза GitHub и ставит всё сама — ничего запускать не нужно.")}
        </p>
        <div className="flex flex-wrap items-center gap-2">
          <Button id="btn-pack-install-github" size="sm" onClick={() => void installGitHub()} disabled={jobBusy || busy !== null} className="gap-1.5">
            {job.state === "downloading" ? <Spinner className="h-3.5 w-3.5" /> : <CloudDownload className="h-3.5 w-3.5" />}
            {t("Установить из GitHub")}
          </Button>
          <Button id="btn-pack-install-zip" size="sm" variant="outline" onClick={() => void installZip()} disabled={jobBusy || busy !== null} className="gap-1.5">
            {busy === "zip" ? <Spinner className="h-3.5 w-3.5" /> : <Package className="h-3.5 w-3.5" />}
            {t("Установить из ZIP")}
          </Button>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Input
            id="pack-zip-path-input"
            value={zipPathDraft}
            onChange={(e) => setZipPathDraft(e.target.value)}
            placeholder={t("путь до ZIP-файла вручную")}
            className="h-8 min-w-56 flex-1 font-mono text-[11px]"
          />
          <Button id="btn-pack-install-zip-path" size="sm" variant="outline" disabled={jobBusy || busy !== null || !zipPathDraft.trim()} onClick={() => void installByPath(zipPathDraft.trim())} className="gap-1.5">
            <Package className="h-3.5 w-3.5" />
            {t("Установить по пути")}
          </Button>
        </div>
        {jobBusy && (
          <div className="flex items-center gap-2 text-xs text-muted-foreground">
            <Spinner className="h-3.5 w-3.5" />
            {job.state === "downloading" ? t("Скачивание пака из GitHub…") : t("Установка пака…")}
          </div>
        )}
        {job.state === "error" && (
          <p className="text-[11px] leading-relaxed text-destructive">{job.msg || t("Не удалось установить пак")}</p>
        )}
        <p className="text-[11px] leading-relaxed text-muted-foreground">
          {t("«Установить из ZIP» — запасной способ: скачайте ZIP пака со страницы релизов и выберите его вручную.")}
        </p>
      </Section>

      {/* ── OCR-пак: распознавание текста на изображениях и в PDF ── */}
      <Section id="settings-pack-ocr" title={t("OCR-пак · распознавание текста")}>
        {!pack ? (
          <div className="flex items-center gap-2 text-xs text-muted-foreground">
            <Spinner className="h-3.5 w-3.5" />
            {t("Загрузка…")}
          </div>
        ) : (
          <>
            <div className="flex flex-wrap items-center gap-2">
              {pack.installed ? (
                <Badge variant="success" icon={<CheckCircle2 className="h-3 w-3" />}>{t("Установлен")}</Badge>
              ) : (
                <Badge variant="neutral" icon={<XCircle className="h-3 w-3" />}>{t("Не установлен")}</Badge>
              )}
              {pack.installed && pack.model && <span className="text-xs text-muted-foreground">{t("Модель: {v1}", { v1: pack.model })}</span>}
            </div>
            {pack.installed && pack.missing.length > 0 && (
              <p className="text-[11px] leading-relaxed text-warning">
                {t("В паке не хватает файлов: {v1} — переустановите пак.", { v1: pack.missing.join(", ") })}
              </p>
            )}
            <div className="flex flex-wrap items-center gap-2 pt-1">
              {pack.installed && (
                <Button
                  id="btn-pack-ocr-remove"
                  size="sm"
                  variant={confirmRemove ? "destructive" : "outline"}
                  onClick={() => void removePack()}
                  disabled={busy === "remove"}
                  className="gap-1.5"
                >
                  {busy === "remove" ? <Spinner className="h-3.5 w-3.5" /> : <Trash2 className="h-3.5 w-3.5" />}
                  {confirmRemove ? t("Точно удалить?") : t("Удалить пак")}
                </Button>
              )}
            </div>
            <p className="text-[11px] leading-relaxed text-muted-foreground">
              {t("Нагрузка модели и устройство (CPU/GPU) настраиваются на вкладке «Индексация».")}
            </p>
          </>
        )}
      </Section>

      {/* ── RustyRAR: движок сжатия архивов ── */}
      <Section id="settings-pack-rustyrar" title={t("RustyRAR · сжатие архивов")}>
        {!engine ? (
          <div className="flex items-center gap-2 text-xs text-muted-foreground">
            <Spinner className="h-3.5 w-3.5" />
            {t("Загрузка…")}
          </div>
        ) : engine.found ? (
          <>
            <div className="flex flex-wrap items-center gap-2">
              <Badge variant="success" icon={<CheckCircle2 className="h-3 w-3" />}>{t("Установлен")}</Badge>
              {engine.version && <span className="text-xs text-muted-foreground">{t("Версия: {v1}", { v1: engine.version })}</span>}
            </div>
            {engine.path && (
              <PathChip id="settings-pack-rustyrar-path" label={t("Файл:")} value={engine.path} />
            )}
          </>
        ) : (
          <>
            <Badge variant="neutral" icon={<XCircle className="h-3 w-3" />}>{t("Не найден")}</Badge>
            <p className="text-[11px] leading-relaxed text-muted-foreground">
              {t("Сжатие архивов работает встроенными средствами (ZIP). Для форматов 7z, tar.gz и tar.zst нужен RustyRAR — он входит в пак компонентов (кнопка «Установить из GitHub» выше).")}
            </p>
          </>
        )}
      </Section>
    </>
  );
}
