/** Checks the CSS subset shared by static templates and live updates. */

import { themePropertyNames } from "../../../ui/src/v2/components/theme-context.ts";
import type { DomElement, DomHost, DomNode } from "./dom.ts";

const properties = new Set([
  "align-items",
  "align-self",
  "aspect-ratio",
  "background-color",
  "border",
  "border-bottom",
  "border-color",
  "border-left",
  "border-radius",
  "border-right",
  "border-style",
  "border-top",
  "border-width",
  "bottom",
  "box-shadow",
  "box-sizing",
  "color",
  "column-gap",
  "contain",
  "cursor",
  "display",
  "flex",
  "flex-basis",
  "flex-direction",
  "flex-grow",
  "flex-shrink",
  "flex-wrap",
  "font-family",
  "font-size",
  "font-style",
  "font-weight",
  "gap",
  "grid-column",
  "grid-row",
  "grid-template-columns",
  "grid-template-rows",
  "height",
  "inset",
  "justify-content",
  "justify-items",
  "justify-self",
  "left",
  "letter-spacing",
  "line-height",
  "margin",
  "margin-bottom",
  "margin-left",
  "margin-right",
  "margin-top",
  "max-height",
  "max-width",
  "min-height",
  "min-width",
  "object-fit",
  "opacity",
  "overflow",
  "overflow-wrap",
  "overflow-x",
  "overflow-y",
  "padding",
  "padding-bottom",
  "padding-left",
  "padding-right",
  "padding-top",
  "place-items",
  "position",
  "right",
  "row-gap",
  "text-align",
  "text-decoration",
  "text-overflow",
  "text-transform",
  "top",
  "transform",
  "transform-origin",
  "transition",
  "user-select",
  "vertical-align",
  "visibility",
  "white-space",
  "width",
  "word-break",
  "z-index",
]);

/** Properties with restricted values that cannot be transition targets. */
function styleProperty(name: string) {
  return properties.has(name) || name === "background" ||
    name === "font-variant-numeric";
}

const custom = /^--[a-zA-Z0-9_-]+$/;
const number = /^(?:\d+(?:\.\d+)?|\.\d+)$/;
const length =
  /^-?(?:\d+(?:\.\d+)?|\.\d+)(?:%|px|em|rem|ch|ex|v[whib]|vmin|vmax|[sdl]v[whib]|[sdl]vmin|[sdl]vmax|pt)?$/i;
const family = /^-?[a-z_][a-z0-9_-]*(?: +-?[a-z_][a-z0-9_-]*)*$/i;

/** Accepts plain family names, optionally enclosed by matching quotes. */
function fontStack(value: string) {
  return value.split(",").every((part) => {
    const name = part.trim();
    return family.test(name) || (
      (name[0] === '"' || name[0] === "'") && name.at(-1) === name[0] &&
      family.test(name.slice(1, -1))
    );
  });
}

/** Requires a sequence of numeric terms separated by arithmetic operators. */
function arithmetic(expression: string) {
  const terms = expression.trim().split(/\s+[+-]\s+|\s*[*\/]\s*/);
  return terms.every((term) => length.test(term));
}

/** Accepts a finite number with one of the units. Zero needs no unit. */
function quantity(value: string, units: RegExp) {
  const [, amount, unit] =
    /^([+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:e[+-]?\d+)?)([a-z%]*)$/i.exec(value) ??
      [];
  return amount !== undefined && Number.isFinite(Number(amount)) &&
    (unit ? units.test(unit) : Number(amount) === 0 || units.test(""));
}

const place = (value: string) =>
  quantity(value, /^(?:%|px|em|rem|ch|ex|vw|vh|vmin|vmax|dvh|dvw|pt)$/i);

/** Accepts a length or a calculation of one. */
const distance = (value: string) =>
  place(value) ||
  value.startsWith("calc(") && reduceCalls(value, false, () => false) === "1";
