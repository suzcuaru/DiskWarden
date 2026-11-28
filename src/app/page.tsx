"use client";

import { AppShell } from "@/components/app/app-shell";
import { AccessProvider } from "@/components/app/access";
import { TruncateTooltipProvider } from "@/components/app/custom-tooltip";
import { I18nProvider, useI18n } from "@/lib/i18n";

// Язык и доступ живут выше каркаса. При смене языка AppShell пересоздаётся (key),
// поэтому все строки, переведённые обычной функцией t(), перерисовываются.
function Bridge() {
  const { lang } = useI18n();
  return (
    <AccessProvider>
      <TruncateTooltipProvider>
        <AppShell key={lang} />
      </TruncateTooltipProvider>
    </AccessProvider>
  );
}

export default function Page() {
  return (
    <I18nProvider>
      <Bridge />
    </I18nProvider>
  );
}
