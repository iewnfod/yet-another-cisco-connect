//! A gear like the settings icon, as a shape drawn with points.

import { extrude, type PointShape, type Section } from "./pointShape";

const TEETH = 8;
/** Radius over a tooth, between the teeth, and of the hole in the middle. */
const TIP = 10;
const ROOT = 7.4;
const HOLE = 3;
/** How thick the gear is. */
const DEPTH = 4;
const SIZE = 2 * TIP;
const INSIDE = 14000;

/** Radius of the outline at `angle`: teeth and valleys with rounded shoulders. */
function outlineRadius(angle: number): number {
  const shoulder = Math.min(Math.max(Math.sin(TEETH * angle) + 0.5, 0), 1);
  return ROOT + (TIP - ROOT) * shoulder * shoulder * (3 - 2 * shoulder);
}

/** The ring between the outline and the hole, as a section of the gear. */
const section: Section = {
  faceArea: Math.PI * (((TIP + ROOT) / 2) ** 2 - HOLE ** 2),
  rimLength: Math.PI * (TIP + ROOT),
  // A point is drawn from the bounding square until it falls on the ring.
  face(random) {
    for (;;) {
      const x = (random() * 2 - 1) * TIP;
      const y = (random() * 2 - 1) * TIP;
      const angle = Math.atan2(y, x);
      const rho = Math.hypot(x, y);
      if (rho < outlineRadius(angle) && rho > HOLE) return [x, y, Math.cos(angle), Math.sin(angle)];
    }
  },
  rim(random) {
    const angle = random() * Math.PI * 2;
    const rho = outlineRadius(angle);
    return [Math.cos(angle) * rho, Math.sin(angle) * rho, Math.cos(angle), Math.sin(angle)];
  },
};

/** The outline and the hole as one path, in the middle of the pattern. */
function path(): string {
  let d = "";
  const steps = 240;
  for (let i = 0; i <= steps; i++) {
    const angle = (i / steps) * Math.PI * 2;
    const rho = outlineRadius(angle);
    d += `${i === 0 ? "M" : "L"}${(TIP + Math.cos(angle) * rho).toFixed(2)} ${(TIP + Math.sin(angle) * rho).toFixed(2)}`;
  }
  return `${d}ZM${TIP + HOLE} ${TIP}A${HOLE} ${HOLE} 0 0 1 ${TIP - HOLE} ${TIP}A${HOLE} ${HOLE} 0 0 1 ${TIP + HOLE} ${TIP}Z`;
}

/** A ring with teeth, thick enough to see its rim from the side, turning slowly. */
export const gear = {
  width: SIZE,
  height: SIZE,
  maxHeight: 0.58,
  shown: 0.72,
  // Below the title in the top right corner.
  centerY: 0.57,
  // A turn every 60 seconds.
  spin: (Math.PI * 2) / 60,
  path: path(),
  inside: INSIDE,
  points: extrude(section, DEPTH, 11, DEPTH / 2),
} satisfies PointShape;
