// Правила очистки: константы, черновик формы и подписи (без JSX).

import { t } from "@/lib/i18n";

import { fmtBytes } from "@/lib/format";
import { daysLabel, type ScheduleMode } from "../../schedule-fields";
import type { CleanupRuleDTO, RuleKind, StateDTO, TriggerType } from "@/lib/types";
export const RULE_KINDS: { value: RuleKind; label: string; hint: string }[] = [
  { value: "junk", label: "Системный мусор", hint: "Только системные категории: временные файлы, кэши, старые загрузки" },
  { value: "files", label: "Файлы в папке", hint: "Удаление по шаблону в указанной папке" },
  { value: "duplicates", label: "Поиск дубликатов", hint: "Отчёт об одинаковых файлах — ничего не удаляет" },
];
export const kindLabel = (k: RuleKind) => t(RULE_KINDS.find((x) => x.value === k)?.label ?? "");

// профиль отображения правил — как в обзоре, выбор запоминается
export type RulesView = "cards" | "list" | "table";
export const VIEW_KEY = "dw-rules-view";
export function loadView(): RulesView {
  try {
    const v = localStorage.getItem(VIEW_KEY);
    return v === "list" || v === "table" ? v : "cards";
  } catch {
    return "cards";
  }
}
export interface RuleDraft {
  name: string;
  kind: RuleKind;
  diskIds: string[];
  junkCategories: string[];
  diskId: string;
  /** путь(ы) для kind="files": разделитель — запятая. Можно указать одну папку или несколько через запятую, например "C:\\Temp,C:\\Logs" */
  path: string;
  fileTypes: string[];
  olderThanDays: string;
  triggerType: TriggerType;
  intervalHours: string;
  usagePercent: string;
  freeSpaceMb: string;
  includeSubfolders: boolean;
  deleteEmptyFolders: boolean;
  enabled: boolean;
  /** архив-правило, выполняемое перед очисткой (legacy) */
  archiveRuleId: string;
  /** встроенная архивация удаляемых файлов */
  archiveEnabled: boolean;
  archivePath: string;
  archiveFormat: string;
  archiveLevel: string;
  /** сколько последних архивов хранить (0 — все) */
  archiveKeep: string;
  scheduleDays: number[];
  /** «ЧЧ:ММ» или "" — по интервалу */
  scheduleTime: string;
  /** способ запуска по расписанию: интервал ИЛИ дни+время — взаимоисключающие */
  scheduleMode: ScheduleMode;
}

export const emptyDraft: RuleDraft = {
  name: "",
  kind: "junk",
  diskIds: [],
  junkCategories: [],
  diskId: "",
  path: "",
  fileTypes: [],
  olderThanDays: "",
  triggerType: "schedule",
  intervalHours: "24",
  usagePercent: "85",
  freeSpaceMb: "20480",
  includeSubfolders: true,
  deleteEmptyFolders: false,
  enabled: true,
  scheduleDays: [],
  scheduleTime: "",
  scheduleMode: "interval",
  archiveRuleId: "",
  archiveEnabled: false,
  archivePath: "",
  archiveFormat: "zip",
  archiveLevel: "6",
  archiveKeep: "5",
};
/** Куда правило применяется: «Все локальные диски», «Очистка мусора · Локальный диск (C:)» или путь. */
export function ruleTarget(rule: CleanupRuleDTO, disks: StateDTO["disks"]): string {
  if (rule.kind === "files") return rule.path;
  return `${kindLabel(rule.kind)} · ${rule.diskIds.length === 0 ? t("Все локальные диски") : rule.diskIds.map((id) => diskLabel(id, disks)).join(", ")}`;
}

/** Название диска из списка («Локальный диск (C:)»), а не голая буква — по просьбе пользователя. */
export function diskLabel(id: string, disks: StateDTO["disks"]): string {
  return disks.find((d) => d.id === id)?.name ?? id;
}

/** Подпись условия: «каждые 24 ч» / «ежедневно в 03:00» + выбранные дни. */
export function triggerValueText(rule: CleanupRuleDTO): string {
  const base =
    rule.triggerType === "schedule"
      ? rule.scheduleTime
        ? t("ежедневно в {v1}", { v1: rule.scheduleTime })
        : rule.intervalHours
          ? t("каждые {v1} ч", { v1: rule.intervalHours })
          : ""
      : rule.triggerType === "usage" && rule.usagePercent
        ? t("занятость ≥ {v1}%", { v1: rule.usagePercent })
        : rule.triggerType === "freespace" && rule.freeSpaceMb
          ? t("свободно < {v1}", { v1: fmtBytes(rule.freeSpaceMb * 1024 * 1024, 0) })
          : t("из панели");
  const days = daysLabel(rule.scheduleDays);
  return [base, days].filter(Boolean).join(" · ");
}
