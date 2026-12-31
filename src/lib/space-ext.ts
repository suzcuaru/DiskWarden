// Категории типов файлов: расширение → категория (цвет + подпись).
// Полоса занятости анализатора и графики панели диска используют categorize().
export interface SpaceExtStatLite {
  ext: string;
  bytes: number;
  files: number;
}
export interface CatAgg {
  id: string;
  label: string;
  bytes: number;
  files: number;
  color: string;
}
interface CatDef {
  id: string;
  label: string;
  color: string;
  exts: string[];
}
export const CAT_DEFS: CatDef[] = [
  {
id: "video",
    label: "Видео",
    color: "#a855f7",
    exts: ["mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m2ts", "mts", "ts", "mpg", "mpeg", "m4v", "3gp", "ogv", "vob", "rm", "rmvb", "asf", "divx", "f4v", "mxf", "m2v", "amv", "wtv", "dvr-ms", "m2p","m1v","h264","h265","hevc","ivf","y4m","yuv"],
  },
  {
    id: "images",
    label: "Изображения",
    color: "#ec4899",
    exts: ["jpg", "jpeg", "png", "gif", "bmp", "webp", "tiff", "tif", "svg", "heic", "heif", "avif", "jfif", "psd", "ai", "eps", "cdr", "cr2", "cr3", "nef", "arw", "dng", "orf", "raf", "ico", "icns", "jpe", "raw", "tga", "dds", "apng", "jxl", "qoi", "hdr", "exr", "svgz", "jp2","jpf","jpx","j2k","sketch","xd","fig","emf","wmf","xpm","cur","ppm","pgm","pbm","pnm","braw"],
  },
  {
    id: "audio",
    label: "Аудио",
    color: "#14b8a6",
    exts: ["mp3", "wav", "flac", "ogg", "oga", "m4a", "aac", "wma", "opus", "amr", "aiff", "aif", "alac", "caf", "mid", "midi", "ape", "wv", "tta", "dsf", "dff", "mka", "ac3", "dts", "spx", "voc", "au", "ra", "mpc", "mka","m4b","m4r","xm","it","s3m","mo3"],
  },
  {
    id: "docs",
    label: "Документы",
    color: "#eab308",
    exts: ["pdf", "doc", "docx", "odt", "rtf", "txt", "md", "tex", "xls", "xlsx", "ods", "csv", "tsv", "ppt", "pptx", "odp", "pages", "numbers", "key", "wps", "wpd", "hwp", "djvu", "docm", "dotx", "xlsm", "xlsb", "potx", "ppsx", "msg", "srt", "abw", "one","onepkg","vsd","vsdx","mpp","pub","xps","oxps","bib","cls","sty","mdx","markdown","wri","uof","uos", "chm","hlp","hxs"],
  },
  {
    id: "ebooks",
    label: "Электронные книги",
    color: "#fb923c",
    exts: ["epub", "mobi", "azw", "azw3", "fb2", "cbz", "cbr", "cb7", "prc", "lit", "lrf", "snb", "ibooks", "azw4","kfx","djvu"],
  },
  {
    id: "archives",
    label: "Архивы",
    color: "#f43f5e",
    exts: ["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "zst", "lz4", "br", "cab", "arj", "lzh", "tgz", "tbz", "txz", "jar", "war", "sit", "sitx", "ace", "uha", "paq", "ipk", "lz","lzma","swm","zipx","pea","dar"],
  },
  {
    id: "diskimages",
    label: "Образы дисков и ВМ",
    color: "#06b6d4",
    exts: ["iso", "img", "dmg", "vhd", "vhdx", "vdi", "vmdk", "wim", "esd", "nrg", "mds", "mdf", "ccd", "bin", "cue", "ova", "ovf", "qcow2", "sparseimage", "toast", "isz","sparsebundle","dsk","hdd", "avhd"],
  },
  {
    id: "software",
    label: "Программы",
    color: "#d946ef",
    exts: ["exe", "dll", "msi", "sys", "ocx", "com", "msp", "mst", "appx", "msix", "elf", "so", "dylib", "app", "deb", "rpm", "pkg", "apk", "aab", "a", "lib", "tlb", "ax", "cpl", "scr", "diagcab", "pyd","pyo","node","msixbundle","appxbundle", "inf","msu","obj","pch","ilk","iobj","ipdb","exp","rcf","diagcfg"],
  },
  {
    id: "code",
    label: "Код",
    color: "#84cc16",
    exts: ["py", "js", "jsx", "ts", "tsx", "html", "htm", "css", "scss", "sass", "less", "php", "rb", "rs", "go", "java", "kt", "swift", "c", "cpp", "h", "hpp", "cs", "vb", "vbs", "lua", "pl", "sh", "bash", "ps1", "bat", "cmd", "asm", "s", "r", "m", "clj", "hs", "erl", "ex", "exs", "dart", "scala", "jl", "groovy", "vue", "svelte", "astro", "ipynb", "f90", "f95", "for", "pas", "razor", "cshtml", "mm", "fs","fsi","fsx","coffee","pug","hbs","ejs","twig","blade","liquid","mustache","gql","graphql","prisma","proto","cmake","mk","ninja","nix","vim","el","lisp","scm","rkt","ino","pde","vhdl","glsl","hlsl","wgsl","sml"],
  },
  {
    id: "db",
    label: "Базы данных",
    color: "#f97316",
    exts: ["db", "sqlite", "sqlite3", "mdb", "accdb", "dbf", "sql", "mdf", "ldf", "ldb", "myd", "frm", "ibd", "db3", "s3db", "wal", "nsf", "fdb", "duckdb", "pdb", "sas7bdat","dta","rdata","rds", "ldb","wdb"],
  },
  {
    id: "fonts",
    label: "Шрифты",
    color: "#6366f1",
    exts: ["ttf", "otf", "woff", "woff2", "eot", "fon", "pfb", "pfm", "afm", "bdf", "sfd", "dfont", "otc","ttc","suit"],
  },
  {
    id: "cad3d",
    label: "3D и CAD",
    color: "#e879f9",
    exts: ["obj", "stl", "blend", "fbx", "glb", "gltf", "dae", "3ds", "ply", "abc", "usdz", "step", "stp", "iges", "igs", "dwg", "dxf", "skp", "sldprt", "sldasm", "iam", "x_t", "3mf", "amf", "c4d", "gbr","gbl","gtl","gts","gto","gtp","gko","kicad_pcb","kicad_sch","sch","brd","pcb","pcbdoc","schdoc","prjpcb","gcode","nc","tap","cnc"],
  },
  {
    id: "configs",
    label: "Конфигурации",
    color: "#94a3b8",
    exts: ["ini", "cfg", "conf", "json", "yaml", "yml", "xml", "toml", "env", "properties", "plist", "reg", "editorconfig", "gitignore", "lock", "gitattributes","dockerignore","npmrc","babelrc","eslintrc","prettierrc","htaccess","htpasswd", "bak","xsd","sqlitedb"],
  },
  {
    id: "logs",
    label: "Логи",
    color: "#6b7280",
    exts: ["log", "out", "err", "etl", "tlog","journal"],
  },
  {
    id: "dumps",
    label: "Дампы",
    color: "#ef4444",
    exts: ["dmp", "mdmp", "hdmp", "core"],
  },
  {
    id: "torrents",
    label: "Торренты",
    color: "#c084fc",
    exts: ["torrent", "nzb"],
  },
  {
    id: "mail",
    label: "Почта",
    color: "#0ea5e9",
    exts: ["eml", "pst", "ost", "mbox", "mbx", "dbx","wab"],
  },
  {
    id: "contacts",
    label: "Контакты и календарь",
    color: "#10b981",
    exts: ["vcf", "ics"],
  },
  {
    id: "games",
    label: "Игры и сохранения",
    color: "#a8a29e",
    exts: ["sav", "save", "pk3", "vpk", "gcf", "uasset","umap","pak","wad","rbxl","rbxm","upk", "vpp","big","arc"],
  },
  {
    id: "system",
    label: "Системные",
    color: "#78716c",
    exts: ["dat", "hive", "pol", "cat", "mui","lex","mun","man", "manifest","mum","sdb","sum","cbp","sym","lex"],
  },
  {
    id: "noext",
    label: "Без расширения",
    color: "#57534e",
    exts: [""],
  },
];

const LOOKUP = new Map<string, { id: string; label: string; color: string }>();
for (const cat of CAT_DEFS) {
  for (const e of cat.exts) {
    if (!LOOKUP.has(e)) LOOKUP.set(e, { id: cat.id, label: cat.label, color: cat.color });
  }
}

/** «jpg» / «.jpg» / «JPG» → категория; null — не известно. */
export function extCategory(ext: string): { id: string; label: string; color: string } | null {
  const key = ext.replace(/^\./, "").toLowerCase();
  return LOOKUP.get(key) ?? null;
}

/** Агрегация статистики по расширениям в категории. «Прочее» — последним. */
export function categorize(stats: SpaceExtStatLite[] | null | undefined): CatAgg[] {
  const acc = new Map<string, CatAgg>();
  for (const st of stats ?? []) {
    const cat = extCategory(st.ext) ?? { id: "other", label: "Прочее", color: "var(--muted-foreground)" };
    const cur = acc.get(cat.id);
    if (cur) {
      cur.bytes += st.bytes;
      cur.files += st.files;
    } else {
      acc.set(cat.id, { id: cat.id, label: cat.label, bytes: st.bytes, files: st.files, color: cat.color });
    }
  }
  const out = [...acc.values()].filter((c) => c.bytes > 0 || c.files > 0);
  out.sort((a, b) => b.bytes - a.bytes);
  // «Прочее» всегда в конце
  const otherIdx = out.findIndex((c) => c.id === "other");
  if (otherIdx >= 0) {
    const [other] = out.splice(otherIdx, 1);
    out.push(other);
  }
  return out;
}
