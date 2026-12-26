import { expect } from "@std/expect";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { confirmInShell } from "../src/row/confirmation.ts";

/** The parts of a document element that a confirmation uses. */
class Node {
  textContent = "";
  style = {};
  open = false;
  children: Node[] = [];
  parentNode?: Node;
  onclick?: (event: { isTrusted: boolean }) => void;

  constructor(readonly tag: string) {}

  append(...nodes: Node[]) {
    for (const node of nodes) {
      node.parentNode = this;
      this.children.push(node);
    }
  }

  remove() {
    const parent = this.parentNode!;
    parent.children = parent.children.filter((node) => node !== this);
    this.parentNode = undefined;
  }

  showModal() {
    this.open = true;
  }

  close() {
    this.open = false;
  }
}

/** A window with a document of its own, where a person can press a button. */
class Page extends EventTarget {
  top: unknown = this;
  opener: unknown = "the page that opened it";
  closed = false;
  navigator = { userActivation: { isActive: true } };
  body = new Node("body");
  document = {
    title: "",
    body: this.body,
    defaultView: this,
    createElement: (tag: string) => new Node(tag),
    hasFocus: () => true,
  };

  close() {
    this.closed = true;
  }

  /** The texts of the open dialog, and none without a dialog. */
  get shown() {
    return this.body.children.flatMap((dialog) =>
      dialog.children.map((node) => node.textContent)
    );
  }

  press(label: string, isTrusted = true) {
    this.body.children[0].children.find((node) => node.textContent === label)!
      .onclick!({ isTrusted });
  }
}

/** Lets each promise that has settled run what waits for it. */
const turn = () => new Promise((resolve) => setTimeout(resolve));

describe("confirmInShell()", () => {
  let page: Page;
  let popup: Page | null;
  let opened: unknown[][];
  let originals: [string, PropertyDescriptor | undefined][];

  /** Shows the page in its own window, or in a frame of another page. */
  function show(framed: boolean) {
    const globals = {
      self: globalThis,
      top: framed ? {} : globalThis,
      document: page.document,
      location: new URL("https://shell.invalid/space"),
      MutationObserver: class {
        observe() {}
        disconnect() {}
        takeRecords() {
          return [];
        }
      },
      open: (...args: unknown[]) => {
        opened.push(args);
        return popup;
      },
    };
    for (const [name, value] of Object.entries(globals)) {
      originals.push([
        name,
        Object.getOwnPropertyDescriptor(globalThis, name),
      ]);
      Object.defineProperty(globalThis, name, { configurable: true, value });
    }
  }

  beforeEach(() => {
    page = new Page();
    popup = new Page();
    opened = [];
    originals = [];
  });

  afterEach(() => {
    for (const [name, original] of originals) {
      if (original) Object.defineProperty(globalThis, name, original);
      else Reflect.deleteProperty(globalThis, name);
    }
  });

  it("asks on a page that has its own window, and returns the time of the press", async () => {
    show(false);
    const confirmed = confirmInShell("Grant?", "To Bea", () => 7n);
    expect(page.shown).toEqual(["Grant?", "To Bea", "Cancel", "Confirm"]);
    page.press("Confirm", false);
    await turn();
    expect(page.shown).not.toEqual([]);
    page.press("Confirm");
    expect(await confirmed).toBe(7n);
    expect(page.shown).toEqual([]);
    expect(opened).toEqual([]);
  });

  for (const answer of ["Confirm", "Cancel"]) {
    it(`asks for a framed page in a window that cannot reach it, and closes the window on "${answer}"`, async () => {
      show(true);
      const confirmed = confirmInShell("Grant?", "To Bea", () => 7n);
      confirmed.catch(() => {});
      // The frame shows only what the window will ask.
      expect(page.shown).toEqual([
        "Review in a separate window",
        "Grant?",
        "Cancel",
        "Open review",
      ]);
      expect(opened).toEqual([]);
      page.press("Open review");
      await turn();
      expect(page.shown).toEqual([]);
      expect(opened).toEqual([["about:blank", "_blank", "popup"]]);
      expect(popup!.opener).toBe(null);
      expect(popup!.document.title).toBe("https://shell.invalid");
      expect(popup!.shown).toEqual(["Grant?", "To Bea", "Cancel", "Confirm"]);
      expect(popup!.closed).toBe(false);
      popup!.press(answer);
      if (answer === "Confirm") expect(await confirmed).toBe(7n);
      else await expect(confirmed).rejects.toThrow("Confirmation canceled");
      expect(popup!.closed).toBe(true);
    });
  }

  for (const blocked of [true, false]) {
    it(`confirms nothing when the window is ${blocked ? "blocked" : "a frame"}`, async () => {
      show(true);
      const frame = new Page();
      frame.top = page;
      popup = blocked ? null : frame;
      const confirmed = confirmInShell("Grant?", "To Bea");
      confirmed.catch(() => {});
      page.press("Open review");
      await expect(confirmed).rejects.toThrow("Review window unavailable");
      expect(frame.shown).toEqual([]);
    });
  }
});
