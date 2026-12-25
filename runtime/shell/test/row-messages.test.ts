import { expect } from "@std/expect";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { showMessage } from "../src/row/messages.ts";
import { installGlobals } from "./browser-globals.ts";

/** The parts of a document element that the messages use. */
class Node {
  textContent = "";
  className = "";
  children: Node[] = [];
  parent?: Node;
  attributes = new Map<string, string>();
  scrollTop = 0;
  scrollHeight = 40;
  onclick?: () => void;

  constructor(readonly tag: string) {}

  get localName() {
    return this.tag;
  }

  setAttribute(name: string, value: string) {
    this.attributes.set(name, value);
  }

  append(...nodes: Node[]) {
    for (const node of nodes) {
      node.remove();
      node.parent = this;
      this.children.push(node);
    }
  }

  after(node: Node) {
    const siblings = this.parent!.children;
    node.parent = this.parent;
    siblings.splice(siblings.indexOf(this) + 1, 0, node);
  }

  remove() {
    if (this.parent) {
      this.parent.children = this.parent.children.filter((n) => n !== this);
    }
    this.parent = undefined;
  }
}

describe("messages", () => {
  let body: Node;
  let nav: Node;
  let page: Node;
  let restore: () => void;

  /** The box with the messages, where the page has one. */
  const box = () => page.children.find((n) => n.className === "row-messages");
  /** The texts that the box shows, from top to bottom. */
  const shown = () => box()?.children[0].children.map((n) => n.textContent);

  beforeEach(() => {
    body = new Node("body");
    page = new Node("div");
    nav = new Node("nav");
    page.append(nav, new Node("main"));
    body.append(page);
    const query = (selector: string) => {
      const inBody = page.parent === body;
      if (selector === ".row-shell:not(:has(~ .row-interruption)) > nav") {
        return inBody && body.children.at(-1) === page ? nav : null;
      }
      if (selector === ".row-shell > .row-messages > [role=alert]") {
        return (inBody && box()?.children[0]) || null;
      }
      throw new Error("Unexpected selector " + selector);
    };
    restore = installGlobals({
      document: {
        body: Object.assign(body, { querySelector: query }),
        createElement: (tag: string) => new Node(tag),
      },
    });
  });

  afterEach(() => restore());

  it("stand between the navigation and the view, and are announced", () => {
    showMessage("Session refused");

    expect(page.children.indexOf(box()!)).toBe(1);
    expect(box()!.children[0].attributes.get("role")).toBe("alert");
    expect(shown()).toEqual(["Session refused"]);
    expect(body.children).toEqual([page]);
  });

  it("share one box, with the last one in view", () => {
    showMessage("first");
    showMessage("second");

    expect(page.children.length).toBe(3);
    expect(shown()).toEqual(["first", "second"]);
    expect(box()!.children[0].scrollTop).toBe(40);
  });

  it("list a repeated message once, at the end", () => {
    showMessage("first");
    showMessage("second");
    showMessage("first");

    expect(shown()).toEqual(["second", "first"]);
  });

  it("go away when dismissed, and a later message appears again", () => {
    showMessage("first");
    box()!.children[1].onclick!();
    expect(box()).toBeUndefined();

    showMessage("second");
    expect(shown()).toEqual(["second"]);
  });

  it("are the text of a window that shows no page", () => {
    page.remove();
    showMessage("Could not reconnect.");
    showMessage("Could not reconnect.");

    expect(body.children.map((n) => [n.tag, n.textContent])).toEqual([
      ["p", "Could not reconnect."],
    ]);
  });

  it("stand beside a page that the notice of an interruption hides", () => {
    body.append(new Node("section"));
    showMessage("Server unavailable");

    expect(box()).toBeUndefined();
    expect(body.children.at(-1)!.textContent).toBe("Server unavailable");
  });
});
