import { useCallback, useState } from "react";
import { AnimatePresence, motion } from "motion/react";

import { useI18n } from "../i18n";
import { bars } from "../lib/ciscoBars";
import { gear } from "../lib/gear";
import { plus } from "../lib/plus";
import type { PointShape } from "../lib/pointShape";
import type { Appearance } from "../state/AppearanceContext";
import { useAppearance } from "../state/AppearanceContext";

import { ParticleBackdrop } from "./ParticleBackdrop";
import { ShapeBackdrop } from "./ShapeBackdrop";

/** Seconds one backdrop takes to replace another. */
const FADE = 0.35;

/** The shape shown behind a screen that has no profile of its own. */
const SHAPES: Record<Exclude<Appearance["backdrop"], "profile">, PointShape> = { bars, gear, plus };

/**
 * Full-window background, always behind everything else. The home screen, the
 * settings screen and the new-profile screen show one of the application's
 * shapes; every other screen shows the profile's photo, or a gradient of its
 * card color. Changing between a shape and a photo cross-fades. All shapes
 * share one layer, so that the points fly from one to the other instead of
 * starting over.
 *
 * A photo is covered by the `.veil` tint, which keeps it clear behind the
 * card and darkens the area where text is shown.
 */
export function Backdrop() {
  const { backdrop, backdropUrl, cardColor } = useAppearance();
  // The shape is drawn as points where WebGL is available, as a filled outline otherwise.
  const [particles, setParticles] = useState(true);
  const noParticles = useCallback(() => setParticles(false), []);
  const fade = {
    initial: { opacity: 0 },
    animate: { opacity: 1 },
    exit: { opacity: 0 },
    transition: { duration: FADE },
  };
  return (
    <AnimatePresence initial={false}>
      {backdrop !== "profile" ? (
        <motion.div key="shape" aria-hidden className="absolute inset-0 overflow-hidden" {...fade}>
          {particles ? (
            <ParticleBackdrop shape={SHAPES[backdrop]} onUnavailable={noParticles} />
          ) : (
            <ShapeBackdrop shape={SHAPES[backdrop]} />
          )}
        </motion.div>
      ) : (
        <motion.div
          key="profile"
          aria-hidden
          className="absolute inset-0 overflow-hidden bg-cover bg-center"
          style={{
            backgroundImage: backdropUrl
              ? `url("${backdropUrl}")`
              : `linear-gradient(160deg, ${cardColor}, color-mix(in srgb, ${cardColor} 78%, #000))`,
          }}
          {...fade}
        >
          {backdropUrl && <div className="veil absolute inset-0" />}
        </motion.div>
      )}
    </AnimatePresence>
  );
}

/** The hand-written application name. Only shown next to the panel, never above it. */
export function BrandTitle() {
  const { t } = useI18n();
  const { backdropInk } = useAppearance();
  return (
    <h1
      className="hidden text-right text-[46px] leading-[1.15] font-script select-none md:block"
      style={{ color: backdropInk }}
    >
      <span className="block">{t("app.name.line1")}</span>
      <span className="block">{t("app.name.line2")}</span>
    </h1>
  );
}
