# -*- coding: utf-8 -*-
"""Патч 2/2 cleanup.tsx: мусорное окно (корзины по дискам), футер, подтверждение."""
import io

p = r"src/components/app/sections/cleanup.tsx"
src = io.open(p, encoding="utf-8").read()


def patch(old, new):
    global src
    assert old in src, "NOT FOUND: " + old[:70]
    src = src.replace(old, new, 1)
    print("patched:", old[:44].replace("\n", " "))


# импорт ChevronDown
patch(
    'import { Copy, HardDriveDownload, Network, Search, Sparkles, Trash2 } from "lucide-react";',
    'import { ChevronDown, Copy, FolderOpen, HardDriveDownload, Network, Search, Sparkles, Trash2 } from "lucide-react";',
)

# мусорное окно: корзины по дискам + сетевые категории (перед блоком дубликатов)
patch(
    "                  {withDup && (\n                    <div className=\"space-y-1.5\" id=\"dup-list\">",
    """                  {/* умный мусор на выбранных дисках: корзины по томам */}
                  {junk && (
                    <div className="space-y-4" id="junk-disk-list" data-testid="junk-disk-list">
                      {netCats.filter((c) => c.bytes > 0 || c.available).length > 0 && (
                        <div className="space-y-1.5">
                          <div className="px-1 text-xs font-semibold uppercase tracking-wide text-muted-foreground">{t("Сетевые ресурсы")}</div>
                          {netCats.map((c) => (
                            <label
                              key={c.categoryId}
                              id={`junk-row-${c.categoryId}`}
                              className={cn(
                                "flex cursor-pointer items-center gap-3 rounded-lg border border-border bg-card px-3 py-2 transition-colors hover:bg-accent/40",
                                c.bytes === 0 && "opacity-60",
                                checked[c.categoryId] && "border-success/40 bg-success/5",
                              )}
                            >
                              <Checkbox
                                id={`junk-check-${c.categoryId}`}
                                checked={checked[c.categoryId] ?? false}
                                onCheckedChange={(v) => setChecked((prev) => ({ ...prev, [c.categoryId]: v === true }))}
                                disabled={c.bytes === 0}
                              />
                              <div className="min-w-0 flex-1">
                                <div className="flex items-baseline justify-between gap-x-3">
                                  <span className="truncate text-sm font-medium">{t(c.label)}</span>
                                  <span className={cn("shrink-0 font-mono text-xs tabular-nums", c.bytes > 0 ? "font-semibold text-foreground" : "text-muted-foreground")}>{fmtBytes(c.bytes)}</span>
                                </div>
                                <div className="truncate font-mono text-[11px] text-muted-foreground/80">{c.path}</div>
                              </div>
                            </label>
                          ))}
                        </div>
                      )}
                      {junk.map((j) => {
                        const buckets: { id: string; title: string; hint: string; files: JunkFileDTO[]; total: number }[] = [
                          { id: "big", title: t("Крупные файлы"), hint: t("от 100 МБ — вне системных папок и игр"), files: j.big, total: j.bigBytes },
                          { id: "old", title: t("Старые файлы"), hint: t("180+ дней без изменений, от 10 МБ"), files: j.old, total: j.oldBytes },
                          { id: "known", title: t("Известный мусор"), hint: t("tmp/dmp/old, Thumbs.db, содержимое cache/tmp и логи 30+ дней"), files: j.known, total: j.knownBytes },
                        ];
                        const anyBucket = buckets.some((b) => b.files.length > 0);
                        return (
                          <div key={j.diskId} className="space-y-1.5">
                            <div className="px-1 text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                              {j.code.toUpperCase()} · {j.target}
                            </div>
                            {!anyBucket && (
                              <div className="rounded-lg border border-dashed border-border px-3 py-3 text-xs text-muted-foreground">
                                {t("Мусора на этом диске не найдено — большие файлы игр и системы не считаем мусором")}
                              </div>
                            )}
                            {buckets.map((b) => {
                              const bkey = `${j.diskId}:${b.id}`;
                              const on = bucketSel.has(bkey);
                              const open = openBuckets.has(bkey);
                              if (b.files.length === 0) return null;
                              return (
                                <div key={bkey} id={`junk-bucket-${bkey}`} className={cn("rounded-lg border px-3 py-2 transition-colors", on ? "border-success/40 bg-success/5" : "border-border bg-card")}>
                                  <div className="flex items-center gap-3">
                                    <Checkbox
                                      id={`junk-bucket-check-${bkey}`}
                                      checked={on}
                                      onCheckedChange={(v) =>
                                        setBucketSel((prev) => {
                                          const next = new Set(prev);
                                          if (v === true) next.add(bkey);
                                          else next.delete(bkey);
                                          return next;
                                        })
                                      }
                                    />
                                    <button
                                      type="button"
                                      className="flex min-w-0 flex-1 items-center gap-2 text-left"
                                      onClick={() =>
                                        setOpenBuckets((prev) => {
                                          const next = new Set(prev);
                                          if (next.has(bkey)) next.delete(bkey);
                                          else next.add(bkey);
                                          return next;
                                        })
                                      }
                                    >
                                      <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform", !open && "-rotate-90")} />
                                      <span className="min-w-0">
                                        <span className="block truncate text-sm font-medium">{b.title}</span>
                                        <span className="block truncate text-[11px] text-muted-foreground">{b.hint}</span>
                                      </span>
                                    </button>
                                    <span className="shrink-0 font-mono text-xs text-muted-foreground tabular-nums">
                                      {b.files.length} {plural(b.files.length, "файл", "файла", "файлов")}
                                    </span>
                                    <span className="shrink-0 font-mono text-xs font-semibold tabular-nums">{fmtBytes(b.total)}</span>
                                  </div>
                                  {open && (
                                    <div className="app-scroll mt-2 max-h-44 space-y-0.5 overflow-auto rounded-md bg-muted/30 p-2">
                                      {b.files.map((f) => (
                                        <div key={f.p} className="flex items-center justify-between gap-2 font-mono text-[11px]">
                                          <span className="min-w-0 truncate text-foreground/70" title={f.p}>
                                            {f.p}
                                          </span>
                                          <span className="shrink-0 text-muted-foreground tabular-nums">{fmtBytes(f.s)}</span>
                                        </div>
                                      ))}
                                    </div>
                                  )}
                                </div>
                              );
                            })}
                          </div>
                        );
                      })}
                    </div>
                  )}

                  {withDup && (
                    <div className="space-y-1.5" id="dup-list">""",
)

