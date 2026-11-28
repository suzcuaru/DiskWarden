// Пробелы между текстом и выражениями в JSX после автоматического перевода
// (фрагменты текста теряли пробелы по краям) и отчёт о непереведённых шаблонах.
// Одноразовый инструмент: node scripts/i18n-spaces.cjs
const fs = require("fs");
const path = require("path");

const ROOT = path.join(__dirname, "..", "src", "components");
const files = [];
(function walk(dir) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) walk(p);
    else if (/\.tsx$/.test(e.name)) files.push(p);
  }
})(ROOT);

const NO_LEAD = /^[.,:;)%\]\u2026]/;
const NO_TRAIL = /[(\u00b7:]$/;
let fixed = 0;
const templates = [];
for (const f of files) {
  let s = fs.readFileSync(f, "utf8");
  const before = s;
  // выражение → текст
  s = s.replace(/\}\{t\("((?:[^"\\]|\\.)*)"/g, (m, key) => (NO_LEAD.test(key) ? m : '}{" "}{t("' + key + '"'));
  // текст → выражение
  s = s.replace(/(t\("((?:[^"\\]|\\.)*)"\))\}\{/g, (m, call, key) => (NO_TRAIL.test(key) ? m : call + '}{" "}{'));
  // текст → открывающий тег
  s = s.replace(/(t\("(?:[^"\\]|\\.)*"\))\}(<\/?[a-zA-Z][\w]*)/g, (m, call, tag) => (tag.startsWith("</") ? m : call + '}{" "}' + tag));
  if (s !== before) {
    fixed++;
    fs.writeFileSync(f, s);
  }
  // шаблонные строки и обычные строки с кириллицей вне t()
  for (const m of s.matchAll(/`([^`]*[\u0400-\u04ff][^`]*)`/g)) templates.push(path.relative(ROOT, f) + ": " + m[1].slice(0, 90));
}
console.log("файлов исправлено: " + fixed);
console.log("шаблонные строки с кириллицей:\n  " + templates.join("\n  "));
