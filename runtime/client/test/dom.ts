import type { DomElement, DomHost, DomNode } from "../src/mod.ts";
import type { DomSelection } from "../src/render/dom.ts";

interface Operations {
  elements: string[];
  clones: number;
  inserts: number;
  moves: number;
  removes: number;
  writes: TestNode[];
}

class TestNode implements DomNode {
  readonly childNodes: TestNode[] = [];
  parentNode: TestNode | null = null;
  moveBefore?: (node: DomNode, before: DomNode | null) => void;
  connectedCallback?(): void;
  disconnectedCallback?(): void;
  connectedMoveCallback?(): void;
  #text: string;

  constructor(readonly dom: TestDocument, readonly kind: string, text = "") {
    this.#text = text;
    if (dom.atomicMoves) {
      this.moveBefore = (node, before) => {
        this.dom.operations.moves++;
        this.#insert(node as TestNode, before as TestNode | null, true);
      };
    }
  }

  get ownerDocument() {
    return this.dom;
  }

  get nodeType(): number {
    switch (this.kind) {
      case "element":
        return 1;
      case "text":
        return 3;
      case "comment":
        return 8;
      default:
        return 11;
    }
  }

  get nextSibling(): TestNode | null {
    const siblings = this.parentNode?.childNodes;
    return siblings?.[siblings.indexOf(this) + 1] ?? null;
  }

  get textContent(): string {
    if (this.kind === "text" || this.kind === "comment") return this.#text;
    return this.childNodes.filter((node) => node.kind !== "comment")
      .map((node) => node.textContent).join("");
  }

  set textContent(text: string | null) {
    this.dom.operations.writes.push(this);
    if (this.kind === "text" || this.kind === "comment") {
      this.#text = text ?? "";
      return;
    }
    for (const child of this.childNodes.slice()) this.#detach(child);
    if (text) this.#insert(this.dom.createTextNode(text), null);
  }

  cloneNode(deep: boolean): TestNode {
    this.dom.operations.clones++;
    const clone = this.copy();
    if (deep) {
      for (const child of this.childNodes) {
        clone.#insert(child.cloneNode(true), null);
      }
    }
    return clone;
  }

  copy(): TestNode {
    return new TestNode(this.dom, this.kind, this.#text);
  }

  insertBefore(node: DomNode, before: DomNode | null): TestNode {
    const child = node as TestNode;
    this.dom.operations.inserts++;
    if (child.kind === "fragment") {
      const failAfter = this.dom.root?.contains(this)
        ? this.dom.failPlacementAfter
        : undefined;
      if (failAfter !== undefined) this.dom.failPlacementAfter = undefined;
      let placed = 0;
      for (const nested of [...child.childNodes]) {
        if (placed === failAfter) throw new Error("Fragment placement failed");
        this.#insert(nested, before as TestNode | null);
        placed++;
      }
    } else {
      if (child.parentNode && child.contains(this.dom.activeElement)) {
        this.dom.activeElement = null;
      }
      this.#insert(child, before as TestNode | null);
    }
    return child;
  }

  removeChild(node: DomNode): TestNode {
    const child = node as TestNode;
    this.dom.operations.removes++;
    if (child.contains(this.dom.activeElement)) this.dom.activeElement = null;
    const connected = this.dom.root?.contains(child);
    this.#detach(child);
    if (connected) child.#notify("disconnectedCallback");
    return child;
  }

  contains(node: DomNode | null): boolean {
    for (let cursor = node; cursor; cursor = cursor.parentNode) {
      if (cursor === this) return true;
    }
    return false;
  }

  /** Whether the node is in the document's tree. */
  get isConnected(): boolean {
    return this.dom.root?.contains(this) ?? false;
  }

  append(...nodes: (TestNode | string)[]): void {
    for (const node of nodes) {
      this.insertBefore(
        typeof node === "string" ? this.dom.createTextNode(node) : node,
        null,
      );
    }
  }

  prepend(...nodes: TestNode[]): void {
    const [first = null] = this.childNodes;
    for (const node of nodes) this.insertBefore(node, first);
  }

  replaceChildren(...nodes: TestNode[]): void {
    for (const node of this.childNodes.slice()) this.removeChild(node);
    this.append(...nodes);
  }

  before(...nodes: TestNode[]): void {
    for (const node of nodes) this.parentNode?.insertBefore(node, this);
  }

  after(...nodes: TestNode[]): void {
    const next = this.nextSibling;
    for (const node of nodes) this.parentNode?.insertBefore(node, next);
  }

  replaceWith(...nodes: TestNode[]): void {
    this.before(...nodes);
    this.remove();
  }

  remove(): void {
    this.parentNode?.removeChild(this);
  }

  /** Reports the standard position flags for nodes in the test tree. */
  compareDocumentPosition(other: DomNode): number {
    if (this === other) return 0;
    if (this.contains(other)) return 4 | 16;
    if (other.contains(this)) return 2 | 8;
    const left = treePath(this);
    const right = treePath(other);
    if (left[0] !== right[0]) return 1;
    let index = 1;
    while (left[index] === right[index]) index++;
    const siblings = Array.from(left[index - 1].childNodes);
    return siblings.indexOf(left[index]) < siblings.indexOf(right[index])
      ? 4
      : 2;
  }

  #detach(node: TestNode): void {
    const index = this.childNodes.indexOf(node);
    if (index < 0) throw new Error("Expected a child node");
    this.dom.selection?.getRangeAt().beforeRemove(node, this, index);
    this.childNodes.splice(index, 1);
    node.parentNode = null;
  }

