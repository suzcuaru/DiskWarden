// Сверка словаря с ключами в исходниках: node scripts/i18n-check.cjs
// Печатает отсутствующие в src/locales/en.json ключи и пишет их в scripts/i18n-missing.json.
const fs = require("fs");
const path = require("path");
const ts = require("typescript");

const ROOT = path.join(__dirname, "..", "src");
const files = [];
(function walk(dir) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) walk(p);
    else if (/\.tsx?$/.test(e.name) && !/i18n\.tsx$|d\.ts$/.test(p)) files.push(p);
  }
})(ROOT);

const keys = new Set();
for (const file of files) {
  const src = fs.readFileSync(file, "utf8");
  const sf = ts.createSourceFile(file, src, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  (function visit(n) {
    if (ts.isCallExpression(n)) {
      const name = n.expression.getText(sf);
      if (name === "t" && n.arguments[0] && ts.isStringLiteral(n.arguments[0])) keys.add(n.arguments[0].text);
      if (name === "plural" && n.arguments.length === 4 && n.arguments.slice(1).every((a) => ts.isStringLiteral(a))) {
        const [a, b, c] = n.arguments.slice(1);
        keys.add(`${a.text}|${b.text}|${c.text}`);
      }
    }
    ts.forEachChild(n, visit);
  })(sf);
}
const dict = JSON.parse(fs.readFileSync(path.join(ROOT, "locales", "en.json"), "utf8"));
const missing = [...keys].filter((k) => !(k in dict)).sort();
const extra = Object.keys(dict).filter((k) => !keys.has(k)).sort();
fs.writeFileSync(path.join(__dirname, "i18n-missing.json"), JSON.stringify(missing, null, 1));
console.log(`ключей в коде: ${keys.size}, в словаре: ${Object.keys(dict).length}, не переведено: ${missing.length}, лишних в словаре: ${extra.length}`);
