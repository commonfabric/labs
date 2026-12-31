import { isPlainObject } from "@commonfabric/js-values/types";
import type { GuestUnavailable } from "@commonfabric/pattern-language/guest";

import { refusedDeclaration, writeStyle } from "./css.ts";
import type { DomElement, DomNode } from "./dom.ts";
import type { SinkClass } from "./ir.ts";
import { svgTags, updateGeometry } from "./svg.ts";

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

/** Words that the page shows for a value that its reader may not see. */
export const WITHHELD_TEXT = "Not shown to you";

/**
 * Stands for a value that is unavailable. Decoders return it instead of a
 * string, so that a text that reads "refused" stays a text.
 */
export class UnavailableValue {
  readonly #reason: GuestUnavailable;

  /** Constructs an instance from the reason that the core sent. */
  constructor(reason: GuestUnavailable) {
    this.#reason = reason;
  }

  /** Why the value is unavailable. */
  get reason(): GuestUnavailable {
    return this.#reason;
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

  /** Reads the text that a component shows, which it may not have reported. */
  readText?(element: DomElement): string | undefined;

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

  /**
   * Names what the sink refuses: a style declaration, as
   * `refusedDeclaration()`, or an attribute of a drawing.
   */
  readonly refused?: (value: unknown, constant: boolean) => string | undefined;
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
/**
 * Attributes a template can set on an HTML element, beyond the common ones.
 * `*` stands for every HTML element. The plan verifier holds an equal list in
 * `element-attributes.txt`.
 */
export const elementAttributes: ReadonlyMap<string, readonly string[]> =
  new Map([
    ["*", "dir lang".split(" ")],
    ["a", "href".split(" ")],
    ["audio", ["controls"]],
    ["button", "disabled name placeholder type value".split(" ")],
    ["img", ["alt"]],
    [
      "input",
      "checked disabled name placeholder readonly required type value".split(
        " ",
      ),
    ],
    ["option", "disabled name placeholder selected type value".split(" ")],
    ["progress", "max value".split(" ")],
    [
      "select",
      "disabled multiple name placeholder required type value".split(" "),
    ],
    [
      "textarea",
      "disabled name placeholder readonly required rows type value".split(" "),
    ],
    ["time", "datetime".split(" ")],
    ["video", ["controls"]],
  ]);

/** Listed attributes that are on whenever they are present. */
const BOOLEAN_ATTRIBUTES = new Set([
  "checked",
  "controls",
  "disabled",
  "multiple",
  "readonly",
  "required",
  "selected",
]);
const COMMON_ATTRIBUTES = new Set([
  "class",
  "id",
  "role",
  "slot",
  "style",
  "title",
]);

// The ARIA attributes here change how a screen reader presents elements
// outside the one that carries them.
const BLOCKED_ATTRIBUTES = new Set([
  "archive",
  "aria-activedescendant",
  "aria-flowto",
  "aria-modal",
  "aria-owns",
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
// Only data properties exposed by the row component table can use the
// default writer. Guest capabilities belong to the trusted host.
const componentProperties = new Map<string, readonly string[]>([
  ["cf-avatar", "alt name size".split(" ")],
  ["cf-badge", "color removable size variant".split(" ")],
  ["cf-author", ["value"]],
  ["cf-button", "color disabled name outline size type variant".split(" ")],
  ["cf-card", "clickable".split(" ")],
  ["cf-cell-link", "cell label link spaceName static".split(" ")],
  [
    "cf-cfc-authorship",
    "allowLiteralText author authorName badgePlacement requiredTextIntegrity value verifyTextIntegrity"
      .split(" "),
  ],
  ["cf-cfc-label", "atom kind text value variant".split(" ")],
  ["cf-cfc-render-boundary", "maxConfidentiality value".split(" ")],
  ["cf-checkbox", "checked disabled indeterminate".split(" ")],
  ["cf-chip", "color interactive label removable size".split(" ")],
  ["cf-collapsible", "disabled open".split(" ")],
  [
    "cf-code-editor",
    "disabled highlights profiles language lineNumbers placeholder readonly value wordWrap"
      .split(" "),
  ],
  [
    "cf-copy-button",
    "disabled feedbackDuration iconOnly size text variant".split(" "),
  ],
  ["cf-custody-answer", "output policy terms".split(" ")],
  ["cf-drag-source", "cell disabled type".split(" ")],
  ["cf-drop-zone", "accept".split(" ")],
  ["cf-empty-state", "message".split(" ")],
  ["cf-file", ["name"]],
  [
    "cf-fab",
    "expanded messages pending pinCount placeholder position previewMessage variant"
      .split(" "),
  ],
  ["cf-heading", "level noMargin".split(" ")],
  ["cf-hover-reveal", ["revealed"]],
  [
    "cf-hstack",
    "align gap justify padding pb pl pr pt px py reverse wrap".split(" "),
  ],
  [
    "cf-image-input",
    "buttonText disabled includeData maxImages maxSizeBytes multiple previewSize removable showPreview size variant"
      .split(" "),
  ],
  [
    "cf-input",
    "accept autocomplete autofocus disabled error inputmode length list max maxlength min minlength multiple name pattern placeholder readonly required showValidation size spellcheck step timingDelay timingStrategy type validationPattern value"
      .split(" "),
  ],
  [
    "cf-keybind",
    "allowRepeat alt code ctrl ignoreEditable meta name preventDefault shift stopPropagation"
      .split(" "),
  ],
  [
    "cf-list-item",
    "description disabled expandable expanded label".split(" "),
  ],
  [
    "cf-access",
    "accessAct accessSubject accessSpace accessRole accessLimit accessUntil accessMembers"
      .split(" "),
  ],
  ["cf-principal", []],
  ["cf-principal-input", []],
  [
    "cf-map",
    "markers center zoom selection fitToBounds interactive".split(" "),
  ],
  ["cf-markdown", "compact content streaming variant".split(" ")],
  [
    "cf-message-input",
    "appearance buttonText disabled name placeholder size value".split(" "),
  ],
  [
    "cf-pattern-install",
    "author destinationName disabled patternId patternTitle".split(" "),
  ],
  [
    "cf-profile-badge",
    "fallbackName noNavigate person personAddress personPrincipal profile showName size variant"
      .split(" "),
  ],
  [
    "cf-person-input",
    "allowAddress excludeAddresses excludePrincipals includeSelf placeholder"
      .split(" "),
  ],
  ["cf-people", "addresses max principals".split(" ")],
  ["cf-render", "cell variant".split(" ")],
  ["cf-progress", "indeterminate max value".split(" ")],
  ["cf-resizable-handle", ["withHandle"]],
  [
    "cf-resizable-panel",
    "collapsible defaultSize hideWhenStacked maxSize minSize".split(" "),
  ],
  ["cf-resizable-panel-group", "direction stackBelow".split(" ")],
  ["cf-screen", "scrollable".split(" ")],
  ["cf-separator", "decorative orientation".split(" ")],
  [
    "cf-select",
    "disabled items multiple name placeholder required size value visibleRows"
      .split(" "),
  ],
  [
    "cf-submit-input",
    "buttonText disabled initialValue multiline placeholder rows value".split(
      " ",
    ),
  ],
  ["cf-tab", "disabled selected value".split(" ")],
  ["cf-tab-list", "orientation variant".split(" ")],
  ["cf-tab-panel", "value".split(" ")],
  ["cf-tabs", "orientation value".split(" ")],
  ["cf-tags", "readonly tags".split(" ")],
  ["cf-text", "block tone truncate variant".split(" ")],
  [
    "cf-textarea",
    "autoResize autocomplete autofocus cols disabled error maxlength minlength name placeholder readonly required resize rows size spellcheck timingDelay timingStrategy value wrap"
      .split(" "),
  ],
  ["cf-theme", "theme".split(" ")],
  ["cf-url-param", "name value".split(" ")],
  ["cf-vscroll", "fadeEdges flex showScrollbar snapToBottom".split(" ")],
  [
    "cf-vstack",
    "align gap justify padding pb pl pr pt px py reverse wrap".split(" "),
  ],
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
  styleChanged?: (element: DomElement) => void,
): Writer {
  if (
    name !== undefined && svgTags.has((node as DomElement).localName)
  ) {
    return {
      write: (value) => updateGeometry(node as DomElement, name, value),
      refused: () => name,
    };
  }
  const writer = name !== undefined && sink.kind === "ComponentProperty"
    ? propertyWriter(node as DomElement, sink.property, registry, component)
    : { write: textOrAttributeWriter(node, name, sink) };
  const target = sink.kind === "ComponentProperty" ? sink.property : name;
  const field = target?.toLowerCase();
  const style = sink.kind === "Style"
    ? field === "style" || field === "transition"
    : field === "style" &&
      (sink.kind === "Attribute" || sink.kind === "Trusted" ||
        (component && sink.kind === "ComponentProperty"));
  return {
    dispose: writer.dispose,
    refused:
      target !== undefined && (sink.kind === "Style" || field === "style")
        ? (value, constant) =>
          refusedDeclaration(
            node as DomElement,
            target,
            scalarText(value) ?? value,
            constant,
          )
        : undefined,
    write(value) {
      try {
        const accepted = writer.write(value);
        if (style) styleChanged?.(node as DomElement);
        return accepted;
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
      if (value instanceof UnavailableValue) {
        const withheld = sink.kind === "Text" && value.reason === "refused";
        node.textContent = withheld ? WITHHELD_TEXT : "";
        return true;
      }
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
    case "InsideLink":
    case "OutsideLink":
    case "Title":
    case "BlobSource":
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
  if (!acceptsAttribute(element.localName, lower)) return false;
  // The link sinks bind the only destination an anchor has.
  if (element.localName === "a" && lower === "href") return false;
  if (element.localName === "cf-markdown" && lower === "content") {
    if (typeof value !== "string") {
      element.removeAttribute("content");
      return value === undefined;
    }
    element.setAttribute("content", value);
    return true;
  }
  if (lower === "style") {
    return sink !== "Url" && writeStyle(element, lower, value);
  }
  const url = URL_ATTRIBUTES.has(lower) || sink === "Url";
  if (
    value === undefined || (value === false && BOOLEAN_ATTRIBUTES.has(lower))
  ) {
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

/** Whether a template can set this lowercase attribute on an element. */
function acceptsAttribute(tag: string, name: string): boolean {
  if (blockedAttribute(name)) return false;
  if (
    COMMON_ATTRIBUTES.has(name) || name.startsWith("aria-") ||
    name.startsWith("data-")
  ) return true;
  // Every other component value reaches a declared property.
  if (tag.includes("-")) {
    return tag === "cf-markdown" && name === "content";
  }
  return ["*", tag].some((key) => elementAttributes.get(key)?.includes(name));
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

/**
 * Reads a position by its field names. A plan without names numbers the
 * columns in field-name order.
 */
function mapPosition(value: unknown) {
  if (!isPlainObject(value)) throw new TypeError("Expected a map position");
  const lat = value.lat ?? value[0], lng = value.lng ?? value[1];
  if (typeof lat !== "number" || typeof lng !== "number") {
    throw new TypeError("Expected a map position");
  }
  return { lat, lng };
}

/** Checks the values that a view supplies for the map's properties. */
function mapProperty(property: string, value: unknown) {
  if (property === "center") return mapPosition(value);
  if (property !== "markers") return value;
  if (!Array.isArray(value)) throw new TypeError("Expected map markers");
  return value.map((item: unknown) => {
    if (!isPlainObject(item)) throw new TypeError("Expected a map marker");
    const title = item.title ?? item[1];
    if (title !== undefined && typeof title !== "string") {
      throw new TypeError("Expected a map marker");
    }
    return { position: mapPosition(item.position ?? item[0]), title };
  });
}

/** Binds a component property and captures the value used for a reset. */
function propertyWriter(
  element: DomElement,
  property: string,
  registry: ComponentBindingRegistry | undefined,
  component: boolean,
): Writer {
  if (element.localName === "cf-iframe") return { write: () => false };
  if (component && element.localName === "cf-tabs" && property === "$value") {
    property = "value";
  }
  // These inputs require an explicit data binding. The HTML attribute
  // named `profile` remains a URL sink.
  if (
    component && (
      (element.localName === "cf-cell-link" && property === "$cell") ||
      (element.localName === "cf-profile-badge" &&
        (property === "profile" || property === "$profile" ||
          property === "person" || property === "personPrincipal" ||
          property === "personAddress")) ||
      (element.localName === "cf-person-input" &&
        (property === "excludePrincipals" ||
          property === "excludeAddresses")) ||
      (element.localName === "cf-people" &&
        (property === "principals" || property === "addresses"))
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

  // Preserve the editor's title binding before falling back to HTML metadata.
  if (element.localName === "cf-code-editor" && property === "title") {
    const title = registry?.bindProperty?.(element, property);
    if (title) return bindingWriter(title);
  }
  if (
    component && (lower.startsWith("aria-") ||
      (lower.startsWith("data-") && !lower.startsWith("data-ui-")) ||
      lower === "id" || lower === "title" || lower === "role")
  ) {
    return {
      write: (value) => writeAttribute(element, lower, value, "Attribute"),
    };
  }
  const binding = registry?.bindProperty?.(element, property);
  if (binding) return bindingWriter(binding);
  const custom = element.localName.includes("-");
  const allowed = custom
    ? component &&
      componentProperties.get(element.localName)?.includes(property)
    : SAFE_PROPERTIES.has(property);
  if (!allowed) return { write: () => false };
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
        value === undefined
          ? initial
          : element.localName === "cf-map"
          ? mapProperty(property, value)
          : value,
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
