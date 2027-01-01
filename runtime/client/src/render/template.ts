import { refusedDeclaration } from "./css.ts";
import type { DomElement, DomHost, DomNode } from "./dom.ts";
import type {
  Attribute,
  EventBinding,
  GuestNode,
  HoleId,
  SinkClass,
  TemplateDef,
  TemplateNode,
  ValueShape,
} from "./ir.ts";
import { isFormDestination, writeAttribute } from "./sinks.ts";
import {
  computedGeometry,
  svgNamespace,
  svgTags,
  writeGeometry,
} from "./svg.ts";
import { isUrlParameter } from "./url-parameter.ts";

type Path = readonly number[];

interface Target {
  readonly path: Path;
  readonly name?: string;
  readonly sink: SinkClass;
  readonly component: boolean;

  /** Names to restore before the component receives the value. */
  readonly shape?: ValueShape;
}

interface ConstantTarget extends Target {
  readonly value: unknown;
}

/** Surface declared by the template around a reviewed control. */
interface ReviewSurface {
  /** Name matched against the field's UI contract. */
  readonly pattern: string;

  /** Ordered evidence names from the static template. */
  readonly integrity: readonly string[];
}

interface EventTarget {
  readonly guest?: boolean;
  readonly review?:
    & Extract<EventBinding["target"], { kind: "Reviewed" }>
    & ReviewSurface
    & { readonly action: string };
  readonly path: Path;
  readonly eventType: string;
  readonly handles: readonly string[];
  readonly payload: readonly string[];
}

interface RegionTarget {
  readonly path: Path;

  /** Whether the region is inside a drawing. */
  readonly drawing: boolean;

  readonly arms: ReadonlyMap<number, number>;
  readonly fallback?: number;
}

interface DisplayTarget {
  readonly path: Path;
  readonly output: boolean;
  readonly attributes: ReadonlyMap<string, Attribute>;
}

interface Blueprint {
  readonly guests: readonly { path: Path; node: GuestNode; index: number }[];
  readonly displays: readonly DisplayTarget[];
  readonly cellLinks: readonly Path[];
  readonly spaceActs: readonly Path[];

  /** Elements that share a value with the page's URL, with their event. */
  readonly urlParameters: readonly {
    path: Path;
    name: string;
    change: number;
  }[];
  readonly tree: DomNode;
  readonly holes: ReadonlyMap<HoleId, readonly Target[]>;
  readonly constants: readonly ConstantTarget[];

  /** For each refused constant, the style declaration to name, if any. */
  readonly rejectedConstants: readonly (string | undefined)[];

  readonly regions: readonly RegionTarget[];
  readonly lists: readonly {
    path: Path;
    windowId: number;

    /** Whether the list is inside a drawing. */
    drawing: boolean;
  }[];
  readonly slots: readonly { path: Path; member?: HoleId }[];
  readonly events: readonly EventTarget[];
  readonly forms: readonly Path[];

  /** Elements whose `aria-busy` the template sets. */
  readonly busy: readonly Path[];

  /** Paths whose static transitions need a preference check on each clone. */
  readonly transitions: readonly Path[];
}

const BLOCKED_TAGS = new Set([
  "applet",
  "base",
  "embed",
  "fencedframe",
  "foreignobject",
  "frame",
  "frameset",
  "iframe",
  "link",
  "meta",
  "object",
  "portal",
  "script",
  "style",
]);

/** A compilation failure whose message identifies a rejected destination. */
export class TemplateCompileError extends Error {}

/**
 * Builds a reusable DOM blueprint and records the structural paths it owns. The
 * nodes of a `drawing` are put inside an `svg` of another template.
 */
