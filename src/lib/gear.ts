//! A gear like the settings icon, as a shape drawn with points.

import { brightness, haloReach, RECORD, seeded, type PointShape } from "./pointShape";

const TEETH = 8;
/** Radius over a tooth, between the teeth, and of the hole in the middle. */
const TIP = 10;
const ROOT = 7.4;
const HOLE = 3;
/** How thick the gear is. */
const DEPTH = 4;
const HALF = DEPTH / 2;
const SIZE = 2 * TIP;
const INSIDE = 14000;

/** Radius of the outline at `angle`: teeth and valleys with rounded shoulders. */
function outlineRadius(angle: number): number {
  const shoulder = Math.min(Math.max(Math.sin(TEETH * angle) + 0.5, 0), 1);
  return ROOT + (TIP - ROOT) * shoulder * shoulder * (3 - 2 * shoulder);
}

/** A point chosen evenly from the face of the gear: inside the outline, outside the hole. */
function facePoint(random: () => number): [number, number, number] {
  for (;;) {
    const x = (random() * 2 - 1) * TIP;
    const y = (random() * 2 - 1) * TIP;
    const angle = Math.atan2(y, x);
    const rho = Math.hypot(x, y);
    if (rho < outlineRadius(angle) && rho > HOLE) return [x, y, angle];
  }
}

/** The outline and the hole as one path, centred on the middle of the pattern. */
function path(): string {
  let d = "";
  const steps = 240;
  for (let i = 0; i <= steps; i++) {
    const angle = (i / steps) * Math.PI * 2;
    const r = outlineRadius(angle);
    d += `${i === 0 ? "M" : "L"}${(TIP + Math.cos(angle) * r).toFixed(2)} ${(TIP + Math.sin(angle) * r).toFixed(2)}`;
  }
  return `${d}ZM${TIP + HOLE} ${TIP}A${HOLE} ${HOLE} 0 0 1 ${TIP - HOLE} ${TIP}A${HOLE} ${HOLE} 0 0 1 ${TIP + HOLE} ${TIP}Z`;
}

/**
 * The gear is a ring with teeth, thick enough to see its rim from the side.
 * Three points in four lie on one of its surfaces; the rest fill its volume.
 */
export const gear: PointShape = {
  width: SIZE,
  height: SIZE,
  maxHeight: 0.58,
  shown: 0.72,
  // Below the title in the top right corner.
  centerY: 0.6,
  // A turn every 60 seconds.
  spin: (Math.PI * 2) / 60,
  path: path(),
  inside: INSIDE,
  points(inside, total) {
    const random = seeded(11);
    const mean = (TIP + ROOT) / 2;
    const face = Math.PI * (mean ** 2 - HOLE ** 2);
    const rim = 2 * Math.PI * mean * DEPTH;
    const records = new Float32Array(total * RECORD);
    for (let i = 0; i < total; i++) {
      // A point inside lies on a surface or fills the volume; one of the halo starts from a surface and steps off it.
      const within = i < inside;
      const onSurface = within ? random() < 0.75 : true;
      const pick = random() * (2 * face + rim);
      const part = onSurface ? (pick < face ? "front" : pick < 2 * face ? "back" : "rim") : "volume";
      const off = within ? 0 : haloReach(random) * HALF;
      let x: number, y: number, z: number, nx: number, ny: number, nz: number;
      if (part === "rim") {
        const angle = random() * Math.PI * 2;
        const r = outlineRadius(angle) + off;
        x = Math.cos(angle) * r;
        y = Math.sin(angle) * r;
        z = (random() * 2 - 1) * HALF;
        nx = Math.cos(angle);
        ny = Math.sin(angle);
        nz = 0;
      } else {
        const [px, py, angle] = facePoint(random);
        x = px;
        y = py;
        z = part === "front" ? -HALF - off : part === "back" ? HALF + off : (random() * 2 - 1) * HALF;
        if (part === "volume") {
          nx = Math.cos(angle);
          ny = Math.sin(angle);
          nz = 0;
        } else {
          nx = 0;
          ny = 0;
          nz = part === "front" ? -1 : 1;
        }
      }
      const lit = brightness(random, within);
      // Nearer the viewer is positive; the gear is DEPTH deep.
      const front = -z / HALF;
      records.set([x, y, z, nx, ny, nz, lit, front], i * RECORD);
    }
    return records;
  },
};