  #insert(node: TestNode, before: TestNode | null, atomic = false): void {
    const connected = this.dom.root?.contains(node);
    if (node.parentNode) node.parentNode.#detach(node);
    if (connected && !atomic) node.#notify("disconnectedCallback");
    const index = before
      ? this.childNodes.indexOf(before)
      : this.childNodes.length;
    if (index < 0) throw new Error("Expected a reference child");
    this.dom.selection?.getRangeAt().beforeInsert(this, index);
    this.childNodes.splice(index, 0, node);
    node.parentNode = this;
    if (this.dom.root?.contains(this)) {
      node.#notify(atomic ? "connectedMoveCallback" : "connectedCallback");
    }
  }

  #notify(
    callback:
      | "connectedCallback"
      | "disconnectedCallback"
      | "connectedMoveCallback",
  ): void {
    if (callback === "connectedMoveCallback" && !this.connectedMoveCallback) {
      this.disconnectedCallback?.();
      this.connectedCallback?.();
    } else {
      this[callback]?.();
    }
    for (const child of this.childNodes) child.#notify(callback);
  }
}

/** The class names of an element. They are not in its `class` attribute. */
class TestClasses {
  readonly #names = new Set<string>();

  add(name: string): void {
    this.#names.add(name);
  }

  remove(name: string): void {
    this.#names.delete(name);
  }

  contains(name: string): boolean {
    return this.#names.has(name);
  }

  toggle(name: string, force = !this.#names.has(name)): boolean {
    if (force) this.add(name);
    else this.remove(name);
    return force;
  }
}

class TestElement extends TestNode implements DomElement {
  readonly attributes = new Map<string, string>();
  readonly properties = new Map<string, string>();
  readonly listeners = new Map<string, Set<EventListener>>();

  /** Listeners that run on the way to the target. */
  readonly captures = new Map<string, Set<EventListener>>();
  readonly content?: TestNode | string;
  readonly lifecycle: string[] = [];
  readonly dataset: Record<string, string> = {};
  readonly classList = new TestClasses();
  #value = "";
  checked = false;
  selectionStart = 0;
  selectionEnd = 0;
  scrollTop = 0;
  readonly style = {
    getPropertyValue: (name: string) =>
      this.properties.get(name) ?? this.#declared(name) ?? "",
    setProperty: (name: string, value: string) => {
      this.dom.operations.writes.push(this);
      this.properties.set(name, value);
    },
    removeProperty: (name: string) => {
      this.dom.operations.writes.push(this);
      const value = this.properties.get(name) ?? "";
      this.properties.delete(name);
      return value;
    },
  };

  constructor(
    dom: TestDocument,
    readonly localName: string,
    readonly namespaceURI?: string,
  ) {
    super(dom, "element");
    if (localName === "template" && dom.templateContent) {
      this.content = new TestNode(dom, "fragment");
    }
    if (localName === "cf-chat-message") this.content = "";
    if (localName === "cf-test-state") {
      this.connectedCallback = () => this.lifecycle.push("connected");
      this.disconnectedCallback = () => {
        this.lifecycle.push("disconnected");
        this.value = "";
      };
      this.connectedMoveCallback = () => this.lifecycle.push("moved");
    }
  }

