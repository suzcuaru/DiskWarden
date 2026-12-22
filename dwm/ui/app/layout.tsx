import type { Metadata } from "next";
import "./globals.css";

export const metadata: Metadata = {
  title: "DWM — DiskWarden Monitor",
  description: "Центр управления агентами DiskWarden",
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="ru">
      <body>{children}</body>
    </html>
  );
}
