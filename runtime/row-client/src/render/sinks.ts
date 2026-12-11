import type { DomElement, DomNode } from "./dom.ts";
import type { SinkClass } from "./ir.ts";

/** A policy-tagged string supplied by the trusted host boundary. */
export class TrustedValue {
  readonly #policy: number;
  readonly #text: string;

  constructor(policy: number, text: string) {
    this.#policy = policy;
    this.#text = text;
  }

  /** Returns the string when the sink names the same policy. */
  static read(value: unknown, policy: number): string | undefined {
    if (
      typeof value === "object" && value !== null && #policy in value &&
      value.#policy === policy
    ) {
      return value.#text;
    }
  }
}

/** Host hooks for properties and handles on registered components. */
export interface ComponentBindingRegistry {
  bindProperty?(
    element: DomElement,
    property: string,
  ): ((value: unknown) => void) | undefined;
  readHandle?(
    element: DomElement,
    event: Event,
    name: string,
  ): unknown;
}

type Writer = (value: unknown) => boolean;

const NAME = /^[a-z_][a-z0-9_.:-]*$/i;
const URL_ATTRIBUTES = new Set([
  "action",
  "background",
  "cite",
  "data",
  "formaction",
  "href",
  "longdesc",
  "manifest",
  "poster",
  "profile",
  "src",
  "usemap",
  "xlink:href",
]);
const BLOCKED_ATTRIBUTES = new Set([
  "archive",
  "attributionsrc",
  "codebase",
  "http-equiv",
  "imagesrcset",
  "is",
  "ping",
  "srcdoc",
  "srcset",
]);
const SAFE_PROPERTIES = new Set([
  "checked",
  "defaultChecked",
  "defaultValue",
  "disabled",
  "indeterminate",
  "multiple",
  "readOnly",
  "required",
  "selected",
  "value",
]);
const BLOCKED_PROPERTIES = new Set([
  "__proto__",
  "constructor",
  "innerhtml",
  "innertext",
  "outerhtml",
  "outertext",
  "prototype",
  "style",
  "textcontent",
]);

// These properties accept values without URL, image, or custom-property tokens.
const CSS_PROPERTIES = new Set([
  "align-items",
  "background-color",
  "border-color",
  "border-radius",
  "border-style",
  "border-width",
  "color",
  "display",
  "flex-direction",
  "flex-grow",
  "flex-shrink",
  "font-size",
  "font-style",
  "font-weight",
  "gap",
  "height",
  "justify-content",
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
  "opacity",
  "overflow",
  "padding",
  "padding-bottom",
  "padding-left",
  "padding-right",
  "padding-top",
  "text-align",
  "text-decoration",
  "visibility",
  "white-space",
  "width",
]);

/** Creates a writer for a text position, an attribute, or a property. */
export function makeWriter(
  node: DomNode,
  name: string | undefined,
  sink: SinkClass,
  registry: ComponentBindingRegistry | undefined,
  component: boolean,
): Writer {
  if (name === undefined) {
    return (value) => {
      const text = sink.kind === "Trusted"
        ? TrustedValue.read(value, sink.policy)
        : sink.kind === "Text"
        ? scalarText(value)
        : undefined;
      node.textContent = text ?? "";
      return value === undefined || text !== undefined;
    };
  }

  // Named targets are elements created by the template compiler.
  const element = node as DomElement;
  switch (sink.kind) {
    case "Text":
      return () => false;
    case "Attribute":
      return (value) => writeAttribute(element, name, value, "Attribute");
    case "Url":
      return (value) => writeAttribute(element, name, value, "Url");
    case "Style":
      return (value) => writeStyle(element, name.toLowerCase(), value);
    case "Trusted":
      return (value) => {
        const text = TrustedValue.read(value, sink.policy);
        if (value !== undefined && text === undefined) {
          writeAttribute(element, name, undefined);
          return false;
        }
        return writeAttribute(element, name, text);
      };
    case "ComponentProperty":
      return propertyWriter(element, sink.property, registry, component);
  }
}

