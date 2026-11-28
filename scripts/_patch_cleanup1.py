# -*- coding: utf-8 -*-
"""Патч 1/2 переработки cleanup.tsx: типы, состояние, proceed, кнопки шапки."""
import io

p = r"src/components/app/sections/cleanup.tsx"
src = io.open(p, encoding="utf-8").read()


def patch(old, new):
    global src
    assert old in src, "NOT FOUND: " + old[:70]
    src = src.replace(old, new, 1)
    print("patched:", old[:44].replace("\n", " "))


# P1: типы
patch(
    "interface DupScanResponse {",
    """interface JunkFileDTO {
  p: string;
  s: number;
  m: number;
}

interface DiskJunkDTO {
  diskId: string;
  code: string;
  target: string;
  big: JunkFileDTO[];
  bigBytes: number;
  old: JunkFileDTO[];
  oldBytes: number;
  known: JunkFileDTO[];
  knownBytes: number;
}

interface JunkScanResponse {
  scope: "disks";
  junk: DiskJunkDTO[];
  categories: JunkCategoryResult[];
  diskIds: string[];
  durationMs: number;
}

interface DupScanResponse {""",
)

# P2: состояние
patch(
    '  const [confirm, setConfirm] = useState<"junk" | "dup" | null>(null);',
    """  const [confirm, setConfirm] = useState<"junk" | "junk-del" | "dup" | null>(null);
  // умный поиск мусора на дисках: три корзины на диск
  const [junk, setJunk] = useState<DiskJunkDTO[] | null>(null);
  const [netCats, setNetCats] = useState<JunkCategoryResult[]>([]);
  const [bucketSel, setBucketSel] = useState<Set<string>>(new Set());
  const [openBuckets, setOpenBuckets] = useState<Set<string>>(new Set());
  const [deleting, setDeleting] = useState(false);""",
)

# P3: resetModal
patch(
    """  const resetModal = () => {
    setScan(null);
    setChecked({});
    setDup(null);
    setDupChecked({});
    setPhase("list");
    setResult(null);
    setConfirm(null);
  };""",
    """  const resetModal = () => {
    setScan(null);
    setChecked({});
    setDup(null);
    setDupChecked({});
    setJunk(null);
    setNetCats([]);
    setBucketSel(new Set());
    setOpenBuckets(new Set());
    setPhase("list");
    setResult(null);
    setConfirm(null);
  };""",
)

# P4: proceed → два (диски + система)
patch(
    '''  /** Проверка выбранных дисков: мусор сразу, дубликаты — если включены. */
  const proceed = useCallback(
    async (ids?: string[]) => {
      const target = ids && ids.length ? ids : disks;
      if (target.length === 0) return;
      resetModal();
      setScanning(true);
      if (withDup) setDupSearching(true);
      try {
        const junkJob = fetchJson<ScanResponse>("/api/cleanup/scan", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskIds: target }),
        });''',
    '''  /** Проверка выбранных дисков: умный поиск мусора на томах + дубликаты по желанию. */
  const proceedDisks = useCallback(
    async (ids?: string[]) => {
      const target = ids && ids.length ? ids : disks;
      if (target.length === 0) return;
      resetModal();
      setScanning(true);
      if (withDup) setDupSearching(true);
      try {
        const junkJob = fetchJson<JunkScanResponse>("/api/cleanup/scan", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskIds: target, scope: "disks" }),
        });''',
)

patch(
    """        const j = await junkJob;
        if (j && j.categories) {
          setScan(j);
          setChecked(Object.fromEntries(j.categories.filter((c) => c.bytes > 0 && c.available).map((c) => [c.categoryId, true])));
        }
        const d = await dupJob;""",
    """        const j = await junkJob;
        if (j) {
          setJunk(j.junk ?? []);
          const net = j.categories ?? [];
          setNetCats(net);
          setChecked(Object.fromEntries(net.filter((c) => c.bytes > 0 && c.available).map((c) => [c.categoryId, true])));
        }
        const d = await dupJob;""",
)

patch(
    "    [disks, withDup, dupMinMb],\n  );",
    """    [disks, withDup, dupMinMb],
  );

  /** Системный мусор: отдельная проверка, диски не участвуют. */
  const proceedSystem = useCallback(async () => {
    resetModal();
    setScanning(true);
    try {
      const j = await fetchJson<ScanResponse>("/api/cleanup/scan", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ scope: "system" }),
      });
      if (j && j.categories) {
        setScan(j);
        setChecked(Object.fromEntries(j.categories.filter((c) => c.bytes > 0 && c.available).map((c) => [c.categoryId, true])));
      }
    } finally {
      setScanning(false);
    }
  }, []);""",
)

