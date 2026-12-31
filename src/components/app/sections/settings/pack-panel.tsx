"use client";

// Вкладка «Пак» в настройках: менеджер паков.
// Паки разделены по софту — каждый пак отдельный zip со своим PACK.json
// (id, name, packVersion, files, sha256). Состояние — GET /api/pack/status,
// управление — POST /api/pack/component {id, action}, установка — POST
// /api/pack/install {zipPath} с опросом GET /api/pack/install-status.
// Установки из GitHub больше нет — только готовый zip (локальный путь).

import { useCallback, useEffect, useRef, useState } from "react";
import { FolderOpen, Package, Trash2, Upload } from "lucide-react";
import { Button } from "@/components/ui/button";
import { toast } from "@/hooks/use-toast";
import { Input } from "@/components/ui/input";
import { Badge, Spinner } from "../../ui-kit";
import { Section } from "./bits";
import { fetchJson, fetchJsonOk, pickFile } from "@/lib/client-api";
import { t } from "@/lib/i18n";

/** Пак: состояние считается по файлам манифеста, выключение — на сервере. */
interface PackComponentDTO {
  id: string;
  name: string;
  installed: boolean;
  disabled: boolean;
  info: string | null;
}

/** GET /api/pack/status — список паков. */
interface PackStatusDTO {
  packs: PackComponentDTO[];
}

/** GET /api/pack/install-status — состояние фоновой установки пака. */
type PackJobState = "idle" | "downloading" | "installing" | "done" | "error";
interface PackJobDTO {
  state: PackJobState;
  msg: string;
}

const JOB_BUSY: PackJobState[] = ["downloading", "installing"];

