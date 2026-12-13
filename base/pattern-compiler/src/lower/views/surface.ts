/** Selects sinks on the declarative HTML and component render surface. */

import type { SinkClass } from "../../plan/schema.ts";

// The compiler rejects unsafe authored destinations before the row-client's
// runtime sink checks. These names follow its render surface.
const ACTIVE_TAGS = new Set(
  "applet base embed fencedframe frame frameset iframe link meta object portal script style"
    .split(" "),
);

const SVG_TAGS = new Set(["svg", "g", "path", "circle", "rect", "line"]);

const HTML_TAGS = new Set(
  ("a abbr address area article aside audio b bdi bdo blockquote br button canvas caption " +
    "cite code col colgroup data datalist dd del details dfn dialog div dl dt em fieldset " +
    "figcaption figure footer form h1 h2 h3 h4 h5 h6 header hgroup hr i img input ins kbd " +
    "label legend li main map mark menu meter nav ol optgroup option output p picture pre " +
    "progress q rp rt ruby s samp search section select slot small source span strong sub " +
    "summary sup table tbody td template textarea tfoot th thead time tr track u ul var " +
    "video wbr").split(" "),
);

const URL_ATTRIBUTES = new Set(
  "action background cite data formaction href longdesc manifest poster profile src usemap xlink:href"
    .split(" "),
);

const BLOCKED_NAMES = new Set(
  ("__proto__ archive attributionsrc codebase constructor dangerouslysetinnerhtml http-equiv " +
    "imagesrcset innerhtml innertext is outerhtml outertext ping prototype srcdoc srcset textcontent")
    .split(" "),
);

const PRESENCE_ATTRIBUTES = new Set(
  ("allowfullscreen async autofocus autoplay checked controls default defer disabled " +
    "formnovalidate inert ismap loop multiple muted nomodule novalidate open playsinline " +
    "readonly required reversed selected").split(" "),
);

const NATIVE_PROPERTIES = new Map([
  ["checked", "checked"],
  ["defaultchecked", "defaultChecked"],
  ["defaultvalue", "defaultValue"],
  ["disabled", "disabled"],
  ["indeterminate", "indeterminate"],
  ["multiple", "multiple"],
  ["readonly", "readOnly"],
  ["required", "required"],
  ["selected", "selected"],
  ["value", "value"],
]);

const CSS_PROPERTIES = new Set(
  ("align-items background-color border-color border-radius border-style border-width " +
    "color display flex-direction flex-grow flex-shrink font-size font-style font-weight " +
    "gap height justify-content letter-spacing line-height margin margin-bottom margin-left " +
    "margin-right margin-top max-height max-width min-height min-width opacity overflow " +
    "padding padding-bottom padding-left padding-right padding-top text-align text-decoration " +
    "border border-bottom border-left border-right border-top box-shadow box-sizing " +
    "cursor flex flex-basis flex-wrap font-family grid-template-columns grid-template-rows " +
    "object-fit overflow-x overflow-y text-overflow transition visibility white-space width")
    .split(" "),
);

const TWO_WAY_EVENTS = new Map([
  ["cf-input/$value", "cf-input"],
  ["cf-textarea/$value", "cf-input"],
  ["cf-select/$value", "cf-change"],
  ["cf-checkbox/$checked", "cf-change"],
  ["cf-switch/$checked", "cf-change"],
]);

/** Whether an authored event requests the capture phase. */
export function captureEvent(name: string): boolean {
  return /^on(?:[A-Z][A-Za-z0-9]*|cf-[a-z0-9-]+)Capture$/.test(name) &&
    name !== "onGotPointerCapture" && name !== "onLostPointerCapture";
}

/** A named target and the browser operation it permits. */
export interface AttributeTarget {
  readonly name: string;
  readonly sink: SinkClass;
  readonly presence: boolean;
  /** Whether this sink can use an inline plan constant. */
  readonly constant: boolean;
  readonly event?: string;
}

/** Identifies tags that can create active browser content. */
export function activeTag(tag: string): boolean {
  return ACTIVE_TAGS.has(tag.toLowerCase());
}

/** Identifies the compiler's native HTML element surface. */
export function nativeTag(tag: string): boolean {
  return HTML_TAGS.has(tag) || SVG_TAGS.has(tag);
}

/** Normalizes listener names without converting them into inline attributes. */
export function eventName(
  name: string,
  component: boolean,
): string | undefined {
  if (name === "onDoubleClick") return "dblclick";
  if (/^on[A-Z][A-Za-z0-9]*$/.test(name)) return name.slice(2).toLowerCase();
  if (component && /^oncf-[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name)) {
    return name.slice(2);
  }
}

