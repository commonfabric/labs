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

/** A CSS number that is finite. A browser ignores a number that ends in a dot. */
function coordinate(value: string) {
  return /^[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:e[+-]?\d+)?$/i.test(value) &&
    Number.isFinite(Number(value));
}

/**
 * Accepts literal geometry and paint with no CSS functions, and what names or
 * hides the drawing for assistive technology. The plan verifier accepts the
 * same values, and `runtime/core/verify/vectors/svg.json` tests both.
 */
function valid(name: string, value: string) {
  switch (name) {
    case "aria-hidden":
      return value === "true" || value === "false";
    case "aria-label":
      return value.isWellFormed();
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
      return coordinate(value) && Number(value) <= 1 &&
        !/^-[^e]*[1-9]/i.test(value);
    case "viewBox":
    case "points": {
      const values = value.split(/[\t\n\f\r ,]/).filter((part) => part !== "");
      return (name === "viewBox"
        ? values.length === 4
        : values.length > 0 && values.length % 2 === 0) &&
        values.every(coordinate);
    }
    case "d":
      return /^[Mm][MmZzLlHhVvCcSsQqTtAaEe0-9.,+\t\n\f\r -]*$/.test(value);
    default:
      return /^(?:width|height|cx|cy|r|rx|ry|x[12]?|y[12]?|stroke-width)$/.test(
        name,
      ) &&
        coordinate(value.replace(/(?:%|px)$/, ""));
  }
}

/** Writes an allowlisted constant into the SVG namespace. */
export function writeGeometry(
  element: DomElement,
  name: string,
  value: unknown,
) {
  const text = name === "aria-hidden" && typeof value === "boolean"
    ? String(value)
    : value;
  if (typeof text !== "string" || !valid(name, text)) return false;
  element.setAttribute(name, text);
  return true;
}