export function PackPanel({ refresh }: { refresh: () => Promise<void> }) {
  const [status, setStatus] = useState<PackStatusDTO | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [zipPathDraft, setZipPathDraft] = useState("");
  const [installing, setInstalling] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  // двухшаговое удаление пака: первый клик — подтверждение
  const [confirmId, setConfirmId] = useState<string | null>(null);
  // фоновая установка пака из zip: состояние опрашивается
  const [job, setJob] = useState<PackJobDTO>({ state: "idle", msg: "" });
  const jobActive = useRef(false);
  const jobStarted = useRef(0);
  const jobFails = useRef(0);

  const load = useCallback(async () => {
    setStatus(await fetchJsonOk<PackStatusDTO>("/api/pack/status").catch(() => null));
  }, []);

  useEffect(() => {
    void load();
    // если установка уже идёт (страницу открыли посреди процесса) — подхватить статус
    void fetchJsonOk<PackJobDTO>("/api/pack/install-status").then((s) => {
      if (s && JOB_BUSY.includes(s.state)) {
        jobActive.current = true;
        jobStarted.current = Date.now();
        jobFails.current = 0;
        setJob(s);
      }
    }).catch(() => undefined);
  }, [load]);

  const checkJob = useCallback(async () => {
    const s = await fetchJsonOk<PackJobDTO>("/api/pack/install-status").catch(() => null);
    if (!s) {
      // не долбим API бесконечно, если статус перестал отвечать
      jobFails.current += 1;
      if (jobFails.current >= 5) {
        jobActive.current = false;
        setJob({ state: "error", msg: t("Не удалось получить статус установки пака") });
      }
      return;
    }
    jobFails.current = 0;
    // страховка от бесконечного ожидания, если бэкенд завис
    if (JOB_BUSY.includes(s.state) && Date.now() - jobStarted.current > 11 * 60 * 1000) {
      jobActive.current = false;
      setJob({ state: "error", msg: t("Превышено время ожидания установки пака — попробуйте ещё раз") });
      return;
    }
    setJob(s);
    if (s.state === "done") {
      jobActive.current = false;
      toast({ title: t("Пак установлен") });
      await load();
      await refresh();
    } else if (s.state === "error") {
      jobActive.current = false;
    }
  }, [load, refresh]);

  // поллинг статуса установки, пока она идёт
  useEffect(() => {
    if (!jobActive.current) return undefined;
    const iv = setInterval(() => void checkJob(), 900);
    return () => clearInterval(iv);
  }, [checkJob, job, job.state]);

  const installZip = async () => {
    const p = zipPathDraft.trim().replace(/"/g, "");
    if (!p) return;
    setInstalling(true);
    try {
      await fetchJsonOk("/api/pack/install", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ zipPath: p }),
      });
      setZipPathDraft("");
      jobActive.current = true;
      jobStarted.current = Date.now();
      jobFails.current = 0;
      setJob({ state: "installing", msg: t("Установка пака…") });
    } catch (e) {
      toast({ title: t("Не удалось установить пак"), description: e instanceof Error ? e.message : undefined });
    } finally {
      setInstalling(false);
    }
  };

  /** Загрузка zip-файла пака телом запроса (drag&drop в окно). */
  const uploadZip = async (file: File) => {
    if (!file.name.toLowerCase().endsWith(".zip")) {
      toast({ title: t("Не удалось установить пак"), description: t("Перетащите zip-файл пака") });
      return;
    }
    setInstalling(true);
    try {
      const res = await fetch("/api/pack/install-upload", {
        method: "POST",
        headers: { "Content-Type": "application/octet-stream" },
        body: file,
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      jobActive.current = true;
      jobStarted.current = Date.now();
      jobFails.current = 0;
      setJob({ state: "installing", msg: t("Установка пака…") });
      setDragOver(false);
    } catch (e) {
      toast({ title: t("Не удалось установить пак"), description: e instanceof Error ? e.message : undefined });
    } finally {
      setInstalling(false);
    }
  };

  /** Выбор zip-файла нативным диалогом (путь сразу на установку). */
  const pickZip = async () => {
    try {
      const p = await pickFile();
      if (!p) return;
      setZipPathDraft(p);
      setInstalling(true);
      await fetchJsonOk("/api/pack/install", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ zipPath: p }),
      });
      setZipPathDraft("");
      jobActive.current = true;
      jobStarted.current = Date.now();
      jobFails.current = 0;
      setJob({ state: "installing", msg: t("Установка пака…") });
    } catch (e) {
      toast({ title: t("Не удалось установить пак"), description: e instanceof Error ? e.message : undefined });
    } finally {
      setInstalling(false);
    }
  };

  const componentAction = async (id: string, action: "enable" | "disable" | "remove") => {
    setBusy(id + action);
    try {
      await fetchJsonOk("/api/pack/component", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ id, action }),
      });
      if (action === "remove") toast({ title: t("Компонент удалён") });
      setConfirmId(null);
      await load();
      await refresh();
    } catch (e) {
      toast({ title: t("Не удалось изменить компонент"), description: e instanceof Error ? e.message : undefined });
    } finally {
      setBusy(null);
    }
  };

  // показываем только установленные паки — состав и версия берутся из манифеста
  const packs = (status?.packs ?? []).filter((p) => p.installed);

  return (
    <Section id="settings-pack" title={t("Паки")}>
      <p className="text-[11px] leading-relaxed text-muted-foreground">
        {t("Паки добавляют программе возможности — распознавание текста, сжатие архивов и другое. Каждый пак — отдельный zip со своим PACK.json: устанавливайте нужные по одному.")}
      </p>

      {/* установка из zip: перетащить файл, выбрать в диалоге или указать путь */}
      <div className="flex flex-col gap-2.5 rounded-xl border p-3.5">
        <div
          id="pack-dropzone"
          className={`flex flex-col items-center justify-center gap-1.5 rounded-lg border border-dashed px-4 py-5 text-center transition-colors ${dragOver ? "border-primary bg-primary/10" : "border-border bg-muted/30"}`}
          onDragOver={(e) => {
            e.preventDefault();
            setDragOver(true);
          }}
          onDragLeave={() => setDragOver(false)}
          onDrop={(e) => {
            e.preventDefault();
            setDragOver(false);
            const f = e.dataTransfer?.files?.[0];
            if (f) void uploadZip(f);
          }}
        >
          <Upload className="h-5 w-5 text-muted-foreground" />
          <p className="text-xs font-medium">{t("Перетащите zip-файл пака сюда")}</p>
          <p className="text-[11px] text-muted-foreground">{t("или выберите файл на диске")}</p>
          <Button id="btn-pack-pick-zip" variant="outline" size="sm" className="mt-1" disabled={installing} onClick={() => void pickZip()}>
            <FolderOpen className="h-3.5 w-3.5" />
            {t("Выбрать zip-файл")}
          </Button>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Input
            id="setting-pack-zip-path"
            className="min-w-0 flex-1 font-mono text-xs"
            placeholder={t("Путь до zip-файла пака")}
            value={zipPathDraft}
            onChange={(e) => setZipPathDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void installZip();
            }}
          />
          <Button id="btn-pack-install-zip" disabled={installing || !zipPathDraft.trim()} onClick={() => void installZip()} className="shrink-0">
            {installing ? <Spinner className="h-4 w-4" /> : <Package className="h-4 w-4" />}
            {t("Установить из zip")}
          </Button>
        </div>
        {JOB_BUSY.includes(job.state) && (
          <p className="flex items-center gap-2 text-[11px] text-muted-foreground" data-testid="pack-install-status">
            <Spinner className="h-3.5 w-3.5" />
            <span className="min-w-0 truncate">{job.msg || t("Установка пака…")}</span>
          </p>
        )}
        {job.state === "error" && (
          <p className="text-[11px] text-destructive">{job.msg}</p>
        )}
      </div>

      {/* список паков: карточки формируются по манифестам установленных паков */}
      <div className="space-y-2" data-testid="pack-list">
        {packs.map((p) => (
          <div key={p.id} className="rounded-xl border p-3.5" data-testid={`pack-component-${p.id}`}>
            <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
              <div className="min-w-0">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-medium">{p.name}</span>
                  {p.disabled ? (
                    <Badge variant="neutral">{t("Выключен")}</Badge>
                  ) : (
                    <Badge variant="success">{t("Установлен")}</Badge>
                  )}
                </div>
                {p.info && <div className="mt-0.5 truncate text-[11px] text-muted-foreground">{p.info}</div>}
              </div>
              <div className="flex shrink-0 flex-wrap items-center gap-2">
                {p.installed && (
                  <Button
                    id={`btn-pack-${p.id}-${p.disabled ? "enable" : "disable"}`}
                    variant="outline"
                    size="sm"
                    disabled={busy === p.id + (p.disabled ? "enable" : "disable")}
                    onClick={() => void componentAction(p.id, p.disabled ? "enable" : "disable")}
                  >
                    {p.disabled ? t("Включить") : t("Выключить")}
                  </Button>
                )}
                {p.installed && (
                  confirmId === p.id ? (
                    <Button
                      id={`btn-pack-${p.id}-remove-confirm`}
                      variant="outline"
                      size="sm"
                      className="border-destructive/40 text-destructive hover:bg-destructive/10"
                      disabled={busy === p.id + "remove"}
                      onClick={() => void componentAction(p.id, "remove")}
                    >
                      {t("Точно удалить?")}
                    </Button>
                  ) : (
                    <Button
                      id={`btn-pack-${p.id}-remove`}
                      variant="outline"
                      size="sm"
                      className="text-destructive hover:bg-destructive/10"
                      onClick={() => setConfirmId(p.id)}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                      {t("Удалить")}
                    </Button>
                  )
                )}
              </div>
            </div>
          </div>
        ))}
        {packs.length === 0 && (
          <p className="rounded-md border border-border bg-muted/40 px-2.5 py-2 text-[11px] text-muted-foreground">
            {t("Паков пока нет — установите нужные из zip-файлов выше.")}
          </p>
        )}
      </div>

      <p className="text-[11px] leading-relaxed text-muted-foreground">
        {t("Каждый пак — отдельный zip со своим PACK.json; состав и версия определяются манифестом пака.")}
      </p>
    </Section>
  );
}
