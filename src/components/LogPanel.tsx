import { RefreshCw } from "lucide-react";

import { PillButton } from "./controls";
import { useI18n } from "../i18n";
import { cx } from "../lib/cx";
import { useAppearance } from "../state/AppearanceContext";
import { useConfig } from "../state/ConfigContext";
import { useVpn } from "../state/VpnContext";

/// Newest log lines kept on screen. Older ones scroll out; all stay in memory.
const VISIBLE = 6;

/** The log area in the lower right corner. Newest line at the bottom. */
export function LogPanel() {
  const { logs } = useVpn();
  const { message, t } = useI18n();
  const { backdropInk } = useAppearance();
  const visible = logs.slice(-VISIBLE);
  const offset = logs.length - visible.length;

  return (
    <div
      aria-live="polite"
      className="flex max-h-48 max-w-[30rem] flex-col items-end justify-end gap-1.5 overflow-hidden self-end text-right text-sm leading-snug"
      style={{ color: backdropInk }}
    >
      {visible.length === 0 && <p>{t("state.ready")}</p>}
      {visible.map((entry, index) => {
        const age = visible.length - 1 - index;
        return (
          <p
            key={offset + index}
            className={cx(
              "max-w-full break-words",
              age >= 4 && "opacity-55",
              age >= 2 && age < 4 && "opacity-80",
            )}
          >
            {message(entry)}
          </p>
        );
      })}
    </div>
  );
}

/** Shown when the configuration could not be read. */
export function LoadError() {
  const { loadError, refresh } = useConfig();
  const { t } = useI18n();
  const { backdropInk } = useAppearance();
  return (
    <div className="flex flex-1 flex-col items-start justify-center gap-4">
      <p role="alert" className="text-sm leading-relaxed" style={{ color: backdropInk }}>
        {loadError ? t("error.load", { detail: loadError }) : ""}
      </p>
      <div className="w-full max-w-60">
        <PillButton onClick={() => void refresh()}>
          <RefreshCw className="size-4" aria-hidden />
          {t("common.retry")}
        </PillButton>
      </div>
    </div>
  );
}
