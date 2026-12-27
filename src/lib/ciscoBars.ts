//! The nine bars above the wordmark in the cisco.com header logo, without the
//! wordmark, as a shape drawn with points.

import { brightness, haloReach, RECORD, seeded, type PointShape } from "./pointShape";

/** Half the width of every bar, in the logo's units. */
const BAR_RADIUS = 2.34;
/** Each entry is `[x, y, y]`: the x of the bar and the y of the centres of its top and bottom caps. */
const BARS: readonly (readonly [number, number, number])[] = [
  [2.34, 17.57, 22.59],
  [15.29, 11.11, 22.59],
  [28.17, 2.25, 27.46],
  [41.17, 11.11, 22.59],
  [54.09, 17.57, 22.59],
  [67.04, 11.11, 22.59],
  [79.92, 2.25, 27.46],
  [92.92, 11.11, 22.59],
  [105.72, 17.57, 22.59],
];
/** Every bar is 4.68 wide; the pattern spans 108.06 × 29.81. */
const WIDTH = 108.06;
const HEIGHT = 29.81;
const INSIDE = 16000;

/** A bar as a rounded outline: over its top, down its right side and back under. */
function outline([x, top, bottom]: readonly [number, number, number]): string {
  const r = BAR_RADIUS;
  return `M${x - r} ${top}a${r} ${r} 0 0 1 ${2 * r} 0v${bottom - top}a${r} ${r} 0 0 1 ${-2 * r} 0z`;
}

/**
 * Each bar is a column with round ends. Three points in four lie near its
 * surface, which is what makes it read as solid; the rest are spread evenly
 * through it.
 */
export const bars: PointShape = {
  width: WIDTH,
  height: HEIGHT,
  maxHeight: 0.92,
  shown: 0.5,
  centerY: 0.5,
  spin: 0,
  path: BARS.map(outline).join(""),
  inside: INSIDE,
  points(inside, total) {
    const random = seeded(7);
    const column = Math.PI * BAR_RADIUS ** 2;
    const ends = (4 / 3) * Math.PI * BAR_RADIUS ** 3;
    const volumes = BARS.map(([, top, bottom]) => column * (bottom - top) + ends);
    const volume = volumes.reduce((sum, each) => sum + each, 0);
    const records = new Float32Array(total * RECORD);
    for (let i = 0; i < total; i++) {
      let pick = random() * volume;
      let bar = 0;
      while (bar < BARS.length - 1 && pick > volumes[bar]) pick -= volumes[bar++];
      const [x, top, bottom] = BARS[bar];
      const [out, along, cap, side] = [random(), random(), random(), random()];
      // Inside, the distance from the axis is spread evenly over the volume.
      const within = i < inside;
      const coat = within && random() < 0.75;
      const reach = (spread: (even: number) => number) =>
        within
          ? BAR_RADIUS * (coat ? 0.72 + 0.28 * out : spread(out))
          : BAR_RADIUS * (1 + haloReach(random));
      let px: number, py: number, pz: number, nx: number, ny: number, nz: number;
      if (random() * volumes[bar] < column * (bottom - top)) {
        // Beside the axis, between the two ends.
        const angle = side * Math.PI * 2;
        const radius = reach(Math.sqrt);
        px = x + Math.cos(angle) * radius;
        py = top + along * (bottom - top);
        pz = Math.sin(angle) * radius;
        nx = Math.cos(angle);
        ny = 0;
        nz = Math.sin(angle);
      } else {
        // Around one of the ends, on its outer half only.
        const upper = cap < 0.5;
        const radius = reach((even) => even ** (1 / 3));
        const cosPhi = along * 2 - 1;
        const sinPhi = Math.sqrt(1 - cosPhi * cosPhi);
        const angle = side * Math.PI * 2;
        nx = sinPhi * Math.cos(angle);
        ny = upper ? -Math.abs(cosPhi) : Math.abs(cosPhi);
        nz = sinPhi * Math.sin(angle);
        px = x + nx * radius;
        py = (upper ? top : bottom) + ny * radius;
        pz = nz * radius;
      }
      const lit = brightness(random, within);
      // Nearer the viewer is positive; a bar is one diameter deep.
      const front = -pz / BAR_RADIUS;
      records.set(
        [px - WIDTH / 2, py - HEIGHT / 2, pz, nx, ny, nz, lit, front],
        i * RECORD,
      );
    }
    return records;
  },
};
