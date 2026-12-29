// Автосгенерировано из src/lib/space-ext.ts — НЕ править руками.
// Категория типа файла → бит в DirStat::cats (id совпадают с фронтендом).
pub const CAT_IDS: [&str; 21] = ["video","images","audio","docs","ebooks","archives","diskimages","software","code","db","fonts","cad3d","configs","logs","dumps","torrents","mail","contacts","games","system","noext"];

fn table() -> &'static std::collections::HashMap<&'static str, u64> {
    static T: std::sync::OnceLock<std::collections::HashMap<&'static str, u64>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut m = std::collections::HashMap::with_capacity(600);
        for (i, (_id, exts)) in CAT_EXT_LIST.iter().enumerate() {
            let bit = 1u64 << i;
            for e in exts.iter() {
                m.insert(*e, bit);
            }
        }
        m
    })
}
const CAT_EXT_LIST: [(&str, &[&str]); 21] = [("video", &["mp4","mkv","avi","mov","wmv","flv","webm","m2ts","mts","ts","mpg","mpeg","m4v","3gp","ogv","vob","rm","rmvb","asf","divx","f4v","mxf","m2v","amv","wtv","dvr-ms","m2p","m1v","h264","h265","hevc","ivf","y4m","yuv"]),("images", &["jpg","jpeg","png","gif","bmp","webp","tiff","tif","svg","heic","heif","avif","jfif","psd","ai","eps","cdr","cr2","cr3","nef","arw","dng","orf","raf","ico","icns","jpe","raw","tga","dds","apng","jxl","qoi","hdr","exr","svgz","jp2","jpf","jpx","j2k","sketch","xd","fig","emf","wmf","xpm","cur","ppm","pgm","pbm","pnm","braw"]),("audio", &["mp3","wav","flac","ogg","oga","m4a","aac","wma","opus","amr","aiff","aif","alac","caf","mid","midi","ape","wv","tta","dsf","dff","mka","ac3","dts","spx","voc","au","ra","mpc","mka","m4b","m4r","xm","it","s3m","mo3"]),("docs", &["pdf","doc","docx","odt","rtf","txt","md","tex","xls","xlsx","ods","csv","tsv","ppt","pptx","odp","pages","numbers","key","wps","wpd","hwp","djvu","docm","dotx","xlsm","xlsb","potx","ppsx","msg","srt","abw","one","onepkg","vsd","vsdx","mpp","pub","xps","oxps","bib","cls","sty","mdx","markdown","wri","uof","uos"]),("ebooks", &["epub","mobi","azw","azw3","fb2","cbz","cbr","cb7","prc","lit","lrf","snb","ibooks","azw4","kfx","djvu"]),("archives", &["zip","rar","7z","tar","gz","bz2","xz","zst","lz4","br","cab","arj","lzh","tgz","tbz","txz","jar","war","sit","sitx","ace","uha","paq","ipk","lz","lzma","swm","zipx","pea","dar"]),("diskimages", &["iso","img","dmg","vhd","vhdx","vdi","vmdk","wim","esd","nrg","mds","mdf","ccd","bin","cue","ova","ovf","qcow2","sparseimage","toast","isz","sparsebundle","dsk","hdd"]),("software", &["exe","dll","msi","sys","ocx","com","msp","mst","appx","msix","elf","so","dylib","app","deb","rpm","pkg","apk","aab","a","lib","tlb","ax","cpl","scr","diagcab","pyd","pyo","node","msixbundle","appxbundle"]),("code", &["py","js","jsx","ts","tsx","html","htm","css","scss","sass","less","php","rb","rs","go","java","kt","swift","c","cpp","h","hpp","cs","vb","vbs","lua","pl","sh","bash","ps1","bat","cmd","asm","s","r","m","clj","hs","erl","ex","exs","dart","scala","jl","groovy","vue","svelte","astro","ipynb","f90","f95","for","pas","razor","cshtml","mm","fs","fsi","fsx","coffee","pug","hbs","ejs","twig","blade","liquid","mustache","gql","graphql","prisma","proto","cmake","mk","ninja","nix","vim","el","lisp","scm","rkt","ino","pde","vhdl","glsl","hlsl","wgsl","sml"]),("db", &["db","sqlite","sqlite3","mdb","accdb","dbf","sql","mdf","ldf","ldb","myd","frm","ibd","db3","s3db","wal","nsf","fdb","duckdb","pdb","sas7bdat","dta","rdata","rds"]),("fonts", &["ttf","otf","woff","woff2","eot","fon","pfb","pfm","afm","bdf","sfd","dfont","otc","ttc","suit"]),("cad3d", &["obj","stl","blend","fbx","glb","gltf","dae","3ds","ply","abc","usdz","step","stp","iges","igs","dwg","dxf","skp","sldprt","sldasm","iam","3mf","amf","c4d","gbr","gbl","gtl","gts","gto","gtp","gko","sch","brd","pcb","pcbdoc","schdoc","prjpcb","gcode","nc","tap","cnc"]),("configs", &["ini","cfg","conf","json","yaml","yml","xml","toml","env","properties","plist","reg","editorconfig","gitignore","lock","gitattributes","dockerignore","npmrc","babelrc","eslintrc","prettierrc","htaccess","htpasswd"]),("logs", &["log","out","err","etl","tlog","journal"]),("dumps", &["dmp","mdmp","hdmp","core"]),("torrents", &["torrent","nzb"]),("mail", &["eml","pst","ost","mbox","mbx"]),("contacts", &["vcf","ics"]),("games", &["sav","save","pk3","vpk","gcf","uasset","umap","pak","wad","rbxl","rbxm","upk"]),("system", &["dat","hive","pol","cat","mui","lex","mun","man"]),("noext", &[])];
/// Бит категории по расширению без точки (нижний регистр); пустое — noext.
pub fn cat_bit(ext: &str) -> u64 {
    if ext.is_empty() {
        return 1u64 << (CAT_IDS.len() - 1);
    }
    table().get(ext).copied().unwrap_or(0)
}
/// id категорий по битовой маске.
pub fn cat_ids_of(bits: u64) -> Vec<&'static str> {
    CAT_IDS.iter().enumerate().filter(|(i, _)| bits & (1u64 << i) != 0).map(|(_, id)| *id).collect()
}