/** Writes a checked HTML attribute and clears it when a value is refused. */
export function writeAttribute(
  element: DomElement,
  name: string,
  value: unknown,
  sink?: "Attribute" | "Url",
): boolean {
  const lower = name.toLowerCase();
  if (blockedAttribute(lower)) return false;
  if (lower === "style") {
    return sink === undefined && writeStyle(element, lower, value);
  }
  const url = URL_ATTRIBUTES.has(lower) || sink === "Url";
  if (value === undefined) {
    element.removeAttribute(name);
    return true;
  }
  const text = url
    ? (typeof value === "string" ? value : undefined)
    : scalarText(value);
  if (text === undefined || (url && (sink === "Attribute" || !safeUrl(text)))) {
    element.removeAttribute(name);
    return false;
  }
  element.setAttribute(name, text);
  return true;
}

function blockedAttribute(name: string): boolean {
  return !NAME.test(name) || name.startsWith("on") ||
    BLOCKED_ATTRIBUTES.has(name);
}

function scalarText(value: unknown): string | undefined {
  switch (typeof value) {
    case "string":
    case "number":
    case "boolean":
    case "bigint":
      return String(value);
  }
  if (value === null) return "";
}

/** Validates URL syntax while retaining the original DOM string. */
function safeUrl(value: string): boolean {
  if (value === "") return true;
  if (
    !/^(?:https?:\/\/|mailto:|\/(?!\/)|\.\.?\/|#)/i.test(value) ||
    // deno-lint-ignore no-control-regex
    /[\\\s\u0000-\u001f\u007f]/u.test(value)
  ) return false;
  return URL.canParse(value, "https://row-client.invalid/");
}

/** Applies a checked CSS property or a complete list of checked declarations. */
function writeStyle(
  element: DomElement,
  name: string,
  value: unknown,
): boolean {
  if (name === "style") {
    if (value === undefined) {
      element.removeAttribute("style");
      return true;
    }
    if (
      typeof value === "string" &&
      value.split(";").map((part) => part.trim()).filter(Boolean).every(
        (declaration) => {
          const colon = declaration.indexOf(":");
          return colon > 0 && safeCss(
            declaration.slice(0, colon).trim().toLowerCase(),
            declaration.slice(colon + 1).trim(),
          );
        },
      )
    ) {
      element.setAttribute("style", value);
      return true;
    }
    element.removeAttribute("style");
    return false;
  }
  if (!CSS_PROPERTIES.has(name)) return false;
  const text = scalarText(value);
  if (text !== undefined && safeCss(name, text)) {
    element.style.setProperty(name, text);
    return true;
  }
  element.style.removeProperty(name);
  return value === undefined;
}

function safeCss(property: string, value: string): boolean {
  return CSS_PROPERTIES.has(property) && /^[a-z0-9 #.,%+\-]+$/i.test(value);
}

/** Binds a component property and captures the value used for a reset. */
function propertyWriter(
  element: DomElement,
  property: string,
  registry: ComponentBindingRegistry | undefined,
  component: boolean,
): Writer {
  const lower = property.toLowerCase();
  if (
    blockedAttribute(lower) || BLOCKED_PROPERTIES.has(lower) ||
    URL_ATTRIBUTES.has(lower)
  ) return () => false;

  const binding = registry?.bindProperty?.(element, property);
  if (binding) {
    return (value) => {
      binding(value);
      return true;
    };
  }
  const custom = component && element.localName.includes("-");
  if (!custom && !SAFE_PROPERTIES.has(property)) return () => false;
  const existed = property in element;
  const initial = Reflect.get(element, property);
  if (typeof initial === "function") return () => false;
  return (value) => {
    if (value === undefined && !existed) {
      return Reflect.deleteProperty(element, property);
    }
    if (!custom && value !== undefined && scalarText(value) === undefined) {
      return false;
    }
    return Reflect.set(
      element,
      property,
      value === undefined ? initial : value,
    );
  };
}
