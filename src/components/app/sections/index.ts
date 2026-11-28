"use client";

import type { ArchiveRuleDTO, CleanupRuleDTO, DiskDetailsDTO, StateDTO } from "@/lib/types";
import { OverviewSection } from "./overview";
import { DiskSection } from "./disk";
import { CleanupSection } from "./cleanup";
import { RulesSection } from "./rules";
import { ArchiveSection } from "./archive";
import { IndexSection } from "./indexing";
import { LogsSection } from "./logs";
import { SettingsSection } from "./settings";

export type SectionId = "overview" | "disk" | "cleanup" | "rules" | "archive" | "index" | "logs" | "settings";

export {
  OverviewSection,
  DiskSection,
  CleanupSection,
  RulesSection,
  ArchiveSection,
  IndexSection,
  LogsSection,
  SettingsSection,
};