  /**
   * The value that the `style` attribute gives a custom property. A browser
   * keeps any text for one, but ignores an invalid value of another property,
   * which this class cannot recognize.
   */
  #declared(name: string): string | undefined {
    if (!name.startsWith("--")) return undefined;
    const parts = this.attributes.get("style")?.split(";") ?? [];
    const own = parts.findLast((part) => part.split(":")[0].trim() === name);
    return own?.slice(own.indexOf(":") + 1).trim();
  }

  get value(): string {
    return this.#value;
  }

  set value(value: string) {
    if (
      this.localName === "input" && this.attributes.get("type") === "file" &&
      value !== ""
    ) {
      throw new DOMException(
        "File input only accepts an empty value",
        "InvalidStateError",
      );
    }
    this.#value = value;
  }

  override cloneNode(deep: boolean): TestElement {
    const clone = super.cloneNode(deep) as TestElement;
    if (
      deep && this.content instanceof TestNode &&
      clone.content instanceof TestNode
    ) {
      for (const child of this.content.childNodes) {
        clone.content.insertBefore(child.cloneNode(true), null);
      }
    }
    return clone;
  }

  override copy(): TestElement {
    const clone = new TestElement(this.dom, this.localName, this.namespaceURI);
    for (const [name, value] of this.attributes) {
      clone.attributes.set(name, value);
    }
    return clone;
  }

  getAttribute(name: string) {
    return this.attributes.get(name) ?? null;
  }

  setAttribute(name: string, value: string): void {
    this.dom.operations.writes.push(this);
    this.attributes.set(name, value);
  }

  removeAttribute(name: string): void {
    this.dom.operations.writes.push(this);
    this.attributes.delete(name);
  }

  addEventListener(
    type: string,
    listener: EventListener,
    capture = false,
  ): void {
    const listeners = capture ? this.captures : this.listeners;
    if (!listeners.has(type)) listeners.set(type, new Set());
    listeners.get(type)!.add(listener);
  }

  removeEventListener(
    type: string,
    listener: EventListener,
    capture = false,
  ): void {
    (capture ? this.captures : this.listeners).get(type)?.delete(listener);
  }

  attachShadow(_options: ShadowRootInit): TestNode {
    return this.dom.createDocumentFragment();
  }

  focus(): void {
    this.dom.activeElement = this;
  }

  dispatch(event: Event): void {
    Object.defineProperty(event, "target", { value: this });
    const targets: TestNode[] = [this];
    if (event.bubbles) {
      for (let node = this.parentNode; node; node = node.parentNode) {
        targets.push(node);
      }
    }
    const elements = targets.filter((node) => node instanceof TestElement);
    const paths = [
      ...elements.map(({ captures }) => captures).toReversed(),
      ...elements.map(({ listeners }) => listeners),
    ];
    for (const listeners of paths) {
      for (const listener of listeners.get(event.type) ?? []) listener(event);
      if (event.cancelBubble) return;
    }
  }

  /** Sends an event as the client does. */
  dispatchEvent(event: Event): boolean {
    this.dispatch(event);
    return !event.defaultPrevented;
  }

  /** Finds matching elements at any depth of a rendered subtree. */
  descendants(tag: string): TestElement[] {
    return this.elements().flatMap((child) =>
      child.localName === tag
        ? [child, ...child.descendants(tag)]
        : child.descendants(tag)
    );
  }

  get children(): TestElement[] {
    return this.elements();
  }

  /** Supports a selector that is one tag name. Any other finds nothing. */
  querySelector(tag: string): TestElement | null {
    return this.descendants(tag)[0] ?? null;
  }

  /** Supports a selector that is one tag name. */
  querySelectorAll(tag: string): TestElement[] {
    return this.descendants(tag);
  }

  elements(tag?: string): TestElement[] {
    return this.childNodes.filter((node): node is TestElement =>
      node instanceof TestElement &&
      (tag === undefined || node.localName === tag)
    );
  }
}

/** Models the DOM's live range boundary adjustments during node moves. */
class TestRange {
  constructor(
    public startContainer: DomNode,
    public startOffset: number,
    public endContainer: DomNode,
    public endOffset: number,
  ) {}

  setStart(node: DomNode, offset: number): void {
    this.startContainer = node;
    this.startOffset = offset;
    if (follows(node, offset, this.endContainer, this.endOffset)) {
      this.endContainer = node;
      this.endOffset = offset;
    }
  }

  setEnd(node: DomNode, offset: number): void {
    this.endContainer = node;
    this.endOffset = offset;
    if (follows(this.startContainer, this.startOffset, node, offset)) {
      this.startContainer = node;
      this.startOffset = offset;
    }
  }

  beforeRemove(node: DomNode, parent: DomNode, index: number): void {
    if (node.contains(this.startContainer)) {
      this.startContainer = parent;
      this.startOffset = index;
    } else if (this.startContainer === parent && this.startOffset > index) {
      this.startOffset--;
    }
    if (node.contains(this.endContainer)) {
      this.endContainer = parent;
      this.endOffset = index;
    } else if (this.endContainer === parent && this.endOffset > index) {
      this.endOffset--;
    }
  }

  beforeInsert(parent: DomNode, index: number): void {
    if (this.startContainer === parent && this.startOffset > index) {
      this.startOffset++;
    }
    if (this.endContainer === parent && this.endOffset > index) {
      this.endOffset++;
    }
  }
}

