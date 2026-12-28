import { useCallback, useEffect } from "react";
import { AnimatePresence, MotionConfig, motion } from "motion/react";

import { Backdrop, BrandTitle } from "./components/Backdrop";
import { LoadError, LogPanel } from "./components/LogPanel";
import { TopBar } from "./components/controls";
import { detectLocale, I18nProvider, useI18n, type MessageKey } from "./i18n";
import { api } from "./lib/api";
import { cx } from "./lib/cx";
import { AppearanceProvider, type Appearance } from "./state/AppearanceContext";
import { ConfigProvider, useConfig } from "./state/ConfigContext";
import { NavigationProvider, useNavigation, type View } from "./state/NavigationContext";
import { useVpn, VpnProvider } from "./state/VpnContext";
import type { AppConfig, Locale, Profile } from "./types";
import { HomeView } from "./views/HomeView";
import { ProfileEditView } from "./views/ProfileEditView";
import { ProfileView } from "./views/ProfileView";
import { SettingsView } from "./views/SettingsView";

export default function App() {
  return (
    // With the system set to reduce motion, cards fade between their forms
    // instead of opening and closing.
    <MotionConfig reducedMotion="user">
      <ConfigProvider>
        <Shell />
      </ConfigProvider>
    </MotionConfig>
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
      <TrayTextSync />
      <VpnProvider>
        <NavigationProvider>
          <ConnectionFocus />
          <Screen />
        </NavigationProvider>
      </VpnProvider>
    </I18nProvider>
  );
}

/** Hands the tray menu its wording, again whenever the language changes. */
function TrayTextSync() {
  const { t } = useI18n();
  useEffect(() => {
    // Without a tray icon the backend keeps the text to itself; nothing here waits on it.
    void api
      .setTrayText({
        show: t("tray.show"),
        disconnect: t("profile.disconnect"),
        cancel: t("common.cancel"),
        quit: t("tray.quit"),
      })
      .catch(() => undefined);
  }, [t]);
  return null;
}

/**
 * Opens the screen of the profile the connection is about: when a connection
 * starts, which is how the window follows one begun from the tray menu, and
 * again when the gateway asks for input.
 */
function ConnectionFocus() {
  const { state, authForm } = useVpn();
  const { navigate } = useNavigation();
  const profileId = authForm
    ? state?.profileId
    : state?.phase === "connecting"
      ? state.profileId
      : undefined;

  // Only a change of that profile navigates, so that a screen the user moves
  // to meanwhile is left alone. `navigate` is read as of the render that
  // brings the new target.
  useEffect(() => {
    if (profileId) navigate({ name: "profile", profileId });
  }, [profileId]);
  return null;
}

/** The frame every screen shares: backdrop, panel on the left, and on the right the log where there is one. */
function Screen() {
  const { view } = useNavigation();
  const { config, loadError } = useConfig();
  const { t } = useI18n();
  const title = screenTitle(view, config, t);
  const settings = view.name === "settings";
  // The log follows a stored profile's connection; the home, settings and new-profile screens have none.
  const showsLog = view.name === "profile" || (view.name === "edit" && !isNewProfile(view, config));

  return (
    <AppearanceProvider
      profile={profileFor(view, config)}
      backdrop={backdropFor(view, config)}
    >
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
          {loadError ? (
            <LoadError />
          ) : config ? (
            // A screen that is left stays where it was, out of the flow and
            // inert, until everything in it has finished leaving. The shell
            // itself fades nothing: a card shared with the arriving screen
            // crosses over inside it and has to stay opaque on both sides.
            <AnimatePresence mode="popLayout" initial={false}>
              <motion.div key={viewKey(view)} className="flex min-h-0 flex-1 flex-col">
                {screenFor(view)}
              </motion.div>
            </AnimatePresence>
          ) : null}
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

/**
 * Tells the screens apart for the presence around them, and one profile's
 * screens from another's.
 */
function viewKey(view: View): string {
  switch (view.name) {
    case "home":
      return "home";
    case "profile":
      return `profile:${view.profileId}`;
    case "edit":
      return `edit:${view.profileId ?? ""}`;
    case "settings":
      return "settings";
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

/** Whether the screen edits a profile that is not stored yet: the editor opens with an id before the first save. */
function isNewProfile(view: View, config: AppConfig | null): boolean {
  return view.name === "edit" && !config?.profile.some((entry) => entry.id === view.profileId);
}

/** The backdrop follows the profile on screen; screens without one show a shape of the application's instead. */
function backdropFor(view: View, config: AppConfig | null): Appearance["backdrop"] {
  if (view.name === "home") return "bars";
  if (view.name === "settings") return "gear";
  // A stored profile keeps its own.
  if (isNewProfile(view, config)) return "plus";
  return "profile";
}

/** The profile whose colors the screen uses; the home and settings screens use none. */
function profileFor(view: View, config: AppConfig | null): Profile | undefined {
  if (!config || view.name === "home" || view.name === "settings") return undefined;
  return config.profile.find((entry) => entry.id === view.profileId);
}
