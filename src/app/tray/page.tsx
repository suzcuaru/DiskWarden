"use client";

import { TrayView } from "@/components/tray/tray-view";
import { I18nProvider, useI18n } from "@/lib/i18n";

// Панель системного трея по правому клику (см. src-tauri/src/tray_panel.rs).
function Bridge() {
  const { lang } = useI18n();
  return <TrayView key={lang} />;
}

export default function TrayPage() {
  return (
    <I18nProvider>
      <Bridge />
    </I18nProvider>
  );
}