/** Orders boundary points by their path through the DOM tree. */
function follows(start: DomNode, from: number, end: DomNode, to: number) {
  function coordinates(node: DomNode, offset: number): number[] {
    const path = treePath(node);
    return [
      ...path.slice(1).map((child, index) =>
        Array.from(path[index].childNodes).indexOf(child) * 2 + 1
      ),
      offset * 2,
    ];
  }
  const first = coordinates(start, from);
  const last = coordinates(end, to);
  const difference = first.findIndex((value, index) => value !== last[index]);
  return difference >= 0 && first[difference] > last[difference];
}

/** The root and successive ancestors down to the node itself. */
function treePath(node: DomNode): DomNode[] {
  const path = [node];
  for (let parent = node.parentNode; parent; parent = parent.parentNode) {
    path.push(parent);
  }
  return path.reverse();
}

/** A selection whose directional endpoints follow its live range. */
class TestSelection implements DomSelection {
  readonly rangeCount = 1;
  readonly setBaseAndExtent?: DomSelection["setBaseAndExtent"];
  readonly collapse?: DomSelection["collapse"];
  readonly extend?: DomSelection["extend"];
  #range: TestRange;
  #backwards: boolean;

  constructor(
    range: TestRange,
    backwards: boolean,
    api: "setBaseAndExtent" | "extend" | "range",
  ) {
    this.#range = range;
    this.#backwards = backwards;
    if (api === "setBaseAndExtent") this.setBaseAndExtent = this.#set;
    if (api === "extend") {
      this.collapse = (node, offset = 0) => {
        if (node) this.#set(node, offset, node, offset);
      };
      this.extend = (node, offset = 0) => {
        this.#set(this.anchorNode, this.anchorOffset, node, offset);
      };
    }
  }

  get anchorNode(): DomNode {
    return this.#backwards
      ? this.#range.endContainer
      : this.#range.startContainer;
  }

  get anchorOffset(): number {
    return this.#backwards ? this.#range.endOffset : this.#range.startOffset;
  }

  get focusNode(): DomNode {
    return this.#backwards
      ? this.#range.startContainer
      : this.#range.endContainer;
  }

  get focusOffset(): number {
    return this.#backwards ? this.#range.startOffset : this.#range.endOffset;
  }

  getRangeAt(): TestRange {
    return this.#range;
  }

  #set(anchor: DomNode, from: number, focus: DomNode, to: number): void {
    this.#backwards = follows(anchor, from, focus, to);
    const [start, startOffset, end, endOffset] = this.#backwards
      ? [focus, to, anchor, from] as const
      : [anchor, from, focus, to] as const;
    this.#range = new TestRange(start, startOffset, end, endOffset);
  }
}

class TestDocument implements DomHost {
  activeElement: TestElement | null = null;
  root?: TestElement;
  selection?: TestSelection;
  failPlacementAfter?: number;
  operations: Operations = {
    elements: [],
    clones: 0,
    inserts: 0,
    moves: 0,
    removes: 0,
    writes: [],
  };

  constructor(
    readonly atomicMoves: boolean,
    readonly templateContent: boolean,
  ) {}

  select(
    start: DomNode,
    from: number,
    end: DomNode,
    to: number,
    { backwards = false, api = "setBaseAndExtent" }: {
      backwards?: boolean;
      api?: "setBaseAndExtent" | "extend" | "range";
    } = {},
  ): TestRange {
    const range = new TestRange(start, from, end, to);
    this.selection = new TestSelection(range, backwards, api);
    return range;
  }

  getSelection() {
    return this.selection ?? null;
  }

  reset(): void {
    this.operations = {
      elements: [],
      clones: 0,
      inserts: 0,
      moves: 0,
      removes: 0,
      writes: [],
    };
  }

  createElementNS(namespace: string, tag: string) {
    return new TestElement(this, tag, namespace);
  }

  createElement(tag: string): TestElement {
    this.operations.elements.push(tag);
    return new TestElement(this, tag.toLowerCase());
  }

  createTextNode(text: string): TestNode {
    return new TestNode(this, "text", text);
  }

  createComment(text: string): TestNode {
    return new TestNode(this, "comment", text);
  }

  createDocumentFragment(): TestNode {
    return new TestNode(this, "fragment");
  }
}

/** Creates an isolated test DOM with externally visible operation counts. */
export function testDom(atomicMoves = true, templateContent = true) {
  const document = new TestDocument(atomicMoves, templateContent);
  const root = document.root = document.createElement("main");
  return { document, root };
}

/** An event as the browser marks one that a person made. */
export function trusted(event: Event, target: DomElement | EventTarget): Event {
  return new Proxy(event, {
    get(source, name) {
      if (name === "isTrusted") return true;
      if (name === "eventPhase") return Event.AT_TARGET;
      if (name === "composedPath") return () => [target];
      const value = Reflect.get(source, name, source);
      return typeof value === "function" ? value.bind(source) : value;
    },
  });
}
