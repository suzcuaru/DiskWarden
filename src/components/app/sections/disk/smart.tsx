"use client";

// SMART-таблица диска и общая плашка «SMART недоступен» (сеть / нет прав драйвера).

import { memo } from "react";
import { t, plural, lazy } from "@/lib/i18n";

import { AlertTriangle } from "lucide-react";
import { cn } from "@/lib/utils";
import { CustomTooltip, InfoHint } from "../../custom-tooltip";
import { DataTable, Panel, Th, toneText } from "../../ui-kit";
import type { DiskDetailsDTO } from "@/lib/types";
// ─────────────── SMART-таблица: все атрибуты сразу, прокрутка внутри блока ───────────────

const SMART_STATUS: Record<string, { label: string; variant: "success" | "warning" | "danger" }> = lazy({
  ok: { label: () => t("Норма"), variant: "success" },
  caution: { label: () => t("Внимание"), variant: "warning" },
  critical: { label: () => t("Критично"), variant: "danger" },
});

/** Что означает атрибут — показываем при наведении на его название. */
const SMART_ATTR_INFO: Record<number, string> = lazy({
  0: () => t("Служебный атрибут SMART: его смысл зависит от производителя диска и модели накопителя; сам по себе не говорит о состоянии."),
  5: () => t("Переназначенные секторы (Reallocated Sectors): диск заменил повреждённые участки из резервной области. Пока значение не растёт — это норма, но любое увеличение означает износ поверхности и риск потери данных; держите резервную копию."),
  9: () => t("Наработка (Power-On Hours): суммарное время работы диска под питанием. Используется вместе с остальными атрибутами для оценки остаточного ресурса, само по себе не является дефектом."),
  12: () => t("Циклы включения (Power Cycle Count): сколько раз диск включался и выключался. Очень большое число при малой наработке может говорить о частых отключениях питания — это вредно для HDD."),
  170: () => t("Доступный резерв SSD (Available Reserved Space): сколько резервных ячеек ещё доступно для замены изношенных. Чем ниже значение, тем меньше запаса; критическое падение означает близкий конец ресурса накопителя."),
  174: () => t("Аварийные отключения (Unexpected Power Loss): питание пропадало без корректного завершения работы. Каждое такое событие может повредить файловую систему или данные; проверьте кабель/блок питания и сделайте копию."),
  176: () => t("SMART-атрибуты диска: обобщённый показатель состояния от контроллера. Отклонение от нормы указывает на деградацию накопителя."),
  177: () => t("Сбои NVMe (Media and Data Integrity Errors): количество ошибок целостности данных/контроллера. Рост значения опасен — возможна потеря или повреждение файлов, требуется резервная копия и замена диска."),
  187: () => t("Нестабильные секторы (Reported Uncorrectable): операции чтения/записи завершались с ошибкой или таймаутом. Диск пытается переназначить такие секторы; если счётчик растёт — поверхность деградирует и данные под угрозой."),
  194: () => t("Температура носителя по SMART: перегрев ускоряет износ электроники и механики. Норма — примерно до 45 °C, выше 56 °C — критично: проверьте охлаждение корпуса."),
  197: () => t("Переназначенные секторы (C5, Current Pending Sector): повреждённые секторы ожидают замены. Если значение растёт — диск находит всё больше дефектных участков, риск потери данных повышен."),
  198: () => t("Неисправимые секторы (C6, Offline Uncorrectable): прочитать данные с секторов не удалось даже после попыток восстановления. Часть информации уже потеряна; счётчик больше нуля — серьёзный повод заменить диск."),
  199: () => t("SMART-коррекция (UDMA CRC Error Count): ошибки передачи по интерфейсу SATA/USB. Обычно виноват кабель или контакты, а не сам диск; при росте замените кабель и проверьте питание."),
  231: () => t("Остаток ресурса SSD (SSD Life Left): оценка оставшегося ресурса ячеек памяти в процентах. Низкое значение означает скорое исчерпание ресурса записи — планируйте замену и резервную копию."),
  241: () => t("Всего записано данных (Total LBAs Written / TBW): суммарный объём записи за жизнь SSD. Сравнивается с паспортным ресурсом TBW; приближение к нему означает выработку ресурса накопителя."),
});

const SMART_STATUS_INFO: Record<string, string> = lazy({
  caution: () => t("Внимание: значение близко к порогу или уже есть дефекты. Проверьте диск, сделайте резервную копию важных данных и следите за динамикой счётчика."),
  critical: () => t("Критично: порог превышен или есть неисправимые дефекты. Высока вероятность отказа диска — срочно сохраните данные и замените накопитель."),
});

