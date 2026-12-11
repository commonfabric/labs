import type {
  Change,
  InstanceId,
  InstanceRef,
  ListKey,
  ListRef,
  MountParent,
  RenderEvent,
  RenderIssue,
} from "./change.ts";
import type { DomContainer, DomElement, DomHost, DomNode } from "./dom.ts";
import type { HoleId, TemplateDef, TemplateKey } from "./ir.ts";
import { type ComponentBindingRegistry, makeWriter } from "./sinks.ts";
import { atPath, compileTemplate } from "./template.ts";

type Blueprint = ReturnType<typeof compileTemplate>;
type Report = (
  issue: Omit<Extract<RenderIssue, { kind: "sink-violation" }>, "changeIndex">,
) => void;
type Fault = "unknown-target" | "invalid-change" | "invalid-template";

interface TemplateEntry {
  readonly definition: TemplateDef;
  readonly constants: ReadonlyMap<number, unknown>;
  blueprint?: Blueprint | null;
}

interface MountSlot {
  readonly anchor: DomNode;
  child?: Mounted;
}

interface Slot extends MountSlot {
  readonly kind: "slot";
}

interface Region extends MountSlot {
  readonly kind: "region";
  readonly arms: ReadonlyMap<number, number>;
  readonly fallback?: number;
  selection?: { readonly arm: number | undefined };
}

interface List {
  readonly anchor: DomNode;
  readonly items: Map<ListKey, Mounted>;
}

interface Mounted {
  readonly instance: InstanceRef;
  readonly templateKey: TemplateKey;
  readonly first: DomNode;
  readonly last: DomNode;
  readonly holes: Map<HoleId, readonly HoleWriter[]>;
  readonly regions: readonly Region[];
  readonly slots: readonly Slot[];
  readonly lists: readonly List[];
  readonly listeners: (() => void)[];
  readonly children: Set<Mounted>;
  owner?: Mounted;
  slot?: Slot | Region;
  list?: List;
  item?: { key: ListKey };
}

interface HoleWriter {
  readonly node: DomNode;
  readonly editingValue: boolean;
  readonly write: (value: unknown) => boolean;
}

interface Destination {
  readonly owner?: Mounted;
  readonly slot?: Slot | Region;
  readonly list?: List;
}

/** Browser callbacks for declared gestures and core-side refusals. */
export interface RendererOptions {
  readonly onEvent?: (event: RenderEvent) => void;
  readonly onRefused?: (refusal: Extract<Change, { kind: "Refused" }>) => void;
  readonly components?: ComponentBindingRegistry;
}

/** Applies decoded changes to reusable templates under a single DOM root. */
export class Renderer {
  readonly #document: DomHost;
  readonly #root: DomContainer;
  readonly #options: RendererOptions;
  readonly #templates = new Map<string, Map<number, TemplateEntry>>();
  readonly #instances = new Map<InstanceId, Mounted>();
  readonly #roots = new Set<Mounted>();
  readonly #startComposition: EventListener;
  readonly #endComposition: EventListener;
  #composing: DomNode | null = null;
  #applying = false;
  #disposed = false;

