//! A screen's backdrop drawn with WebGL: the accent darkened into a gradient,
//! and a shape made of points that gather from beyond the right edge, then
//! drift and twinkle in place. When the shape changes, every point flies from
//! where it was to where it belongs in the new shape.

import { useEffect, useRef } from "react";

import {
  groundChannels,
  layout,
  RECORD,
  seeded,
  UNIT_AT_DEFAULT,
  type PointShape,
} from "../lib/pointShape";
import { useAppearance } from "../state/AppearanceContext";

/** Points in all. Each shape decides how many of them lie inside it; the rest form its halo. */
const COUNT = 17800;
/** Multiplies every point's light. The points add up, so one alone is faint. */
const GAIN = 2.4;
/** Seconds the last point takes to reach a new shape. */
const MORPH = 1.4;
/** Bytes between two points' records, and between their random numbers. */
const STRIDE = RECORD * 4;

const CONTEXT: WebGLContextAttributes = {
  alpha: false,
  antialias: false,
  depth: false,
  stencil: false,
  powerPreference: "low-power",
};

const GROUND_VERTEX = `
attribute vec2 aCorner;
void main() {
  gl_Position = vec4(aCorner, 0.0, 1.0);
}
`;

// The gradient from the top-left to the bottom-right corner.
const GROUND_FRAGMENT = `
precision mediump float;
uniform vec2 uSize;
uniform float uRatio;
uniform vec3 uNear;
uniform vec3 uFar;
void main() {
  vec2 p = vec2(gl_FragCoord.x / uRatio, uSize.y - gl_FragCoord.y / uRatio);
  gl_FragColor = vec4(mix(uNear, uFar, (p.x + p.y) / (uSize.x + uSize.y)), 1.0);
}
`;

const POINT_VERTEX = `
attribute vec3 aFromPosition;
attribute vec3 aFromNormal;
attribute vec2 aFromShade;    // brightness, and how far forward the point sits in the shape
attribute vec3 aToPosition;
attribute vec3 aToNormal;
attribute vec2 aToShade;
attribute vec4 aRandom;

uniform vec2 uSize;      // window, in CSS pixels
uniform float uRatio;    // canvas pixels per CSS pixel
uniform float uTime;     // seconds since mount
uniform float uStill;    // 1 when the points neither drift nor twinkle
uniform float uMorph;    // 0 at the shape shown before, 1 at the current one
uniform vec4 uFrom;      // centre of the previous pattern in CSS pixels, pixels per unit, and the angle it has turned by
uniform vec4 uTo;        // the same for the current pattern

const float TAU = 6.2831853;
const float DELAY = 0.4;
const float TRAVEL = 1.6;
// Light from the left, above and the front. y grows downwards, z into the screen.
const vec3 LIGHT = vec3(-0.75, -0.55, -0.4);

varying float vLight;
varying float vWhite;

// Turned in the plane of the screen, around the shape's centre.
vec2 turned(vec2 v, float angle) {
  float c = cos(angle), s = sin(angle);
  return vec2(v.x * c - v.y * s, v.x * s + v.y * c);
}

void main() {
  // From the previous shape to the current one, each point at its own time.
  float change = clamp((uMorph - aRandom.w * 0.3) / 0.7, 0.0, 1.0);
  change = change * change * (3.0 - 2.0 * change);
  vec3 position = vec3(
      mix(turned(aFromPosition.xy, uFrom.w), turned(aToPosition.xy, uTo.w), change),
      mix(aFromPosition.z, aToPosition.z, change));
  vec3 normal = vec3(
      mix(turned(aFromNormal.xy, uFrom.w), turned(aToNormal.xy, uTo.w), change),
      mix(aFromNormal.z, aToNormal.z, change));
  vec2 shade = mix(aFromShade, aToShade, change);
  vec4 layout = mix(uFrom, uTo, change);

  // Drift around the home position, each point in its own direction and at its own pace.
  float angle = aRandom.z * TAU;
  float pace = mix(0.08, 0.25, aRandom.y);
  float reach = mix(0.12, 0.45, aRandom.w);
  float phase = aRandom.x * TAU;
  vec3 drift = vec3(cos(angle) * sin(uTime * pace * TAU + phase),
      sin(angle) * sin(uTime * pace * TAU + phase) + cos(uTime * pace * TAU + phase) * 0.4,
      cos(uTime * pace * 0.63 * TAU + phase) * 0.6) * reach * (1.0 - uStill);
  vec2 home = layout.xy + (position.xy + drift.xy) * layout.z;

  // Arrival: each point starts beyond the right edge and gathers into the shape.
  vec2 beyond = vec2(
      max(0.0, uSize.x - home.x) + mix(0.1, 0.8, aRandom.x) * uSize.x,
      (aRandom.y - 0.5) * mix(0.3, 1.2, aRandom.z) * uSize.y);
  float progress = uStill > 0.5 ? 1.0 : clamp((uTime - aRandom.w * DELAY) / TRAVEL, 0.0, 1.0);
  float gathered = 1.0 - pow(1.0 - progress, 3.0);

  // Lit by which side of the shape a point lies on; within it, the nearer the viewer the brighter.
  float lit = 0.35 + 0.65 * max(dot(normal, LIGHT), 0.0);

  // Twinkle, slowly and only part of the way down.
  float twinkle = mix(0.6 + 0.4 * sin(uTime * mix(0.15, 0.5, aRandom.z) * TAU + phase * 1.7), 1.0, uStill);
  vLight = shade.x * twinkle * smoothstep(0.0, 0.3, progress) * lit * (1.0 + 0.3 * shade.y);
  vWhite = shade.x * shade.x * shade.x * 0.5;

  vec2 clip = (home + beyond * (1.0 - gathered)) / uSize * 2.0 - 1.0;
  gl_Position = vec4(clip.x, -clip.y, 0.0, 1.0);
  gl_PointSize = mix(2.4, 4.6, shade.x) * sqrt(layout.z / ${UNIT_AT_DEFAULT.toFixed(2)}) * (1.0 + 0.12 * shade.y) * uRatio;
}
`;

