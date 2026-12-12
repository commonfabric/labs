import type { DomElement, DomNode } from "./dom.ts";
import type { SinkClass } from "./ir.ts";

/**
 * A policy-tagged string minted exclusively by the core ABI or boundary
 * decoder after verifying kernel clearance. Host and user code must pass
 * these markers through unchanged.
 */
export class TrustedValue {
  readonly #policy: number;
  readonly #text: string;

  /** Constructs an instance from a kernel-cleared policy and string. */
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
  /** Creates an instance-local binding for a declared property. */
  bindProperty?(
    element: DomElement,
    property: string,
  ): ComponentBinding | ComponentBinding["write"] | undefined;

  /** Reads a handle or delegates to the renderer's default handle reader. */
  readHandle?(
    element: DomElement,
    event: Event,
    name: string,
  ): HandleRead;
}

/** Host property writer with optional instance-local teardown. */
export interface ComponentBinding {
  /** Applies a value or resets the property when passed `undefined`. */
  write(value: unknown): void;

  /** Releases binding-owned resources before the instance is removed. */
  dispose?(): void;
}

/** Result of a registered handle read, including handled absence. */
export type HandleRead =
  | { readonly handled: true; readonly value: unknown }
  | { readonly handled: false };

/** A sink write that reports whether the destination accepted the value. */
type Write = (value: unknown) => boolean;

/** An instance-local sink and its optional teardown. */
interface Writer {
  /** Writes a value, returning false on a sink rejection. */
  readonly write: Write;

  /** Releases resources held by the sink. */
  readonly dispose?: () => void;
}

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

/** Creates a writer that reports DOM write failures as sink rejections. */
export function makeWriter(
  node: DomNode,
  name: string | undefined,
  sink: SinkClass,
  registry: ComponentBindingRegistry | undefined,
  component: boolean,
): Writer {
  const writer = name !== undefined && sink.kind === "ComponentProperty"
    ? propertyWriter(node as DomElement, sink.property, registry, component)
    : { write: textOrAttributeWriter(node, name, sink) };
  return {
    dispose: writer.dispose,
    write(value) {
      try {
        return writer.write(value);
      } catch {
        return false;
      }
    },
  };
}

/** Selects the value check for a text position or named attribute. */
function textOrAttributeWriter(
  node: DomNode,
  name: string | undefined,
  sink: SinkClass,
): Write {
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
    case "ComponentProperty":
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
  }
}

/** Identifies attributes that redirect submission to a URL or another form. */
export function isFormDestination(tag: string, name: string): boolean {
  return name === "form" || (tag === "form" && name === "action") ||
    ((tag === "input" || tag === "button") && name === "formaction");
}

/** Writes a checked HTML attribute and clears it when a value is refused. */
export function writeAttribute(
  element: DomElement,
  name: string,
  value: unknown,
  sink?: "Attribute" | "Url",
): boolean {
  const lower = name.toLowerCase();
  if (blockedAttribute(lower) || isFormDestination(element.localName, lower)) {
    return false;
  }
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
    URL_ATTRIBUTES.has(lower) || isFormDestination(element.localName, lower)
  ) return { write: () => false };

  // Hyphenated ARIA names are attributes even on custom elements.
  if (component && lower.startsWith("aria-")) {
    return {
      write: (value) => writeAttribute(element, lower, value, "Attribute"),
    };
  }
  const binding = registry?.bindProperty?.(element, property);
  if (binding) {
    if (typeof binding === "function") {
      return {
        write(value) {
          binding(value);
          return true;
        },
      };
    }
    return {
      write(value) {
        binding.write(value);
        return true;
      },
      dispose: binding.dispose?.bind(binding),
    };
  }
  const custom = component && element.localName.includes("-");
  if (!custom && !SAFE_PROPERTIES.has(property)) return { write: () => false };
  const existed = property in element;
  const initial = Reflect.get(element, property);
  if (typeof initial === "function") return { write: () => false };
  return {
    write(value) {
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
    },
  };
}