export function compileTemplate(
  document: DomHost,
  definition: TemplateDef,
  constants: ReadonlyMap<number, unknown>,
  drawing = false,
): Blueprint {
  const template = document.createElement("template");
  const container = childContainer(template);
  const tree = container === template
    ? document.createDocumentFragment()
    : container;
  const dom = tree.ownerDocument ?? document;
  const holes = new Map<HoleId, Target[]>();
  const properties: ConstantTarget[] = [];
  const regions: RegionTarget[] = [];
  const lists: { path: Path; windowId: number; drawing: boolean }[] = [];
  const slots: { path: Path; member?: HoleId }[] = [];
  const events: EventTarget[] = [];
  const forms: Path[] = [];
  const busy: Path[] = [];
  const transitions: Path[] = [];
  const guests: { path: Path; node: GuestNode; index: number }[] = [];
  const displays: DisplayTarget[] = [];
  const cellLinks: Path[] = [];
  const spaceActs: Path[] = [];
  const urlParameters: { path: Path; name: string; change: number }[] = [];
  const rejectedConstants: (string | undefined)[] = [];

  function addHole(
    hole: HoleId,
    path: Path,
    name?: string,
    component = false,
    shape?: ValueShape,
  ) {
    const declaration = definition.holes.get(hole);
    if (!declaration) {
      throw new TemplateCompileError("Template references an undeclared hole");
    }
    const targets = holes.get(hole) ?? [];
    targets.push({ path, name, component, sink: declaration.sink, shape });
    holes.set(hole, targets);
  }

  function visit(
    node: TemplateNode,
    parent: DomNode,
    prefix: Path,
    inSvg = false,
    surface?: ReviewSurface,
  ) {
    if (inSvg && node.kind === "Text" && !node.value.trim()) return;
    if (
      inSvg && !["Element", "Fragment", "Region", "List"].includes(node.kind)
    ) throw new TemplateCompileError("SVG accepts only shapes");
    const path = [...prefix, parent.childNodes.length];
    switch (node.kind) {
      case "Fragment":
        for (const child of node.children) {
          visit(child, parent, prefix, inSvg, surface);
        }
        break;
      case "Text":
        parent.insertBefore(dom.createTextNode(node.value), null);
        break;
      case "Hole":
        addHole(node.hole, path);
        parent.insertBefore(dom.createTextNode(""), null);
        break;
      case "Region":
        regions.push({
          path,
          arms: new Map(node.arms),
          fallback: node.default,
          drawing: inSvg,
        });
        parent.insertBefore(dom.createComment("region"), null);
        break;
      case "List":
        lists.push({ path, windowId: node.windowId, drawing: inSvg });
        parent.insertBefore(dom.createComment("list"), null);
        break;
      case "Application":
      case "MemberView":
        slots.push({
          path,
          member: node.kind === "MemberView" ? node.member : undefined,
        });
        parent.insertBefore(dom.createComment("slot"), null);
        break;
      case "Guest": {
        guests.push({ path, node, index: events.length });
        for (const eventType of node.events.keys()) {
          events.push({
            path,
            eventType,
            guest: true,
            handles: [],
            payload: [],
          });
        }
        parent.insertBefore(dom.createElement("cf-iframe"), null);
        break;
      }
      case "Element":
      case "Component": {
        const component = node.kind === "Component";
        const tag = component ? node.component : node.tag;
        const lowerTag = tag.toLowerCase();
        if (BLOCKED_TAGS.has(lowerTag)) {
          throw new TemplateCompileError(
            `Template tag <${lowerTag}> is outside the HTML render surface`,
          );
        }
        if (component && lowerTag === "cf-cell-link") cellLinks.push(path);
        if (lowerTag === "cf-space-act") {
          if (!component || node.children.length || node.events.size) {
            throw new TemplateCompileError("Invalid space control");
          }
          spaceActs.push(path);
        }
        if (lowerTag === "cf-url-param") {
          const name = component ? node.properties.get("name") : undefined;
          const parameter = name?.kind === "Constant" &&
            constants.get(name.value);
          const change = node.events.get("cf-change");
          if (
            !component || node.children.length || node.events.size !== 1 ||
            change?.prediction.kind !== "SessionLocal" ||
            !isUrlParameter(parameter)
          ) throw new TemplateCompileError("Invalid URL parameter");
          urlParameters.push({ path, name: parameter, change: events.length });
        }
        if (lowerTag === "cf-iframe") {
          throw new TemplateCompileError(
            "Template guest frames require a guest declaration",
          );
        }
        const svg = inSvg || lowerTag === "svg";
        if (svg && (component || !svgTags.has(tag) || node.events.size)) {
          throw new TemplateCompileError("Invalid SVG element");
        }
        if (!svg && svgTags.has(lowerTag)) {
          throw new TemplateCompileError("SVG shape outside of an SVG");
        }
        const element = svg
          ? dom.createElementNS(svgNamespace, tag)
          : dom.createElement(tag);
        parent.insertBefore(element, null);
        const attributes = component ? node.properties : node.attributes;
        // A preview can replace only ordinary text. Never take ownership of a
        // subtree, a trusted hole, or another control's event destination.
        const ordinary = (name: string) => {
          const attr = attributes.get(name);
          return attr?.kind !== "Hole" ||
            definition.holes.get(attr.hole)?.sink.kind !== "Trusted";
        };
        if (
          !svg && attributes.has("data-pending-output") &&
          ordinary("data-pending-output") &&
          !component && lowerTag === "span" &&
          !node.events.size && !attributes.has("aria-busy") &&
          node.children.length <= 1 &&
          node.children.every((child) =>
            child.kind === "Text" ||
            (child.kind === "Hole" &&
              definition.holes.get(child.hole)?.sink.kind === "Text")
          )
        ) {
          displays.push({ path, output: true, attributes });
        }
        if (
          !svg && attributes.has("data-pending-group") &&
          attributes.has("data-pending-text") &&
          (lowerTag === "button" || lowerTag === "cf-textarea") &&
          [
            "data-pending-group",
            "data-pending-text",
            "aria-pressed",
            "data-pending-pressed",
            "data-pending-rest",
          ].every(
            ordinary,
          )
        ) {
          displays.push({ path, output: false, attributes });
        }
        if (lowerTag === "cf-markdown" && node.children.length) {
          const [child] = node.children;
          if (
            node.children.length !== 1 || attributes.has("content") ||
            (child.kind !== "Text" && child.kind !== "Hole")
          ) {
            throw new TemplateCompileError(
              "Markdown requires a single text source",
            );
          }
          const target = {
            path,
            name: "content",
            component,
            sink: { kind: "Attribute" } as const,
          };
          if (child.kind === "Text") {
            properties.push({ ...target, value: child.value });
          } else {
            const declaration = definition.holes.get(child.hole);
            if (declaration?.sink.kind !== "Text") {
              throw new TemplateCompileError("Expected Markdown text");
            }
            const targets = holes.get(child.hole) ?? [];
            targets.push(target);
            holes.set(child.hole, targets);
          }
        }
        if (lowerTag === "form") forms.push(path);
        let pattern: string | undefined;
        let integrity: string | undefined;
        let action: string | undefined;
        for (const [name, attribute] of attributes) {
          if (svg) {
            if (attribute.kind === "Hole") {
              const sink = definition.holes.get(attribute.hole)?.sink;
              if (sink?.kind !== "Attribute" || !computedGeometry(name)) {
                throw new TemplateCompileError("Invalid SVG attribute");
              }
              addHole(attribute.hole, path, name);
            } else if (
              !writeGeometry(element, name, constants.get(attribute.value))
            ) {
              throw new TemplateCompileError("Invalid SVG attribute");
            }
            continue;
          }
          if (isFormDestination(lowerTag, name.toLowerCase())) {
            throw new TemplateCompileError(
              "Template cannot set a native form submission destination",
            );
          }
          if (name.toLowerCase().startsWith("data-ui-")) {
            const value = attribute.kind === "Constant" &&
              constants.get(attribute.value);
            if (typeof value !== "string" || !value.trim()) {
              throw new TemplateCompileError(
                "Expected a static UI declaration",
              );
            }
            if (name === "data-ui-pattern") pattern = value;
            else if (name === "data-ui-event-integrity") integrity = value;
            else if (name === "data-ui-action") action = value;
            else throw new TemplateCompileError("Unknown UI declaration");
          }
          if (attribute.kind === "Hole") {
            addHole(attribute.hole, path, name, component, attribute.shape);
          } else {
            if (!constants.has(attribute.value)) {
              throw new TemplateCompileError("Missing template constant");
            }
            const value = constants.get(attribute.value);
            if (component && !name.startsWith("data-ui-")) {
              properties.push({
                path,
                name,
                component,
                sink: { kind: "ComponentProperty", property: name },
                value,
              });
            } else if (!writeAttribute(element, name, value)) {
              rejectedConstants.push(
                name.toLowerCase() === "style"
                  ? refusedDeclaration(element, name, value, true)
                  : undefined,
              );
            } else if (
              name.toLowerCase() === "style" &&
              element.style.getPropertyValue?.("transition")
            ) {
              transitions.push(path);
            }
          }
        }
        if (pattern || integrity) {
          if (!pattern || !integrity) {
            throw new TemplateCompileError("Incomplete UI surface declaration");
          }
          surface = { pattern, integrity: integrity.trim().split(/\s+/) };
        }
        if (attributes.has("aria-busy")) busy.push(path);
        for (const [eventType, binding] of node.events) {
          const event = { path, eventType, ...eventInputs(binding) };
          if (binding.target.kind === "Reviewed") {
            if (!surface || !action) {
              throw new TemplateCompileError("Missing reviewed UI declaration");
            }
            events.push({
              ...event,
              review: { ...binding.target, ...surface, action },
            });
          } else events.push(event);
        }
        if (lowerTag === "cf-markdown") break;
        for (const child of node.children) {
          visit(child, childContainer(element), path, svg, surface);
        }
        break;
      }
    }
  }

  visit(definition.root, tree, [], drawing);
  return {
    tree,
    holes,
    busy,
    constants: properties,
    guests,
    displays,
    cellLinks,
    spaceActs,
    urlParameters,
    rejectedConstants,
    regions,
    lists,
    slots,
    events,
    forms,
    transitions,
  };
}

/** Resolves a structural target on a fresh clone. */
export function atPath(root: DomNode, path: Path): DomNode {
  let node = root;
  for (const index of path) node = childContainer(node).childNodes[index];
  return node;
}

/** Resolves inert children only for an HTML template with a fragment. */
function childContainer(node: DomNode): DomNode {
  if (
    node.nodeType === 1 && "localName" in node && node.localName === "template"
  ) {
    const content = (node as DomElement).content;
    if (
      typeof content === "object" && content !== null &&
      "nodeType" in content && content.nodeType === 11 &&
      "childNodes" in content && content.childNodes != null
    ) return content as DomNode;
  }
  return node;
}

/** Collects host-supplied arguments for the gesture and its lookups. */
function eventInputs(binding: EventBinding) {
  const handles = new Set<string>();
  const payload = new Set<string>();
  for (
    const args of [
      binding.arguments,
      ...binding.lookups.map((lookup) => lookup.parameters),
    ]
  ) {
    for (const argument of args.values()) {
      if (argument.kind === "Handle") handles.add(argument.name);
      if (argument.kind === "Payload") payload.add(argument.name);
    }
  }
  return {
    handles: [...handles],
    payload: [...payload],
  };
}