/** Resolves the authored attribute to a safe attribute, style, or property. */
export function attributeTarget(
  tag: string,
  authored: string,
  component: boolean,
): AttributeTarget | undefined {
  const lower = authored.toLowerCase();
  if (
    BLOCKED_NAMES.has(lower) || lower.startsWith("on") || lower === "form" ||
    (tag === "form" && lower === "action") ||
    ((tag === "input" || tag === "button") && lower === "formaction")
  ) return;

  if (lower === "style" || URL_ATTRIBUTES.has(lower)) {
    return {
      name: lower,
      sink: { variant: lower === "style" ? "Style" : "Url" },
      presence: false,
      constant: !component,
    };
  }
  if (component) {
    if (/^(?:aria|data)-[a-z0-9-]+$/.test(authored) || authored === "role") {
      return {
        name: authored,
        sink: { variant: "Attribute" },
        presence: false,
        constant: false,
      };
    }
    const event = TWO_WAY_EVENTS.get(`${tag}/${authored}`);
    const property = event || (tag === "cf-drag-source" && authored === "$cell")
      ? authored.slice(1)
      : authored === "class"
      ? "className"
      : authored;
    if (!/^[a-z_][a-z0-9_]*$/i.test(property)) return;
    return {
      name: property,
      sink: { variant: "ComponentProperty", property },
      presence: false,
      constant: true,
      event,
    };
  }

  if (SVG_TAGS.has(tag)) {
    const name = authored.replace(
      /^stroke(Width|Linecap|Linejoin)$/,
      "stroke-$1",
    );
    return {
      name: ["viewBox", "preserveAspectRatio"].includes(name)
        ? name
        : name.toLowerCase(),
      sink: { variant: "Attribute" },
      presence: false,
      constant: true,
    };
  }
  const property = NATIVE_PROPERTIES.get(lower);
  const presence = PRESENCE_ATTRIBUTES.has(lower);
  if (
    property && (presence || lower !== "value" ||
      /^(?:input|textarea|select|option|button|meter|progress|li|output)$/.test(
        tag,
      ))
  ) {
    return {
      name: lower,
      sink: { variant: "ComponentProperty", property },
      presence,
      constant: presence || (lower === "value" &&
        tag !== "textarea" && tag !== "select" && tag !== "output"),
    };
  }
  return {
    name: lower === "classname" ? "class" : lower === "htmlfor" ? "for" : lower,
    sink: { variant: "Attribute" },
    presence,
    constant: true,
  };
}

/** SVG paint attributes can otherwise load external resources via url(). */
export function acceptsPaint(
  tag: string,
  name: string,
  value: unknown,
): boolean {
  if (!SVG_TAGS.has(tag) || (name !== "fill" && name !== "stroke")) return true;
  return typeof value === "string" && safeCssValue(value.trim());
}

/** Checks static URL and CSS values against the renderer's sink constraints. */
export function acceptsStatic(sink: SinkClass, value: unknown): boolean {
  if (sink.variant === "Url") {
    return typeof value === "string" && (value === "" ||
      (/^(?:https?:\/\/|mailto:|\/(?!\/)|\.\.?\/|#)/i.test(value) &&
        // deno-lint-ignore no-control-regex
        !/[\\\s\u0000-\u001f\u007f]/u.test(value) &&
        URL.canParse(value, "https://row-client.invalid/")));
  }
  if (sink.variant === "Style") {
    return typeof value === "string" &&
      value.split(";").map((part) => part.trim()).filter(Boolean).every(
        (part) => {
          const colon = part.indexOf(":");
          return colon > 0 &&
            CSS_PROPERTIES.has(part.slice(0, colon).trim().toLowerCase()) &&
            safeCssValue(part.slice(colon + 1).trim());
        },
      );
  }
  return true;
}

/** Checks nested color, token and arithmetic expressions from the inside out. */
function safeCssValue(value: string): boolean {
  value = value.replace(/"[- a-z0-9_]+"|'[- a-z0-9_]+'/gi, "font");
  if (/\/\*|\*\//.test(value)) return false;
  for (let depth = 0; value.includes("(") && depth < 12; depth++) {
    const next = value.replace(
      /([a-z0-9_-]+)\(([^()]*)\)/gi,
      (full, name: string, args: string) => {
        if (/^var$/i.test(name)) {
          return /^\s*--[a-z0-9_-]+\s*(,[- a-z0-9#.,%+]+)?$/i.test(args)
            ? "token"
            : full;
        }
        return /^(calc|rgba?|hsla?)$/i.test(name) &&
            /^[- a-z0-9#.,%+*/]+$/i.test(args)
          ? "value"
          : full;
      },
    );
    if (next === value) return false;
    value = next;
  }
  return /^[- a-z0-9_#.,%+]+$/i.test(value);
}
