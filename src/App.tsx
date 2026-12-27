import { useCallback } from "react";

import { Backdrop, BrandTitle } from "./components/Backdrop";
import { LoadError, LogPanel } from "./components/LogPanel";
import { TopBar } from "./components/controls";
import { detectLocale, I18nProvider, useI18n, type MessageKey } from "./i18n";
import { cx } from "./lib/cx";
import { AppearanceProvider, type Appearance } from "./state/AppearanceContext";
import { ConfigProvider, useConfig } from "./state/ConfigContext";
import { NavigationProvider, useNavigation, type View } from "./state/NavigationContext";
import { VpnProvider } from "./state/VpnContext";
import type { AppConfig, Locale, Profile } from "./types";
import { HomeView } from "./views/HomeView";
import { ProfileEditView } from "./views/ProfileEditView";
import { ProfileView } from "./views/ProfileView";
import { SettingsView } from "./views/SettingsView";

export default function App() {
  return (
    <ConfigProvider>
      <Shell />
    </ConfigProvider>
  );
}

/** Picks the language, then wires the providers that depend on it. */
function Shell() {
  const { config, saveSettings } = useConfig();
  const locale: Locale = config?.settings.language ?? detectLocale();

  // Switching the language is applied at once and stored right away.
  const setLocale = useCallback(
    (next: Locale) => {
      if (!config) return;
      void saveSettings({ ...config.settings, language: next });
    },
    [config, saveSettings],
  );

  return (
    <I18nProvider locale={locale} onLocaleChange={setLocale}>
      <VpnProvider>
        <NavigationProvider>
          <Screen />
        </NavigationProvider>
      </VpnProvider>
    </I18nProvider>
  );
}

/** The frame every screen shares: backdrop, panel on the left, and on the right the log where there is one. */
function Screen() {
  const { view } = useNavigation();
  const { config, loadError } = useConfig();
  const { t } = useI18n();
  const title = screenTitle(view, config, t);
  const settings = view.name === "settings";
  // The log follows a profile's connection; the home and settings screens have none.
  const showsLog = view.name === "profile" || view.name === "edit";

  return (
    <AppearanceProvider profile={profileFor(view, config)} backdrop={backdropFor(view)}>
      <div className="relative flex h-dvh min-h-0 w-full flex-col overflow-hidden md:flex-row">
        <Backdrop />
        {/* Narrow windows stack the panel above the log; wide ones split left
            and right. The card is 344px wide in a 775px window, as designed,
            and grows with the window up to 440px (402 and 498 include the
            panel's own margins). A narrow column next to it holds the action
            buttons. */}
        {/* Narrow windows stack the panel above the log; wide ones split left
            and right. The card is 344px wide in a 775px window, as designed,
            and grows with the window up to 440px (394 and 490 include the
            panel's own margins). A narrow column next to it holds the action
            buttons, 8px away from the card. */}
        <main
          className={cx(
            "relative z-10 flex min-h-0 flex-1 flex-col gap-4 p-5 md:min-w-[394px] md:pt-[46px] md:pr-1 md:pb-[46px] md:pl-[46px]",
            // The settings form has more in it than a profile card, so from 1024px the
            // panel takes two shares of the width against the side's one, up to a wider cap.
            settings ? "md:max-w-[640px] lg:grow-2" : "md:max-w-[490px]",
          )}
        >
          {/* On narrow windows the buttons sit on top of the panel. */}
          <div className="md:hidden">
            <TopBar title={title} />
          </div>
          {loadError ? <LoadError /> : config ? screenFor(view) : null}
        </main>
        {/* On wide windows they form a column beside the card. Its last button
            is centred on the "new profile" button, which is 40px high and
            ends 46px above the bottom, hence 46 + 2. */}
        <div className="relative z-10 hidden w-[44px] shrink-0 flex-col items-center justify-end gap-2 pb-[48px] md:flex">
          <TopBar column />
        </div>
        <aside className="pointer-events-none relative z-10 flex min-h-0 shrink-0 flex-col justify-end gap-3 px-5 pt-1 pb-6 md:flex-1 md:justify-between md:pt-[46px] md:pr-[55px] md:pb-12 md:pl-6">
          <BrandTitle />
          {showsLog && <LogPanel />}
        </aside>
      </div>
    </AppearanceProvider>
  );
}

/** Name of the current screen, where it has one. */
function screenTitle(
  view: View,
  config: AppConfig | null,
  t: (key: MessageKey) => string,
): string | undefined {
  switch (view.name) {
    case "settings":
      return t("settings.title");
    case "edit":
      return config?.profile.some((entry) => entry.id === view.profileId)
        ? t("edit.editTitle")
        : t("edit.newTitle");
    default:
      return undefined;
  }
}

function screenFor(view: View) {
  switch (view.name) {
    case "home":
      return <HomeView />;
    case "profile":
      return <ProfileView />;
    case "edit":
      return <ProfileEditView />;
    case "settings":
      return <SettingsView />;
  }
}

/** The backdrop follows the profile on screen; the home and settings screens show a shape of the application's instead. */
function backdropFor(view: View): Appearance["backdrop"] {
  if (view.name === "home") return "bars";
  if (view.name === "settings") return "gear";
  return "profile";
}

/** The profile whose colors the screen uses; the home and settings screens use none. */
function profileFor(view: View, config: AppConfig | null): Profile | undefined {
  if (!config || view.name === "home" || view.name === "settings") return undefined;
  return config.profile.find((entry) => entry.id === view.profileId);
}
