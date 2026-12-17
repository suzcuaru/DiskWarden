// Защищённые системные папки: показывать можно, выделять и удалять — нельзя никогда.
// Единый источник для окна анализа и окна очистки (правил).

export const PROTECTED_DIRS = new Set([
  "windows", "program files", "program files (x86)", "programdata",
  "system volume information", "$recycle.bin", "recovery", "boot", "efi",
  "usr", "etc", "sys", "var",
]);

export function isProtectedPath(p: string): boolean {
  const trimmed = p.replace(/[\\/]+$/, "").toLowerCase();
  if (trimmed.length <= 3) return true;
  return trimmed.split(/[\\/]/).some((part) => PROTECTED_DIRS.has(part));
}
