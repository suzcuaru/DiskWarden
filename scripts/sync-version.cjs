#!/usr/bin/env node
/**
 * Синхронизация версии из VERSION (корень репозитория) во все производные места:
 *   src-tauri/Cargo.toml, src-tauri/tauri.conf.json, README.md, src-tauri/Cargo.lock.
 *
 * Запуск после правки VERSION:  node scripts/sync-version.cjs
 * build.rs сверяет VERSION с Cargo.toml и падает при расхождении — этот шаг забыть не выйдет.
 */
const fs = require("fs");
const path = require("path");

const root = path.join(__dirname, "..");
const read = (p) => fs.readFileSync(path.join(root, p), "utf8");
const write = (p, s) => fs.writeFileSync(path.join(root, p), s);

const version = read("VERSION").trim();
if (!/^\d+\.\d+\.\d+$/.test(version)) {
  console.error(`[X] VERSION: ожидается формат X.Y.Z, сейчас: «${version}»`);
  process.exit(1);
}

const updated = [];
const patch = (file, re, make, hint) => {
  const src = read(file);
  if (!re.test(src)) {
    console.error(`[X] ${file}: не найден фрагмент (${hint})`);
    process.exit(1);
  }
  const next = src.replace(re, make(version));
  if (next !== src) {
    write(file, next);
    updated.push(file);
  }
};

// [package] version — первый `version = "..."` в начале строки (зависимости пишутся в одну строку с именем)
patch("src-tauri/Cargo.toml", /^version = "[^"]*"/m, (v) => `version = "${v}"`, 'version = "..." под [package]');
patch("src-tauri/tauri.conf.json", /"version":\s*"[^"]*"/, (v) => `"version": "${v}"`, '"version": "..."');
patch("README.md", /Версия: \*\*[^*]+\*\*/, (v) => `Версия: **${v}**`, "строка «Версия: **…**»");

// Cargo.lock: версия именно пакета diskwarden — первая `version = ` после `name = "diskwarden"`
const lock = read("src-tauri/Cargo.lock");
const nameIdx = lock.indexOf('name = "diskwarden"');
const m = nameIdx >= 0 ? /^version = "[^"]*"/m.exec(lock.slice(nameIdx)) : null;
if (!m) {
  console.error("[X] src-tauri/Cargo.lock: не найден блок пакета diskwarden");
  process.exit(1);
}
const at = nameIdx + m.index;
const line = `version = "${version}"`;
if (lock.slice(at, at + m[0].length) !== line) {
  write("src-tauri/Cargo.lock", lock.slice(0, at) + line + lock.slice(at + m[0].length));
  updated.push("src-tauri/Cargo.lock");
}

console.log(`Версия: ${version}`);
if (updated.length) {
  console.log(`Обновлено: ${updated.join(", ")}`);
} else {
  console.log("Все файлы уже в этой версии — изменений нет.");
}
