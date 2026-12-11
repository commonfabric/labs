/** The DOM node operations used by the renderer. */
export interface DomNode {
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
  readonly content?: DomNode;
  readonly style: Pick<CSSStyleDeclaration, "setProperty" | "removeProperty">;
  setAttribute(name: string, value: string): void;
  removeAttribute(name: string): void;
}

/** A browser `Document` or a deterministic DOM adapter. */
export interface DomHost {
  readonly activeElement: DomNode | null;
  createElement(tag: string): DomElement;
  createTextNode(text: string): DomNode;
  createComment(text: string): DomNode;
  createDocumentFragment(): DomNode;
  importNode?(node: DomNode, deep: boolean): DomNode;
}