const factor = (value: string) => quantity(value, /^$/);
const angle = (value: string) => quantity(value, /^(?:deg|turn|rad)$/i);

/** The check of each argument, and how many a call can have. */
const transforms: ReadonlyMap<string, [(value: string) => boolean, number]> =
  new Map([
    ["translate", [distance, 2]],
    ["translateX", [distance, 1]],
    ["translateY", [distance, 1]],
    ["scale", [factor, 2]],
    ["scaleX", [factor, 1]],
    ["scaleY", [factor, 1]],
    ["rotate", [angle, 1]],
  ]);

/** Accepts up to eight calls in the plane. */
function transform(value: string) {
  if (value === "none") return true;
  // An argument can be a calculation, which has groups of its own.
  let nesting = 0;
  let start = 0;
  const calls: string[] = [];
  for (let i = 0; i < value.length; i++) {
    if (value[i] === "(") nesting++;
    else if (value[i] === ")" && --nesting === 0) {
      calls.push(value.slice(start, i).trim());
      start = i + 1;
    }
    if (nesting < 0) return false;
  }
  return nesting === 0 && !value.slice(start).trim() &&
    calls.length > 0 && calls.length <= 8 && calls.every((call) => {
      const open = call.indexOf("(");
      const [accepts, most] = transforms.get(call.slice(0, open)) ?? [];
      const values = call.slice(open + 1).split(",").map((part) => part.trim());
      return accepts !== undefined && values.length <= most! &&
        values.every(accepts);
    });
}

/** Accepts one or two places. A keyword names the axis it belongs to. */
function transformOrigin(value: string) {
  const across = (word: string) => /^(?:left|center|right)$/.test(word);
  const down = (word: string) => /^(?:top|center|bottom)$/.test(word);
  const [a, b, more] = value.split(/\s+/);
  if (b === undefined) return across(a) || down(a) || place(a);
  return more === undefined &&
    ((across(a) || place(a)) && (down(b) || place(b)) ||
      down(a) && across(b));
}

/** Restricts animation to named visual properties and finite time literals. */
function transition(value: string) {
  return value.split(",").every((part) => {
    const [name, duration, easing, delay, extra] = part.trim().split(/\s+/);
    const time = /^(?:\d+(?:\.\d+)?|\.\d+)(?:ms|s)$/;
    return properties.has(name) &&
      !["position", "z-index", "transition", "cursor", "display", "visibility"]
        .includes(name) &&
      time.test(duration) &&
      (!easing ||
        /^(?:linear|ease|ease-in|ease-out|ease-in-out)$/.test(easing)) &&
      (!delay || time.test(delay)) && !extra;
  });
}

/** Adapts mounted template transitions to the browser’s motion preference. */
export function observeTransitions(document: DomHost) {
  const query = document.defaultView?.matchMedia?.(
    "(prefers-reduced-motion: reduce)",
  );
  if (!query) return;
  const tracked = new Map<DomElement, { full: string; reduced: string }>();
  const update = () => {
    for (const [element, { full, reduced }] of tracked) {
      if (full !== reduced) {
        element.style.setProperty("transition", query.matches ? reduced : full);
      }
    }
  };
  return (element: DomElement, cleanups: (() => void)[]) => {
    const full = element.style.getPropertyValue?.("transition") ?? "";
    if (!full && !tracked.has(element)) return;
    // The transition grammar admits only named easing functions. A comma
    // always starts a new property, with its own duration and delay.
    const parts = full.split(/,\s*/);
    const fades = parts.filter((part) =>
      /(?:^|\s)(?:opacity|color|background-color|border-color)(?:\s|$)/.test(
        part,
      )
    );
    const reduced = !full || parts.length === fades.length
      ? full
      : fades.join(", ") || "none";
    if (!tracked.has(element)) {
      if (full === reduced) return;
      if (!tracked.size) query.addEventListener("change", update);
      cleanups.push(() => {
        tracked.delete(element);
        if (!tracked.size) query.removeEventListener("change", update);
      });
    }
    tracked.set(element, { full, reduced });
    if (query.matches && full !== reduced) {
      element.style.setProperty("transition", reduced);
    }
  };
}

