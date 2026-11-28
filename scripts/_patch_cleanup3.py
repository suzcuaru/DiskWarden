# -*- coding: utf-8 -*-
"""Патч 3: опции алгоритмов, скрытие пустых категорий, убрать кнопки Проверить из строк."""
import io

p = r"src/components/app/sections/cleanup.tsx"
src = io.open(p, encoding="utf-8").read()


def patch(old, new):
    global src
    assert old in src, "NOT FOUND: " + old[:70]
    src = src.replace(old, new, 1)
    print("patched:", old[:44].replace("\n", " "))


# 1) состояние алгоритмов
patch(
    "  const [withDup, setWithDup] = useState(false);",
    """  const [withDup, setWithDup] = useState(false);
  // алгоритмы поиска мусора на дисках (как у телефонных «чистильщиков»)
  const [junkBig, setJunkBig] = useState(true);
  const [junkOld, setJunkOld] = useState(true);
  const [junkKnown, setJunkKnown] = useState(true);""",
)

# 2) опции: переключатели алгоритмов после дубликатов
patch(
    """            {withDup && (
              <div className="flex flex-wrap items-center gap-3" id="dup-minsize-block">
                <span className="text-[11px] text-muted-foreground">{t("Мин. размер файла")}</span>
                <Slider id="dup-minsize-slider" value={[dupMinMb]} min={1} max={500} step={1} onValueChange={(v) => setDupMinMb(v[0] ?? 50)} className="w-48" aria-label={t("Минимальный размер файла")} />
                <span className="w-20 font-mono text-xs font-medium text-foreground tabular-nums">{dupMinMb} {t("МБ")}</span>
              </div>
            )}
          </div>""",
    """            {withDup && (
              <div className="flex flex-wrap items-center gap-3" id="dup-minsize-block">
                <span className="text-[11px] text-muted-foreground">{t("Мин. размер файла")}</span>
                <Slider id="dup-minsize-slider" value={[dupMinMb]} min={1} max={500} step={1} onValueChange={(v) => setDupMinMb(v[0] ?? 50)} className="w-48" aria-label={t("Минимальный размер файла")} />
                <span className="w-20 font-mono text-xs font-medium text-foreground tabular-nums">{dupMinMb} {t("МБ")}</span>
              </div>
            )}
            <div className="flex flex-wrap items-center gap-x-6 gap-y-2 border-t border-border pt-2.5" id="junk-algos">
              <span className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground">{t("Алгоритмы поиска мусора")}</span>
              <label className="flex cursor-pointer items-center gap-2 text-xs" id="junk-algo-big-label">
                <Switch id="junk-algo-big" checked={junkBig} onCheckedChange={setJunkBig} aria-label={t("Большие файлы")} />
                {t("Большие файлы")}
                <span className="text-[11px] text-muted-foreground/70">{t("от 100 МБ")}</span>
              </label>
              <label className="flex cursor-pointer items-center gap-2 text-xs" id="junk-algo-old-label">
                <Switch id="junk-algo-old" checked={junkOld} onCheckedChange={setJunkOld} aria-label={t("Старые файлы")} />
                {t("Старые файлы")}
                <span className="text-[11px] text-muted-foreground/70">{t("180+ дней, от 10 МБ")}</span>
              </label>
              <label className="flex cursor-pointer items-center gap-2 text-xs" id="junk-algo-known-label">
                <Switch id="junk-algo-known" checked={junkKnown} onCheckedChange={setJunkKnown} aria-label={t("Известный мусор")} />
                {t("Известный мусор")}
                <span className="text-[11px] text-muted-foreground/70">{t("tmp/dmp/old, кэш-папки, логи 30+ дней")}</span>
              </label>
            </div>
          </div>""",
)

# 3) скрыть пустые/недоступные категории в системном скане + сообщение если всё чисто
patch(
    "                      {scan.categories.map((c) => (",
    "                      {scan.categories.filter((c) => c.bytes > 0).map((c) => (",
)
patch(
    '''                      {scan.categories.filter((c) => c.bytes > 0).map((c) => (''',
    """                      {scan.categories.filter((c) => c.bytes > 0).length === 0 && (
                        <div className="rounded-lg border border-dashed border-border px-3 py-4 text-center text-xs text-muted-foreground" data-testid="junk-system-empty">
                          {t("Системный мусор не найден — всё уже чисто")}
                        </div>
                      )}
                      {scan.categories.filter((c) => c.bytes > 0).map((c) => ( """.rstrip()
    + "\n",
)