// Each point is a soft dot whose light adds to what is already there.
const POINT_FRAGMENT = `
precision mediump float;
uniform vec3 uColor;
uniform float uGain;
varying float vLight;
varying float vWhite;
void main() {
  vec2 d = gl_PointCoord * 2.0 - 1.0;
  float r2 = dot(d, d);
  if (r2 > 1.0) discard;
  float soft = (exp(-r2 * 2.5) - 0.0821) / 0.9179;
  gl_FragColor = vec4(mix(uColor, vec3(1.0), vWhite) * (vLight * uGain * soft), 1.0);
}
`;

/** Compiles the shaders and links them: `null` when the driver rejects them. */
function createProgram(
  gl: WebGLRenderingContext,
  vertexSource: string,
  fragmentSource: string,
): WebGLProgram | null {
  const program = gl.createProgram();
  if (!program) return null;
  for (const [type, source] of [
    [gl.VERTEX_SHADER, vertexSource],
    [gl.FRAGMENT_SHADER, fragmentSource],
  ] as const) {
    const shader = gl.createShader(type);
    if (!shader) continue;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (gl.getShaderParameter(shader, gl.COMPILE_STATUS)) gl.attachShader(program, shader);
    gl.deleteShader(shader);
  }
  gl.linkProgram(program);
  if (gl.getProgramParameter(program, gl.LINK_STATUS)) return program;
  gl.deleteProgram(program);
  return null;
}

