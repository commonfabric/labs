/** Static vector geometry with no navigation, animation or external resources. */

import type { DomElement } from "./dom.ts";

/** Namespace shared by the outer viewport and its shapes. */
export const svgNamespace = "http://www.w3.org/2000/svg";

/** Elements that may appear inside a static SVG. */
export const svgTags = new Set([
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

const coordinate = /^-?(?:\d+(?:\.\d+)?|\.\d+)(?:e[+-]?\d+)?$/i;

/**
 * Accepts literal geometry and paint with no CSS functions, and what names or
 * hides the drawing for assistive technology.
 */
function valid(name: string, value: string) {
  switch (name) {
    case "aria-hidden":
      return value === "true" || value === "false";
    case "aria-label":
      return true;
    case "role":
      return /^(?:img|none|presentation)$/.test(value);
    case "fill":
    case "stroke":
      return /^(?:#[a-f0-9]{3,4}|#[a-f0-9]{6}|#[a-f0-9]{8}|[a-z]+)$/i.test(
        value,
      );
    case "stroke-linecap":
      return /^(butt|round|square)$/.test(value);
    case "stroke-linejoin":
      return /^(round|bevel|miter)$/.test(value);
    case "opacity":
      return coordinate.test(value) && Number(value) >= 0 && Number(value) <= 1;
    case "viewBox":
    case "points": {
      const values = value.trim().split(/[\s,]+/);
      return (name === "viewBox"
        ? values.length === 4
        : values.length % 2 === 0) &&
        values.every((part) => coordinate.test(part));
    }
    case "d":
      return /^[Mm][MmZzLlHhVvCcSsQqTtAaEe0-9.,+\s-]+$/.test(value);
    default:
      return /^(?:width|height|cx|cy|r|rx|ry|x[12]?|y[12]?|stroke-width)$/.test(
        name,
      ) &&
        coordinate.test(value.replace(/(?:%|px)$/, ""));
  }
}

/** Writes an allowlisted constant into the SVG namespace. */
export function writeGeometry(
  element: DomElement,
  name: string,
  value: unknown,
) {
  if (
    (typeof value !== "string" && typeof value !== "number" &&
      typeof value !== "boolean") ||
    !valid(name, String(value))
  ) return false;
  element.setAttribute(name, String(value));
  return true;
}
