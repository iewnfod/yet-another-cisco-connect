//! Color helpers behind the per-profile appearance.

/** Default card color and the two text colors. */
export const DEFAULT_CARD = "#FFFFFF";
export const DEFAULT_ACCENT = "#1A73E8";
const INK_DARK = "#1A1A1A";
const INK_LIGHT = "#FFFFFF";

/** Accepts `#RGB`, `#RRGGBB` and `RRGGBB`; returns `#RRGGBB` or the fallback. */
export function normalizeHex(input: string | undefined, fallback: string): string {
  const text = input?.trim().replace(/^#/, "") ?? "";
  if (/^[0-9a-f]{3}$/i.test(text)) {
    return `#${text.split("").map((digit) => digit + digit).join("")}`.toUpperCase();
  }
  if (/^[0-9a-f]{6}$/i.test(text)) {
    return `#${text.toUpperCase()}`;
  }
  return fallback;
}

/** sRGB relative luminance, WCAG definition. */
export function luminance(hex: string): number {
  const channels = [1, 3, 5].map((offset) => {
    const channel = Number.parseInt(hex.slice(offset, offset + 2), 16) / 255;
    return channel <= 0.03928 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
}

/** Dark text on light colors, white text on dark ones. */
export function inkOn(hex: string): string {
  return luminance(hex) > 0.4 ? INK_DARK : INK_LIGHT;
}

/**
 * Text on a themed button. The design sets it in white; only a theme color
 * so light that white would vanish falls back to dark text.
 */
export function inkOnAccent(hex: string): string {
  return luminance(hex) > 0.8 ? INK_DARK : INK_LIGHT;
}

/** The three channels of a `#RRGGBB` color, each from 0 to 255. */
export function channels(hex: string): [number, number, number] {
  return [1, 3, 5].map((offset) => Number.parseInt(hex.slice(offset, offset + 2), 16)) as [number, number, number];
}

/** A `#RRGGBB` color scaled towards black, as `#RRGGBB`. */
export function darkened(hex: string, factor: number): string {
  const [r, g, b] = channels(hex).map((value) => Math.round(value * factor));
  return `#${[r, g, b].map((value) => value.toString(16).padStart(2, "0")).join("")}`;
}

/** `rgba()` form of a color, for translucent cards. */
export function withAlpha(hex: string, alpha: number): string {
  const [r, g, b] = channels(hex);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}
