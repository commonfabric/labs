import type { DomElement, DomHost, DomNode } from "./dom.ts";
import type {
  EventBinding,
  HoleId,
  SinkClass,
  TemplateDef,
  TemplateNode,
} from "./ir.ts";
import { writeAttribute } from "./sinks.ts";

type Path = readonly number[];

interface Target {
  readonly path: Path;
  readonly name?: string;
  readonly sink: SinkClass;
  readonly component: boolean;
}

interface ConstantTarget extends Target {
  readonly value: unknown;
}

interface EventTarget {
  readonly path: Path;
  readonly eventType: string;
  readonly names: readonly string[];
}

interface RegionTarget {
  readonly path: Path;
  readonly arms: ReadonlyMap<number, number>;
  readonly fallback?: number;
}

interface Blueprint {
  readonly tree: DomNode;
  readonly holes: ReadonlyMap<HoleId, readonly Target[]>;
  readonly constants: readonly ConstantTarget[];
  readonly rejectedConstants: boolean;
  readonly regions: readonly RegionTarget[];
  readonly lists: readonly Path[];
  readonly slots: readonly Path[];
  readonly events: readonly EventTarget[];
}

const BLOCKED_TAGS = new Set(["base", "embed", "object", "script", "style"]);

/** Builds a reusable DOM blueprint and records the structural paths it owns. */
export function compileTemplate(
  document: DomHost,
  definition: TemplateDef,
  constants: ReadonlyMap<number, unknown>,
): Blueprint {
  const tree = document.createElement("template").content ??
    document.createDocumentFragment();
  const dom = tree.ownerDocument ?? document;
  const holes = new Map<HoleId, Target[]>();
  const properties: ConstantTarget[] = [];
  const regions: RegionTarget[] = [];
  const lists: Path[] = [];
  const slots: Path[] = [];
  const events: EventTarget[] = [];
  let rejectedConstants = false;

  function addHole(hole: HoleId, path: Path, name?: string, component = false) {
    const declaration = definition.holes.get(hole);
    if (!declaration) throw new Error("Template references an undeclared hole");
    const targets = holes.get(hole) ?? [];
    targets.push({ path, name, component, sink: declaration.sink });
    holes.set(hole, targets);
  }

  function visit(node: TemplateNode, parent: DomNode, prefix: Path) {
    const path = [...prefix, parent.childNodes.length];
    switch (node.kind) {
      case "Fragment":
        for (const child of node.children) visit(child, parent, prefix);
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
        });
        parent.insertBefore(dom.createComment("region"), null);
        break;
      case "List":
        lists.push(path);
        parent.insertBefore(dom.createComment("list"), null);
        break;
      case "Application":
      case "MemberView":
        slots.push(path);
        parent.insertBefore(dom.createComment("slot"), null);
        break;
      case "Element":
      case "Component": {
        const component = node.kind === "Component";
        const tag = component ? node.component : node.tag;
        if (BLOCKED_TAGS.has(tag.toLowerCase())) {
          throw new Error("Template tag is outside the HTML render surface");
        }
        const element = dom.createElement(tag);
        for (
          const [name, attribute] of component
            ? node.properties
            : node.attributes
        ) {
          if (attribute.kind === "Hole") {
            addHole(attribute.hole, path, name, component);
          } else {
            if (!constants.has(attribute.value)) {
              throw new Error("Missing template constant");
            }
            const value = constants.get(attribute.value);
            if (component) {
              properties.push({
                path,
                name,
                component,
                sink: { kind: "ComponentProperty", property: name },
                value,
              });
            } else if (!writeAttribute(element, name, value)) {
              rejectedConstants = true;
            }
          }
        }
        for (const [eventType, binding] of node.events) {
          events.push({ path, eventType, names: handleNames(binding) });
        }
        parent.insertBefore(element, null);
        for (const child of node.children) {
          visit(child, childContainer(element), path);
        }
        break;
      }
    }
  }

  visit(definition.root, tree, []);
  return {
    tree,
    holes,
    constants: properties,
    rejectedConstants,
    regions,
    lists,
    slots,
    events,
  };
}

/** Resolves a structural target on a fresh clone. */
export function atPath(root: DomNode, path: Path): DomNode {
  let node = root;
  for (const index of path) node = childContainer(node).childNodes[index];
  return node;
}

function childContainer(node: DomNode): DomNode {
  return (node as DomElement).content ?? node;
}

/** Collects declared handles from the gesture and its lookup arguments. */
function handleNames(binding: EventBinding): string[] {
  const names = new Set<string>();
  for (
    const args of [
      binding.arguments,
      ...binding.lookups.map((lookup) => lookup.parameters),
    ]
  ) {
    for (const argument of args.values()) {
      if (argument.kind === "Handle") names.add(argument.name);
    }
  }
  return [...names];
}
