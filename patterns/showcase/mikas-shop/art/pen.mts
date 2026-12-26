/** Turns simple shapes into the wobbly dots of a child's crayon. */

import { type Dot, width } from "../crayon.mts";

export type Point = readonly [x: number, y: number];

/** Says whether a point belongs to a shape. */
export type Shape = (x: number, y: number) => boolean;

/** The crayons in Mika's box, and a few shades that only the samples use. */
export const INK = {
  black: "#333",
  red: "#d43",
  orange: "#f83",
  yellow: "#fc2",
  green: "#3a4",
  blue: "#27c",
  purple: "#84b",
  brown: "#863",
  pink: "#f8a",
  grey: "#99a",
  sky: "#8cf",
  skin: "#fca",
  white: "#fff",
} as const;

export interface Pen {
  dots: Dot[];
  random(): number;
  dot(x: number, y: number, ink: string, spread?: number): void;
  line(
    points: readonly Point[],
    ink: string,
    spread?: number,
    wobble?: number,
  ): void;
  oval(
    x: number,
    y: number,
    rx: number,
    ry: number,
    ink: string,
    spread?: number,
    from?: number,
    to?: number,
    wobble?: number,
  ): void;
  /** Scribbles over a shape inside the given box. */
  fill(
    shape: Shape,
    box: readonly [number, number, number, number],
    ink: string,
    spread?: number,
    gap?: number,
    slope?: number,
  ): void;
}

export function inOval(x: number, y: number, rx: number, ry: number): Shape {
  return (px, py) => ((px - x) / rx) ** 2 + ((py - y) / ry) ** 2 < 1;
}

/** The same seed always gives the same wobble. */
export function pen(seed: number): Pen {
  let state = seed;
  const random = () => (state = (state * 16807) % 2147483647) / 2147483647;
  const dots: Dot[] = [];
  let phase = random() * 9;

  const inside = (value: number) =>
    Math.round(Math.max(3, Math.min(196, value)));
  const dot: Pen["dot"] = (x, y, ink, spread = 1) => {
    dots.push({ x: inside(x), y: inside(y), ink, spread });
  };

  const line: Pen["line"] = (points, ink, spread = 0, wobble = 1.2) => {
    const step = width(spread) * 0.62;
    let left = 0;
    for (let i = 1; i < points.length; i++) {
      const [ax, ay] = points[i - 1];
      const [bx, by] = points[i];
      const length = Math.hypot(bx - ax, by - ay);
      let done = left;
      while (done < length) {
        phase += 0.33 + random() * 0.2;
        const share = done / length;
        const off = Math.sin(phase) * wobble +
          (random() - 0.5) * wobble * 0.8;
        dot(
          ax + (bx - ax) * share - (by - ay) / length * off,
          ay + (by - ay) * share + (bx - ax) / length * off,
          ink,
          spread,
        );
        done += step;
      }
      left = done - length;
    }
    dot(...points[points.length - 1], ink, spread);
  };

  const oval: Pen["oval"] = (
    x,
    y,
    rx,
    ry,
    ink,
    spread = 0,
    from = -0.2,
    to = 6.5,
    wobble = 1.2,
  ) => {
    const points: Point[] = [];
    const squeeze = 1 + (random() - 0.5) * 0.06;
    for (let a = from; a <= to + 0.001; a += 0.22) {
      const swell = 1 + Math.sin(a * 2 + phase) * 0.03;
      points.push([
        x + Math.cos(a) * rx * swell * squeeze,
        y + Math.sin(a) * ry * swell,
      ]);
    }
    line(points, ink, spread, wobble);
  };

  const fill: Pen["fill"] = (
    shape,
    [x0, y0, x1, y1],
    ink,
    spread = 3,
    gap = 1,
    slope = 0.35,
  ) => {
    const row = width(spread) * gap;
    const rise = Math.abs((x1 - x0) * slope);
    let back = false;
    let last: Point | undefined;
    for (let start = y0 - rise; start < y1 + rise; start += row) {
      const run: Point[] = [];
      for (let x = x0; x <= x1; x += 2) {
        const y = start + (x - x0) * slope + Math.sin(x / 13 + start) * 0.8;
        if (y >= y0 && y <= y1 && shape(x, y)) run.push([x, y]);
      }
      if (run.length < 2) continue;
      const over = (random() - 0.4) * 5;
      const [endX, endY] = run[run.length - 1];
      const ends: Point[] = [run[0], [endX + over, endY + over * slope]];
      if (back) ends.reverse();
      const [first, end] = ends;
      if (
        last && Math.hypot(last[0] - first[0], last[1] - first[1]) < row * 2.6
      ) {
        line([last, first], ink, spread, 0.4);
      }
      line(ends, ink, spread, 0.9);
      last = end;
      back = !back;
    }
  };

  return { dots, random, dot, line, oval, fill };
}
