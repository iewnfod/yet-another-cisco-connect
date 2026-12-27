//! Controls that take their colors from the surrounding appearance.
//!
//! Dimensions follow the design file: inputs and buttons are 40px high with a
//! 16px radius, text is 14px, and raised surfaces share one shadow
//! (offset 2, blur 4, black at 25%).

import {
  type ButtonHTMLAttributes,
  type CSSProperties,
  type InputHTMLAttributes,
  type ReactNode,
} from "react";
import { ArrowLeft, Loader2, Pencil, Settings } from "lucide-react";

import { Dropdown, type Choice } from "./Dropdown";
import { useI18n } from "../i18n";
import { cx } from "../lib/cx";
import { inkOnAccent, withAlpha } from "../lib/color";
import { useAppearance } from "../state/AppearanceContext";
import { useNavigation } from "../state/NavigationContext";

/// How much of the card color shows through a card.
export const CARD_OPACITY = 0.7;

/// Text and icons inside inputs and value boxes.
const INPUT_INK = "#171717";

/** The surface shared by inputs and value boxes. */
const FIELD_BASE =
  "h-10 w-full rounded-2xl px-3 text-sm shadow-raised ring-1 ring-black/5 outline-none transition focus:ring-2 focus:ring-black/25";

const fieldStyle = (): CSSProperties => ({
  backgroundColor: "#FFFFFF",
  color: INPUT_INK,
});

interface MaterialProps {
  /// Background color, usually translucent.
  tint: string;
  blur: "backdrop-blur-lg" | "backdrop-blur-xl";
  /// Shadow of the material, drawn by a layer of its own.
  shadow?: string;
  /// Extra classes for the tinted layer.
  tintClassName?: string;
}

/**
 * The material of cards and card-like buttons: the backdrop blurred and
 * tinted, with the shadow on top.
 *
 * The blur and the shadow are sibling layers inside the element, which only
 * has to be `relative isolate`. WebKit feeds an element's own shadow into
 * its backdrop blur, which turns the small shadow into a haze around the
 * edge; a shadow drawn by a separate layer above is not part of that input.
 *
 * Hover effects belong on the tinted layer (`tintClassName`), never on the
 * element around it: a filter on an ancestor makes that ancestor the root
 * of what descendants can blur, and the blur then sees nothing of the page.
 */
export function Material({ tint, blur, shadow, tintClassName }: MaterialProps) {
  return (
    <>
      <div
        aria-hidden
        className={cx(
          "absolute inset-0 -z-10 rounded-[inherit] transition duration-200",
          blur,
          tintClassName,
        )}
        style={{ backgroundColor: tint }}
      />
      {shadow && (
        <div aria-hidden className={cx("pointer-events-none absolute inset-0 rounded-[inherit]", shadow)} />
      )}
    </>
  );
}

/** A card in the profile's color. Padding is given by the caller. */
export function GlassCard({ children, className }: { children: ReactNode; className?: string }) {
  const { cardColor, ink } = useAppearance();
  return (
    <div className={cx("relative isolate rounded-2xl", className)} style={{ color: ink }}>
      <Material tint={withAlpha(cardColor, CARD_OPACITY)} blur="backdrop-blur-xl" shadow="shadow-raised" />
      {children}
    </div>
  );
}

interface PillButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  /** Shows a spinner and disables the button. */
  busy?: boolean;
  /** Lets the backdrop show through: 80% opaque, with the backdrop blurred. */
  translucent?: boolean;
  /** Uses the application-wide accent color instead of the profile's theme. */
  accent?: boolean;
}

/** The capsule button used for every primary action. */
export function PillButton({
  busy = false,
  translucent = false,
  accent = false,
  className,
  children,
  disabled,
  type = "button",
  ...rest
}: PillButtonProps) {
  const { themeColor, accentColor } = useAppearance();
  const color = accent ? accentColor : themeColor;
  return (
    <button
      {...rest}
      type={type}
      disabled={disabled || busy}
      className={cx(
        "inline-flex h-10 w-full shrink-0 items-center justify-center gap-2 rounded-full px-6",
        "text-sm font-normal transition duration-200 select-none",
        "active:scale-[0.98] disabled:cursor-not-allowed disabled:opacity-60",
        translucent && "relative isolate",
        className,
      )}
      style={{
        backgroundColor: translucent ? undefined : color,
        color: inkOnAccent(color),
      }}
    >
      {translucent && <Material tint={withAlpha(color, 0.8)} blur="backdrop-blur-lg" />}
      {busy && <Loader2 className="size-4 animate-spin" aria-hidden />}
      {children}
    </button>
  );
}

/**
 * A round button for icons that sit on the backdrop. It has the same material
 * as the cards, so it stays visible over any part of the photo.
 */
export function IconButton({
  label,
  onClick,
  children,
}: {
  label: string;
  onClick: () => void;
  children: ReactNode;
}) {
  const { cardColor, ink } = useAppearance();
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className="group relative isolate flex size-9 items-center justify-center rounded-full transition duration-200 active:scale-95 [&>svg]:size-4"
      style={{ color: ink }}
    >
      <Material
        tint={withAlpha(cardColor, CARD_OPACITY)}
        blur="backdrop-blur-xl"
        shadow="shadow-raised"
        tintClassName="group-hover:brightness-110"
      />
      {children}
    </button>
  );
}