// memo: таблица большая и статичная — не должна перерисовываться при поллах активности
export const SmartTableBlock = memo(function SmartTableBlock({ smart }: { smart: DiskDetailsDTO["smart"] }) {
  const caution = smart.filter((s) => s.status !== "ok").length;

  return (
    <Panel
      id="smart-table-block"
      testId="smart-table"
      title={t("SMART-атрибуты")}
      hintId="hint-smart"
      hint={t("SMART-атрибуты носителя: нормированное значение (ниже порога —опасно), худшее за всю жизнь диска и сырое значение с единицей измерения.")}
      subtitle={<span className="font-mono font-normal">{smart.length} {t("атрибутов")}</span>}
      actions={caution > 0 && (
        <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-warning" id="smart-caution-hint">
          <AlertTriangle className="h-3.5 w-3.5" />
          {caution} {plural(caution, "требует внимания", "требуют внимания", "требуют внимания")}
        </span>
      )}
      bodyClassName="space-y-2"
    >
      <DataTable
        // без минимальной ширины: таблица подстраивается под панель, а не уезжает за её край;
        // без внутреннего скролла (scrollClassName пустой): колесо над таблицей крутит вкладку,
        // а не невидимую прокрутку контейнера (скроллбар таблиц скрыт глобально)
        scrollClassName=""
        minWidth="min-w-0"
        className="[&_td:first-child]:pl-2.5 [&_td:last-child]:pr-2.5 [&_th:first-child]:pl-2.5 [&_th:last-child]:pr-2.5"
        head={
          <tr>
            <Th className="w-8"> ID </Th>
            <Th>{t("Атрибут")}</Th>
            <Th className="text-right">{t("Значение")}</Th>
            <Th className="text-right">{t("Худшее")}</Th>
            <Th className="hidden text-right sm:table-cell">{t("Порог")}</Th>
            <Th className="hidden text-right md:table-cell">{t("Сырое значение")}</Th>
          </tr>
        }
        rows={
          <>
            {smart.map((s) => {
              const st = SMART_STATUS[s.status] ?? SMART_STATUS.ok;
              // столбца «Состояние» больше нет: проблемная строка помечается цветной
              // полосой слева, проблемное значение — цветом; вся строка не красится
              const stripe = st.variant === "warning" ? "var(--warning)" : st.variant === "danger" ? "var(--destructive)" : null;
              const info = SMART_ATTR_INFO[s.attrId];
              return (
                <tr
                  key={s.attrId}
                  className="border-t border-border transition-colors hover:bg-accent/40 odd:bg-muted/20"
                  style={stripe ? { boxShadow: `inset 3px 0 0 ${stripe}` } : undefined}
                  id={`smart-row-${s.attrId}`}
                  data-status={s.status}
                >
                  <td className="whitespace-nowrap px-2 py-1.5">
                    <span className="inline-flex h-5 min-w-7 items-center justify-center rounded bg-muted px-1 font-mono text-[10px] text-muted-foreground">{String(s.attrId).padStart(2, "0")}</span>
                  </td>
                  <td className="px-2 py-1.5">
                    <CustomTooltip
                      content={[
                        info ?? s.name,
                        st.variant !== "success" ? SMART_STATUS_INFO[st.variant] : null,
                        st.variant !== "success"
                          ? t("Сейчас: значение {v1}, худшее {v2}, порог {v3}.", { v1: s.value, v2: s.worst, v3: s.threshold })
                          : null,
                      ].filter(Boolean).join(" ")}
                    >
                      <span
                        // имя проблемного атрибута красится в цвет проблемы (по просьбе пользователя)
                        className={cn("cursor-help whitespace-normal break-words", st.variant !== "success" && toneText[st.variant])}
                      >
                        {s.name}
                      </span>
                    </CustomTooltip>
                  </td>
                  <td className={cn("whitespace-nowrap px-2 py-1.5 text-right font-mono text-xs tabular-nums", st.variant !== "success" && toneText[st.variant])}>{s.value}</td>
                  <td className="whitespace-nowrap px-2 py-1.5 text-right font-mono text-xs tabular-nums text-muted-foreground">{s.worst}</td>
                  <td className="hidden whitespace-nowrap px-2 py-1.5 text-right font-mono text-xs tabular-nums text-muted-foreground sm:table-cell">{s.threshold}</td>
                  <td className="hidden whitespace-nowrap px-2 py-1.5 text-right font-mono text-xs tabular-nums text-muted-foreground sm:table-cell">{s.raw}</td>
                </tr>
              );
            })}
          </>
        }
      />
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-muted-foreground" id="smart-legend">
        <span>{t("Норма")}</span>
        <span className="text-warning">{t("Требует внимания")}</span>
        <span className="text-destructive">{t("Критично")}</span>
        <span>{t("Порог 0 — атрибут не считается диагностическим")}</span>
      </div>
    </Panel>
  );
});

// ─────────────── Общая плашка «SMART недоступен» (сеть / нет прав драйвера) ───────────────

export function SmartUnavailableBox({ id, tone, icon, title, hintId, hint, body }: { id: string; tone: "teal" | "success"; icon: React.ReactNode; title: string; hintId: string; hint: string; body: React.ReactNode }) {
  return (
    <div className={cn("rounded-xl border border-dashed border-border bg-muted/30 p-4", tone === "teal" && "border-teal-500/25")} id={id}>
      <div className="flex items-start gap-3">
        <div className={cn("flex h-9 w-9 shrink-0 items-center justify-center rounded-lg", tone === "teal" ? "bg-teal-500/10" : "bg-success/10")}>
          {icon}
        </div>
        <div className="min-w-0 space-y-1">
          <div className="flex items-center gap-2 text-sm font-medium">
            {title}{" "}{" "}<InfoHint id={hintId} content={hint} />
          </div>
          <p className="text-xs leading-relaxed text-muted-foreground">{body}</p>
        </div>
      </div>
    </div>
  );
}
