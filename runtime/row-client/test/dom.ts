import type { DomElement, DomHost, DomNode } from "../src/mod.ts";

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
  #text: string;

  constructor(readonly dom: TestDocument, readonly kind: string, text = "") {
    this.#text = text;
    if (dom.atomicMoves) {
      this.moveBefore = (node, before) => {
        this.dom.operations.moves++;
        this.#insert(node as TestNode, before as TestNode | null);
      };
    }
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
    this.#text = text ?? "";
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
      for (const nested of [...child.childNodes]) {
        this.#insert(nested, before as TestNode | null);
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
    this.#detach(child);
    return child;
  }

  contains(node: DomNode | null): boolean {
    for (let cursor = node; cursor; cursor = cursor.parentNode) {
      if (cursor === this) return true;
    }
    return false;
  }

  #detach(node: TestNode): void {
    const index = this.childNodes.indexOf(node);
    if (index < 0) throw new Error("Expected a child node");
    this.dom.selection?.beforeRemove(node, this, index);
    this.childNodes.splice(index, 1);
    node.parentNode = null;
  }

  #insert(node: TestNode, before: TestNode | null): void {
    if (node.parentNode) node.parentNode.#detach(node);
    const index = before
      ? this.childNodes.indexOf(before)
      : this.childNodes.length;
    if (index < 0) throw new Error("Expected a reference child");
    this.dom.selection?.beforeInsert(this, index);
    this.childNodes.splice(index, 0, node);
    node.parentNode = this;
  }
}

class TestElement extends TestNode implements DomElement {
  readonly attributes = new Map<string, string>();
  readonly properties = new Map<string, string>();
  readonly listeners = new Map<string, Set<EventListener>>();
  readonly content?: TestNode | string;
  #value = "";
  checked = false;
  selectionStart = 0;
  selectionEnd = 0;
  scrollTop = 0;
  readonly style = {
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

  constructor(dom: TestDocument, readonly localName: string) {
    super(dom, "element");
    if (localName === "template" && dom.templateContent) {
      this.content = new TestNode(dom, "fragment");
    }
    if (localName === "cf-chat-message") this.content = "";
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
    const clone = new TestElement(this.dom, this.localName);
    for (const [name, value] of this.attributes) {
      clone.attributes.set(name, value);
    }
    return clone;
  }

  setAttribute(name: string, value: string): void {
    this.dom.operations.writes.push(this);
    this.attributes.set(name, value);
  }

  removeAttribute(name: string): void {
    this.dom.operations.writes.push(this);
    this.attributes.delete(name);
  }

  addEventListener(type: string, listener: EventListener): void {
    if (!this.listeners.has(type)) this.listeners.set(type, new Set());
    this.listeners.get(type)!.add(listener);
  }

  removeEventListener(type: string, listener: EventListener): void {
    this.listeners.get(type)?.delete(listener);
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
    for (const node of targets) {
      if (node instanceof TestElement) {
        for (const listener of node.listeners.get(event.type) ?? []) {
          listener(event);
        }
      }
    }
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
  }

  setEnd(node: DomNode, offset: number): void {
    this.endContainer = node;
    this.endOffset = offset;
  }

  beforeRemove(node: DomNode, parent: DomNode, index: number): void {
    if (node.contains(this.startContainer)) {
      this.setStart(parent, index);
    } else if (this.startContainer === parent && this.startOffset > index) {
      this.startOffset--;
    }
    if (node.contains(this.endContainer)) {
      this.setEnd(parent, index);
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

class TestDocument implements DomHost {
  activeElement: TestElement | null = null;
  selection?: TestRange;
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

  select(start: DomNode, from: number, end: DomNode, to: number): TestRange {
    return this.selection = new TestRange(start, from, end, to);
  }

  getSelection() {
    const range = this.selection;
    return range ? { rangeCount: 1, getRangeAt: () => range } : null;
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
  return { document, root: document.createElement("main") };
}
