//! A small i18n built on context: two dictionaries, `{name}` placeholders,
//! and a type check that keeps both dictionaries in sync.

import { createContext, useCallback, useContext, useMemo, type ReactNode } from "react";

import type { Locale, Message } from "../types";
import { en } from "./en";
import { zhCN, type MessageKey } from "./zh-CN";

export type { Locale, MessageKey };

const DICTIONARIES: Record<Locale, Record<MessageKey, string>> = { "zh-CN": zhCN, en };

/** Language to start with when the user has not chosen one. */
export function detectLocale(): Locale {
  return navigator.language.toLowerCase().startsWith("zh") ? "zh-CN" : "en";
}

function format(template: string, args?: Record<string, string>): string {
  if (!args) return template;
  return template.replace(/\{(\w+)\}/g, (placeholder, name: string) => args[name] ?? placeholder);
}

interface I18n {
  locale: Locale;
  setLocale: (locale: Locale) => void;
  /** Translates a key known at build time. */
  t: (key: MessageKey, args?: Record<string, string>) => string;
  /** Translates a key that arrived from the backend. Unknown keys are shown as is. */
  message: (message: Message) => string;
}

const I18nContext = createContext<I18n | null>(null);

export function I18nProvider({
  locale,
  onLocaleChange,
  children,
}: {
  locale: Locale;
  onLocaleChange: (locale: Locale) => void;
  children: ReactNode;
}) {
  const translate = useCallback(
    (key: string, args?: Record<string, string>) =>
      format(DICTIONARIES[locale][key as MessageKey] ?? key, args),
    [locale],
  );

  const value = useMemo<I18n>(
    () => ({
      locale,
      setLocale: onLocaleChange,
      t: translate,
      message: (message) => translate(message.key, message.args),
    }),
    [locale, onLocaleChange, translate],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18n {
  const value = useContext(I18nContext);
  if (!value) throw new Error("useI18n must be used inside <I18nProvider>");
  return value;
}
