import { useLayoutEffect, useRef, useState } from "react";
import { motion } from "motion/react";

import { CARD_LAYOUT } from "./motion";
import { useI18n } from "../i18n";
import { cx } from "../lib/cx";
import { withAlpha } from "../lib/color";
import { useAppearance } from "../state/AppearanceContext";

/// Images at least this many times wider than tall already carry the name.
const LOCKUP_RATIO = 2.5;

/// Whether an image of the given size is a name-bearing lockup.
function isLockup(width: number, height: number): boolean {
  return height > 0 && width / height >= LOCKUP_RATIO;
}

/**
 * The profile's logo and names. Colors come from the surrounding appearance,
 * so the same component serves the list and the detail card.
 *
 * A wide logo is a complete emblem-plus-name image and is shown on its own,
 * as in the design file. A roughly square one is an emblem, and the name is
 * set next to it.
 */
export function ProfileHeading({
  title,
  subtitle,
  compact = false,
  layoutId,
}: {
  title: string;
  subtitle?: string;
  compact?: boolean;
  /**
   * Derives the ids the logo and the names share between the list card and
   * the detail card. Each then moves and scales on its own instead of
   * stretching with the card, which changes height several times over.
   */
  layoutId?: string;
}) {
  const { logoUrl, ink } = useAppearance();
  const logoId = layoutId ? `${layoutId}-logo` : undefined;
  const namesId = layoutId ? `${layoutId}-names` : undefined;
  // `null` until the image dimensions are known.
  const [wide, setWide] = useState<boolean | null>(null);
  const image = useRef<HTMLImageElement>(null);

  // An image served from the cache can be complete before `load` would fire,
  // so inspect it on mount and only wait for the event otherwise.
  useLayoutEffect(() => {
    const element = image.current;
    if (logoUrl && element?.complete && element.naturalWidth > 0) {
      setWide(isLockup(element.naturalWidth, element.naturalHeight));
    } else {
      setWide(null);
    }
  }, [logoUrl]);

  const showText = !logoUrl || wide === false;

  return (
    <div className={cx("flex min-w-0 items-center", compact ? "gap-3" : "gap-2")}>
      {logoUrl ? (
        <motion.img
          ref={image}
          src={logoUrl}
          alt=""
          layoutId={logoId}
          transition={{ layout: CARD_LAYOUT }}
          // Hidden until it is known whether the name has to be set next to it.
          className={cx(
            "shrink-0 object-contain",
            compact ? "h-10" : "h-[57px]",
            wide === null && "invisible",
          )}
          onLoad={(event) => {
            const { naturalWidth, naturalHeight } = event.currentTarget;
            setWide(isLockup(naturalWidth, naturalHeight));
          }}
        />
      ) : (
        <motion.span
          aria-hidden
          layoutId={logoId}
          transition={{ layout: CARD_LAYOUT }}
          className={cx(
            "flex shrink-0 items-center justify-center rounded-xl font-serif font-semibold",
            compact ? "size-10 text-lg" : "size-12 text-2xl",
          )}
          style={{ backgroundColor: withAlpha(ink, 0.12), color: ink }}
        >
          {Array.from(title)[0] ?? "?"}
        </motion.span>
      )}
      {showText && (
        <motion.div layoutId={namesId} transition={{ layout: CARD_LAYOUT }} className="min-w-0">
          {/* The full name stays readable; only the subtitle of a list card is cut short. */}
          <div
            className={cx(
              "font-serif font-semibold leading-tight tracking-wide",
              compact ? "truncate text-lg" : "text-2xl break-words",
            )}
          >
            {title}
          </div>
          {subtitle && (
            <div
              className={cx(
                "font-bold tracking-[0.18em] uppercase opacity-80",
                compact ? "mt-0.5 truncate text-[10px]" : "mt-1 text-[11px] leading-snug break-words",
              )}
            >
              {subtitle}
            </div>
          )}
        </motion.div>
      )}
    </div>
  );
}

/** Read-only display of the gateway, shaped like an input. */
export function GatewayField({
  gateway,
  dimmed = false,
  className,
}: {
  gateway: string;
  dimmed?: boolean;
  className?: string;
}) {
  const { t } = useI18n();
  return (
    <label className={cx("flex min-w-0 flex-col gap-1", dimmed && "opacity-60", className)}>
      <span className="text-sm">{t("profile.gateway")}</span>
      <span
        className="flex h-10 w-full items-center rounded-2xl bg-white px-3 text-sm text-neutral-950 shadow-raised ring-1 ring-black/5"
        style={{ color: "#171717" }}
      >
        <span className="truncate">{gateway}</span>
      </span>
    </label>
  );
}