interface SecondaryButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  busy?: boolean;
}

/**
 * The capsule button for actions next to a primary one. Same size and shape
 * as `PillButton`, but tinted with the card's text color instead of the
 * theme color.
 */
export function SecondaryButton({
  busy = false,
  className,
  children,
  disabled,
  type = "button",
  ...rest
}: SecondaryButtonProps) {
  const { ink } = useAppearance();
  return (
    <button
      {...rest}
      type={type}
      disabled={disabled || busy}
      className={cx(
        "inline-flex h-10 shrink-0 items-center justify-center gap-2 rounded-full px-6",
        "text-sm font-normal transition duration-200 select-none",
        "active:scale-[0.98] disabled:cursor-not-allowed disabled:opacity-60",
        className,
      )}
      style={{ backgroundColor: withAlpha(ink, 0.12), color: ink }}
    >
      {busy && <Loader2 className="size-4 animate-spin" aria-hidden />}
      {children}
    </button>
  );
}

/** A round button for icons that sit on a card. */
export function CardIconButton({
  label,
  onClick,
  className,
  children,
}: {
  label: string;
  onClick: () => void;
  className?: string;
  children: ReactNode;
}) {
  const { ink } = useAppearance();
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className={cx(
        "flex size-10 shrink-0 items-center justify-center rounded-full transition active:scale-95 [&>svg]:size-4",
        className,
      )}
      style={{ backgroundColor: withAlpha(ink, 0.12), color: ink }}
    >
      {children}
    </button>
  );
}

interface FieldLabelProps {
  label: string;
  dimmed?: boolean;
  /** A line of help text below the control. */
  hint?: string;
  /** Sizing of the whole field, for callers that place it in a row. */
  className?: string;
  children: ReactNode;
}

/** A label above its control, with optional help text below. */
function FieldLabel({ label, dimmed = false, hint, className, children }: FieldLabelProps) {
  return (
    <label className={cx("flex min-w-0 flex-col gap-1", dimmed && "opacity-60", className)}>
      <span className="text-sm">{label}</span>
      {children}
      {hint && <span className="text-xs leading-relaxed opacity-70">{hint}</span>}
    </label>
  );
}

interface TextFieldProps extends InputHTMLAttributes<HTMLInputElement> {
  label: string;
  dimmed?: boolean;
  hint?: string;
}

/** A labeled text input. `className` sizes the whole field, label included. */
export function TextField({ label, dimmed, hint, className, ...rest }: TextFieldProps) {
  return (
    <FieldLabel label={label} dimmed={dimmed} hint={hint} className={className}>
      <input
        {...rest}
        className={cx(FIELD_BASE, "placeholder:text-neutral-400 disabled:opacity-60")}
        style={fieldStyle()}
      />
    </FieldLabel>
  );
}

interface SelectFieldProps {
  label: string;
  value: string;
  options: Choice[];
  onChange: (value: string) => void;
  disabled?: boolean;
}

/** A labeled dropdown, drawn by the application rather than the WebView. */
export function SelectField({ label, value, options, onChange, disabled }: SelectFieldProps) {
  return (
    <FieldLabel label={label}>
      <Dropdown
        value={value}
        options={options}
        onChange={onChange}
        disabled={disabled}
        className={FIELD_BASE}
        style={fieldStyle()}
      />
    </FieldLabel>
  );
}

/**
 * Back, edit and settings buttons, whichever apply to the current screen.
 *
 * As a bar it runs along the top with the screen title; as a column it
 * stacks beside the card, bottom-aligned with it, without the title.
 */
export function TopBar({ title, column = false }: { title?: string; column?: boolean }) {
  const { t } = useI18n();
  const { view, navigate } = useNavigation();
  const { backdropInk } = useAppearance();
  const canGoBack = view.name !== "home";
  const profileId = view.name === "profile" ? view.profileId : undefined;
  const canOpenSettings = view.name === "home" || view.name === "profile";

  const back = canGoBack ? (
    <IconButton label={t("common.back")} onClick={() => navigate({ name: "home" })}>
      <ArrowLeft aria-hidden />
    </IconButton>
  ) : null;
  const edit = profileId ? (
    <IconButton label={t("common.edit")} onClick={() => navigate({ name: "edit", profileId })}>
      <Pencil aria-hidden />
    </IconButton>
  ) : null;
  const settings = canOpenSettings ? (
    <IconButton label={t("home.settings")} onClick={() => navigate({ name: "settings" })}>
      <Settings aria-hidden />
    </IconButton>
  ) : null;

  if (column) {
    return (
      <div className="pointer-events-auto flex flex-col gap-2">
        {back}
        {edit}
        {settings}
      </div>
    );
  }

  return (
    // Above content that scrolls underneath; clickable inside a pass-through area.
    <header className="pointer-events-auto relative z-10 flex min-h-9 items-center justify-between gap-2">
      <div className="flex min-w-0 items-center gap-2">
        {back}
        {title && (
          <h2 className="truncate text-base font-semibold" style={{ color: backdropInk }}>
            {title}
          </h2>
        )}
      </div>
      <div className="flex items-center gap-2">
        {edit}
        {settings}
      </div>
    </header>
  );
}
