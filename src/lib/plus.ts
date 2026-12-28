//! A plus like the "new profile" button's icon, as a shape drawn with points.

import { extrude, type PointShape, type Section } from "./pointShape";

/** Half the length of the plus, half the width of its arms, and how thick it is. */
const A = 10;
const B = 3;
const DEPTH = 4;
const SIZE = 2 * A;
const INSIDE = 14000;

/** A quarter turn takes one arm to the next. */
function quarter(x: number, y: number, turns: number): [number, number] {
  for (let i = 0; i < turns; i++) [x, y] = [-y, x];
  return [x, y];
}

/** Picks one of `weights`, the larger ones more often. */
function draw(random: () => number, weights: readonly number[]): number {
  let pick = random() * weights.reduce((sum, weight) => sum + weight, 0);
  let index = 0;
  while (index < weights.length - 1 && pick > weights[index]) pick -= weights[index++];
  return index;
}

/** The middle square, a rectangle and a half-disc for each of the four arms. */
const section: Section = {
  faceArea: (2 * B) ** 2 + 4 * (2 * B * (A - 2 * B)) + 2 * Math.PI * B ** 2,
  rimLength: 8 * (A - 2 * B) + 2 * Math.PI * B,
  face(random) {
    const part = draw(random, [(2 * B) ** 2, 2 * B * (A - 2 * B), (Math.PI * B ** 2) / 2]);
    const arm = Math.floor(random() * 4);
    // Points inside are lit as the rim nearest them would be, so they carry the direction out from the centre.
    if (part === 2) {
      const phi = (random() * 2 - 1) * (Math.PI / 2);
      const rho = B * Math.sqrt(random());
      const [nx, ny] = quarter(Math.cos(phi), Math.sin(phi), arm);
      const [x, y] = quarter(A - B + rho * Math.cos(phi), rho * Math.sin(phi), arm);
      return [x, y, nx, ny];
    }
    const x = part === 0 ? (random() * 2 - 1) * B : B + random() * (A - 2 * B);
    const y = (random() * 2 - 1) * B;
    const [px, py] = quarter(x, y, arm);
    const length = Math.max(Math.hypot(px, py), 0.01);
    return [px, py, px / length, py / length];
  },
  rim(random) {
    const arm = Math.floor(random() * 4);
    // The half-circle at the end of the arm, then its two long sides.
    if (draw(random, [Math.PI * B, 2 * (A - 2 * B)]) === 0) {
      const phi = (random() * 2 - 1) * (Math.PI / 2);
      const [nx, ny] = quarter(Math.cos(phi), Math.sin(phi), arm);
      const [x, y] = quarter(A - B + B * Math.cos(phi), B * Math.sin(phi), arm);
      return [x, y, nx, ny];
    }
    const side = random() < 0.5 ? -1 : 1;
    const [nx, ny] = quarter(0, side, arm);
    const [x, y] = quarter(B + random() * (A - 2 * B), side * B, arm);
    return [x, y, nx, ny];
  },
};

/** Both arms as round-ended bars, wound the same way so that they fill as one. */
function path(): string {
  // Each starts at the middle of one long side and runs clockwise: a straight side, two quarter-circles, the far side, two quarter-circles, back.
  const across = `M${A} ${A - B}h${A - B}a${B} ${B} 0 0 1 ${B} ${B}a${B} ${B} 0 0 1 ${-B} ${B}h${2 * B - 2 * A}a${B} ${B} 0 0 1 ${-B} ${-B}a${B} ${B} 0 0 1 ${B} ${-B}h${A - B}z`;
  const upright = `M${A + B} ${A}v${A - B}a${B} ${B} 0 0 1 ${-B} ${B}a${B} ${B} 0 0 1 ${-B} ${-B}v${2 * B - 2 * A}a${B} ${B} 0 0 1 ${B} ${-B}a${B} ${B} 0 0 1 ${B} ${B}v${A - B}z`;
  return `${across}${upright}`;
}

/** A plus with round-ended arms, almost whole at the right edge. */
export const plus = {
  width: SIZE,
  height: SIZE,
  maxHeight: 0.5,
  shown: 0.9,
  // At the same height as the gear.
  centerY: 0.57,
  spin: 0,
  path: path(),
  fillRule: "nonzero",
  inside: INSIDE,
  points: extrude(section, DEPTH, 5, B),
} satisfies PointShape;