  constructor(
    document: DomHost,
    root: DomContainer,
    options: RendererOptions = {},
  ) {
    this.#document = document;
    this.#root = root;
    this.#options = options;
    this.#startComposition = (event) => {
      this.#composing = event.target as DomNode | null;
    };
    this.#endComposition = () => {
      this.#composing = null;
    };
    root.addEventListener("compositionstart", this.#startComposition, true);
    root.addEventListener("compositionend", this.#endComposition, true);
  }

  /** Registers an immutable decoded template and its plan's constant table. */
  registerTemplate(
    key: TemplateKey,
    definition: TemplateDef,
    constants: ReadonlyMap<number, unknown> = new Map(),
  ): void {
    this.#assertOpen();
    let plan = this.#templates.get(key.planHash);
    if (!plan) this.#templates.set(key.planHash, plan = new Map());
    if (!plan.has(key.templateId)) {
      plan.set(key.templateId, { definition, constants });
    }
  }

  /** Applies commands in order and returns the addresses of refused writes. */
  apply(changes: readonly Change[]): RenderIssue[] {
    this.#assertOpen();
    if (this.#applying) {
      throw new Error(
        "Renderer changes must be applied outside an active batch",
      );
    }
    const issues: RenderIssue[] = [];
    this.#applying = true;
    try {
      for (const [changeIndex, change] of changes.entries()) {
        const fault = this.#apply(
          change,
          (issue) => issues.push({ ...issue, changeIndex }),
        );
        if (fault) issues.push({ kind: fault, changeIndex });
      }
    } finally {
      this.#applying = false;
    }
    return issues;
  }

  /** Releases mounted content, event registrations, and template blueprints. */
  dispose(): void {
    if (this.#disposed) return;
    if (this.#applying) {
      throw new Error("Cannot dispose the renderer during a batch");
    }
    this.#disposed = true;
    this.#composing = null;
    for (const root of this.#roots) this.#unmount(root);
    this.#root.removeEventListener(
      "compositionstart",
      this.#startComposition,
      true,
    );
    this.#root.removeEventListener(
      "compositionend",
      this.#endComposition,
      true,
    );
    this.#templates.clear();
  }

  #assertOpen(): void {
    if (this.#disposed) throw new Error("The renderer is disposed");
  }

  #apply(change: Change, report: Report): Fault | undefined {
    switch (change.kind) {
      case "Mount":
        return this.#mount(change, report);
      case "Refused":
        this.#options.onRefused?.(change);
        return;
      case "Unmount":
      case "SetHole":
      case "SetRegion": {
        const mounted = this.#instance(change.instance);
        if (!mounted) return "unknown-target";
        if (change.kind === "Unmount") {
          this.#unmount(mounted);
          return;
        }
        if (change.kind === "SetRegion") {
          return this.#setRegion(mounted, change, report);
        }
        return this.#setHole(mounted, change.hole, change.value, report);
      }
      case "ListInsert":
      case "ListMove":
      case "ListRemove":
      case "Rekey":
        return this.#changeList(change);
    }
  }

  #instance(ref: InstanceRef): Mounted | undefined {
    if (typeof ref === "number") return this.#instances.get(ref);
    return this.#instance(ref.instance)?.regions[ref.region]?.child;
  }

  #list(ref: ListRef): List | undefined {
    return this.#instance(ref.instance)?.lists[ref.list];
  }

  #destination(parent: MountParent): Destination | undefined {
    if (parent.kind === "root") return {};
    if (parent.kind === "list-item") {
      const owner = this.#instance(parent.list.instance);
      const list = owner?.lists[parent.list.list];
      if (list) return { owner, list };
      return;
    }
    const owner = this.#instance(parent.instance);
    const slot = parent.kind === "region"
      ? owner?.regions[parent.region]
      : owner?.slots[parent.slot];
    if (slot) return { owner, slot };
  }

  #mount(
    change: Extract<Change, { kind: "Mount" }>,
    report: Report,
  ): Fault | undefined {
    if (this.#instances.has(change.instance)) return "invalid-change";
    const destination = this.#destination(change.parent);
    if (!destination) return "unknown-target";
    if (destination.slot?.child) return "invalid-change";
    const prepared = this.#prepare(change.instance, change.templateKey, report);
    if (typeof prepared === "string") return prepared;
    this.#attach(prepared, destination);
  }

  /** Clones a blueprint and binds instance-local targets before insertion. */
  #prepare(
    instance: InstanceRef,
    templateKey: TemplateKey,
    report: Report,
  ): { mounted: Mounted; fragment: DomNode } | Fault {
    const entry = this.#templates.get(templateKey.planHash)?.get(
      templateKey.templateId,
    );
    if (!entry) return "unknown-target";
    if (entry.blueprint === undefined) {
      try {
        entry.blueprint = compileTemplate(
          this.#document,
          entry.definition,
          entry.constants,
        );
      } catch {
        entry.blueprint = null;
      }
    }
    const blueprint = entry.blueprint;
    if (!blueprint) return "invalid-template";
    const fragment = this.#document.importNode?.(blueprint.tree, true) ??
      blueprint.tree.cloneNode(true);
    const holes = new Map<HoleId, readonly HoleWriter[]>();
    const components = this.#options.components;
    for (const [hole, targets] of blueprint.holes) {
      holes.set(
        hole,
        targets.map(({ path, name, sink, component }) => {
          const node = atPath(fragment, path);
          return {
            node,
            editingValue: sink.kind === "ComponentProperty"
              ? sink.property === "value"
              : name?.toLowerCase() === "value",
            write: makeWriter(node, name, sink, components, component),
          };
        }),
      );
    }
    const regions = blueprint.regions.map((
      { path, arms, fallback },
    ): Region => ({
      kind: "region",
      anchor: atPath(fragment, path),
      arms,
      fallback,
    }));
    const lists = blueprint.lists.map((path) => ({
      anchor: atPath(fragment, path),
      items: new Map<ListKey, Mounted>(),
    }));
    const slots = blueprint.slots.map((path): Slot => ({
      kind: "slot",
      anchor: atPath(fragment, path),
    }));
    const listeners = blueprint.events.map(
      ({ path, eventType, names }, bindingIndex) => {
        const element = atPath(fragment, path) as DomElement;
        const listener: EventListener = (event) => {
          this.#dispatch(instance, element, bindingIndex, event, names);
        };
        element.addEventListener(eventType, listener);
        return () => element.removeEventListener(eventType, listener);
      },
    );

    const constants = blueprint.constants.map((
      { path, name, sink, component, value },
    ) => ({
      write: makeWriter(
        atPath(fragment, path),
        name,
        sink,
        components,
        component,
      ),
      value,
    }));
    for (const { write, value } of constants) {
      if (!write(value)) report({ kind: "sink-violation", templateKey });
    }
    if (blueprint.rejectedConstants) {
      report({ kind: "sink-violation", templateKey });
    }

    const first = this.#document.createComment("");
    const last = this.#document.createComment("");
    fragment.insertBefore(first, fragment.childNodes[0] ?? null);
    fragment.insertBefore(last, null);
    const mounted = {
      instance,
      templateKey,
      first,
      last,
      holes,
      regions,
      slots,
      lists,
      listeners,
      children: new Set<Mounted>(),
    };
    return { mounted, fragment };
  }

  #attach(
    { mounted, fragment }: { mounted: Mounted; fragment: DomNode },
    { owner, slot, list }: Destination,
  ): void {
    mounted.owner = owner;
    mounted.slot = slot;
    mounted.list = list;
    (owner?.children ?? this.#roots).add(mounted);
    if (slot) slot.child = mounted;
    if (typeof mounted.instance === "number") {
      this.#instances.set(mounted.instance, mounted);
    }
    if (!list) {
      const anchor = slot?.anchor ?? null;
      const parent = anchor ? anchor.parentNode! : this.#root;
      parent.insertBefore(fragment, anchor);
    }
  }

  /** Unlinks a whole instance and cancels each listener that it owns. */
  #unmount(mounted: Mounted): void {
    if (typeof mounted.instance === "number") {
      this.#instances.delete(mounted.instance);
    }
    (mounted.owner?.children ?? this.#roots).delete(mounted);
    if (mounted.slot) {
      mounted.slot.child = undefined;
      if (mounted.slot.kind === "region") mounted.slot.selection = undefined;
    }
    if (mounted.item) mounted.list!.items.delete(mounted.item.key);
    for (const stop of mounted.listeners) stop();
    for (const child of mounted.children) this.#unmount(child);
    for (const node of range(mounted)) {
      if (this.#composing && node.contains(this.#composing)) {
        this.#composing = null;
      }
      node.parentNode!.removeChild(node);
    }
  }

  #setHole(
    mounted: Mounted,
    hole: HoleId,
    value: unknown,
    report: Report,
  ): Fault | undefined {
    const writers = mounted.holes.get(hole);
    if (!writers) return "unknown-target";
    let accepted = true;
    for (const { node, editingValue, write } of writers) {
      if (editingValue && this.#composing && node.contains(this.#composing)) {
        continue;
      }
      if (!write(value)) accepted = false;
    }
    if (!accepted) {
      report({
        kind: "sink-violation",
        templateKey: mounted.templateKey,
        hole,
      });
    }
  }

  #setRegion(
    mounted: Mounted,
    change: Extract<Change, { kind: "SetRegion" }>,
    report: Report,
  ): Fault | undefined {
    const region = mounted.regions[change.region];
    if (!region) return "unknown-target";
    const arm = change.arm !== undefined && region.arms.has(change.arm)
      ? change.arm
      : undefined;
    if (region.selection && region.selection.arm === arm) return;
    const templateId = arm === undefined
      ? region.fallback
      : region.arms.get(arm);
    const prepared = templateId === undefined ? undefined : this.#prepare(
      { instance: mounted.instance, region: change.region },
      { planHash: mounted.templateKey.planHash, templateId },
      report,
    );
    if (typeof prepared === "string") return prepared;
    if (region.child) this.#unmount(region.child);
    if (prepared) this.#attach(prepared, { owner: mounted, slot: region });
    region.selection = { arm };
  }

  #changeList(
    change: Extract<
      Change,
      { kind: "ListInsert" | "ListMove" | "ListRemove" | "Rekey" }
    >,
  ): Fault | undefined {
    const list = this.#list(change.list);
    if (!list) return "unknown-target";
    if (change.kind === "Rekey") {
      const item = list.items.get(change.from);
      if (!item) return "unknown-target";
      const target = list.items.get(change.to);
      if (item === target) return;
      if (target) return "invalid-change";
      list.items.delete(change.from);
      item.item!.key = change.to;
      list.items.set(change.to, item);
      return;
    }
    if (change.kind === "ListRemove") {
      const item = list.items.get(change.key);
      if (!item) return "unknown-target";
      this.#unmount(item);
      return;
    }

    const before = change.before === undefined
      ? list.anchor
      : list.items.get(change.before)?.first;
    if (!before) return "unknown-target";
    if (change.kind === "ListInsert") {
      const item = this.#instances.get(change.item);
      if (!item) return "unknown-target";
      if (item.list !== list || item.item || list.items.has(change.key)) {
        return "invalid-change";
      }
      list.items.set(change.key, item);
      item.item = { key: change.key };
      before.parentNode!.insertBefore(item.first.parentNode!, before);
      return;
    }
    const item = list.items.get(change.key);
    if (!item) return "unknown-target";
    this.#move(item, before, list.anchor);
  }

  /** Moves a range while retaining focus and IME state on the edited element. */
  #move(item: Mounted, before: DomNode, anchor: DomNode): void {
    const after = item.last.nextSibling!;
    if (before === item.first || before === after) return;
    const parent = before.parentNode!;
    const nodes = range(item);
    if (parent.moveBefore) {
      for (const node of nodes) parent.moveBefore(node, before);
      return;
    }

    // With ordinary DOM insertion, rotate the neighboring range around an
    // edited item so the edited subtree stays connected.
    const active = this.#root.getRootNode?.().activeElement ??
      this.#document.activeElement;
    if (
      nodes.some((node) =>
        node.contains(active) || node.contains(this.#composing)
      )
    ) {
      let cursor = after;
      while (cursor !== before && cursor !== anchor) {
        cursor = cursor.nextSibling!;
      }
      if (cursor === before) {
        moveUntil(parent, after, before, item.first);
      } else {
        moveUntil(parent, before, item.first, after);
      }
      return;
    }
    for (const node of nodes) parent.insertBefore(node, before);
  }

  #dispatch(
    instance: InstanceRef,
    element: DomElement,
    bindingIndex: number,
    event: Event,
    names: readonly string[],
  ): void {
    if (this.#applying || !this.#root.contains(element)) return;
    if (event.type === "submit") event.preventDefault();
    if (
      Reflect.get(event, "isComposing") === true ||
      (this.#composing && element.contains(this.#composing) &&
        (event.type === "submit" || event.type === "input" ||
          event.type === "change" || names.includes("value")))
    ) return;

    const handles = Object.fromEntries(names.map((name) => {
      const value = this.#options.components?.readHandle?.(
        element,
        event,
        name,
      );
      return [
        name,
        value === undefined ? handleValue(element, event, name) : value,
      ];
    }));
    this.#options.onEvent?.({
      instance,
      bindingIndex,
      eventType: event.type,
      handles,
    });
  }
}

/** Captures the inclusive DOM range of an instance, including nested mounts. */
function range(mounted: Mounted): DomNode[] {
  const nodes = [mounted.first];
  while (nodes[nodes.length - 1] !== mounted.last) {
    nodes.push(nodes[nodes.length - 1].nextSibling!);
  }
  return nodes;
}

function moveUntil(
  parent: DomNode,
  start: DomNode,
  end: DomNode,
  before: DomNode,
): void {
  let node = start;
  while (node !== end) {
    const next = node.nextSibling!;
    parent.insertBefore(node, before);
    node = next;
  }
}

/** Reads a declared value from the event or its bound element. */
function handleValue(element: DomElement, event: Event, name: string): unknown {
  for (const source of [event, element]) {
    const value = Reflect.get(source, name);
    switch (typeof value) {
      case "string":
      case "boolean":
      case "number":
      case "bigint":
        return value;
    }
  }
}
