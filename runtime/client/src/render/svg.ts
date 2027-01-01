/** Vector geometry with no navigation, animation or external resources. */

import type { DomElement } from "./dom.ts";

/** Namespace shared by the outer viewport and its shapes. */
export const svgNamespace = "http://www.w3.org/2000/svg";

/** Elements of a drawing. A template has no HTML element with these names. */
export const svgTags: ReadonlySet<string> = new Set([
  "svg",
  "g",
  "path",
  "circle",
  "rect",
  "line",
  "polyline",
  "polygon",
  "ellipse",
]);

/** A CSS number that is finite. A browser ignores a number that ends in a dot. */
function coordinate(value: string) {
  return /^[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:e[+-]?\d+)?$/i.test(value) &&
    Number.isFinite(Number(value));
}

/** A coordinate or a size, with an optional unit. */
const length = (value: string) => coordinate(value.replace(/(?:%|px)$/, ""));

const paint = (value: string) =>
  /^(?:#[a-f0-9]{3,4}|#[a-f0-9]{6}|#[a-f0-9]{8}|[a-z]+)$/i.test(value);

const unit = (value: string) =>
  coordinate(value) && Number(value) <= 1 && !/^-[^e]*[1-9]/i.test(value);

/** Splits numbers that spaces or commas separate, if each one is valid. */
function coordinates(value: string): string[] | undefined {
  const values = value.split(/[\t\n\f\r ,]/).filter((part) => part !== "");
  return values.every(coordinate) ? values : undefined;
}

/** Accepts up to eight calls in the notation of SVG, without units. */
function transform(value: string) {
  const calls = value.split(")");
  const separators = /^[\t\n\f\r ,]+/;
  return calls.pop()!.replace(separators, "") === "" &&
    calls.length > 0 && calls.length <= 8 &&
    calls.every((call) => {
      const [, name, text] =
        /^([a-z]+)\(([^(]*)$/.exec(call.replace(separators, "")) ?? [];
      const count = coordinates(text ?? "")?.length;
      return name === "rotate"
        ? count === 1 || count === 3
        : (name === "translate" || name === "scale") &&
          (count === 1 || count === 2);
    });
}

/**
 * Accepts geometry and paint with no CSS functions, and what names or hides
 * the drawing for assistive technology. The plan verifier accepts the same
 * values, and `runtime/core/verify/vectors/svg.json` tests both.
 */
const checks: ReadonlyMap<string, (value: string) => boolean> = new Map([
  ["aria-hidden", (value) => value === "true" || value === "false"],
  ["aria-label", (value) => value.isWellFormed()],
  ["role", (value) => /^(?:img|none|presentation)$/.test(value)],
  ["fill", paint],
  ["stroke", paint],
  ["stroke-linecap", (value) => /^(?:butt|round|square)$/.test(value)],
  ["stroke-linejoin", (value) => /^(?:round|bevel|miter)$/.test(value)],
  ["opacity", unit],
  ["fill-opacity", unit],
  ["stroke-opacity", unit],
  ["transform", transform],
  ["viewBox", (value) => coordinates(value)?.length === 4],
  ["points", (value) => {
    const count = coordinates(value)?.length ?? 0;
    return count > 0 && count % 2 === 0;
  }],
  [
    "d",
    (value) => /^[Mm][MmZzLlHhVvCcSsQqTtAaEe0-9.,+\t\n\f\r -]*$/.test(value),
  ],
  ...[
    "width",
    "height",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x",
    "x1",
    "x2",
    "y",
    "y1",
    "y2",
    "stroke-width",
  ].map((name) => [name, length] as const),
]);

/** Writes an allowlisted literal into the SVG namespace. */
export function writeGeometry(
  element: DomElement,
  name: string,
  value: unknown,
): boolean {
  const text = name === "aria-hidden" && typeof value === "boolean"
    ? String(value)
    : value;
  if (typeof text !== "string" || !checks.get(name)?.(text)) return false;
  element.setAttribute(name, text);
  return true;
}

/**
 * Whether a drawing's attribute can have a computed value. The role cannot,
 * because it says what kind of thing the drawing is.
 */
export function computedGeometry(name: string): boolean {
  return name !== "role" && checks.has(name);
}

/** Writes a computed value, and clears the attribute if it is refused. */
export function updateGeometry(
  element: DomElement,
  name: string,
  value: unknown,
): boolean {
  const text = typeof value === "number" || typeof value === "bigint"
    ? String(value)
    : value;
  if (writeGeometry(element, name, text)) return true;
  element.removeAttribute(name);
  return value === undefined;
}