export function ParticleBackdrop({
  shape,
  onUnavailable,
}: {
  shape: PointShape;
  onUnavailable: () => void;
}) {
  const { accentColor } = useAppearance();
  const canvasRef = useRef<HTMLCanvasElement>(null);
  // Read on every frame; the colors change rarely.
  const colors = useRef(groundChannels(accentColor));
  const redraw = useRef<() => void>(() => {});
  // Set once WebGL is up: flies the points to a new shape.
  const flyTo = useRef<(next: PointShape) => void>(() => {});
  const shown = useRef(shape);

  useEffect(() => {
    colors.current = groundChannels(accentColor);
    redraw.current();
  }, [accentColor]);

  // The first shape is gathered on mount; every later one is flown to.
  useEffect(() => {
    if (shown.current === shape) return;
    shown.current = shape;
    flyTo.current(shape);
  }, [shape]);

  useEffect(() => {
    const canvas = canvasRef.current;
    const gl = canvas?.getContext("webgl", CONTEXT) ?? null;
    const groundProgram = gl ? createProgram(gl, GROUND_VERTEX, GROUND_FRAGMENT) : null;
    const pointProgram = gl ? createProgram(gl, POINT_VERTEX, POINT_FRAGMENT) : null;
    const buffers = gl && [gl.createBuffer(), gl.createBuffer(), gl.createBuffer()];
    const [fromBuffer, toBuffer, randomBuffer] = buffers ?? [];
    if (!canvas || !gl || !groundProgram || !pointProgram || !fromBuffer || !toBuffer || !randomBuffer) {
      onUnavailable();
      return;
    }
    const at = (program: WebGLProgram, name: string) => gl.getAttribLocation(program, name);
    const uniform = (program: WebGLProgram, name: string) => gl.getUniformLocation(program, name);
    const aCorner = at(groundProgram, "aCorner");
    const aFrom = [at(pointProgram, "aFromPosition"), at(pointProgram, "aFromNormal"), at(pointProgram, "aFromShade")];
    const aTo = [at(pointProgram, "aToPosition"), at(pointProgram, "aToNormal"), at(pointProgram, "aToShade")];
    const aRandom = at(pointProgram, "aRandom");
    const g = {
      size: uniform(groundProgram, "uSize"),
      ratio: uniform(groundProgram, "uRatio"),
      near: uniform(groundProgram, "uNear"),
      far: uniform(groundProgram, "uFar"),
    };
    const p = {
      size: uniform(pointProgram, "uSize"),
      ratio: uniform(pointProgram, "uRatio"),
      time: uniform(pointProgram, "uTime"),
      still: uniform(pointProgram, "uStill"),
      morph: uniform(pointProgram, "uMorph"),
      from: uniform(pointProgram, "uFrom"),
      to: uniform(pointProgram, "uTo"),
      color: uniform(pointProgram, "uColor"),
      gain: uniform(pointProgram, "uGain"),
    };

    // One triangle covering the window.
    const triangle = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, triangle);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);

    // Each point's place in the shape shown before and in the current one. The
    // same random numbers serve both, so that a point keeps its drift and twinkle.
    const from = new Float32Array(COUNT * RECORD);
    const to = new Float32Array(COUNT * RECORD);
    to.set(shape.points(shape.inside, COUNT));
    from.set(to);
    const upload = () => {
      gl.bindBuffer(gl.ARRAY_BUFFER, fromBuffer);
      gl.bufferData(gl.ARRAY_BUFFER, from, gl.STATIC_DRAW);
      gl.bindBuffer(gl.ARRAY_BUFFER, toBuffer);
      gl.bufferData(gl.ARRAY_BUFFER, to, gl.STATIC_DRAW);
    };
    upload();
    const random = seeded(3);
    const noise = new Float32Array(COUNT * 4);
    for (let i = 0; i < noise.length; i++) noise[i] = random();
    gl.bindBuffer(gl.ARRAY_BUFFER, randomBuffer);
    gl.bufferData(gl.ARRAY_BUFFER, noise, gl.STATIC_DRAW);

    const size = { width: 0, height: 0 };
    let ratio = 0;
    const fit = () => {
      ratio = window.devicePixelRatio || 1;
      canvas.width = Math.max(1, Math.round(size.width * ratio));
      canvas.height = Math.max(1, Math.round(size.height * ratio));
      gl.viewport(0, 0, canvas.width, canvas.height);
    };
    // Under "reduce motion" the points are in place and still.
    const still = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    let seconds = 0;
    // The shape shown before and the current one, and when the flight between them began.
    let before = shape;
    let after = shape;
    let flight = -1e9;

    const draw = () => {
      if (size.width === 0 || size.height === 0) return;
      // A window moved to a screen with another scale needs no resize event for that.
      if (ratio !== (window.devicePixelRatio || 1)) fit();
      const { width, height } = size;
      const { near, far, line } = colors.current;
      const attribute = (location: number, count: number, offset: number, stride: number) => {
        if (location < 0) return;
        gl.enableVertexAttribArray(location);
        gl.vertexAttribPointer(location, count, gl.FLOAT, false, stride, offset * 4);
      };

      gl.disable(gl.BLEND);
      gl.useProgram(groundProgram);
      gl.bindBuffer(gl.ARRAY_BUFFER, triangle);
      for (const location of [...aFrom, ...aTo, aRandom]) {
        if (location >= 0) gl.disableVertexAttribArray(location);
      }
      if (aCorner >= 0) {
        gl.enableVertexAttribArray(aCorner);
        gl.vertexAttribPointer(aCorner, 2, gl.FLOAT, false, 0, 0);
      }
      gl.uniform2f(g.size, width, height);
      gl.uniform1f(g.ratio, ratio);
      gl.uniform3fv(g.near, near);
      gl.uniform3fv(g.far, far);
      gl.drawArrays(gl.TRIANGLES, 0, 3);

      gl.enable(gl.BLEND);
      gl.blendFunc(gl.ONE, gl.ONE);
      gl.useProgram(pointProgram);
      if (aCorner >= 0) gl.disableVertexAttribArray(aCorner);
      gl.bindBuffer(gl.ARRAY_BUFFER, fromBuffer);
      for (let k = 0; k < 3; k++) attribute(aFrom[k], k === 2 ? 2 : 3, k * 3, STRIDE);
      gl.bindBuffer(gl.ARRAY_BUFFER, toBuffer);
      for (let k = 0; k < 3; k++) attribute(aTo[k], k === 2 ? 2 : 3, k * 3, STRIDE);
      gl.bindBuffer(gl.ARRAY_BUFFER, randomBuffer);
      attribute(aRandom, 4, 0, 16);
      gl.uniform2f(p.size, width, height);
      gl.uniform1f(p.ratio, ratio);
      gl.uniform1f(p.time, still ? 0 : seconds);
      gl.uniform1f(p.still, still ? 1 : 0);
      gl.uniform1f(p.morph, still ? 1 : Math.min(Math.max((seconds - flight) / MORPH, 0), 1));
      for (const [location, current] of [
        [p.from, before],
        [p.to, after],
      ] as const) {
        const { unit, centerX, centerY } = layout(current, width, height);
        gl.uniform4f(location, centerX, centerY, unit, current.spin * seconds);
      }
      gl.uniform3fv(p.color, line);
      gl.uniform1f(p.gain, GAIN);
      gl.drawArrays(gl.POINTS, 0, COUNT);
    };
    redraw.current = draw;

    flyTo.current = (next) => {
      from.set(to);
      to.set(next.points(next.inside, COUNT));
      upload();
      before = after;
      after = next;
      flight = still ? -1e9 : seconds;
      draw();
    };

    // Drawn at once, so that the canvas is never shown blank; the observer
    // follows later resizes.
    size.width = canvas.clientWidth;
    size.height = canvas.clientHeight;
    fit();
    draw();
    const observer = new ResizeObserver(([entry]) => {
      size.width = entry.contentRect.width;
      size.height = entry.contentRect.height;
      fit();
      draw();
    });
    observer.observe(canvas);

    let frame = 0;
    if (!still) {
      const start = performance.now();
      const loop = (now: number) => {
        seconds = (now - start) / 1000;
        draw();
        frame = requestAnimationFrame(loop);
      };
      frame = requestAnimationFrame(loop);
    }

    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      redraw.current = () => {};
      flyTo.current = () => {};
      gl.deleteBuffer(triangle);
      gl.deleteBuffer(fromBuffer);
      gl.deleteBuffer(toBuffer);
      gl.deleteBuffer(randomBuffer);
      gl.deleteProgram(groundProgram);
      gl.deleteProgram(pointProgram);
    };
  }, [onUnavailable]);

  // A canvas keeps its own size unless it is told to fill its parent.
  return <canvas ref={canvasRef} aria-hidden className="absolute inset-0 h-full w-full" />;
}
