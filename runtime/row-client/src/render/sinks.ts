import { writeStyle } from "./css.ts";
import type { DomElement, DomNode } from "./dom.ts";
import type { SinkClass } from "./ir.ts";
import { renderMarkdown } from "./markdown.ts";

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

/** Host hooks for properties and event arguments on registered components. */
export interface ComponentBindingRegistry {
  /** Registers browser controls before the renderer clones its first template. */
  register?(): void;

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

  /** Supplies a scalar payload field or returns `undefined` for the DOM reader. */
  readPayload?(element: DomElement, event: Event, name: string): unknown;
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
      return (value) => writeStyle(element, name, scalarText(value) ?? value);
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
  if (element.localName === "a") {
    if (lower === "target" && value !== undefined) {
      if (value !== "_blank" && value !== "_self") {
        element.removeAttribute("target");
        return false;
      }
      if (value === "_blank") {
        element.setAttribute("rel", "noopener noreferrer");
      }
    }
    if (lower === "rel" && element.getAttribute("target") === "_blank") {
      element.setAttribute("rel", "noopener noreferrer");
      return true;
    }
  }
  if (element.localName === "cf-markdown" && lower === "content") {
    return renderMarkdown(element, value, safeUrl);
  }
  if (lower === "style") {
    return sink !== "Url" && writeStyle(element, lower, value);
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

/** Formats a display scalar without coercing objects. */
export function scalarText(value: unknown): string | undefined {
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
export function safeUrl(value: string): boolean {
  if (value === "") return true;
  if (
    !/^(?:https?:\/\/|mailto:|\/(?!\/)|\.\.?\/|#)/i.test(value) ||
    // deno-lint-ignore no-control-regex
    /[\\\s\u0000-\u001f\u007f]/u.test(value)
  ) return false;
  return URL.canParse(value, "https://row-client.invalid/");
}

/** Binds a component property and captures the value used for a reset. */
function propertyWriter(
  element: DomElement,
  property: string,
  registry: ComponentBindingRegistry | undefined,
  component: boolean,
): Writer {
  if (component && element.localName === "cf-tabs" && property === "$value") {
    property = "value";
  }
  // These inputs require an explicit data binding. The HTML attribute
  // named `profile` remains a URL sink.
  if (
    component && (
      (element.localName === "cf-cell-link" && property === "$cell") ||
      (element.localName === "cf-profile-badge" &&
        (property === "profile" || property === "$profile"))
    )
  ) {
    const binding = registry?.bindProperty?.(element, property);
    return binding ? bindingWriter(binding) : { write: () => false };
  }
  const lower = property.toLowerCase();
  if (
    component && (lower === "style" || lower === "class" || lower === "slot" ||
      (element.localName === "cf-markdown" && lower === "content"))
  ) {
    return {
      write: (value) => writeAttribute(element, lower, value, "Attribute"),
    };
  }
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
  if (binding) return bindingWriter(binding);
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

/** Adapts a registered component's writer to the sink result contract. */
function bindingWriter(
  binding: ComponentBinding | ComponentBinding["write"],
): Writer {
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