# 4) убрать кнопки «Проверить» из строк дисков
patch(
    """                  <Button
                    id={`btn-disk-scan-${d.code}`}
                    size="sm"
                    variant="outline"
                    className="shrink-0"
                    disabled={scanning}
                    onClick={(e) => {
                      e.stopPropagation();
                      changeDisks([d.id]);
                      void proceedDisks([d.id]);
                    }}
                  >
                    <Search className="h-3.5 w-3.5" />
                    {t("Проверить")}
                  </Button>
""",
    "",
)

# 5) мусорное окно: скрывать выключенные алгоритмы
patch(
    """                        const buckets: { id: string; title: string; hint: string; files: JunkFileDTO[]; total: number }[] = [
                          { id: "big", title: t("Крупные файлы"), hint: t("от 100 МБ — вне системных папок и игр"), files: j.big, total: j.bigBytes },
                          { id: "old", title: t("Старые файлы"), hint: t("180+ дней без изменений, от 10 МБ"), files: j.old, total: j.oldBytes },
                          { id: "known", title: t("Известный мусор"), hint: t("tmp/dmp/old, Thumbs.db, содержимое cache/tmp и логи 30+ дней"), files: j.known, total: j.knownBytes },
                        ];""",
    """                        const buckets: { id: string; title: string; hint: string; files: JunkFileDTO[]; total: number }[] = [
                          ...(junkBig ? [{ id: "big", title: t("Крупные файлы"), hint: t("от 100 МБ — вне системных папок и игр"), files: j.big, total: j.bigBytes }] : []),
                          ...(junkOld ? [{ id: "old", title: t("Старые файлы"), hint: t("180+ дней без изменений, от 10 МБ"), files: j.old, total: j.oldBytes }] : []),
                          ...(junkKnown ? [{ id: "known", title: t("Известный мусор"), hint: t("tmp/dmp/old, Thumbs.db, содержимое cache/tmp и логи 30+ дней"), files: j.known, total: j.knownBytes }] : []),
                        ];""",
)

# 6) выбор мусора: тоже только включённые алгоритмы
patch(
    """      const buckets: [string, JunkFileDTO[]][] = [["big", j.big], ["old", j.old], ["known", j.known]];""",
    """      const buckets: [string, JunkFileDTO[]][] = [
        ...(junkBig ? [["big", j.big] as [string, JunkFileDTO[]]] : []),
        ...(junkOld ? [["old", j.old] as [string, JunkFileDTO[]]] : []),
        ...(junkKnown ? [["known", j.known] as [string, JunkFileDTO[]]] : []),
      ];""",
)

# 7) «нечего искать» на диске, когда все алгоритмы выключены
patch(
    '''                            {!anyBucket && (
                              <div className="rounded-lg border border-dashed border-border px-3 py-3 text-xs text-muted-foreground">
                                {t("Мусора на этом диске не найдено — большие файлы игр и системы не считаем мусором")}
                              </div>
                            )}''',
    '''                            {!anyBucket && (
                              <div className="rounded-lg border border-dashed border-border px-3 py-3 text-xs text-muted-foreground">
                                {junkBig || junkOld || junkKnown
                                  ? t("Мусора на этом диске не найдено — большие файлы игр и системы не считаем мусором")
                                  : t("Все алгоритмы поиска выключены в опциях")}
                              </div>
                            )}''',
)

# Switch импорт
patch(
    'import { Dialog, Badge, PageHeader, ProgressBar, Spinner, ConfirmOverlay, DiskPicker, RingProgress, SwitchRow } from "../ui-kit";',
    'import { Dialog, Badge, PageHeader, ProgressBar, Spinner, ConfirmOverlay, DiskPicker, RingProgress, Switch, SwitchRow } from "../ui-kit";',
)

io.open(p, "w", encoding="utf-8", newline="\n").write(src)
print("PART 3 OK")