# P5: выбор мусора + удаление
patch(
    "  const runCleanup = async () => {",
    '''  /** Выбранные корзины мусора: пути по дискам и объём. */
  const junkSelection = useMemo(() => {
    const paths: string[] = [];
    const byDisk = new Map<string, string[]>();
    let count = 0;
    let bytes = 0;
    for (const j of junk ?? []) {
      const buckets: [string, JunkFileDTO[]][] = [["big", j.big], ["old", j.old], ["known", j.known]];
      const diskPaths: string[] = [];
      for (const [bucket, files] of buckets) {
        if (!bucketSel.has(`${j.diskId}:${bucket}`)) continue;
        for (const f of files) {
          paths.push(f.p);
          diskPaths.push(f.p);
          count += 1;
          bytes += f.s;
        }
      }
      if (diskPaths.length) byDisk.set(j.diskId, diskPaths);
    }
    return { paths, byDisk, count, bytes };
  }, [junk, bucketSel]);

  const netCatSel = useMemo(() => {
    const on = netCats.filter((c) => checked[c.categoryId]);
    return { ids: on.map((c) => c.categoryId), bytes: on.reduce((a, c) => a + c.bytes, 0) };
  }, [netCats, checked]);

  /** Удалить выбранный мусор с дисков: всегда в корзину — восстановимо. */
  const deleteJunk = async () => {
    setConfirm(null);
    setDeleting(true);
    try {
      let deleted = 0;
      let freed = 0;
      for (const [diskId, paths] of junkSelection.byDisk) {
        const res = await fetchJson<{ deleted?: number; freedBytes?: number }>("/api/space/delete", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskId, paths, mode: "recycle" }),
        });
        deleted += res?.deleted ?? 0;
        freed += res?.freedBytes ?? 0;
      }
      if (netCatSel.ids.length) {
        const netDiskIds = state.disks.filter((d) => d.kind === "network").map((d) => d.id);
        const res = await fetchJson<{ freedBytes?: number; filesTotal?: number }>("/api/cleanup/run", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ diskIds: netDiskIds, categories: netCatSel.ids }),
        });
        deleted += res?.filesTotal ?? 0;
        freed += res?.freedBytes ?? 0;
      }
      toast({ title: t("Удалено {v1} ({v2})", { v1: deleted.toLocaleString(numberLocale), v2: fmtBytes(freed) }), description: t("Файлы можно восстановить из корзины") });
      resetModal();
      await refresh();
    } finally {
      setDeleting(false);
    }
  };

  const runCleanup = async () => {''',
)

# P6/P7: modalOpen + busy
patch(
    "  const modalOpen = scan !== null || scanning || dup !== null;",
    "  const modalOpen = scan !== null || junk !== null || scanning || dup !== null;",
)
patch(
    '  const busy = phase === "cleaning" || phase === "dupdeleting";',
    '  const busy = phase === "cleaning" || phase === "dupdeleting" || deleting;',
)

# P8: две кнопки в шапке
patch(
    """        actions={
          <Button
            id="btn-junk-scan"
            onClick={() => void proceed()}
            disabled={scanning || disks.length === 0}
            className="h-6 min-w-36 gap-1.5 px-2 text-[11px]"
            title={t("Системный мусор общий для всего компьютера, а корзина включает все локальные диски — поэтому при выборе нескольких локальных дисков он считается один раз. Для сетевых ресурсов добавляются их временные папки и кэш превью.")}
          >
            {scanning ? <Spinner className="h-3 w-3" /> : <Search className="h-3 w-3" />}
            {scanning ? t("Проверяем…") : t("Проверить выбранные")}
          </Button>
        }""",
    """        actions={
          <>
            <Button
              id="btn-junk-scan-system"
              onClick={() => void proceedSystem()}
              disabled={scanning}
              className="h-6 gap-1.5 px-2 text-[11px]"
              title={t("Системный мусор: временные файлы, кэши, старые загрузки и корзина — один на весь компьютер, диски не участвуют")}
            >
              {scanning ? <Spinner className="h-3 w-3" /> : <Sparkles className="h-3 w-3" />}
              {t("Системный мусор")}
            </Button>
            <Button
              id="btn-junk-scan"
              onClick={() => void proceedDisks()}
              disabled={scanning || disks.length === 0}
              className="h-6 min-w-36 gap-1.5 px-2 text-[11px]"
              title={t("Умный поиск мусора на выбранных дисках: крупные файлы, старые файлы и известный мусор. Игры, система и Program Files не трогаются. Дубликаты — отдельной опцией ниже.")}
            >
              {scanning ? <Spinner className="h-3 w-3" /> : <Search className="h-3 w-3" />}
              {scanning ? t("Проверяем…") : t("Проверить диски")}
            </Button>
          </>
        }""",
)

io.open(p, "w", encoding="utf-8", newline="\n").write(src)
print("PART 1 OK")