/** Checks one value. A reference to a custom property has to be `defined`. */
function safeValue(
  property: string,
  value: string,
  defined: (name: string) => boolean,
): boolean {
  if (
    !value || value.length > 4096 ||
    /[^a-zA-Z0-9_ #.,%+*/()'"\t\r\n-]/.test(value) || /\/\*/.test(value)
  ) return false;
  // The background shorthand also accepts images. Only admit literal colors.
  if (property === "background") {
    return /^(?:#[0-9a-f]{3,4}|#[0-9a-f]{6}|#[0-9a-f]{8}|transparent|white|black)$/i
      .test(value);
  }
  if (property === "font-variant-numeric") {
    return /^(?:normal|tabular-nums|proportional-nums)$/.test(value);
  }
  if (property === "position") {
    return /^(relative|sticky|static|absolute)$/.test(value);
  }
  if (property === "z-index") {
    return /^-?\d+$/.test(value) && Math.abs(Number(value)) <= 1000;
  }
  if (property === "transition") return transition(value);
  if (property === "transform") return transform(value);
  if (property === "transform-origin") return transformOrigin(value);
  if (property === "cursor") {
    return /^(auto|default|pointer|text|move|grab|grabbing|help|wait|not-allowed|crosshair|progress|zoom-in|zoom-out|[ewns]+-resize)$/
      .test(value);
  }
  if (
    property === "font-family" || (custom.test(property) && /["']/.test(value))
  ) {
    return fontStack(
      value.replace(
        /\bvar\((--[a-zA-Z0-9_-]+)\)/g,
        (call, name) => defined(name) ? "serif" : call,
      ),
    );
  }
  const grid = property === "grid-template-columns" ||
    property === "grid-template-rows";
  const reduced = reduceCalls(value, grid, defined);
  if (reduced === undefined) return false;
  value = reduced;
  if (property === "opacity") return number.test(value) && Number(value) <= 1;
  if (property === "aspect-ratio") {
    return /^(?:auto|\d+(?:\.\d+)?(?: *\/ *\d+(?:\.\d+)?)?)$/.test(value);
  }
  if (property === "grid-column" || property === "grid-row") {
    return /^(?:auto|(?:span +)?-?\d+)(?: *\/ *(?:auto|(?:span +)?-?\d+))?$/
      .test(value);
  }
  return /^[a-z0-9_ #.,%+\t\r\n-]+$/i.test(value);
}

/**
 * Replaces each complete, recognized call by an inert token. Returns
 * `undefined` where a call is not recognized.
 */
function reduceCalls(
  value: string,
  grid: boolean,
  defined: (name: string) => boolean,
): string | undefined {
  for (let depth = 0; depth < 8 && value.includes("("); depth++) {
    // Grouped arithmetic is valid after the opening parenthesis of calc
    // or a binary operator. Leave every named function to its own grammar.
    const grouped = value.replace(
      /([(*/+-]\s*)\(([^()]*)\)/g,
      (call, prefix, body) => arithmetic(body) ? prefix + "1" : call,
    );
    const next = grouped.replace(
      /([a-zA-Z0-9_-]+)\(([^()]*)\)/g,
      (call, fn, body: string) => {
        if (fn === "var" && custom.test(body) && defined(body)) return "1";
        if (fn === "calc" && arithmetic(body)) return "1";
        if (
          /^(?:rgb|hsl)a?$/.test(fn) && /^[0-9.,% /+-]+$/.test(body)
        ) return "red";
        if (
          grid && fn === "minmax" &&
          /^[a-z0-9.% -]+, *[a-z0-9.% -]+$/.test(body)
        ) return "1fr";
        if (
          grid && fn === "repeat" &&
          /^(?:[1-9]\d{0,2}|auto-fit|auto-fill), *[a-z0-9.% -]+$/.test(body)
        ) return "1fr";
        return call;
      },
    );
    if (next === value) return undefined;
    value = next;
  }
  return value;
}

function propertyName(name: string) {
  return name.startsWith("--") ? name : name.toLowerCase();
}

const definiteHeightLength =
  /^(?:0|(?:\d+(?:\.\d+)?|\.\d+)(?:px|em|rem|ch|ex|cm|mm|in|pt|pc|v[whib]|vmin|vmax|[sdl]v[whib]|[sdl]vmin|[sdl]vmax))$/i;
const heightKeywordOrPercent =
  /^(?:auto|initial|unset|inherit|revert|revert-layer|min-content|max-content|fit-content|stretch|(?:\d+(?:\.\d+)?|\.\d+)%)$/i;
const positiveAspectRatio =
  /^(?:0*[1-9]\d*(?:\.\d+)?|0?\.\d*[1-9]\d*)(?: *\/ *(?:0*[1-9]\d*(?:\.\d+)?|0?\.\d*[1-9]\d*))?$/;

function isCalcFactorLength(term: string): boolean {
  const parts = term.trim().split(/\s*([*\/])\s*/);
  let hasLength = false;
  for (let i = 0; i < parts.length; i += 2) {
    const op = i === 0 ? "*" : parts[i - 1];
    const token = parts[i].replace(/^[(\s]+|[)\s]+$/g, "");
    if (!token) return false;
    if (op === "/") {
      if (!number.test(token) || Number(token) === 0) return false;
    } else if (definiteHeightLength.test(token) && token !== "0") {
      if (hasLength) return false;
      hasLength = true;
    } else if (!number.test(token)) {
      return false;
    }
  }
  return hasLength;
}

function isExplicitHeight(value: string): boolean {
  const normalized = value.trim().toLowerCase();
  if (!normalized || normalized.includes("%")) return false;
  if (definiteHeightLength.test(normalized)) return true;
  if (!normalized.startsWith("calc(") || !normalized.endsWith(")")) {
    return false;
  }
  const body = normalized.slice(5, -1).trim();
  if (!body) return false;
  return body.split(/\s+[+-]\s+/).every(isCalcFactorLength);
}

function isKnownHeightValue(value: string): boolean {
  const normalized = value.trim().toLowerCase();
  if (
    isExplicitHeight(normalized) || heightKeywordOrPercent.test(normalized)
  ) return true;
  return normalized.startsWith("calc(") && normalized.endsWith(")") &&
    normalized.includes("%");
}

function isExplicitAspectRatio(value: string): boolean {
  return positiveAspectRatio.test(value.trim());
}

function isKnownAspectRatio(value: string): boolean {
  const normalized = value.trim().toLowerCase();
  return isExplicitAspectRatio(normalized) ||
    /^(?:auto|initial|unset|inherit|revert|revert-layer)$/.test(normalized);
}

function syncSized(element: DomElement, sized: boolean) {
  if (sized) element.setAttribute("data-cf-sized", "");
  else element.removeAttribute("data-cf-sized");
}

/**
 * Whether `name` is a variable that `cf-theme` publishes. The renderer cannot
 * see the value a stylesheet or a later theme gives it, so the reference is
 * accepted by name and every writer checks its own values: `writeStyle()` those
 * in a pattern's styles, and `cf-theme` those in the themes it is given. Other
 * components write the `theme` they are given without a check. A pattern cannot
 * set it: `componentProperties` lists `theme` for `cf-theme` alone.
 */
function themeVariable(name: string): boolean {
  return themePropertyNames().includes(name);
}

/**
 * Returns whether a reference from `element` to a custom property resolves to
 * a checked value. The search starts at `from` and stops at the nearest inline
 * definition. Apart from the theme's variables, ambient CSS is never trusted.
 */
function definedAround(from: DomNode | null, name: string): boolean {
  if (themeVariable(name)) return true;
  for (let node = from; node; node = node.parentNode) {
    if (node.nodeType !== 1) continue;
    const current = (node as DomElement).style.getPropertyValue?.(name);
    if (current) return safeValue(name, current.trim(), themeVariable);
  }
  return false;
}

/** Splits a whole `style` and checks each declaration beside the others. */
function checkDeclarations(element: DomElement, style: string) {
  const declared = new Set<string>();
  const parts = style.split(";").map((part) => part.trim()).filter(Boolean)
    .map((source) => {
      const colon = source.indexOf(":");
      const key = colon > 0 ? propertyName(source.slice(0, colon).trim()) : "";
      if (custom.test(key)) declared.add(key);
      return { source, key, text: source.slice(colon + 1).trim() };
    });
  // The parent is where the search starts, since this style is being replaced.
  const defined = (name: string) =>
    declared.has(name) || definedAround(element.parentNode, name);
  return parts.map((part) => ({
    ...part,
    allowed: (styleProperty(part.key) || custom.test(part.key)) &&
      safeValue(part.key, part.text, defined),
  }));
}

/** Checks one property written on its own, which can use the element's own. */
function checkProperty(element: DomElement, property: string, value: string) {
  return (styleProperty(property) || custom.test(property)) &&
    safeValue(property, value, (name) => definedAround(element, name));
}

/**
 * Returns the first declaration `writeStyle()` refuses in `value`, to name in
 * a diagnostic, or `undefined` when there is none to name. A `constant` is
 * pattern source, so its declaration is quoted whole. Any other value can carry
 * row data, so only the name of a supported property is returned.
 */
export function refusedDeclaration(
  element: DomElement,
  name: string,
  value: unknown,
  constant: boolean,
): string | undefined {
  if (typeof value !== "string") return;
  const property = propertyName(name);
  const refused = property === "style"
    ? checkDeclarations(element, value).find((part) => !part.allowed)
    : checkProperty(element, property, value)
    ? undefined
    : { key: property, source: `${property}: ${value}` };
  if (!refused) return;
  if (constant) return refused.source;
  return styleProperty(refused.key) ? refused.key : undefined;
}

/** Checks all declarations before committing the style attribute atomically. */
export function writeStyle(
  element: DomElement,
  name: string,
  value: unknown,
): boolean {
  const property = propertyName(name);
  if (property === "style") {
    if (typeof value === "string") {
      const parts = checkDeclarations(element, value);
      if (parts.every((part) => part.allowed)) {
        element.setAttribute("style", value);
        const appliedHeight = element.style.getPropertyValue?.("height") ?? "";
        const appliedAspect =
          element.style.getPropertyValue?.("aspect-ratio") ?? "";
        let height = appliedHeight;
        let aspectRatio = appliedAspect;
        if (!height && !aspectRatio) {
          for (const { key, text } of parts) {
            if (key === "height" && isKnownHeightValue(text)) height = text;
            else if (key === "aspect-ratio" && isKnownAspectRatio(text)) {
              aspectRatio = text;
            }
          }
        }
        syncSized(
          element,
          isExplicitHeight(height) || isExplicitAspectRatio(aspectRatio),
        );
        return true;
      }
    }
    element.removeAttribute("style");
    syncSized(element, false);
  } else {
    if (!styleProperty(property) && !custom.test(property)) return false;
    const ok = typeof value === "string" &&
      checkProperty(element, property, value);
    if (ok) {
      element.style.setProperty(property, value);
    } else {
      element.style.removeProperty(property);
    }
    if (property === "height" || property === "aspect-ratio") {
      const height = element.style.getPropertyValue?.("height") ?? "";
      const aspectRatio = element.style.getPropertyValue?.("aspect-ratio") ??
        "";
      syncSized(
        element,
        isExplicitHeight(height) || isExplicitAspectRatio(aspectRatio),
      );
    }
    if (ok) return true;
  }
  return value === undefined;
}