# футер: системный вид (был) + мусорный вид (новый)
patch(
    '        footer={phase === "list" && (\n          <div className="flex flex-wrap items-center justify-between gap-3 bg-muted/20 rounded-lg px-3 py-2.5 -mx-1" id="cleanup-actions">',
    '''        footer={
          phase === "list" && junk ? (
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg bg-muted/20 px-3 py-2.5" id="junk-disk-actions">
              <div className="text-xs text-muted-foreground tabular-nums" data-testid="junk-selection">
                {t("Выделено: {n} ({v})", { n: (junkSelection.count + netCatSel.ids.length).toLocaleString(numberLocale), v: fmtBytes(junkSelection.bytes + netCatSel.bytes) })}
              </div>
              <div className="flex flex-wrap gap-2">
                {dup && dupSelected.paths.length > 0 && (
                  <Button
                    id="btn-dup-delete-junk"
                    variant="outline"
                    size="sm"
                    className="border-warning/40 text-warning hover:bg-warning/10"
                    disabled={deleting}
                    onClick={() => setConfirm("dup")}
                  >
                    <Copy className="h-4 w-4" />
                    {t("Удалить дубликаты")}
                  </Button>
                )}
                <Button
                  id="btn-junk-delete"
                  variant="outline"
                  size="sm"
                  className="border-warning/40 text-warning hover:bg-warning/10"
                  disabled={deleting || (junkSelection.count === 0 && netCatSel.ids.length === 0)}
                  onClick={() => setConfirm("junk-del")}
                >
                  <Trash2 className="h-4 w-4" />
                  {t("Удалить в корзину")}
                </Button>
              </div>
            </div>
          ) : phase === "list" && scan ? (
          <div className="flex flex-wrap items-center justify-between gap-3 bg-muted/20 rounded-lg px-3 py-2.5 -mx-1" id="cleanup-actions">''',
)

# закрыть тернарник после системного блока: найти конец cleanup-actions div и закрывающую )}
src_tail_anchor = """              {withDup && (
                <Button
                  id="btn-dup-delete"
                  variant="outline"
                  size="sm"
                  className="min-w-44 border-warning/40 text-warning hover:bg-warning/10"
                  disabled={dupSelected.paths.length === 0}
                  onClick={() => setConfirm("dup")}
                >
                  <Copy className="h-4 w-4" />
                  {t("Удалить дубликаты")}
                </Button>
              )}
            </div>
          </div>
        )}"""
assert src_tail_anchor in src, "system footer tail not found"
src = src.replace(
    src_tail_anchor,
    """              {withDup && (
                <Button
                  id="btn-dup-delete"
                  variant="outline"
                  size="sm"
                  className="min-w-44 border-warning/40 text-warning hover:bg-warning/10"
                  disabled={dupSelected.paths.length === 0}
                  onClick={() => setConfirm("dup")}
                >
                  <Copy className="h-4 w-4" />
                  {t("Удалить дубликаты")}
                </Button>
              )}
            </div>
          </div>
          )
        : null}""",
    1,
)
print("footer ternary done")

# подтверждение удаления мусора
patch(
    """      {confirm === "dup" && (""",
    """      {confirm === "junk-del" && (
        <ConfirmOverlay
          id="confirm-junk-del"
          title={t("Удалить в корзину?")}
          body={t("{n} объект(ов) на {v} будут перемещены в корзину — их можно восстановить.", { n: junkSelection.count + netCatSel.ids.length, v: fmtBytes(junkSelection.bytes + netCatSel.bytes) })}
          confirmLabel={t("В корзину")}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void deleteJunk()}
        />
      )}
      {confirm === "dup" && (""",
)

io.open(p, "w", encoding="utf-8", newline="\n").write(src)
print("PART 2 OK")
