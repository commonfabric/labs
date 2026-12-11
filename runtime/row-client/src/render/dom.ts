/** The live selection and range operations used when moving DOM nodes. */
export interface DomSelection {
  /** Anchor node and offset, which identify a backwards selection. */
  readonly anchorNode?: DomNode | null;
  readonly anchorOffset?: number;

  /** Number of live ranges in the selection. */
  readonly rangeCount: number;

  /** Returns a live range whose boundaries may be adjusted by DOM mutations. */
  getRangeAt(index: number): DomRange;

  /** Sets a single selection with an explicit anchor and focus. */
  setBaseAndExtent?(
    anchorNode: DomNode,
    anchorOffset: number,
    focusNode: DomNode,
    focusOffset: number,
  ): void;
}

/** The boundary points of a live DOM range. */
interface DomRange {
  /** Node containing the start boundary. */
  readonly startContainer: DomNode;

  /** Offset of the start boundary within its node. */
  readonly startOffset: number;

  /** Node containing the end boundary. */
  readonly endContainer: DomNode;

  /** Offset of the end boundary within its node. */
  readonly endOffset: number;

  /** Sets the start boundary on the live range. */
  setStart(node: DomNode, offset: number): void;

  /** Sets the end boundary on the live range. */
  setEnd(node: DomNode, offset: number): void;
}

/** The DOM node operations used by the renderer. */
export interface DomNode {
  readonly nodeType: number;
  readonly activeElement?: DomNode | null;
  readonly ownerDocument?: DomHost | null;
  readonly childNodes: ArrayLike<DomNode>;
  readonly parentNode: DomNode | null;
  readonly nextSibling: DomNode | null;
  textContent: string | null;
  cloneNode(deep: boolean): DomNode;
  insertBefore(node: DomNode, before: DomNode | null): DomNode;
  removeChild(node: DomNode): DomNode;
  contains(node: DomNode | null): boolean;
  getRootNode?(): DomNode;
  getSelection?(): DomSelection | null;
  moveBefore?(node: DomNode, before: DomNode | null): void;
}

/** A root that can host content and capture editing events. */
export interface DomContainer extends DomNode {
  addEventListener(
    type: string,
    listener: EventListener,
    capture?: boolean,
  ): void;
  removeEventListener(
    type: string,
    listener: EventListener,
    capture?: boolean,
  ): void;
}

/** An HTML element or its equivalent in a DOM adapter. */
export interface DomElement extends DomContainer {
  readonly localName: string;
  readonly content?: unknown;
  readonly style: Pick<CSSStyleDeclaration, "setProperty" | "removeProperty">;
  setAttribute(name: string, value: string): void;
  removeAttribute(name: string): void;
}

/** A browser `Document` or a deterministic DOM adapter. */
export interface DomHost {
  readonly activeElement: DomNode | null;
  getSelection?(): DomSelection | null;
  createElement(tag: string): DomElement;
  createTextNode(text: string): DomNode;
  createComment(text: string): DomNode;
  createDocumentFragment(): DomNode;
  importNode?(node: DomNode, deep: boolean): DomNode;
}
