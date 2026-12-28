//! Per-profile colors and images, resolved once and read through context.
//! Wrap any subtree in `<AppearanceProvider profile={...}>`; nested
//! components call `useAppearance()` instead of receiving colors as props.

import { createContext, useContext, useMemo, type ReactNode } from "react";

import { DEFAULT_ACCENT, DEFAULT_CARD, inkOn, luminance, normalizeHex } from "../lib/color";
import type { Profile } from "../types";

import { useConfig } from "./ConfigContext";

export interface Appearance {
  /** The profile the colors come from, `null` for the shared default. */
  profile: Profile | null;
  /** Color of buttons and other accents. */
  themeColor: string;
  /// The application-wide accent color, for controls that belong to no profile.
  accentColor: string;
  /** Card background as `#RRGGBB`. */
  cardColor: string;
  /** Text color that stays readable on the card. */
  ink: string;
  /** Text color for the area behind the cards. */
  backdropInk: string;
  /** What lies behind the cards: the profile's own setting, or one of the application's shapes. */
  backdrop: "profile" | "bars" | "gear" | "plus";
  backdropUrl: string | null;
  logoUrl: string | null;
}

const AppearanceContext = createContext<Appearance | null>(null);

// Luminance below which the area behind the cards counts as dark.
const DARK = 0.35;
const LIGHT_INK = "#FFFFFF";
const DARK_INK = "#1A1A1A";

export function AppearanceProvider({
  profile,
  backdrop = "profile",
  children,
}: {
  profile?: Profile;
  /** What lies behind: the profile's photo or color, or one of the application's shapes. */
  backdrop?: Appearance["backdrop"];
  children: ReactNode;
}) {
  const { config, imageUrl } = useConfig();

  const appearance = useMemo<Appearance>(() => {
    const accent = normalizeHex(config?.settings.accentColor, DEFAULT_ACCENT);
    const cardColor = normalizeHex(profile?.backgroundColor, DEFAULT_CARD);
    const backdropUrl = backdrop === "profile" ? imageUrl(profile?.backgroundImage) : null;
    // A photo is dimmed by the backdrop and the application's shapes are on a dark ground,
    // so text on either is always light.
    const dark = backdrop !== "profile" || backdropUrl !== null || luminance(cardColor) < DARK;
    return {
      profile: profile ?? null,
      themeColor: normalizeHex(profile?.themeColor, accent),
      accentColor: accent,
      cardColor,
      ink: inkOn(cardColor),
      backdropInk: dark ? LIGHT_INK : DARK_INK,
      backdrop: backdrop ?? "profile",
      backdropUrl,
      logoUrl: imageUrl(profile?.logo),
    };
  }, [backdrop, config, imageUrl, profile]);

  return <AppearanceContext.Provider value={appearance}>{children}</AppearanceContext.Provider>;
}

export function useAppearance(): Appearance {
  const value = useContext(AppearanceContext);
  if (!value) throw new Error("useAppearance must be used inside <AppearanceProvider>");
  return value;
}
