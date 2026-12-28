import { Check, Loader2, RefreshCw } from "lucide-react";
import { motion } from "motion/react";
import { useCallback, useEffect, useState, type FormEvent } from "react";

import { CardIconButton, GlassCard, PillButton, SelectField, SwitchField, TextField } from "../components/controls";
import { CARD_CONTENT, SETTINGS_CARD_LAYOUT_ID } from "../components/motion";
import { useI18n } from "../i18n";
import { api, describeError } from "../lib/api";
import { DEFAULT_ACCENT, normalizeHex, withAlpha } from "../lib/color";
import { useAppearance } from "../state/AppearanceContext";
import { useConfig } from "../state/ConfigContext";
import type { Locale, OpStatus } from "../types";

/** Languages name themselves. */
const LOCALES: { name: Locale; label: string }[] = [
  { name: "zh-CN", label: "简体中文" },
  { name: "en", label: "English" },
];

const DEFAULT_HOST = "127.0.0.1";
const DEFAULT_PORT = 1080;

/** Application-wide settings: language, proxy listener and access, accent color. */
export function SettingsView() {
  const { config, saveSettings } = useConfig();
  const { t, locale, setLocale } = useI18n();
  const { ink } = useAppearance();
  const settings = config?.settings;
  const [host, setHost] = useState(settings?.socks5Host ?? DEFAULT_HOST);
  const [port, setPort] = useState(String(settings?.socks5Port ?? DEFAULT_PORT));
  const [proxyUser, setProxyUser] = useState(settings?.socks5User ?? "");
  const [proxyPassword, setProxyPassword] = useState(settings?.socks5Password ?? "");
  const [closeToTray, setCloseToTray] = useState(settings?.closeToTray ?? true);
  const [accent, setAccent] = useState(normalizeHex(settings?.accentColor, DEFAULT_ACCENT));
  const [op, setOp] = useState<OpStatus | null>(null);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const checkOp = useCallback(() => {
    setOp(null);
    void api
      .opStatus()
      .then(setOp)
      .catch(() => setOp({ installed: false }));
  }, []);

  useEffect(() => {
    checkOp();
  }, [checkOp]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setSaving(true);
    setError(null);
    setSaved(false);
    // The backend rejects a pair of which only one side is set.
    const credentials =
      proxyUser.trim() && proxyPassword
        ? { socks5User: proxyUser.trim(), socks5Password: proxyPassword }
        : {};
    try {
      await saveSettings({
        language: locale,
        socks5Host: host,
        socks5Port: Number(port),
        accentColor: accent,
        closeToTray,
        ...credentials,
      });
      setSaved(true);
      window.setTimeout(() => setSaved(false), 2000);
    } catch (error) {
      setError(describeError(error));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      {/* The card is the settings button opened up, and closes back into it. */}
      <GlassCard
        layoutId={SETTINGS_CARD_LAYOUT_ID}
        className="flex min-h-0 flex-1 flex-col px-8 pt-6 pb-8"
      >
        {/* Everything in the card arrives once the card has mostly opened. */}
        <motion.form
          onSubmit={(event) => void submit(event)}
          className="flex min-h-0 flex-1 flex-col gap-4"
          {...CARD_CONTENT}
        >
          {/* Free space on every side keeps the focus ring of the inputs whole;
              the negative margins leave the content where it was. */}
          <div className="-mx-3 -mt-1 flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto px-3 pt-1 pb-2">
            <SelectField
              label={t("settings.language")}
              value={locale}
              options={LOCALES.map((entry) => ({ name: entry.name, label: entry.label }))}
              onChange={(value) => setLocale(value as Locale)}
            />

            <section className="flex flex-col gap-4" style={{ borderTop: `1px solid ${withAlpha(ink, 0.14)}`, paddingTop: 16 }}>
              <h3 className="text-sm">{t("settings.proxy")}</h3>
              <div className="flex items-end gap-3">
                <TextField
                  className="flex-1"
                  label={t("settings.host")}
                  value={host}
                  spellCheck={false}
                  onChange={(event) => setHost(event.target.value)}
                />
                <TextField
                  className="w-28"
                  label={t("settings.port")}
                  type="number"
                  min={1}
                  max={65535}
                  value={port}
                  onChange={(event) => setPort(event.target.value)}
                />
              </div>
              <div className="flex flex-col gap-4" style={{ borderTop: `1px solid ${withAlpha(ink, 0.14)}`, paddingTop: 16 }}>
                <h3 className="text-sm">{t("settings.proxyAuth")}</h3>
                <TextField
                  label={t("field.username")}
                  value={proxyUser}
                  autoComplete="off"
                  onChange={(event) => setProxyUser(event.target.value)}
                />
                <TextField
                  label={t("field.password")}
                  type="password"
                  value={proxyPassword}
                  autoComplete="new-password"
                  onChange={(event) => setProxyPassword(event.target.value)}
                />
                <p className="text-xs leading-relaxed opacity-70">{t("settings.proxyAuthHint")}</p>
              </div>
            </section>

            <label
              className="flex items-center justify-between gap-3"
              style={{ borderTop: `1px solid ${withAlpha(ink, 0.14)}`, paddingTop: 16 }}
            >
              <span className="text-sm">{t("settings.accentColor")}</span>
              <span
                className="relative size-9 overflow-hidden rounded-full ring-1 ring-black/10 transition active:scale-95"
                style={{ backgroundColor: accent }}
              >
                <input
                  type="color"
                  value={accent}
                  aria-label={t("settings.accentColor")}
                  onChange={(event) => setAccent(event.target.value)}
                  className="absolute inset-0 size-full cursor-pointer opacity-0"
                />
              </span>
            </label>

            <section
              style={{ borderTop: `1px solid ${withAlpha(ink, 0.14)}`, paddingTop: 16 }}
            >
              <SwitchField
                label={t("settings.closeToTray")}
                hint={t("settings.closeToTrayHint")}
                checked={closeToTray}
                onChange={setCloseToTray}
              />
            </section>

            <section
              className="flex items-start justify-between gap-3"
              style={{ borderTop: `1px solid ${withAlpha(ink, 0.14)}`, paddingTop: 16 }}
            >
              <div className="flex min-w-0 flex-col gap-1">
                <h3 className="text-sm">{t("settings.op")}</h3>
                {op === null ? (
                  <Loader2 className="size-5 animate-spin opacity-70" aria-hidden />
                ) : op.installed ? (
                  <p className="text-sm opacity-80">
                    {t("settings.opInstalled", { version: op.version ?? "?" })}
                  </p>
                ) : (
                  <p
                    className="text-sm leading-relaxed"
                    style={{ color: ink === "#FFFFFF" ? "#FFCDD2" : "#B3261E" }}
                  >
                    {t("settings.opMissing")}
                  </p>
                )}
              </div>
              <CardIconButton label={t("common.retry")} onClick={checkOp} className="size-10">
                <RefreshCw className="size-4" aria-hidden />
              </CardIconButton>
            </section>
          </div>

          {error && (
            <p
              role="alert"
              className="text-sm leading-relaxed"
              style={{ color: ink === "#FFFFFF" ? "#FFCDD2" : "#B3261E" }}
            >
              {t("error.save", { detail: error })}
            </p>
          )}
          <div className="flex shrink-0 flex-col gap-2 pt-1">
            <PillButton type="submit" busy={saving}>
              {saved && <Check className="size-5" aria-hidden />}
              {saved ? t("settings.saved") : t("common.save")}
            </PillButton>
          </div>
        </motion.form>
      </GlassCard>
    </div>
  );
}
