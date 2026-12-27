//! A shape drawn as points for a screen's backdrop: centred on the right edge
//! with part of it beyond, lit from one side so that it reads as solid. The
//! shared pieces, and the gradient behind every such backdrop.

import type { CSSProperties } from "react";

import { channels, darkened } from "./color";

/** How much of the window's width the pattern may fill. */
const PATTERN_WIDTHS = 1.3;

/** Floats per point: position, normal, brightness, and how far forward it sits. */
export const RECORD = 8;

export interface PointShape {
  /** The shape's bounding box in its own units. */
  width: number;
  height: number;
  /** The most of the window's height it may take. */
  maxHeight: number;
  /** How much of it shows: half of it lies beyond the right edge at 0.5. */
  shown: number;
  /** Where its centre lies, as a share of the window's height from the top. */
  centerY: number;
  /** How fast it turns around its centre, in radians per second; 0 keeps it still. */
  spin: number;
  /** Its outline as an SVG path in the same units, for the fallback. */
  path: string;
  /** Of all the points, how many lie inside the shape; the rest form the halo around it. */
  inside: number;
  /**
   * `total` points: the first `inside` evenly inside the shape, the rest
   * thinning away from its surface. Positions are relative to its centre.
   */
  points(inside: number, total: number): Float32Array;
}

/** Random numbers from a fixed seed, so that the points are the same every time. */
export function seeded(seed: number): () => number {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let value = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    value = (value + Math.imul(value ^ (value >>> 7), 61 | value)) ^ value;
    return ((value ^ (value >>> 14)) >>> 0) / 4294967296;
  };
}

/** Brightness of a point: most are dim, a few are bright; the halo's are faint. */
export function brightness(random: () => number, within: boolean): number {
  return within ? 0.3 + 0.7 * random() ** 2 : 0.08 + 0.2 * random();
}

/**
 * A point in the halo lies this far beyond the surface: from just outside it
 * to several times further, so that the halo thins away.
 */
export function haloReach(random: () => number): number {
  return 0.3 + 1.8 * random();
}

/** Pixels per unit of the bars in the default 1066-pixel-wide window; sizes are relative to it. */
export const UNIT_AT_DEFAULT = (PATTERN_WIDTHS * 1066) / 108.06;

/** Where the pattern lies in a window of the given size: its centre, and one unit of it. */
export function layout(shape: PointShape, width: number, height: number) {
  const pattern = Math.min(
    PATTERN_WIDTHS * width,
    shape.maxHeight * height * (shape.width / shape.height),
  );
  return {
    unit: pattern / shape.width,
    centerX: width - (shape.shown - 0.5) * pattern,
    centerY: shape.centerY * height,
  };
}

/** The element that holds the pattern in the fallback, placed as `layout` places it. */
export function patternStyle(shape: PointShape): CSSProperties {
  return {
    position: "absolute",
    top: `${shape.centerY * 100}%`,
    right: 0,
    width: `min(${PATTERN_WIDTHS * 100}%, ${Math.round(shape.maxHeight * 100 * (shape.width / shape.height))}vh)`,
    aspectRatio: `${shape.width} / ${shape.height}`,
    translate: `${(1 - shape.shown) * 100}% -50%`,
  };
}

/** How much of the accent is left at the top-left and at the bottom-right corner of the backdrop. */
const NEAR = 0.34;
const FAR = 0.13;

/** The two corner colors as `#RRGGBB`, for the CSS gradient. */
export function ground(accent: string) {
  return { near: darkened(accent, NEAR), far: darkened(accent, FAR) };
}

/** The same colors, and the accent itself, as channels from 0 to 1 for a shader. */
export function groundChannels(accent: string) {
  const scaled = (factor: number) => channels(darkened(accent, factor)).map((value) => value / 255);
  return { near: scaled(NEAR), far: scaled(FAR), line: channels(accent).map((value) => value / 255) };
}
