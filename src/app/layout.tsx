import type { Metadata } from "next";
import { Geist, Geist_Mono } from "next/font/google";
import "./globals.css";
import { Toaster } from "@/components/ui/toaster";
import { ThemeProvider } from "@/components/theme-provider";

const geistSans = Geist({
  variable: "--font-geist-sans",
  subsets: ["latin"],
});

const geistMono = Geist_Mono({
  variable: "--font-geist-mono",
  subsets: ["latin"],
});

export const metadata: Metadata = {
  title: "DiskWarden — менеджер дисков",
  description:
    "Мониторинг занятого места и SMART, очистка мусора и дубликатов, правила очистки по расписанию и порогам, автоархивация с index.MD, индексация файлов. Локальные и сетевые диски (SMB/NFS).",
  keywords: ["DiskWarden", "диски", "SMART", "очистка", "архивация", "SMB", "NFS"],
  icons: {
    icon: "/icon.png",
  },
};

export default function RootLayout({
  children,
}: Readonly<{
  children: React.ReactNode;
}>) {
  return (
    <html lang="ru" suppressHydrationWarning>
      <head>
        {/* Главное окно (Tauri, путь /) помечаем до гидрации: окно прозрачно —
            CSS рисует скруглённые углы. Веб и окна /tray /space /cleanup — без атрибута. */}
        <script
          dangerouslySetInnerHTML={{
            __html: `try{if("__TAURI_INTERNALS__" in window&&location.pathname==="/"){document.documentElement.dataset.dwDesktop="1"}else{delete document.documentElement.dataset.dwDesktop}}catch(e){}`,
          }}
        />
      </head>
      <body className={`${geistSans.variable} ${geistMono.variable} antialiased bg-background text-foreground`}>
        <ThemeProvider attribute="class" defaultTheme="dark" enableSystem disableTransitionOnChange>
          {children}
          <Toaster />
        </ThemeProvider>
      </body>
    </html>
  );
}
