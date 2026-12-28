//! A shape as a plain filled outline that slides in from beyond the right
//! edge and then stays still. Shown in place of the points where WebGL is
//! unavailable: a change of shape cross-fades instead of flying.

import { AnimatePresence, motion, useReducedMotion } from "motion/react";

import { ground, patternStyle, type PointShape } from "../lib/pointShape";
import { useAppearance } from "../state/AppearanceContext";

/** Seconds the shape takes to arrive, and to fade out when another replaces it. */
const ARRIVAL = 1.2;
const FADE = 0.5;

export function ShapeBackdrop({ shape }: { shape: PointShape }) {
  const { accentColor } = useAppearance();
  const still = useReducedMotion() ?? false;
  const { near, far } = ground(accentColor);
  return (
    <div
      aria-hidden
      className="absolute inset-0 overflow-hidden"
      style={{ background: `linear-gradient(135deg, ${near}, ${far})` }}
    >
      <AnimatePresence initial={false}>
        <motion.div
          key={shape.path}
          style={patternStyle(shape)}
          initial={{ opacity: 0, x: still ? 0 : "35%" }}
          animate={{ opacity: 1, x: 0 }}
          exit={{ opacity: 0 }}
          transition={{ opacity: { duration: FADE }, x: { type: "spring", visualDuration: ARRIVAL, bounce: 0.2 } }}
        >
          <motion.svg
            className="h-full w-full"
            viewBox={`0 0 ${shape.width} ${shape.height}`}
            style={{ originX: 0.5, originY: 0.5 }}
            animate={still || shape.spin === 0 ? undefined : { rotate: 360 }}
            transition={{ duration: (Math.PI * 2) / shape.spin, ease: "linear", repeat: Infinity }}
          >
            <path d={shape.path} fill={accentColor} fillRule={shape.fillRule ?? "evenodd"} />
          </motion.svg>
        </motion.div>
      </AnimatePresence>
    </div>
  );
}
